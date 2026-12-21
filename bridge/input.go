package main

// WhatsApp as input. These functions turn whatsmeow's events and protos into the core's values,
// and look up the facts the core needs to judge them. They decide nothing.

import (
	"strings"

	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/proto/waSyncAction"
	"go.mau.fi/whatsmeow/proto/waWeb"
	"go.mau.fi/whatsmeow/types"
	"go.mau.fi/whatsmeow/types/events"
	"google.golang.org/protobuf/proto"

	"keely/bridge/core"
)

func refOf(jid, alt types.JID) core.Ref {
	r := core.Ref{JID: jid.ToNonAD().String()}
	if !alt.IsEmpty() {
		r.Alt = alt.ToNonAD().String()
	}
	return r
}

// chatRef names an event's chat. A 1:1 chat's other address is its other person's.
func chatRef(src types.MessageSource) core.Ref {
	alt := src.SenderAlt
	if src.IsFromMe {
		alt = src.RecipientAlt
	}
	return refOf(src.Chat, alt)
}

// plainJID is a JID from a proto without its device part, "" when it isn't one.
func plainJID(s string) string {
	j, err := types.ParseJID(s)
	if err != nil || j.IsEmpty() {
		return ""
	}
	return j.ToNonAD().String()
}

// incoming translates a message event.
func incoming(e *events.Message, history bool) core.Incoming {
	in := core.Incoming{ID: e.Info.ID, Chat: chatRef(e.Info.MessageSource), Sender: refOf(e.Info.Sender, e.Info.SenderAlt),
		FromMe: e.Info.IsFromMe, TS: e.Info.Timestamp.Unix(), PushName: e.Info.PushName, History: history}
	if history {
		in.HistoryStatus = webStatus(e.SourceWebMsg.GetStatus())
	}
	if pm := e.Message.GetProtocolMessage(); pm != nil {
		in.Target = pm.GetKey().GetID()
		switch pm.GetType() {
		case waE2E.ProtocolMessage_REVOKE:
			in.Revokes = true
		case waE2E.ProtocolMessage_MESSAGE_EDIT:
			in.Edits = true
			in.Content = contentOf(pm.GetEditedMessage())
		}
		return in
	}
	in.Content = contentOf(e.Message)
	if ci := contextOf(e.Message); ci != nil {
		in.Forwarded = ci.GetIsForwarded()
		if ci.GetStanzaID() != "" && ci.GetQuotedMessage() != nil {
			in.QuoteID, in.Quote, in.QuoteFrom = ci.GetStanzaID(), contentOf(ci.GetQuotedMessage()), plainJID(ci.GetParticipant())
		}
		for _, mj := range ci.GetMentionedJID() {
			if j := plainJID(mj); j != "" {
				in.Tagged = append(in.Tagged, j)
			}
		}
	}
	return in
}

func webStatus(s waWeb.WebMessageInfo_Status) int {
	switch s {
	case waWeb.WebMessageInfo_ERROR:
		return core.StatusFailed
	case waWeb.WebMessageInfo_PENDING:
		return core.StatusPending
	case waWeb.WebMessageInfo_DELIVERY_ACK:
		return core.StatusDelivered
	case waWeb.WebMessageInfo_READ, waWeb.WebMessageInfo_PLAYED:
		return core.StatusRead
	}
	return core.StatusSent
}

func receipt(e *events.Receipt) core.Receipt {
	return core.Receipt{Chat: chatRef(e.MessageSource), FromMe: e.IsFromMe, Group: e.IsGroup,
		Read:   e.Type == types.ReceiptTypeRead || e.Type == types.ReceiptTypeReadSelf,
		Played: e.Type == types.ReceiptTypePlayed, Got: e.Type == types.ReceiptTypeDelivered}
}

