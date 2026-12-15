package main

import (
	"context"
	"errors"
	"go.mau.fi/whatsmeow"
	"sort"
	"strings"
	"time"

	"go.mau.fi/whatsmeow/appstate"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/proto/waWeb"
	"go.mau.fi/whatsmeow/types"
	"go.mau.fi/whatsmeow/types/events"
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
	// People tagged in a sent message: their JID, and the name the text shows after "@".
	Mentions []member `json:"mentions"`
	Path     string   `json:"path"`
	At       int64    `json:"at"` // when a scheduled message goes, in Unix seconds
	Files    []string `json:"files"`
}

type member struct {
	JID  string `json:"jid"`
	Name string `json:"name"`
}

func (b *Bridge) handle(c command) {
	switch c.C {
	case "open":
		b.setOpen(c.JID)
		if c.JID == "" {
			return // the chat was closed
		}
		b.fetchMissing(b.sendHistory(c.JID))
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
		b.send(c.JID, c.Text, c.Reply, c.Mentions)
	case "send_file":
		go b.sendFile(c)
	case "download":
		// Videos and documents download when asked: they can be large.
		b.mu.Lock()
		delete(b.failed, c.JID+"/"+c.ID)
		b.mu.Unlock()
		b.fetch(c.JID, c.ID)
	case "members":
		go b.members(c.JID)
	case "edit":
		go b.edit(c)
	case "delete":
		go b.deleteMsg(c)
	case "forward":
		go b.forward(c)
	case "pin", "archive", "mark", "delete_chat", "clear_chat":
		go b.chatAction(c)
	case "schedule", "schedule_update", "schedule_send", "schedule_cancel":
		go b.scheduleCmd(c)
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
	return chat, msgs
}

// fetchMissing downloads the photos of these messages that have none yet, newest first.
func (b *Bridge) fetchMissing(chat string, msgs []Msg) {
	for i := len(msgs) - 1; i >= 0; i-- {
		if m := msgs[i]; (m.Kind == kindImage || m.Kind == kindSticker) && m.File == "" {
			b.fetch(chat, m.ID)
		}
	}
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
	out := []member{}
	for _, p := range info.Participants {
		pn := p.PhoneNumber
		if pn.IsEmpty() {
			pn = b.phoneJID(p.JID, types.EmptyJID)
		}
		if cli.Store.ID != nil && (pn.User == cli.Store.ID.User || p.JID.User == cli.Store.LID.User) {
			continue
		}
		out = append(out, member{JID: p.JID.ToNonAD().String(), Name: b.personName(pn, p.DisplayName)})
	}
	return out, nil
}

func (b *Bridge) send(chat, text, reply string, mentions []member) {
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
	m, msg := b.buildText(cli, jid, text, reply, mentions)
	b.sendBuilt(jid, &m, msg)
}

// buildText makes a text message: the stored copy and what goes on the wire.
func (b *Bridge) buildText(cli *whatsmeow.Client, jid types.JID, text, reply string, mentions []member) (Msg, *waE2E.Message) {
	m := Msg{ID: cli.GenerateMessageID(), FromMe: true, TS: time.Now().Unix(), Text: text, Status: statusPending}
	var wire string
	var tagged []string
	wire, tagged, m.Mentions = tagWire(text, mentions)
	var ci *waE2E.ContextInfo
	if reply != "" {
		if q, orig := b.quoteOf(cli, jid, reply); q != nil {
			ci = q
			m.QuoteID, m.QuoteFromMe, m.QuoteName = reply, orig.FromMe, orig.SenderName
			m.QuoteText = orig.Text
			if orig.Kind == kindImage {
				m.QuoteText = strings.TrimSuffix("Photo · "+orig.Text, " · ")
			}
		}
	}
	if len(tagged) > 0 {
		if ci == nil {
			ci = &waE2E.ContextInfo{}
		}
		ci.MentionedJID = tagged
	}
	msg := &waE2E.Message{Conversation: &wire}
	if ci != nil {
		msg = &waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: &wire, ContextInfo: ci}}
	}
	return m, msg
}

// tagWire turns "@Name" tags of `mentions` in text into the wire's "@<number>", with the JIDs
// and names tagged. The stored text keeps "@Name".
func tagWire(text string, mentions []member) (wire string, jids, names []string) {
	wire = text
	for _, mb := range mentions {
		j, err := types.ParseJID(mb.JID)
		if err != nil || !strings.Contains(text, "@"+mb.Name) {
			continue
		}
		wire = strings.ReplaceAll(wire, "@"+mb.Name, "@"+j.User)
		jids = append(jids, j.String())
		names = append(names, mb.Name)
	}
	return wire, jids, names
}

