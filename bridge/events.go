package main

import (
	"context"
	"errors"
	"go.mau.fi/whatsmeow"
	"runtime/debug"
	"strings"
	"time"

	"go.mau.fi/whatsmeow/appstate"
	"go.mau.fi/whatsmeow/proto/waSyncAction"
	"go.mau.fi/whatsmeow/types"
	"go.mau.fi/whatsmeow/types/events"

	"keely/bridge/core"
)

type command struct {
	C     string `json:"c"`
	JID   string `json:"jid"`
	Text  string `json:"text"`
	Phone string `json:"phone"`
	On    bool   `json:"on"`
	ID    string `json:"id"`
	From  string `json:"from"`
	Reply string `json:"reply"`
	// A link as typed in the text: the preview to fetch, or to send with the text.
	Link string `json:"link"`
	// People tagged in a sent message: their JID, and the name the text shows after "@".
	Mentions []member `json:"mentions"`
	Path     string   `json:"path"`
	At       int64    `json:"at"` // when a scheduled message goes, in Unix seconds
	Files    []string `json:"files"`
	// What the UI answers to a draft event (see draftAnswer).
	Draft *draftAnswer `json:"draft"`
	// What the UI answers to a local event: "" when done, else why not.
	Error string `json:"error"`
}

func (b *Bridge) handle(c command) {
	switch c.C {
	case "peek":
		// The chat shows, and stays unread here and on WhatsApp.
		b.setOpen(c.JID, true)
		b.sendHistory(c.JID)
	case "open":
		b.setOpen(c.JID, false)
		if c.JID == "" {
			return // the chat was closed
		}
		b.sendHistory(c.JID)
		b.readActive()
		if cli := b.client(); cli != nil && c.JID != "" {
			if jid, err := types.ParseJID(c.JID); err == nil {
				go cli.SubscribePresence(b.ctx, jid)
			}
		}
	case "focus":
		b.setFocused(c.On)
		b.readActive()
		if cli := b.client(); cli != nil && cli.IsLoggedIn() {
			p := types.PresenceUnavailable
			if c.On {
				p = types.PresenceAvailable
			}
			go cli.SendPresence(b.ctx, p)
		}
	case "send":
		b.send(c.JID, c.Text, c.Reply, c.Link, c.Mentions)
	case "link_preview":
		go b.sendLinkPreview(c.Link)
	case "send_file":
		go b.sendFile(c)
	case "fetch":
		// A photo or sticker came into view: download it, once. Others wait to be asked.
		if m, err := b.store.Get(b.ctx, c.JID, c.ID); err == nil && m != nil && m.File == "" && (m.Kind == core.KindImage || m.Kind == core.KindSticker) {
			b.fetch(c.JID, c.ID)
		}
	case "download":
		// Large videos and documents download when asked (see core.AutoFetchMax).
		b.mu.Lock()
		delete(b.failed, c.JID+"/"+c.ID)
		b.mu.Unlock()
		b.fetch(c.JID, c.ID)
	case "members":
		go b.members(c.JID)
	case "edit":
		go b.edit(c)
	case "react":
		go b.react(c)
	case "delete":
		go b.deleteMsg(c)
	case "forward":
		go b.forward(c)
	case "pin", "archive", "mark", "delete_chat", "clear_chat":
		go func() {
			if err := b.chatAction(b.ctx, c.JID, core.ChatAct{Do: core.ChatDo(c.C), On: c.On}); err != nil {
				b.fail(err.Error())
			}
		}()
	case "draft_done":
		b.draftDone(c)
	case "local_done":
		b.localDone(c)
	case "schedule", "schedule_forward", "schedule_update", "schedule_send", "schedule_cancel":
		go b.scheduleCmd(c)
	case "theme_search", "theme_install", "theme_import":
		go b.themeCmd(c)
	case "older":
		go b.sendOlder(c.JID, c.ID)
	case "around":
		go b.sendAround(c.JID, c.ID)
	case "search":
		go b.search(c.Text, c.JID)
	case "contacts":
		go b.sendContacts()
	case "gallery":
		go b.sendGallery(c.JID, c.Text)
	case "start":
		go b.startChat(c.Phone)
	case "relink":
		go b.start()
	case "logout":
		go b.logout()
	default:
		b.log.Warnf("unknown command %q", c.C)
	}
}