// chatAct translates a chat change made on another device, with the chat it is about.
func chatAct(evt any) (core.Ref, core.ChatAct) {
	upTo := func(r *waSyncAction.SyncActionMessageRange) int64 { return r.GetLastMessageTimestamp() }
	switch e := evt.(type) {
	case *events.DeleteChat:
		return refOf(e.JID, types.EmptyJID), core.ChatAct{Do: core.DeleteChat, TS: upTo(e.Action.GetMessageRange())}
	case *events.ClearChat:
		return refOf(e.JID, types.EmptyJID), core.ChatAct{Do: core.ClearChat, TS: upTo(e.Action.GetMessageRange())}
	case *events.Pin:
		return refOf(e.JID, types.EmptyJID), core.ChatAct{Do: core.PinChat, On: e.Action.GetPinned(), TS: e.Timestamp.Unix()}
	case *events.Archive:
		return refOf(e.JID, types.EmptyJID), core.ChatAct{Do: core.ArchiveChat, On: e.Action.GetArchived()}
	case *events.MarkChatAsRead:
		return refOf(e.JID, types.EmptyJID), core.ChatAct{Do: core.MarkChat, On: e.Action.GetRead()}
	}
	return core.Ref{}, core.ChatAct{}
}

var callResults = map[waSyncAction.CallLogRecord_CallResult]core.CallResult{
	waSyncAction.CallLogRecord_ONGOING:           core.CallOngoing,
	waSyncAction.CallLogRecord_UPCOMING:          core.CallOngoing,
	waSyncAction.CallLogRecord_CONNECTED:         core.CallConnected,
	waSyncAction.CallLogRecord_ACCEPTEDELSEWHERE: core.CallElsewhere,
	waSyncAction.CallLogRecord_REJECTED:          core.CallDeclined,
	waSyncAction.CallLogRecord_FAILED:            core.CallFailed,
	waSyncAction.CallLogRecord_UNAVAILABLE:       core.CallFailed,
	waSyncAction.CallLogRecord_INVALID:           core.CallFailed,
}

// callOf translates a call record, with whose chat it belongs to: its group, or the other person.
// ok is false for a record that is no call in a chat.
func callOf(r *waSyncAction.CallLogRecord) (c core.Call, with core.Ref, ok bool) {
	if r == nil || r.GetCallID() == "" || r.GetIsCallLink() {
		return c, with, false
	}
	c = core.Call{ID: r.GetCallID(), Incoming: r.GetIsIncoming(), Video: r.GetIsVideo(), TS: r.GetStartTime(), Secs: r.GetDuration(),
		Result: callResults[r.GetCallResult()]}
	peer := r.GetCallCreatorJID()
	if g := r.GetGroupJID(); g != "" {
		peer = g
	} else if !c.Incoming {
		if len(r.GetParticipants()) == 0 {
			return c, with, false
		}
		peer = r.GetParticipants()[0].GetUserJID()
	}
	with.JID = plainJID(peer)
	return c, with, with.JID != ""
}

// account is the linked account, zero before one is linked.
func (b *Bridge) account() core.Account {
	cli := b.client()
	if cli == nil || cli.Store.ID == nil {
		return core.Account{}
	}
	return core.Account{Phone: cli.Store.ID.User, LID: cli.Store.LID.User, Name: cli.Store.PushName}
}

// facts looks up the people behind these numbers, each a phone number or a LID.
func (b *Bridge) facts(users ...string) core.Facts {
	f := core.Facts{Me: b.account(), People: make(map[string]core.Person, len(users))}
	cli := b.client()
	b.mu.Lock()
	lids, names := b.importedLIDs, b.importedNames
	b.mu.Unlock()
	for _, u := range users {
		if u == "" {
			continue
		}
		p := core.Person{Phone: lids[u]}
		if p.Phone == "" && cli != nil && cli.Store.LIDs != nil {
			if pn, err := cli.Store.LIDs.GetPNForLID(b.ctx, types.NewJID(u, types.HiddenUserServer)); err == nil {
				p.Phone = pn.User
			}
		}
		phone := p.Phone
		if phone == "" {
			phone = u
		}
		p.Name = b.contactName(types.NewJID(phone, types.DefaultUserServer))
		if p.Name == "" {
			p.Name = b.contactName(types.NewJID(u, types.HiddenUserServer))
		}
		p.Imported = names[phone]
		f.People[u] = p
	}
	return f
}

