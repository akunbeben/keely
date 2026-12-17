package core

import (
	"errors"
	"fmt"
	"slices"
	"strings"
)

// Incoming is one message event from WhatsApp, translated but not judged. JIDs and tags are as
// WhatsApp sent them.
type Incoming struct {
	ID       string
	Chat     Ref
	Sender   Ref
	FromMe   bool
	TS       int64
	PushName string // the sender's profile name, as the message carried it
	Content  Msg    // what it holds: text, kind, media
	// The message it answers, if any: its ID, content and author.
	QuoteID   string
	Quote     Msg
	QuoteFrom string
	Tagged    []string // JIDs tagged
	Forwarded bool
	// It edits or deletes message Target instead of being one.
	Edits, Revokes bool
	Target         string
	// Replayed from the phone's history, with the status it had there.
	History       bool
	HistoryStatus int
}

// Refs lists the numbers whose owners Receive needs to know.
func (in Incoming) Refs() []string {
	var out []string
	add := func(users ...string) {
		for _, u := range users {
			if u != "" && !slices.Contains(out, u) {
				out = append(out, u)
			}
		}
	}
	for _, r := range []Ref{in.Chat, in.Sender} {
		add(User(r.JID), User(r.Alt))
	}
	add(User(in.QuoteFrom))
	for _, j := range in.Tagged {
		add(User(j))
	}
	add(TagRefs(in.Content.Text)...)
	add(TagRefs(in.Quote.Text)...)
	return out
}

// Action is what a message event does to its chat.
type Action int

const (
	Ignore Action = iota
	Add
	Edit
	Revoke
)

// Received is what becomes of a message event.
type Received struct {
	Do     Action
	Chat   string
	Msg    Msg    // the message to add
	Target string // the message to edit or revoke
	Text   string // its new text
	Fetch  bool   // download its media now
	// The user is looking at the chat: tell WhatsApp the message was read.
	Read bool
}

// Receive decides what a message event means. `active` is the chat the user is looking at.
func Receive(in Incoming, f Facts, active string) Received {
	chat, ok := f.Chat(in.Chat)
	if !ok {
		return Received{}
	}
	switch {
	case in.Revokes:
		return Received{Do: Revoke, Chat: chat, Target: in.Target}
	case in.Edits && in.Content.Text != "":
		return Received{Do: Edit, Chat: chat, Target: in.Target, Text: in.Content.Text}
	case in.Edits || in.Content.Empty():
		return Received{}
	}
	m := in.Content
	m.ID, m.FromMe, m.TS, m.Forwarded = in.ID, in.FromMe, in.TS, in.Forwarded
	if IsGroup(chat) && !in.FromMe {
		m.Sender, m.SenderName = f.Person(in.Sender), f.SenderName(in.Sender, in.PushName)
	}
	if in.QuoteID != "" {
		m.QuoteID = in.QuoteID
		m.QuoteText, _ = f.ResolveTags(QuoteText(in.Quote), nil)
		m.QuoteFromMe = f.Me.Is(User(in.QuoteFrom))
		if !m.QuoteFromMe && in.QuoteFrom != "" {
			m.QuoteName = f.name(Ref{JID: in.QuoteFrom}, "")
		}
	}
	f.tag(&m, in.Tagged)
	r := Received{Do: Add, Chat: chat, Fetch: !in.History && m.AutoFetch()}
	switch {
	case in.FromMe && in.History:
		m.Status = in.HistoryStatus
	case in.FromMe:
		m.Status = StatusSent
	case in.History:
		m.Status = StatusRead // the newest are marked unread again (see StillUnread)
	case active == chat:
		m.Status, r.Read = StatusRead, true
	default:
		m.Status = StatusUnread
	}
	r.Msg = m
	return r
}

// tag turns the "@<digits>" of a message's tags into "@Name", as WhatsApp shows them.
func (f Facts) tag(m *Msg, tagged []string) {
	for _, j := range tagged {
		m.MentionJIDs = append(m.MentionJIDs, j)
		if !strings.Contains(m.Text, "@"+User(j)) {
			continue
		}
		name, ok := f.tagName(User(j))
		if !ok {
			// A tag WhatsApp vouched for: its number is the best we have.
			name = strings.TrimLeft(f.name(Ref{JID: j}, ""), "@")
		}
		m.Text = strings.ReplaceAll(m.Text, "@"+User(j), "@"+name)
		m.Mentions = append(m.Mentions, name)
	}
	m.Text, m.Mentions = f.ResolveTags(m.Text, m.Mentions)
}

// QuoteText is the line a reply shows of the message it answers.
func QuoteText(m Msg) string {
	label := func(name string) string { return strings.TrimSuffix(name+" · "+m.Text, " · ") }
	switch m.Kind {
	case KindImage:
		return label("Photo")
	case KindSticker:
		return "Sticker"
	case KindVideo:
		return label("Video")
	case KindDocument:
		return label("Document")
	}
	return m.Text
}