// sendHistory sends a chat's recent messages and returns them.
func (b *Bridge) sendHistory(chat string) (string, []Msg) {
	if chat == "" {
		return chat, nil
	}
	msgs, err := b.store.Recent(b.ctx, chat, 500)
	if err != nil {
		b.log.Errorf("history: %v", err)
		return chat, nil
	}
	b.emit(map[string]any{"t": "history", "jid": chat, "messages": msgs})
	b.queueFaces(chat, msgs)
	return chat, msgs
}

// readActive marks the active chat read here and on WhatsApp.
func (b *Bridge) readActive() {
	chat := b.active()
	if chat == "" {
		return
	}
	unread, err := b.store.Unread(b.ctx, chat)
	if err != nil || len(unread) == 0 {
		return
	}
	if err := b.store.MarkRead(b.ctx, chat); err != nil {
		b.log.Errorf("mark read: %v", err)
		return
	}
	b.markDirty()
	cli := b.client()
	jid, err := types.ParseJID(chat)
	if cli == nil || err != nil {
		return
	}
	go func() {
		for sender, ids := range unread {
			from := jid
			if sender != "" {
				if from, err = types.ParseJID(sender); err != nil {
					continue
				}
			}
			mids := make([]types.MessageID, len(ids))
			for i, id := range ids {
				mids[i] = id
			}
			if err := cli.MarkRead(b.ctx, mids, time.Now(), jid, from); err != nil {
				b.log.Warnf("read receipt: %v", err)
			}
		}
	}()
}

// members sends the people in a group, for tagging.
func (b *Bridge) members(chat string) {
	jid, err := types.ParseJID(chat)
	if err != nil || jid.Server != types.GroupServer {
		return
	}
	out, err := b.groupMembers(b.ctx, jid)
	if err != nil {
		b.log.Warnf("group info: %v", err)
		return
	}
	b.emit(map[string]any{"t": "members", "jid": chat, "members": out})
}

// groupMembers asks WhatsApp who is in a group, the account itself left out.
func (b *Bridge) groupMembers(ctx context.Context, jid types.JID) ([]member, error) {
	if b.testMembers != nil {
		return b.testMembers, nil
	}
	cli := b.client()
	if cli == nil || !cli.IsLoggedIn() {
		return nil, errors.New("not connected to WhatsApp")
	}
	info, err := cli.GetGroupInfo(ctx, jid)
	if err != nil {
		return nil, err
	}
	me := b.account()
	out := []member{}
	for _, p := range info.Participants {
		who := refOf(p.JID, p.PhoneNumber)
		if me.Is(p.JID.User) || me.Is(p.PhoneNumber.User) {
			continue
		}
		out = append(out, member{JID: who.JID, Name: b.personName(who, p.DisplayName)})
	}
	return out, nil
}

// send sends a text message. A `link` in it goes with its preview, when one loads.
func (b *Bridge) send(chat, text, reply, link string, mentions []member) {
	text = strings.TrimSpace(text)
	cli := b.client()
	jid, err := types.ParseJID(chat)
	if text == "" || err != nil {
		return
	}
	if cli == nil || !cli.IsLoggedIn() {
		b.fail("Not connected. The message wasn't sent.")
		return
	}
	out := b.compose(core.Draft{ID: cli.GenerateMessageID(), Chat: chat, Text: text, Tags: mentions}, reply)
	if !strings.Contains(out.Wire, link) {
		link = ""
	}
	// The composer showed the preview, so it is usually ready: the bubble shows it at once.
	p := b.cachedLink(link)
	if p != nil {
		b.giveLink(chat, &out.Msg, link, p)
	}
	if err := b.showOutgoing(chat, &out.Msg); err != nil {
		b.fail(err.Error())
		return
	}
	go func() {
		msg := textProto(out)
		if link != "" && p == nil {
			// Sent after a restart: the preview is fetched again.
			var err error
			if p, err = b.linkPreview(link); err != nil {
				b.log.Warnf("link preview %s: %v", link, err)
			} else {
				b.giveLink(chat, &out.Msg, link, p)
				if m, err := b.store.SetLink(b.ctx, chat, out.Msg); err == nil && m != nil {
					b.emitMsg(chat, m)
				}
			}
		}
		if p != nil {
			msg = b.withPreview(cli, out, link, p)
		}
		b.deliver(cli, jid, out.Msg.ID, msg)
	}()
}