// refFacts looks up the people an event names.
func (b *Bridge) refFacts(refs ...core.Ref) core.Facts {
	var users []string
	for _, r := range refs {
		users = append(users, core.User(r.JID), core.User(r.Alt))
	}
	return b.facts(users...)
}

// chatOf is the chat an event belongs to.
func (b *Bridge) chatOf(r core.Ref) (string, bool) { return b.refFacts(r).Chat(r) }

// personName names someone by the JID WhatsApp gave.
func (b *Bridge) personName(r core.Ref, push string) string { return b.refFacts(r).SenderName(r, push) }

// resolveTags turns raw tags in stored or imported text into names.
func (b *Bridge) resolveTags(text string, names []string) (string, []string) {
	refs := core.TagRefs(text)
	if len(refs) == 0 {
		return text, names
	}
	return b.facts(refs...).ResolveTags(text, names)
}

func contactOf(c types.ContactInfo) core.Contact {
	return core.Contact{Full: c.FullName, First: c.FirstName, Push: c.PushName, Business: c.BusinessName}
}

func (b *Bridge) contactName(jid types.JID) string {
	cli := b.client()
	if cli == nil || cli.Store.Contacts == nil {
		return ""
	}
	c, err := cli.Store.Contacts.GetContact(b.ctx, jid)
	if err != nil {
		return ""
	}
	return contactOf(c).Name()
}

// contentOf turns a message into what the chat shows: text, or a photo or sticker to download
// with its caption. Other media show as a short label and caption. Kind and text both empty
// means the message shows nothing.
func contentOf(m *waE2E.Message) Msg {
	if m == nil {
		return Msg{}
	}
	if t := m.GetConversation(); t != "" {
		return Msg{Text: t}
	}
	if e := m.GetExtendedTextMessage(); e != nil {
		msg := Msg{Text: e.GetText()}
		if e.GetMatchedText() != "" && (e.GetTitle() != "" || e.GetDescription() != "") {
			msg = msg.WithLink(e.GetMatchedText(), core.LinkPage{Title: e.GetTitle(), Description: e.GetDescription()})
			msg.Preview = e.GetJPEGThumbnail()
		}
		return msg
	}
	if img := m.GetImageMessage(); img != nil {
		media, _ := proto.Marshal(img)
		return Msg{Kind: core.KindImage, Text: img.GetCaption(), W: int(img.GetWidth()), H: int(img.GetHeight()),
			Media: media, Preview: img.GetJPEGThumbnail()}
	}
	if st := m.GetStickerMessage(); st != nil {
		media, _ := proto.Marshal(st)
		return Msg{Kind: core.KindSticker, W: int(st.GetWidth()), H: int(st.GetHeight()), Media: media, Preview: st.GetPngThumbnail()}
	}
	if v := m.GetVideoMessage(); v != nil {
		media, _ := proto.Marshal(v)
		return Msg{Kind: core.KindVideo, Text: v.GetCaption(), W: int(v.GetWidth()), H: int(v.GetHeight()),
			Size: int64(v.GetFileLength()), Media: media, Preview: v.GetJPEGThumbnail()}
	}
	if d := m.GetDocumentMessage(); d != nil {
		media, _ := proto.Marshal(d)
		name := d.GetFileName()
		if name == "" {
			name = d.GetTitle()
		}
		if name == "" {
			name = "Document"
		}
		return Msg{Kind: core.KindDocument, Text: name, Caption: d.GetCaption(), Size: int64(d.GetFileLength()),
			Media: media, Preview: d.GetJPEGThumbnail()}
	}
	if t := businessText(m); t != "" {
		return Msg{Text: t}
	}
	if a := m.GetAudioMessage(); a != nil {
		media, _ := proto.Marshal(a)
		// The caption holds how long it runs, as a call's does.
		return Msg{Kind: core.KindAudio, Text: "[Voice message]", Caption: core.Clock(int64(a.GetSeconds())), Size: int64(a.GetFileLength()), Media: media}
	}
	switch {
	case m.GetDocumentWithCaptionMessage() != nil:
		return contentOf(m.GetDocumentWithCaptionMessage().GetMessage())
	case m.GetLocationMessage() != nil:
		l := m.GetLocationMessage()
		return Msg{Text: core.Place(l.GetName(), l.GetAddress(), l.GetDegreesLatitude(), l.GetDegreesLongitude())}
	case m.GetLiveLocationMessage() != nil:
		l := m.GetLiveLocationMessage()
		return Msg{Text: core.Place(l.GetCaption(), "", l.GetDegreesLatitude(), l.GetDegreesLongitude())}
	case m.GetContactMessage() != nil:
		return Msg{Text: core.ContactCard(m.GetContactMessage().GetDisplayName(), m.GetContactMessage().GetVcard())}
	}
	return Msg{}
}

