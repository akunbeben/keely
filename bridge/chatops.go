package main

import (
	"fmt"
	"os"
	"strings"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/appstate"
	"go.mau.fi/whatsmeow/proto/waCommon"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/proto/waSyncAction"
	"go.mau.fi/whatsmeow/types"
	"go.mau.fi/whatsmeow/types/events"
	"google.golang.org/protobuf/proto"
)

// appStateVersion marks a full app state sync done after chat actions were first handled, so
// deletes, pins and archives made earlier on the phone apply too.
const appStateVersion = "1"

func (b *Bridge) resyncAppState(cli *whatsmeow.Client) {
	if b.store.Meta(b.ctx, "appstate") == appStateVersion {
		return
	}
	for _, name := range []appstate.WAPatchName{appstate.WAPatchRegularHigh, appstate.WAPatchRegularLow} {
		if err := cli.FetchAppState(b.ctx, name, true, false); err != nil {
			b.log.Warnf("app state %s: %v", name, err)
			return
		}
	}
	_ = b.store.SetMeta(b.ctx, "appstate", appStateVersion)
	b.markDirty()
}

func rangeTS(r *waSyncAction.SyncActionMessageRange) int64 { return r.GetLastMessageTimestamp() }

// onChatAction applies a chat change made on another device.
func (b *Bridge) onChatAction(evt any) {
	var jid types.JID
	switch e := evt.(type) {
	case *events.DeleteChat:
		jid = e.JID
	case *events.ClearChat:
		jid = e.JID
	case *events.Pin:
		jid = e.JID
	case *events.Archive:
		jid = e.JID
	case *events.MarkChatAsRead:
		jid = e.JID
	case *events.DeleteForMe:
		jid = e.ChatJID
	}
	chat, ok := b.chatOf(types.MessageSource{Chat: jid})
	if !ok {
		return
	}
	switch e := evt.(type) {
	case *events.DeleteChat:
		b.removeUpTo(chat, rangeTS(e.Action.GetMessageRange()))
	case *events.ClearChat:
		b.removeUpTo(chat, rangeTS(e.Action.GetMessageRange()))
	case *events.Pin:
		v := int64(0)
		if e.Action.GetPinned() {
			v = e.Timestamp.Unix()
		}
		_ = b.store.SetFlag(b.ctx, chat, "pinned", v)
	case *events.Archive:
		_ = b.store.SetFlag(b.ctx, chat, "archived", boolInt(e.Action.GetArchived()))
	case *events.MarkChatAsRead:
		if e.Action.GetRead() {
			_ = b.store.MarkRead(b.ctx, chat)
		} else {
			_ = b.store.SetFlag(b.ctx, chat, "marked_unread", 1)
		}
	case *events.DeleteForMe:
		files, err := b.store.DeleteMsg(b.ctx, chat, e.MessageID)
		if err == nil {
			b.removeFiles(files)
			b.emit(map[string]any{"t": "deleted", "jid": chat, "id": e.MessageID})
		}
	}
	b.markDirty()
}

func boolInt(v bool) int64 {
	if v {
		return 1
	}
	return 0
}

// removeFiles deletes media files this app downloaded. Files elsewhere (wacli's archive) stay.
func (b *Bridge) removeFiles(files []string) {
	for _, f := range files {
		if strings.HasPrefix(f, b.mediaDir+string(os.PathSeparator)) {
			_ = os.Remove(f)
		}
	}
}

// removeUpTo deletes a chat's messages up to `ts`, here and in the open view.
func (b *Bridge) removeUpTo(chat string, ts int64) {
	files, err := b.store.DeleteUpTo(b.ctx, chat, ts)
	if err != nil {
		b.log.Errorf("delete chat: %v", err)
		return
	}
	b.removeFiles(files)
	b.mu.Lock()
	open := b.open
	b.mu.Unlock()
	if open == chat {
		b.sendHistory(chat)
	}
}

// lastKey names a chat's newest message for patches that say up to where they apply.
func (b *Bridge) lastKey(cli *whatsmeow.Client, chat types.JID) (time.Time, *waCommon.MessageKey) {
	m, err := b.store.Last(b.ctx, chat.String())
	if err != nil || m == nil {
		return time.Time{}, nil
	}
	key := &waCommon.MessageKey{RemoteJID: proto.String(chat.String()), FromMe: proto.Bool(m.FromMe), ID: proto.String(m.ID)}
	if !m.FromMe {
		key.Participant = proto.String(chat.String())
	}
	return time.Unix(m.TS, 0), key
}