// compose puts a message together now, answering message `reply` if one is given.
func (b *Bridge) compose(d core.Draft, reply string) core.Outgoing {
	d.TS = time.Now().Unix()
	if reply != "" {
		if m, err := b.store.GetWithMedia(b.ctx, d.Chat, reply); err == nil {
			d.ReplyTo = m
		}
	}
	return core.Compose(d, b.account())
}

func (b *Bridge) emitMsg(chat string, m *Msg) {
	b.emit(map[string]any{"t": "msg", "jid": chat, "msg": m})
}

func (b *Bridge) startChat(phone string) {
	jid, err := b.resolvePhone(b.ctx, phone)
	if err != nil {
		b.fail(err.Error())
		return
	}
	b.emit(map[string]any{"t": "resolved", "jid": jid, "name": b.nameOf(jid)})
}

// resolvePhone asks WhatsApp for the account behind a phone number with its country code. Its
// error is a sentence for the user.
func (b *Bridge) resolvePhone(ctx context.Context, phone string) (string, error) {
	digits, ok := core.Digits(phone)
	cli := b.client()
	if !ok {
		return "", errors.New("Enter the number with its country code.")
	}
	if cli == nil || !cli.IsLoggedIn() {
		return "", errors.New("Not connected.")
	}
	res, err := cli.IsOnWhatsApp(ctx, []string{"+" + digits})
	if err != nil {
		return "", errors.New("Couldn't check the number: " + err.Error())
	}
	if len(res) == 0 || !res[0].IsIn {
		return "", errors.New("This number isn't on WhatsApp.")
	}
	return core.AccountJID(refOf(res[0].JID, res[0].PhoneNumber), digits), nil
}

func (b *Bridge) logout() {
	if cli := b.client(); cli != nil {
		if err := cli.Logout(b.ctx); err != nil {
			b.log.Warnf("logout: %v", err)
			cli.Disconnect()
			if cli.Store.ID != nil {
				_ = cli.Store.Delete(b.ctx)
			}
		}
	}
	b.reset()
}

// reset forgets the account's chats and shows a fresh QR code.
func (b *Bridge) reset() {
	b.mu.Lock()
	b.cli = nil
	b.open = ""
	b.mu.Unlock()
	b.wipe()
	b.start()
}

// wipe deletes the archive: every chat, message and media file.
func (b *Bridge) wipe() {
	if err := b.store.Clear(b.ctx); err != nil {
		b.log.Errorf("clear: %v", err)
	}
	b.mu.Lock()
	b.importedLIDs, b.importedNames = nil, nil
	b.mu.Unlock()
	b.clearMedia()
	b.markDirty()
}

// unlinked shows a fresh QR code after WhatsApp ended the link: the phone removed this device, or
// stayed away too long. The archive stays, as no other copy of it may exist. It goes only when a
// different account links (see claimArchive).
func (b *Bridge) unlinked() {
	b.mu.Lock()
	b.cli = nil
	b.mu.Unlock()
	b.start()
}

// claimArchive ties the archive to the account that is linked. Another account's archive is
// wiped first, so two accounts' chats never mix.
func (b *Bridge) claimArchive(phone string) {
	if phone == "" {
		return
	}
	owner := b.store.Meta(b.ctx, "owner")
	if owner == phone {
		return
	}
	if !(core.Account{Phone: phone}).Owns(owner) {
		b.log.Warnf("another account linked: clearing the previous account's archive")
		b.wipe()
	}
	if err := b.store.SetMeta(b.ctx, "owner", phone); err != nil {
		b.log.Errorf("archive owner: %v", err)
	}
}

