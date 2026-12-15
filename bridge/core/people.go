package core

import (
	"regexp"
	"slices"
	"strings"
)

// Who is who. WhatsApp names a person by phone number or by LID, an opaque number, and mixes
// both. Chats and senders here go by phone number whenever one is known, so one person never
// has two chats. This file is the only place that decides it.

const (
	phoneServer = "s.whatsapp.net"
	lidServer   = "lid"
	groupServer = "g.us"
)

// Ref is a person or group as WhatsApp named them in one event: a JID, and the other address it
// gave for the same person, if any.
type Ref struct{ JID, Alt string }

// Contact is what the account knows about a person.
type Contact struct{ Full, First, Push, Business string }

// Name is the contact's best name, "" for none.
func (c Contact) Name() string {
	for _, n := range []string{c.Full, c.First, c.Push, c.Business} {
		if n != "" && !Redacted(n) {
			return n
		}
	}
	return ""
}

// Account is the linked account. Its zero value is none.
type Account struct{ Phone, LID, Name string }

// Is reports whether a JID's user part is the account's.
func (a Account) Is(user string) bool { return user != "" && (user == a.Phone || user == a.LID) }

// JID is the account's own address, "" for none.
func (a Account) JID() string {
	if a.Phone == "" {
		return ""
	}
	return PhoneJID(a.Phone)
}

// TagName is the account's name as a tag shows it.
func (a Account) TagName() string {
	if n := strings.TrimLeft(a.Name, "@"); n != "" {
		return n
	}
	return "You"
}

// Person is what is known about one number, which may be a phone number or a LID.
type Person struct {
	Phone    string // the phone number behind a LID, "" when the number is no known LID
	Name     string // from the account's contacts
	Imported string // from an imported archive
}

// Facts is what the bridge looked up for an event, by the numbers Refs asked for.
type Facts struct {
	Me     Account
	People map[string]Person
}

// User is a JID's part before the "@".
func User(jid string) string { user, _, _ := strings.Cut(jid, "@"); return user }

func server(jid string) string { _, s, _ := strings.Cut(jid, "@"); return s }

func IsGroup(jid string) bool { return server(jid) == groupServer }

// Replyable is a person or a group: not a broadcast list, a channel or status.
func Replyable(jid string) bool {
	s := server(jid)
	return s == phoneServer || s == lidServer || s == groupServer
}

// PhoneJID is the JID of a phone number.
func PhoneJID(phone string) string { return phone + "@" + phoneServer }

// Person is the JID a person goes by here: their phone number's when it is known.
func (f Facts) Person(r Ref) string {
	if server(r.JID) != lidServer {
		return r.JID
	}
	if server(r.Alt) == phoneServer {
		return r.Alt
	}
	if p := f.People[User(r.JID)].Phone; p != "" {
		return PhoneJID(p)
	}
	return r.JID
}

// Chat is the chat an event belongs to. Broadcasts, status updates and channels are no chats here.
func (f Facts) Chat(r Ref) (string, bool) {
	if !Replyable(r.JID) {
		return "", false
	}
	return f.Person(r), true
}

// name is the person's name by their JID here, then `push`, the name their message carried, then
// an imported one, then the number.
func (f Facts) name(r Ref, push string) string {
	jid := f.Person(r)
	// A LID's facts may be filed under the LID, the phone number, or both.
	a, b := f.People[User(jid)], f.People[User(r.JID)]
	if Redacted(push) {
		push = ""
	}
	for _, n := range []string{a.Name, b.Name, push, a.Imported, b.Imported} {
		if n != "" {
			return n
		}
	}
	return PhoneLabel(jid)
}

// SenderName names who wrote a message.
func (f Facts) SenderName(r Ref, push string) string { return f.name(r, push) }

// ChatName is a chat's display name: the saved contact name, then the name WhatsApp gave the
// chat, then the person's own profile name, then the phone number.
func ChatName(c Chat, who Contact, me Account) string {
	if me.Is(User(c.JID)) && !IsGroup(c.JID) {
		// The chat with yourself, as WhatsApp names it.
		name := strings.TrimLeft(me.Name, "@")
		if name == "" {
			name = PhoneLabel(c.JID)
		}
		return name + " (You)"
	}
	if IsGroup(c.JID) {
		if c.Name == "" {
			return "Grup"
		}
		return c.Name
	}
	for _, n := range []string{who.Full, who.First, c.Name, who.Business, who.Push} {
		if n != "" && !Redacted(n) {
			return n
		}
	}
	return PhoneLabel(c.JID)
}

// Redacted reports a name WhatsApp masked, such as "+62∙∙∙∙∙∙44".
func Redacted(name string) bool { return strings.ContainsAny(name, "∙•") }

// PhoneLabel shows a person by number.
func PhoneLabel(jid string) string {
	if server(jid) == phoneServer {
		return "+" + User(jid)
	}
	return User(jid)
}

// AccountJID is the chat of an account found by its phone number. WhatsApp may answer with a LID
// alone; the number asked for names the chat then.
func AccountJID(r Ref, digits string) string {
	if jid := (Facts{}).Person(r); server(jid) == phoneServer {
		return jid
	}
	return PhoneJID(digits)
}

// Digits keeps a phone number's digits, or is false when it can't be one with its country code.
func Digits(phone string) (string, bool) {
	d := onlyDigits(phone)
	return d, len(d) >= 7 && !strings.HasPrefix(d, "0")
}

func onlyDigits(s string) string {
	return strings.Map(func(r rune) rune {
		if r >= '0' && r <= '9' {
			return r
		}
		return -1
	}, s)
}

// Matches finds a chat by part of its name, or by three or more digits of its number.
func (c Chat) Matches(q string) bool {
	q = strings.ToLower(strings.TrimSpace(q))
	digits := onlyDigits(q)
	return strings.Contains(strings.ToLower(c.Name), q) ||
		(len(digits) >= 3 && strings.Trim(q, "+0123456789 -()") == "" && strings.Contains(User(c.JID), digits))
}

// A tag in raw WhatsApp text: "@" and the tagged person's number or LID.
var tagRe = regexp.MustCompile(`@(\d{8,})`)

// TagRefs lists the numbers tagged in raw text, for the bridge to look up.
func TagRefs(text string) []string {
	if !strings.Contains(text, "@") {
		return nil
	}
	var out []string
	for _, m := range tagRe.FindAllStringSubmatch(text, -1) {
		if !slices.Contains(out, m[1]) {
			out = append(out, m[1])
		}
	}
	return out
}

// tagName names the person a raw "@<digits>" tag points at, by phone number or LID. Without a
// name or a known LID the digits may be anything (an amount, a code, an unknown LID), and ok is
// false.
func (f Facts) tagName(user string) (string, bool) {
	p := f.People[user]
	if f.Me.Is(user) || f.Me.Is(p.Phone) {
		return f.Me.TagName(), true
	}
	for _, n := range []string{p.Name, p.Imported} {
		if n != "" {
			return strings.TrimLeft(n, "@"), true
		}
	}
	if p.Phone != "" {
		return PhoneLabel(PhoneJID(p.Phone)), true
	}
	return "", false
}

// ResolveTags turns raw "@<digits>" tags into "@Name", as WhatsApp shows them, and adds the names
// to `names` so the UI can highlight them.
func (f Facts) ResolveTags(text string, names []string) (string, []string) {
	out := tagRe.ReplaceAllStringFunc(text, func(tag string) string {
		name, ok := f.tagName(tag[1:])
		if !ok {
			return tag
		}
		names = append(names, name)
		return "@" + name
	})
	return out, names
}