// StillUnread picks the messages of a synced chat that stay unread: its newest `count` from others.
func StillUnread(msgs []Incoming, count int) []string {
	msgs = slices.DeleteFunc(slices.Clone(msgs), func(m Incoming) bool { return m.FromMe })
	slices.SortStableFunc(msgs, func(a, b Incoming) int { return int(b.TS - a.TS) })
	var ids []string
	for _, m := range msgs[:min(max(count, 0), len(msgs))] {
		ids = append(ids, m.ID)
	}
	return ids
}

// Receipt is what WhatsApp reports about messages that reached someone.
type Receipt struct {
	Chat   Ref
	FromMe bool // from another of the user's devices
	Group  bool
	Read   bool // the chat was read
	Played bool // a voice message was played
	Got    bool // the messages arrived
}

// Status is the status a receipt gives its messages, and whether those are the user's own. ok is
// false for a receipt that says nothing.
func (r Receipt) Status() (status int, mine, ok bool) {
	switch {
	case r.FromMe:
		return StatusRead, false, r.Read
	// In a group one member's read receipt doesn't make the message read by all, so groups stop
	// at delivered.
	case (r.Read || r.Played) && !r.Group:
		return StatusRead, true, true
	case r.Read || r.Played || r.Got:
		return StatusDelivered, true, true
	}
	return 0, false, false
}

// Draft is a message to send, before it has its parts put together.
type Draft struct {
	ID      string
	TS      int64
	Chat    string
	Text    string
	Tags    []Member
	ReplyTo *Msg // the message it answers, with its media details
	File    *File
}

// File is a file to send.
type File struct {
	Kind, Name, Path string
	Size             int64
	W, H             int
}

// Outgoing is a message ready to go: how the chat shows it, and what WhatsApp gets.
type Outgoing struct {
	Msg    Msg
	Wire   string   // the text or caption, with tags as WhatsApp wants them
	Tagged []string // JIDs tagged
	Quote  *Quote
}

// Quote is the answered message as a reply carries it.
type Quote struct {
	ID, From string
	Msg      Msg
}

// Compose puts a message together, the same way for text and files.
func Compose(d Draft, me Account) Outgoing {
	m := Msg{ID: d.ID, FromMe: true, TS: d.TS, Text: strings.TrimSpace(d.Text), Status: StatusPending}
	out := Outgoing{}
	out.Wire, out.Tagged, m.Mentions = TagWire(m.Text, d.Tags)
	if f := d.File; f != nil {
		m.Kind, m.File, m.W, m.H = f.Kind, f.Path, f.W, f.H
		if f.Kind != KindImage {
			m.Size = f.Size
		}
		if f.Kind == KindDocument {
			m.Text, m.Caption = f.Name, m.Text
		}
	}
	if q := d.ReplyTo; q != nil {
		from := d.Chat
		if q.FromMe && me.Phone != "" {
			from = me.JID()
		} else if q.Sender != "" {
			from = q.Sender
		}
		out.Quote = &Quote{ID: q.ID, From: from, Msg: *q}
		m.QuoteID, m.QuoteFromMe, m.QuoteName, m.QuoteText = q.ID, q.FromMe, q.SenderName, QuoteText(*q)
	}
	out.Msg = m
	return out
}

// ForwardError says why a message can't be forwarded, nil when it can.
func (m Msg) ForwardError() error {
	switch {
	case m.Kind == KindRevoked || m.Kind == KindCall || m.Empty():
		return errors.New("a deleted message or a call can't be forwarded")
	case m.HasMedia() && len(m.Media) == 0: // voice messages from older versions kept none
		return errors.New("this message's media can't be forwarded")
	}
	return nil
}

// Forward is a copy of a stored message as the chat it goes to shows it.
func Forward(src Msg, id string, ts int64) Msg {
	return Msg{ID: id, FromMe: true, TS: ts, Text: src.Text, Caption: src.Caption, Size: src.Size, Status: StatusPending, Kind: src.Kind,
		W: src.W, H: src.H, File: src.File, Thumb: src.Thumb, Forwarded: true, Media: src.Media}
}

// AnswerError says why a message can't be answered, nil when it can.
func (m Msg) AnswerError() error {
	if m.Kind == KindRevoked || m.Kind == KindCall {
		return fmt.Errorf("a deleted message or a call takes no reply")
	}
	return nil
}

// HasMedia reports a message with a file to download.
func (m Msg) HasMedia() bool {
	return slices.Contains([]string{KindImage, KindSticker, KindVideo, KindDocument, KindAudio}, m.Kind)
}

// Call is a finished call from the account's log.
type Call struct {
	ID              string
	Chat            string
	Incoming, Video bool
	TS, Secs        int64
	Result          CallResult
}

type CallResult int

const (
	CallMissed CallResult = iota
	CallOngoing
	CallConnected
	CallElsewhere // answered on another device
	CallDeclined
	CallFailed
)