func (b *Bridge) onEvent(evt any) {
	switch e := evt.(type) {
	case *events.Connected:
		cli := b.client()
		if cli == nil || cli.Store.ID == nil {
			return
		}
		b.claimArchive(cli.Store.ID.User)
		b.state("ready", nil)
		b.wakeSchedule() // messages due while offline go now
		b.mu.Lock()
		focused := b.focused
		b.mu.Unlock()
		if focused {
			go cli.SendPresence(b.ctx, types.PresenceAvailable)
		}
		go b.resyncAppState(cli)
		go b.syncGroups(cli)
	case *events.Disconnected:
		b.state("offline", nil)
	case *events.StreamReplaced:
		b.state("offline", nil)
		b.fail("This session was opened on another device.")
	case *events.PairSuccess:
		b.claimArchive(e.ID.User)
	case *events.LoggedOut:
		go b.unlinked()
	case *events.Message:
		b.onMessage(e, false)
	case *events.HistorySync:
		b.mu.Lock()
		b.contactsStale = true // a sync brings push names
		b.mu.Unlock()
		b.onHistory(e)
		// A sync arrives in large pieces: give their memory back now rather than over minutes.
		debug.FreeOSMemory()
	case *events.Receipt:
		b.onReceipt(e)
	case *events.ChatPresence:
		if chat, ok := b.chatOf(chatRef(e.MessageSource)); ok && !e.IsFromMe {
			name := ""
			if e.IsGroup {
				name = b.personName(refOf(e.Sender, e.SenderAlt), "")
			}
			b.emit(map[string]any{"t": "typing", "jid": chat, "on": e.State == types.ChatPresenceComposing, "name": name})
		}
	case *events.PushName, *events.Contact, *events.BusinessName:
		b.mu.Lock()
		b.contactsStale = true
		b.mu.Unlock()
		b.markDirty()
	case *events.GroupInfo:
		if e.Name != nil {
			_ = b.store.SetChatName(b.ctx, e.JID.String(), e.Name.Name)
			b.markDirty()
		}
	case *events.Picture:
		if chat, ok := b.chatOf(refOf(e.JID, types.EmptyJID)); ok {
			file, _ := b.store.Avatar(b.ctx, chat)
			_ = b.store.SetAvatar(b.ctx, chat, file, "", 0)
			b.queueAvatar(chat)
		}
	case *events.JoinedGroup:
		_ = b.store.SetChatName(b.ctx, e.JID.String(), e.Name)
		b.markDirty()
	case *events.DeleteChat, *events.ClearChat, *events.Pin, *events.Archive, *events.MarkChatAsRead:
		ref, act := chatAct(evt)
		if chat, ok := b.chatOf(ref); ok {
			b.applyChatAct(chat, act)
		}
	case *events.DeleteForMe:
		if chat, ok := b.chatOf(refOf(e.ChatJID, types.EmptyJID)); ok {
			b.dropMsg(chat, e.MessageID)
		}
	case *events.AppState:
		if len(e.Index) > 0 && e.Index[0] == appstate.IndexCallLog {
			b.onCallLog(e.GetCallLogAction().GetCallLogRecord())
		}
	}
}

// onMessage stores what a message event means and shows it. It reports whether a chat changed.
func (b *Bridge) onMessage(e *events.Message, history bool) bool {
	if rm := e.Message.GetReactionMessage(); rm != nil {
		b.onReaction(e, rm, history)
		return false
	}
	in := incoming(e, history)
	r := core.Receive(in, b.facts(in.Refs()...), b.active())
	switch r.Do {
	case core.Edit, core.Revoke:
		var m *Msg
		var err error
		if r.Do == core.Revoke {
			m, err = b.store.Revoke(b.ctx, r.Chat, r.Target)
		} else {
			m, err = b.store.Edit(b.ctx, r.Chat, r.Target, r.Text)
		}
		if err == nil && m != nil && !history {
			b.emitMsg(r.Chat, m)
			b.markDirty()
		}
		return m != nil
	case core.Add:
		b.saveThumb(r.Chat, &r.Msg)
		inserted, err := b.store.Insert(b.ctx, r.Chat, r.Msg)
		if err != nil {
			b.log.Errorf("store message: %v", err)
			return false
		}
		if !inserted || history {
			return inserted
		}
		if r.Fetch {
			b.fetch(r.Chat, r.Msg.ID)
		}
		// "new" marks a message that just arrived from someone else: the UI may notify.
		// "mention": it calls for the user by name, which rings even in a muted chat.
		b.emit(map[string]any{"t": "msg", "jid": r.Chat, "msg": &r.Msg, "new": !r.Msg.FromMe, "mention": core.MentionsMe(r.Msg, r.Chat, b.account())})
		b.markDirty()
		if b.isOpen(r.Chat) {
			b.queueFaces(r.Chat, []Msg{r.Msg})
		}
		if cli := b.client(); r.Read && cli != nil {
			go cli.MarkRead(b.ctx, []types.MessageID{r.Msg.ID}, time.Now(), e.Info.Chat, e.Info.Sender)
		}
		return true
	}
	return false
}