func (b *Bridge) emitMsg(chat string, m *Msg) {
	b.emit(map[string]any{"t": "msg", "jid": chat, "msg": m})
}

func (b *Bridge) startChat(phone string) {
	digits := strings.Map(func(r rune) rune {
		if r >= '0' && r <= '9' {
			return r
		}
		return -1
	}, phone)
	cli := b.client()
	if len(digits) < 7 || strings.HasPrefix(digits, "0") || cli == nil || !cli.IsLoggedIn() {
		b.fail("Enter the number with its country code.")
		return
	}
	res, err := cli.IsOnWhatsApp(b.ctx, []string{"+" + digits})
	if err != nil {
		b.fail("Couldn't check the number: " + err.Error())
		return
	}
	if len(res) == 0 || !res[0].IsIn {
		b.fail("This number isn't on WhatsApp.")
		return
	}
	jid := res[0].JID.ToNonAD()
	b.emit(map[string]any{"t": "resolved", "jid": jid.String(), "name": b.nameOf(jid, "")})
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
	if err := b.store.Clear(b.ctx); err != nil {
		b.log.Errorf("clear: %v", err)
	}
	b.clearMedia()
	b.markDirty()
	b.start()
}

func (b *Bridge) onEvent(evt any) {
	switch e := evt.(type) {
	case *events.Connected:
		cli := b.client()
		if cli == nil || cli.Store.ID == nil {
			return
		}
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
	case *events.LoggedOut:
		go b.reset()
	case *events.Message:
		b.onMessage(e, false)
	case *events.HistorySync:
		b.mu.Lock()
		b.contactsStale = true // a sync brings push names
		b.mu.Unlock()
		b.onHistory(e)
	case *events.Receipt:
		b.onReceipt(e)
	case *events.ChatPresence:
		if chat, ok := b.chatOf(e.MessageSource); ok && !e.IsFromMe {
			name := ""
			if e.IsGroup {
				name = b.personName(b.phoneJID(e.Sender.ToNonAD(), e.SenderAlt), "")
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
		if chat, ok := b.chatOf(types.MessageSource{Chat: e.JID}); ok {
			file, _ := b.store.Avatar(b.ctx, chat)
			_ = b.store.SetAvatar(b.ctx, chat, file, "", 0)
			b.queueAvatar(chat)
		}
	case *events.JoinedGroup:
		_ = b.store.SetChatName(b.ctx, e.JID.String(), e.Name)
		b.markDirty()
	case *events.DeleteChat, *events.ClearChat, *events.Pin, *events.Archive, *events.MarkChatAsRead, *events.DeleteForMe:
		b.onChatAction(evt)
	case *events.AppState:
		if len(e.Index) > 0 && e.Index[0] == appstate.IndexCallLog {
			b.onCallLog(e.GetCallLogAction().GetCallLogRecord())
		}
	}
}

// chatOf maps a message source to its chat: a group, or a 1:1 chat keyed by phone number when
// one is known. Broadcasts, status updates and channels are not chats here.
func (b *Bridge) chatOf(src types.MessageSource) (string, bool) {
	chat := src.Chat.ToNonAD()
	if chat.Server == types.GroupServer {
		return chat.String(), true
	}
	if chat.Server != types.DefaultUserServer && chat.Server != types.HiddenUserServer {
		return "", false
	}
	if chat.Server == types.HiddenUserServer {
		alt := src.SenderAlt
		if src.IsFromMe {
			alt = src.RecipientAlt
		}
		chat = b.phoneJID(chat, alt)
	}
	return chat.String(), true
}

func (b *Bridge) phoneJID(lid, alt types.JID) types.JID {
	if alt.Server == types.DefaultUserServer {
		return alt.ToNonAD()
	}
	if cli := b.client(); cli != nil {
		if pn, err := cli.Store.LIDs.GetPNForLID(b.ctx, lid); err == nil && !pn.IsEmpty() {
			return pn.ToNonAD()
		}
	}
	return lid
}

func (b *Bridge) onMessage(e *events.Message, history bool) bool {
	chat, ok := b.chatOf(e.Info.MessageSource)
	if !ok {
		return false
	}
	if pm := e.Message.GetProtocolMessage(); pm != nil {
		var m *Msg
		var err error
		id := pm.GetKey().GetID()
		switch pm.GetType() {
		case waE2E.ProtocolMessage_REVOKE:
			m, err = b.store.Revoke(b.ctx, chat, id)
		case waE2E.ProtocolMessage_MESSAGE_EDIT:
			c := contentOf(pm.GetEditedMessage())
			if c.Text == "" {
				return false
			}
			m, err = b.store.Edit(b.ctx, chat, id, c.Text)
		default:
			return false
		}
		if err == nil && m != nil && !history {
			b.emitMsg(chat, m)
			b.markDirty()
		}
		return m != nil
	}
	m := contentOf(e.Message)
	if m.empty() {
		return false
	}
	m.ID, m.FromMe, m.TS, m.Status = e.Info.ID, e.Info.IsFromMe, e.Info.Timestamp.Unix(), statusUnread
	if e.Info.IsGroup && !m.FromMe {
		sender := b.phoneJID(e.Info.Sender.ToNonAD(), e.Info.SenderAlt)
		m.Sender, m.SenderName = sender.String(), b.personName(sender, e.Info.PushName)
	}
	b.saveThumb(chat, &m)
	b.applyContext(&m, e.Message)
	m.Text, m.Mentions = b.resolveMentions(m.Text, m.Mentions)
	m.QuoteText, _ = b.resolveMentions(m.QuoteText, nil)
	readNow := false
	switch {
	case m.FromMe && history:
		m.Status = webStatus(e.SourceWebMsg.GetStatus())
	case m.FromMe:
		m.Status = statusSent
	case history:
		m.Status = statusRead // onHistory marks the newest ones unread again
	case b.active() == chat:
		m.Status, readNow = statusRead, true
	}
	inserted, err := b.store.Insert(b.ctx, chat, m)
	if err != nil {
		b.log.Errorf("store message: %v", err)
		return false
	}
	if inserted && !history {
		if m.Kind == kindImage || m.Kind == kindSticker {
			b.fetch(chat, m.ID)
		}
		// "new" marks a message that just arrived from someone else: the UI may notify.
		b.emit(map[string]any{"t": "msg", "jid": chat, "msg": &m, "new": !m.FromMe})
		b.markDirty()
		if readNow {
			if cli := b.client(); cli != nil {
				go cli.MarkRead(b.ctx, []types.MessageID{m.ID}, time.Now(), e.Info.Chat, e.Info.Sender)
			}
		}
	}
	return inserted
}

func webStatus(s waWeb.WebMessageInfo_Status) int {
	switch s {
	case waWeb.WebMessageInfo_ERROR:
		return statusFailed
	case waWeb.WebMessageInfo_PENDING:
		return statusPending
	case waWeb.WebMessageInfo_DELIVERY_ACK:
		return statusDelivered
	case waWeb.WebMessageInfo_READ, waWeb.WebMessageInfo_PLAYED:
		return statusRead
	}
	return statusSent
}

func (b *Bridge) onHistory(e *events.HistorySync) {
	cli := b.client()
	if cli == nil {
		return
	}
	open := ""
	b.mu.Lock()
	open = b.open
	b.mu.Unlock()
	openTouched := false
	for _, conv := range e.Data.GetConversations() {
		jid, err := types.ParseJID(conv.GetID())
		if err != nil || (jid.Server != types.DefaultUserServer && jid.Server != types.HiddenUserServer && jid.Server != types.GroupServer) {
			continue
		}
		var chat string
		var incoming []events.Message
		for _, hm := range conv.GetMessages() {
			evt, err := cli.ParseWebMessage(jid, hm.GetMessage())
			if err != nil {
				continue
			}
			c, ok := b.chatOf(evt.Info.MessageSource)
			if !ok {
				continue
			}
			chat = c
			b.onMessage(evt, true)
			if !evt.Info.IsFromMe {
				incoming = append(incoming, *evt)
			}
		}
		if chat == "" {
			continue
		}
		b.restoreUnread(chat, incoming, int(conv.GetUnreadCount()))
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

// restoreUnread keeps a synced chat's unread count: its newest `count` incoming messages stay unread.
func (b *Bridge) restoreUnread(chat string, incoming []events.Message, count int) {
	sort.Slice(incoming, func(i, j int) bool { return incoming[i].Info.Timestamp.After(incoming[j].Info.Timestamp) })
	for i := 0; i < count && i < len(incoming); i++ {
		if _, err := b.store.db.ExecContext(b.ctx, `UPDATE messages SET status = ? WHERE chat = ? AND id = ?`,
			statusUnread, chat, incoming[i].Info.ID); err != nil {
			b.log.Warnf("unread: %v", err)
		}
	}
}

func (b *Bridge) onReceipt(e *events.Receipt) {
	chat, ok := b.chatOf(e.MessageSource)
	if !ok {
		return
	}
	read := e.Type == types.ReceiptTypeRead || e.Type == types.ReceiptTypeReadSelf
	if e.IsFromMe {
		// Read on another of the user's devices.
		if !read {
			return
		}
		for _, id := range e.MessageIDs {
			if _, err := b.store.db.ExecContext(b.ctx, `UPDATE messages SET status = ? WHERE chat = ? AND id = ? AND from_me = 0`,
				statusRead, chat, id); err != nil {
				b.log.Warnf("receipt: %v", err)
			}
		}
		b.markDirty()
		return
	}
	status := statusDelivered
	// In a group one member's read receipt doesn't make the message read by all, so groups stop at delivered.
	if (read || e.Type == types.ReceiptTypePlayed) && !e.IsGroup {
		status = statusRead
	} else if e.Type != types.ReceiptTypeDelivered && !read && e.Type != types.ReceiptTypePlayed {
		return
	}
	for _, id := range e.MessageIDs {
		if m, err := b.store.SetStatus(b.ctx, chat, id, status); err == nil && m != nil && m.FromMe {
			b.emitMsg(chat, m)
		}
	}
	b.markDirty()
}

// nameChats fills each chat's display name: the saved contact name, then the name WhatsApp gave
// the chat, then the person's own profile name, then the phone number.
func (b *Bridge) nameChats(chats []Chat) {
	cli := b.client()
	var contacts map[types.JID]types.ContactInfo
	if cli != nil {
		contacts = b.allContacts(cli)
	}
	for i := range chats {
		jid, err := types.ParseJID(chats[i].JID)
		if err != nil {
			continue
		}
		if cli != nil && cli.Store.ID != nil && jid.User == cli.Store.ID.User {
			// The chat with yourself, as WhatsApp names it.
			name := strings.TrimLeft(cli.Store.PushName, "@")
			if name == "" {
				name = phoneLabel(jid)
			}
			chats[i].Name = name + " (You)"
			continue
		}
		if jid.Server == types.GroupServer {
			if chats[i].Name == "" {
				chats[i].Name = "Grup"
			}
			continue
		}
		c := contacts[jid]
		if redacted(chats[i].Name) {
			chats[i].Name = ""
		}
		if redacted(c.PushName) {
			c.PushName = ""
		}
		switch {
		case c.FullName != "":
			chats[i].Name = c.FullName
		case c.FirstName != "":
			chats[i].Name = c.FirstName
		case chats[i].Name != "":
		case c.BusinessName != "":
			chats[i].Name = c.BusinessName
		case c.PushName != "":
			chats[i].Name = c.PushName
		default:
			chats[i].Name = phoneLabel(jid)
		}
	}
}

func (b *Bridge) nameOf(jid types.JID, fallback string) string {
	chats := []Chat{{JID: jid.String(), Name: fallback}}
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
	all, err := cli.Store.Contacts.GetAllContacts(b.ctx)
	if err != nil {
		return cached
	}
	b.mu.Lock()
	b.contacts, b.contactsStale = all, false
	b.mu.Unlock()
	return all
}

// personName names a group member: the saved contact name, else their profile name, else the
// push name the message carried, else the number.
func (b *Bridge) personName(jid types.JID, push string) string {
	if cli := b.client(); cli != nil {
		if c, err := cli.Store.Contacts.GetContact(b.ctx, jid); err == nil {
			for _, n := range []string{c.FullName, c.FirstName, c.PushName, c.BusinessName} {
				if n != "" && !redacted(n) {
					return n
				}
			}
		}
	}
	if push != "" && !redacted(push) {
		return push
	}
	return phoneLabel(jid)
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

// redacted reports a name WhatsApp masked, such as "+62∙∙∙∙∙∙44".
func redacted(name string) bool { return strings.ContainsAny(name, "∙•") }

func phoneLabel(jid types.JID) string {
	if jid.Server == types.DefaultUserServer {
		return "+" + jid.User
	}
	return jid.User
}