// Message is how a chat's history shows the call. A call still ringing or going on waits for its
// final record, and ok is false.
func (c Call) Message() (m Msg, ok bool) {
	m = Msg{ID: "call-" + c.ID, FromMe: !c.Incoming, TS: c.TS, Status: StatusRead, Kind: KindCall}
	kind := "voice call"
	if c.Video {
		kind = "video call"
	}
	m.Text = strings.ToUpper(kind[:1]) + kind[1:]
	switch {
	case c.Result == CallOngoing:
		return Msg{}, false
	case c.Result == CallConnected:
		m.Caption = duration(c.Secs)
	case c.Result == CallElsewhere:
		m.Caption = "Answered on another device"
	case c.Incoming && c.Result == CallDeclined:
		m.Text = "Declined " + kind
	case c.Incoming:
		m.Text = "Missed " + kind
	case c.Result == CallDeclined:
		m.Caption = "Declined"
	case c.Result == CallFailed:
		m.Caption = "Failed"
	default:
		m.Caption = "No answer"
	}
	return m, true
}

// duration as WhatsApp shows a call's length: 0:42, 12:05, 1:02:09.
// Clock is how long something runs, as "1:05". "" for nothing.
func Clock(secs int64) string {
	if secs <= 0 {
		return ""
	}
	return duration(secs)
}

// Place is a shared location as text: its name and address, then a map link the chat can open.
func Place(name, address string, lat, lng float64) string {
	lines := []string{"📍 Location"}
	if name = strings.TrimSpace(name); name != "" {
		lines[0] = "📍 " + name
	}
	if address = strings.TrimSpace(address); address != "" && address != name {
		lines = append(lines, address)
	}
	if lat != 0 || lng != 0 {
		lines = append(lines, fmt.Sprintf("https://maps.google.com/?q=%.6f,%.6f", lat, lng))
	}
	return strings.Join(lines, "\n")
}

// ContactCard is a shared contact as text: the name, then each phone number of its vCard with
// its country code, so a chat can be started with it.
func ContactCard(name, vcard string) string {
	lines := []string{"👤 " + strings.TrimSpace(name)}
	if strings.TrimSpace(name) == "" {
		lines[0] = "👤 Contact"
	}
	seen := map[string]bool{}
	for _, l := range strings.Split(vcard, "\n") {
		head, value, ok := strings.Cut(strings.TrimSpace(l), ":")
		if !ok || !strings.HasPrefix(strings.ToUpper(head), "TEL") && !strings.Contains(strings.ToUpper(head), ".TEL") {
			continue
		}
		digits := strings.Map(func(r rune) rune {
			if r >= '0' && r <= '9' {
				return r
			}
			return -1
		}, value)
		// WhatsApp puts the account's own number in "waid=", which always has the country code.
		if _, id, ok := strings.Cut(strings.ToLower(head), "waid="); ok {
			if end := strings.IndexAny(id, ";:"); end >= 0 {
				id = id[:end]
			}
			digits = id
		}
		if len(digits) < 7 || seen[digits] {
			continue
		}
		seen[digits] = true
		// A number written without its country code stays as written.
		if strings.HasPrefix(digits, "0") {
			lines = append(lines, digits)
		} else {
			lines = append(lines, "+"+digits)
		}
	}
	return strings.Join(lines, "\n")
}

func duration(secs int64) string {
	h, m, s := secs/3600, secs/60%60, secs%60
	if h > 0 {
		return fmt.Sprintf("%d:%02d:%02d", h, m, s)
	}
	return fmt.Sprintf("%d:%02d", m, s)
}

// ChatAct is something done to a whole chat, here or on another of the user's devices.
type ChatAct struct {
	Do ChatDo
	On bool  // pin, archive or read, or the opposite
	TS int64 // when it was pinned; the last message deleted, 0 for all
}

type ChatDo string

const (
	PinChat     ChatDo = "pin"
	ArchiveChat ChatDo = "archive"
	MarkChat    ChatDo = "mark" // On: read
	DeleteChat  ChatDo = "delete_chat"
	ClearChat   ChatDo = "clear_chat"
)

// Flag is a chat's stored mark and its new value.
type Flag struct {
	Name  string // pinned (as the pin time), archived or marked_unread
	Value int64
}

// Outcome is what a chat action changes.
type Outcome struct {
	Flags  []Flag
	Read   bool // every message counts as read
	Delete bool // the messages up to TS go
}

func (a ChatAct) Outcome() Outcome {
	on := int64(0)
	if a.On {
		on = 1
	}
	switch a.Do {
	case PinChat:
		return Outcome{Flags: []Flag{{"pinned", on * a.TS}}}
	case ArchiveChat:
		flags := []Flag{{"archived", on}}
		if a.On { // an archived chat is no longer pinned
			flags = append(flags, Flag{"pinned", 0})
		}
		return Outcome{Flags: flags}
	case MarkChat:
		if a.On {
			return Outcome{Read: true}
		}
		return Outcome{Flags: []Flag{{"marked_unread", 1}}}
	case DeleteChat, ClearChat:
		return Outcome{Delete: true}
	}
	return Outcome{}
}