// businessText reads the message kinds businesses and bots send (templates, buttons, lists,
// interactive cards) and polls, as WhatsApp shows them: bold title, body, italic footer.
func businessText(m *waE2E.Message) string {
	card := func(title, body, footer string) string {
		var parts []string
		if title = strings.TrimSpace(title); title != "" {
			parts = append(parts, "*"+title+"*")
		}
		if body = strings.TrimSpace(body); body != "" {
			parts = append(parts, body)
		}
		if footer = strings.TrimSpace(footer); footer != "" {
			parts = append(parts, "_"+footer+"_")
		}
		return strings.Join(parts, "\n\n")
	}
	if t := m.GetTemplateMessage(); t != nil {
		if h := t.GetHydratedTemplate(); h != nil {
			return card(h.GetHydratedTitleText(), h.GetHydratedContentText(), h.GetHydratedFooterText())
		}
		if h := t.GetHydratedFourRowTemplate(); h != nil {
			return card(h.GetHydratedTitleText(), h.GetHydratedContentText(), h.GetHydratedFooterText())
		}
		if i := t.GetInteractiveMessageTemplate(); i != nil {
			return card(i.GetHeader().GetTitle(), i.GetBody().GetText(), i.GetFooter().GetText())
		}
	}
	if i := m.GetInteractiveMessage(); i != nil {
		return card(i.GetHeader().GetTitle(), i.GetBody().GetText(), i.GetFooter().GetText())
	}
	if b := m.GetButtonsMessage(); b != nil {
		return card(b.GetText(), b.GetContentText(), b.GetFooterText())
	}
	if l := m.GetListMessage(); l != nil {
		return card(l.GetTitle(), l.GetDescription(), "")
	}
	if r := m.GetButtonsResponseMessage(); r != nil {
		return r.GetSelectedDisplayText()
	}
	if r := m.GetTemplateButtonReplyMessage(); r != nil {
		return r.GetSelectedDisplayText()
	}
	if r := m.GetListResponseMessage(); r != nil {
		return r.GetTitle()
	}
	if r := m.GetInteractiveResponseMessage(); r != nil {
		return r.GetBody().GetText()
	}
	poll := m.GetPollCreationMessage()
	if poll == nil {
		poll = m.GetPollCreationMessageV3()
	}
	if poll != nil {
		lines := []string{"📊 *" + poll.GetName() + "*"}
		for _, o := range poll.GetOptions() {
			lines = append(lines, "◦ "+o.GetOptionName())
		}
		return strings.Join(lines, "\n")
	}
	return ""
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