// chatAction runs a chat menu action here and syncs it to the account's other devices.
func (b *Bridge) chatAction(c command) {
	cli := b.client()
	jid, err := types.ParseJID(c.JID)
	if cli == nil || err != nil || !cli.IsLoggedIn() {
		b.fail("Not connected.")
		return
	}
	ts, key := b.lastKey(cli, jid)
	var patch appstate.PatchInfo
	switch c.C {
	case "pin":
		patch = appstate.BuildPin(jid, c.On)
	case "archive":
		patch = appstate.BuildArchive(jid, c.On, ts, key)
	case "mark":
		patch = appstate.BuildMarkChatAsRead(jid, c.On, ts, key)
	case "delete_chat":
		patch = appstate.BuildDeleteChat(jid, ts, key, true)
	case "clear_chat":
		patch = appstate.PatchInfo{Type: appstate.WAPatchRegularHigh, Mutations: []appstate.MutationInfo{{
			Index:   []string{appstate.IndexClearChat, jid.String(), "1", "0"},
			Version: 6,
			Value: &waSyncAction.SyncActionValue{ClearChatAction: &waSyncAction.ClearChatAction{
				MessageRange: &waSyncAction.SyncActionMessageRange{LastMessageTimestamp: proto.Int64(ts.Unix())},
			}},
		}}}
	}
	if err := cli.SendAppState(b.ctx, patch); err != nil {
		b.log.Warnf("%s: %v", c.C, err)
		b.fail("Couldn't save the change to WhatsApp.")
		return
	}
	// Apply here at once; the server doesn't echo a patch back to the device that sent it.
	chat := jid.String()
	switch c.C {
	case "pin":
		v := int64(0)
		if c.On {
			v = time.Now().Unix()
		}
		_ = b.store.SetFlag(b.ctx, chat, "pinned", v)
	case "archive":
		_ = b.store.SetFlag(b.ctx, chat, "archived", boolInt(c.On))
		if c.On {
			_ = b.store.SetFlag(b.ctx, chat, "pinned", 0)
		}
	case "mark":
		if c.On {
			_ = b.store.MarkRead(b.ctx, chat)
		} else {
			_ = b.store.SetFlag(b.ctx, chat, "marked_unread", 1)
		}
	case "delete_chat", "clear_chat":
		b.removeUpTo(chat, 0)
	}
	b.markDirty()
}

// deleteMsg deletes a message for this account only, or for everyone when it's the user's own.
func (b *Bridge) deleteMsg(c command) {
	cli := b.client()
	jid, err := types.ParseJID(c.JID)
	if cli == nil || err != nil || !cli.IsLoggedIn() {
		b.fail("Not connected.")
		return
	}
	m, err := b.store.Get(b.ctx, c.JID, c.ID)
	if err != nil || m == nil {
		return
	}
	if c.On {
		if !m.FromMe {
			return
		}
		if _, err := cli.SendMessage(b.ctx, jid, cli.BuildRevoke(jid, types.EmptyJID, c.ID)); err != nil {
			b.log.Warnf("revoke: %v", err)
			b.fail("Couldn't delete the message for everyone.")
			return
		}
		if m, err := b.store.Revoke(b.ctx, c.JID, c.ID); err == nil && m != nil {
			b.emitMsg(c.JID, m)
		}
		b.markDirty()
		return
	}
	fromMe, sender := "0", "0"
	if m.FromMe {
		fromMe = "1"
	} else if m.Sender != "" {
		sender = m.Sender
	}
	patch := appstate.PatchInfo{Type: appstate.WAPatchRegularHigh, Mutations: []appstate.MutationInfo{{
		Index:   []string{appstate.IndexDeleteMessageForMe, jid.String(), c.ID, fromMe, sender},
		Version: 3,
		Value: &waSyncAction.SyncActionValue{DeleteMessageForMeAction: &waSyncAction.DeleteMessageForMeAction{
			DeleteMedia: proto.Bool(true), MessageTimestamp: proto.Int64(m.TS),
		}},
	}}}
	if err := cli.SendAppState(b.ctx, patch); err != nil {
		b.log.Warnf("delete for me: %v", err)
		b.fail("Couldn't delete the message.")
		return
	}
	files, _ := b.store.DeleteMsg(b.ctx, c.JID, c.ID)
	b.removeFiles(files)
	b.emit(map[string]any{"t": "deleted", "jid": c.JID, "id": c.ID})
	b.markDirty()
}

