package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/appstate"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/proto/waSyncAction"
	"go.mau.fi/whatsmeow/types"
	"google.golang.org/protobuf/proto"

	"keely/bridge/core"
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

// applyChatAct changes a chat here: an action done on another device, or one just synced to them.
func (b *Bridge) applyChatAct(chat string, a core.ChatAct) {
	out := a.Outcome()
	for _, f := range out.Flags {
		_ = b.store.SetFlag(b.ctx, chat, f.Name, f.Value)
	}
	if out.Read {
		_ = b.store.MarkRead(b.ctx, chat)
	}
	if out.Delete {
		b.removeUpTo(chat, a.TS)
	}
	b.markDirty()
}

// dropMsg removes one message, for this account only.
func (b *Bridge) dropMsg(chat, id string) {
	files, err := b.store.DeleteMsg(b.ctx, chat, id)
	if err != nil {
		b.log.Errorf("delete message: %v", err)
		return
	}
	b.removeFiles(files)
	b.emit(map[string]any{"t": "deleted", "jid": chat, "id": id})
	b.markDirty()
}

// removeFiles deletes media files in the media folder. Files elsewhere stay.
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

// chatAction runs a chat menu action and syncs it to the account's other devices. Its error is a
// sentence for the user.
func (b *Bridge) chatAction(ctx context.Context, chat string, a core.ChatAct) error {
	cli := b.client()
	jid, err := types.ParseJID(chat)
	if cli == nil || err != nil || !cli.IsLoggedIn() {
		return errors.New("Not connected.")
	}
	if a.Do == core.PinChat {
		a.TS = time.Now().Unix()
	}
	last, _ := b.store.Last(b.ctx, chat)
	if err := cli.SendAppState(ctx, chatPatch(jid, a, last)); err != nil {
		b.log.Warnf("%s: %v", a.Do, err)
		return errors.New("Couldn't save the change to WhatsApp.")
	}
	// Apply here at once; the server doesn't echo a patch back to the device that sent it.
	b.applyChatAct(chat, a)
	return nil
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
	b.dropMsg(c.JID, c.ID)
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
	// The tags go out as real mentions again: an edit replaces the whole message.
	wire, tagged, names := core.TagWire(text, c.Mentions)
	var ci *waE2E.ContextInfo
	if len(tagged) > 0 {
		ci = &waE2E.ContextInfo{MentionedJID: tagged}
	}
	var content *waE2E.Message
	if m.Kind == core.KindImage {
		kind, blob, err := b.store.Media(b.ctx, c.JID, c.ID)
		var im waE2E.ImageMessage
		if err != nil || kind != core.KindImage || proto.Unmarshal(blob, &im) != nil {
			return
		}
		im.Caption, im.ContextInfo = &wire, ci
		content = &waE2E.Message{ImageMessage: &im}
	} else if ci != nil {
		content = &waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: &wire, ContextInfo: ci}}
	} else {
		content = &waE2E.Message{Conversation: &wire}
	}
	if _, err := cli.SendMessage(b.ctx, jid, cli.BuildEdit(jid, c.ID, content)); err != nil {
		b.log.Warnf("edit: %v", err)
		b.fail("Couldn't edit the message.")
		return
	}
	if m, err := b.store.EditTagged(b.ctx, c.JID, c.ID, text, names, tagged); err == nil && m != nil {
		b.emitMsg(c.JID, m)
	}
	b.markDirty()
}

// forward sends a copy of message `id` from chat `from` to another chat, with the user's text.
func (b *Bridge) forward(c command) {
	cli := b.client()
	to, err := types.ParseJID(c.JID)
	if cli == nil || err != nil || !cli.IsLoggedIn() {
		b.fail("Not connected.")
		return
	}
	src, err := b.forwardable(c.From, c.ID)
	var text string
	var tags []member
	if err == nil {
		text, tags, _, err = b.tagText(c.JID, strings.TrimSpace(c.Text))
	}
	id := cli.GenerateMessageID()
	if err == nil {
		err = b.forwardAs(cli, to, *src, id)
	}
	if err != nil {
		b.fail("Not forwarded: " + err.Error())
		return
	}
	// What the user adds follows as a reply that quotes the forward.
	if text != "" {
		if err := b.sendTextAs(cli, to, text, id, tags, cli.GenerateMessageID()); err != nil {
			b.fail("Forwarded, but the message wasn't sent.")
		}
	}
}

// forwardable is message `id` of chat `from`, whole, if it can be forwarded.
func (b *Bridge) forwardable(from, id string) (*Msg, error) {
	m, err := b.store.GetWithMedia(b.ctx, from, id)
	if err != nil {
		return nil, err
	}
	if m == nil {
		return nil, errors.New("the message is gone")
	}
	return m, m.ForwardError()
}

// forwardAs sends a copy of `src` as message `id`, and returns once WhatsApp took or refused it.
func (b *Bridge) forwardAs(cli *whatsmeow.Client, to types.JID, src Msg, id string) error {
	msg, err := forwardProto(src)
	if err != nil {
		return err
	}
	m := core.Forward(src, id, time.Now().Unix())
	// The original may have been deleted since it was scheduled, with its files.
	for _, f := range []*string{&m.File, &m.Thumb} {
		if _, err := os.Stat(*f); err != nil {
			*f = ""
		}
	}
	if err := b.showOutgoing(to.String(), &m); err != nil {
		return err
	}
	return b.deliver(cli, to, id, msg)
}

// sendTextAs sends text as message `id`, and returns once WhatsApp took or refused it.
func (b *Bridge) sendTextAs(cli *whatsmeow.Client, to types.JID, text, reply string, tags []member, id string) error {
	out := b.compose(core.Draft{ID: id, Chat: to.String(), Text: text, Tags: tags}, reply)
	if err := b.showOutgoing(to.String(), &out.Msg); err != nil {
		return err
	}
	return b.deliver(cli, to, id, textProto(out))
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
	status := core.StatusSent
	_, err := cli.SendMessage(b.ctx, to, msg, whatsmeow.SendRequestExtra{ID: id})
	if err != nil {
		b.log.Warnf("send: %v", err)
		status = core.StatusFailed
	}
	if got, err := b.store.SetStatus(b.ctx, chat, id, status); err == nil && got != nil {
		b.emitMsg(chat, got)
	}
	b.markDirty() // the list's ticks follow the last message's status
	return err
}