func (b *Bridge) onHistory(e *events.HistorySync) {
	cli := b.client()
	if cli == nil {
		return
	}
	b.mu.Lock()
	open := b.open
	b.mu.Unlock()
	openTouched := false
	for _, conv := range e.Data.GetConversations() {
		jid, err := types.ParseJID(conv.GetID())
		if err != nil || !core.Replyable(jid.String()) {
			continue
		}
		chat := ""
		var got []core.Incoming
		for _, hm := range conv.GetMessages() {
			evt, err := cli.ParseWebMessage(jid, hm.GetMessage())
			if err != nil {
				continue
			}
			c, ok := b.chatOf(chatRef(evt.Info.MessageSource))
			if !ok {
				continue
			}
			chat = c
			b.onMessage(evt, true)
			b.historyReactions(c, evt.Info.ID, hm.GetMessage().GetReactions())
			got = append(got, core.Incoming{ID: evt.Info.ID, FromMe: evt.Info.IsFromMe, TS: evt.Info.Timestamp.Unix()})
		}
		if chat == "" {
			continue
		}
		if err := b.store.SetIncomingStatus(b.ctx, chat, core.StillUnread(got, int(conv.GetUnreadCount())), core.StatusUnread); err != nil {
			b.log.Warnf("unread: %v", err)
		}
		name := conv.GetName()
		if name == "" {
			name = conv.GetDisplayName()
		}
		_ = b.store.SetName(b.ctx, chat, name)
		if chat == open {
			openTouched = true
		}
	}
	b.markDirty()
	if openTouched {
		b.sendHistory(open)
	}
}

func (b *Bridge) onReceipt(e *events.Receipt) {
	r := receipt(e)
	status, mine, ok := r.Status()
	if !ok {
		return
	}
	chat, ok := b.chatOf(r.Chat)
	if !ok {
		return
	}
	if !mine {
		if err := b.store.SetIncomingStatus(b.ctx, chat, e.MessageIDs, status); err != nil {
			b.log.Warnf("receipt: %v", err)
		}
	} else {
		for _, id := range e.MessageIDs {
			if m, err := b.store.SetStatus(b.ctx, chat, id, status); err == nil && m != nil && m.FromMe {
				b.emitMsg(chat, m)
			}
		}
	}
	b.markDirty()
}

func (b *Bridge) onCallLog(r *waSyncAction.CallLogRecord) {
	c, with, ok := callOf(r)
	if !ok {
		return
	}
	m, ok := c.Message()
	if !ok {
		return
	}
	// A caller WhatsApp names only by an unknown LID has no chat to show the call in.
	chat, ok := b.chatOf(with)
	if !ok || strings.HasSuffix(chat, "@lid") {
		return
	}
	if err := b.store.PutCall(b.ctx, chat, m); err != nil {
		b.log.Errorf("store call: %v", err)
		return
	}
	b.emitMsg(chat, &m)
	b.markDirty()
}

// nameChats fills each chat's display name.
func (b *Bridge) nameChats(chats []Chat) {
	var contacts map[types.JID]types.ContactInfo
	if cli := b.client(); cli != nil {
		contacts = b.allContacts(cli)
	}
	me := b.account()
	for i := range chats {
		if jid, err := types.ParseJID(chats[i].JID); err == nil {
			chats[i].Name = core.ChatName(chats[i], contactOf(contacts[jid]), me)
		}
	}
}

func (b *Bridge) nameOf(jid string) string {
	chats := []Chat{{JID: jid}}
	b.nameChats(chats)
	return chats[0].Name
}

// allContacts returns every contact, reading the store only after a change.
func (b *Bridge) allContacts(cli *whatsmeow.Client) map[types.JID]types.ContactInfo {
	b.mu.Lock()
	stale, cached := b.contactsStale, b.contacts
	b.mu.Unlock()
	if !stale && cached != nil {
		return cached
	}
	if cli.Store.Contacts == nil { // no account linked yet
		return cached
	}
	all, err := cli.Store.Contacts.GetAllContacts(b.ctx)
	if err != nil {
		return cached
	}
	b.mu.Lock()
	b.contacts, b.contactsStale = all, false
	b.mu.Unlock()
	return all
}

// syncGroups names every group the account is in.
func (b *Bridge) syncGroups(cli *whatsmeow.Client) {
	groups, err := cli.GetJoinedGroups(b.ctx)
	if err != nil {
		b.log.Warnf("groups: %v", err)
		return
	}
	for _, g := range groups {
		_ = b.store.SetChatName(b.ctx, g.JID.String(), g.Name)
	}
	b.markDirty()
}
