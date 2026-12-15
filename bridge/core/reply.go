package core

import (
	"regexp"
	"strings"
	"time"
	"unicode"
)

// Which chats wait for an answer. The structure is fixed here: a sticker or a lone emoji closes
// an exchange, a group waits only when it answers or tags you, a stranger only with a short
// question or greeting. The words, which depend on the language people chat in, come from
// ReplyRules.

// ReplyWindow is how far back a chat may still wait for an answer.
const ReplyWindow = 7 * 24 * time.Hour

// strangerMax is the longest message from someone you never wrote to that may still be a
// personal question rather than a notice.
const strangerMax = 300

// ReplyRun is how many of a chat's newest messages are read to find what came after your last one.
const ReplyRun = 30

// RunMsg is one incoming message after your last one in a chat.
type RunMsg struct {
	Text, Kind      string
	QuoteMe, TagsMe bool
}

// light reports whether a message closes a conversation rather than opens one: a sticker, a
// lone emoji, or an acknowledgement.
func (m RunMsg) light(r *Matcher) bool {
	if m.Kind == "sticker" {
		return true
	}
	words := strings.TrimSpace(strings.Map(func(r rune) rune {
		if unicode.IsLetter(r) || unicode.IsDigit(r) || unicode.IsSpace(r) || strings.ContainsRune("?,.!~-'", r) {
			return r
		}
		return -1
	}, m.Text))
	if words == "" {
		return m.Kind == "" // a photo or file without a caption still says something
	}
	if r.name != nil {
		// "thanks Sam" closes like "thanks bro"; "Sam" alone calls you.
		if words = strings.TrimSpace(r.name.ReplaceAllString(words, " ")); words == "" {
			return false
		}
	}
	return r.ack != nil && r.ack.MatchString(words)
}

// NeedsReply decides from the incoming messages since your last one, newest first. `wrote` says
// whether you ever wrote in the chat.
func NeedsReply(run []RunMsg, wrote, group bool, r *Matcher) bool {
	if len(run) == 0 {
		return false
	}
	// The newest message closing the exchange ("ok", a lone emoji) ends it, whatever came before.
	if run[0].light(r) {
		return false
	}
	if group {
		// A group waits on you only when someone answers or tags you.
		for _, m := range run {
			if m.QuoteMe || m.TagsMe {
				return true
			}
		}
		return false
	}
	if !wrote {
		// A stranger's or a business's message: only a short question or greeting to you, not
		// a notice ("please complete your payment").
		for _, m := range run {
			if len(m.Text) <= strangerMax && (strings.Contains(m.Text, "?") || r.calls(m.Text)) {
				return true
			}
		}
		return false
	}
	return true
}

// Waits reports a chat that may wait for an answer, so its last messages are worth reading:
// someone else wrote last, not too long ago.
func (c Chat) Waits(now time.Time) bool {
	return !c.LastFromMe && c.LastTS >= now.Add(-ReplyWindow).Unix() && c.LastKind != KindCall && c.LastKind != KindRevoked && Replyable(c.JID)
}

// ReplyRules are the words that decide whether a chat waits for your answer. Each entry is a
// regular expression matched as whole words, ignoring case. A list given in the file replaces
// the default one.
type ReplyRules struct {
	// Acks close a conversation when a message holds nothing else: "ok", "thanks".
	Acks []string `json:"acks"`
	// Titles may follow an ack and still close it: "ok bro", "thanks so much".
	Titles []string `json:"titles"`
	// Greetings that open a message from someone you never wrote to and want an answer.
	Greetings []string `json:"greetings"`
	// Names people call you by. The first word of your WhatsApp profile name always counts.
	Names []string `json:"names"`
}

var DefaultReplyRules = ReplyRules{
	Acks: []string{`ok`, `okay`, `k+`, `noted`, `yes`, `yep`, `yup`, `yeah`, `sure`, `cool`, `great`, `perfect`,
		`awesome`, `nice`, `good`, `done`, `got it`, `will do`, `sounds good`, `all ?right`, `agreed`, `np`,
		`no problem`, `no worries`, `cheers`, `thanks`, `thank you`, `thx`, `ty`, `you'?re welcome`, `welcome`,
		`lol`, `haha+`, `hehe+`, `lmao`, `amen`},
	Titles:    []string{`bro`, `dude`, `man`, `mate`, `sir`, `ma'?am`, `boss`, `babe`, `so much`, `a lot`, `again`, `too`, `all`},
	Greetings: []string{`hi`, `hey`, `hello`, `yo`, `ping`, `good (morning|afternoon|evening)`, `morning`, `evening`},
}

// Merge puts the lists a rules file gives in place of the defaults. A rule that is no valid
// expression is an error: skipping it would silently mark the wrong chats.
func (r ReplyRules) Merge(file ReplyRules) (ReplyRules, error) {
	for _, f := range []struct {
		to   *[]string
		from []string
	}{
		{&r.Acks, file.Acks}, {&r.Titles, file.Titles}, {&r.Greetings, file.Greetings}, {&r.Names, file.Names},
	} {
		if f.from != nil {
			*f.to = f.from
		}
	}
	return r, r.Match("").err
}

// Matcher is ReplyRules compiled, with the account's own name.
type Matcher struct {
	ack, greet, name *regexp.Regexp
	err              error // a rule that is not a valid expression
}

// Match compiles the rules, adding the first word of `profile`, the account's profile name.
func (r *ReplyRules) Match(profile string) *Matcher {
	if r == nil {
		r = &DefaultReplyRules
	}
	m := &Matcher{}
	compile := func(re string) *regexp.Regexp {
		c, err := regexp.Compile(re)
		if err != nil && m.err == nil {
			m.err = err
		}
		return c
	}
	if words := append(append([]string{}, r.Acks...), r.Titles...); len(r.Acks) > 0 {
		m.ack = compile(`(?i)^(\s*(` + strings.Join(words, "|") + `)\b[\s,.!~]*)+$`)
	}
	if len(r.Greetings) > 0 {
		m.greet = compile(`(?i)^\s*(` + strings.Join(r.Greetings, "|") + `)\b`)
	}
	names := append([]string{}, r.Names...)
	if first, _, _ := strings.Cut(strings.TrimSpace(profile), " "); len([]rune(first)) >= 3 {
		names = append(names, regexp.QuoteMeta(first))
	}
	if len(names) > 0 {
		m.name = compile(`(?i)\b(` + strings.Join(names, "|") + `)\b`)
	}
	return m
}

// calls reports whether a message greets you or calls you by name.
func (m *Matcher) calls(text string) bool {
	return m.greet != nil && m.greet.MatchString(text) || m.name != nil && m.name.MatchString(text)
}