// edit changes the text of one of the user's own messages.
func (b *Bridge) edit(c command) {
	cli := b.client()
	jid, err := types.ParseJID(c.JID)
	text := strings.TrimSpace(c.Text)
	if cli == nil || err != nil || text == "" {
		return
	}
	m, err := b.store.Get(b.ctx, c.JID, c.ID)
	if err != nil || m == nil || !m.FromMe {
		return
	}
	var content *waE2E.Message
	if m.Kind == kindImage {
		kind, blob, err := b.store.Media(b.ctx, c.JID, c.ID)
		var im waE2E.ImageMessage
		if err != nil || kind != kindImage || proto.Unmarshal(blob, &im) != nil {
			return
		}
		im.Caption = &text
		content = &waE2E.Message{ImageMessage: &im}
	} else {
		content = &waE2E.Message{Conversation: &text}
	}
	if _, err := cli.SendMessage(b.ctx, jid, cli.BuildEdit(jid, c.ID, content)); err != nil {
		b.log.Warnf("edit: %v", err)
		b.fail("Couldn't edit the message.")
		return
	}
	if m, err := b.store.Edit(b.ctx, c.JID, c.ID, text); err == nil && m != nil {
		b.emitMsg(c.JID, m)
	}
	b.markDirty()
}

// quoteOf builds the reply context for message `id` in `chat`.
func (b *Bridge) quoteOf(cli *whatsmeow.Client, chat types.JID, id string) (*waE2E.ContextInfo, *Msg) {
	q, err := b.store.MediaRow(b.ctx, chat.String(), id)
	if err != nil {
		return nil, nil
	}
	orig, err := b.store.Get(b.ctx, chat.String(), id)
	if err != nil || orig == nil {
		return nil, nil
	}
	sender := chat
	if orig.FromMe && cli.Store.ID != nil {
		sender = cli.Store.ID.ToNonAD()
	} else if orig.Sender != "" {
		if s, err := types.ParseJID(orig.Sender); err == nil {
			sender = s
		}
	}
	quoted := &waE2E.Message{Conversation: proto.String(q.Text)}
	if q.Kind == kindImage {
		var im waE2E.ImageMessage
		if proto.Unmarshal(q.media, &im) == nil {
			quoted = &waE2E.Message{ImageMessage: &im}
		}
	}
	ci := &waE2E.ContextInfo{StanzaID: proto.String(id), Participant: proto.String(sender.String()), QuotedMessage: quoted}
	return ci, orig
}

// forward sends a copy of message `id` from chat `from` to chat `to`.
func (b *Bridge) forward(c command) {
	cli := b.client()
	to, err := types.ParseJID(c.JID)
	if cli == nil || err != nil || !cli.IsLoggedIn() {
		b.fail("Not connected.")
		return
	}
	src, err := b.store.MediaRow(b.ctx, c.From, c.ID)
	if err != nil {
		return
	}
	ci := &waE2E.ContextInfo{IsForwarded: proto.Bool(true), ForwardingScore: proto.Uint32(1)}
	var msg *waE2E.Message
	switch src.Kind {
	case kindImage:
		var im waE2E.ImageMessage
		if proto.Unmarshal(src.media, &im) != nil {
			return
		}
		im.ContextInfo = ci
		msg = &waE2E.Message{ImageMessage: &im}
	case kindSticker:
		var sm waE2E.StickerMessage
		if proto.Unmarshal(src.media, &sm) != nil {
			return
		}
		sm.ContextInfo = ci
		msg = &waE2E.Message{StickerMessage: &sm}
	case kindVideo:
		var vm waE2E.VideoMessage
		if proto.Unmarshal(src.media, &vm) != nil {
			return
		}
		vm.ContextInfo = ci
		msg = &waE2E.Message{VideoMessage: &vm}
	case kindDocument:
		var dm waE2E.DocumentMessage
		if proto.Unmarshal(src.media, &dm) != nil {
			return
		}
		dm.ContextInfo = ci
		msg = &waE2E.Message{DocumentMessage: &dm}
	case kindAudio:
		// Voice messages from older versions kept no media to forward.
		var am waE2E.AudioMessage
		if len(src.media) == 0 || proto.Unmarshal(src.media, &am) != nil {
			return
		}
		am.ContextInfo = ci
		msg = &waE2E.Message{AudioMessage: &am}
	case "":
		if src.Text == "" {
			return
		}
		msg = &waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: proto.String(src.Text), ContextInfo: ci}}
	default:
		return
	}
	m := Msg{ID: cli.GenerateMessageID(), FromMe: true, TS: time.Now().Unix(), Text: src.Text, Status: statusPending,
		Kind: src.Kind, W: src.W, H: src.H, File: src.File, Thumb: src.Thumb, Forwarded: true, media: src.media}
	b.sendBuilt(to, &m, msg)
}

// sendBuilt stores an outgoing message, shows it, and sends it in the background.
func (b *Bridge) sendBuilt(to types.JID, m *Msg, msg *waE2E.Message) {
	if err := b.showOutgoing(to.String(), m); err != nil {
		b.fail(err.Error())
		return
	}
	go b.deliver(b.client(), to, m.ID, msg)
}

// showOutgoing stores an outgoing message as pending and shows it.
func (b *Bridge) showOutgoing(chat string, m *Msg) error {
	if _, err := b.store.Insert(b.ctx, chat, *m); err != nil {
		return fmt.Errorf("Couldn't save the message: %w", err)
	}
	b.emitMsg(chat, m)
	b.markDirty()
	return nil
}

// deliver sends a stored message and records how it went.
func (b *Bridge) deliver(cli *whatsmeow.Client, to types.JID, id string, msg *waE2E.Message) error {
	chat := to.String()
	status := statusSent
	_, err := cli.SendMessage(b.ctx, to, msg, whatsmeow.SendRequestExtra{ID: id})
	if err != nil {
		b.log.Warnf("send: %v", err)
		status = statusFailed
	}
	if got, err := b.store.SetStatus(b.ctx, chat, id, status); err == nil && got != nil {
		b.emitMsg(chat, got)
	}
	b.markDirty() // the list's ticks follow the last message's status
	return err
}

// contextOf returns the reply and forward details a received message carries.
func contextOf(m *waE2E.Message) *waE2E.ContextInfo {
	switch {
	case m.GetExtendedTextMessage() != nil:
		return m.GetExtendedTextMessage().GetContextInfo()
	case m.GetImageMessage() != nil:
		return m.GetImageMessage().GetContextInfo()
	case m.GetStickerMessage() != nil:
		return m.GetStickerMessage().GetContextInfo()
	case m.GetVideoMessage() != nil:
		return m.GetVideoMessage().GetContextInfo()
	case m.GetDocumentMessage() != nil:
		return m.GetDocumentMessage().GetContextInfo()
	case m.GetAudioMessage() != nil:
		return m.GetAudioMessage().GetContextInfo()
	}
	return nil
}

// applyContext fills a received message's quote and forward fields.
func (b *Bridge) applyContext(m *Msg, raw *waE2E.Message) {
	ci := contextOf(raw)
	if ci == nil {
		return
	}
	m.Forwarded = ci.GetIsForwarded()
	if id := ci.GetStanzaID(); id != "" && ci.GetQuotedMessage() != nil {
		q := contentOf(ci.GetQuotedMessage())
		m.QuoteID = id
		m.QuoteText = q.Text
		switch {
		case q.Kind == kindImage && q.Text == "":
			m.QuoteText = "Photo"
		case q.Kind == kindImage:
			m.QuoteText = "Photo · " + q.Text
		case q.Kind == kindSticker:
			m.QuoteText = "Sticker"
		case q.Kind == kindVideo:
			m.QuoteText = strings.TrimSuffix("Video · "+q.Text, " · ")
		case q.Kind == kindDocument:
			m.QuoteText = "Document · " + q.Text
		}
		if cli := b.client(); cli != nil && cli.Store.ID != nil {
			p, _ := types.ParseJID(ci.GetParticipant())
			m.QuoteFromMe = p.User == cli.Store.ID.User || (!cli.Store.LID.IsEmpty() && p.User == cli.Store.LID.User)
			if !m.QuoteFromMe && !p.IsEmpty() {
				m.QuoteName = b.personName(b.phoneJID(p.ToNonAD(), types.EmptyJID), "")
			}
		}
	}
	// "@6281234" in the text becomes "@Name", as WhatsApp shows mentions.
	for _, mj := range ci.GetMentionedJID() {
		j, err := types.ParseJID(mj)
		if err != nil {
			continue
		}
		m.MentionJIDs = append(m.MentionJIDs, j.ToNonAD().String())
		if !strings.Contains(m.Text, "@"+j.User) {
			continue
		}
		name, ok := b.mentionName(j.User)
		if !ok {
			// A tag WhatsApp named for us: its number is the best we have.
			name = strings.TrimLeft(b.personName(b.phoneJID(j.ToNonAD(), types.EmptyJID), ""), "@")
		}
		m.Text = strings.ReplaceAll(m.Text, "@"+j.User, "@"+name)
		m.Mentions = append(m.Mentions, name)
	}
}
