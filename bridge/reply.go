package main

import (
	"context"
	"strings"
	"time"
	"unicode"
)

// Which chats wait for an answer. The structure is fixed here: a sticker or a lone emoji closes
// an exchange, a group waits only when it answers or tags you, a stranger only with a short
// question or greeting. The words, which depend on the language people chat in, come from
// ReplyRules (replyrules.go).

// replyWindow is how far back a chat may still wait for an answer.
const replyWindow = 7 * 24 * time.Hour

// strangerMax is the longest message from someone you never wrote to that may still be a
// personal question rather than a notice.
const strangerMax = 300

// replyRun is how many of a chat's newest messages are read to find what came after your last one.
const replyRun = 30

// runMsg is one incoming message after your last one in a chat.
type runMsg struct {
	text, kind      string
	quoteMe, tagsMe bool
}

// light reports whether a message closes a conversation rather than opens one: a sticker, a
// lone emoji, or an acknowledgement.
func (m runMsg) light(r *replyMatch) bool {
	if m.kind == "sticker" {
		return true
	}
	words := strings.TrimSpace(strings.Map(func(r rune) rune {
		if unicode.IsLetter(r) || unicode.IsDigit(r) || unicode.IsSpace(r) || strings.ContainsRune("?,.!~-'", r) {
			return r
		}
		return -1
	}, m.text))
	if words == "" {
		return m.kind == "" // a photo or file without a caption still says something
	}
	if r.name != nil {
		// "thanks Sam" closes like "thanks bro"; "Sam" alone calls you.
		if words = strings.TrimSpace(r.name.ReplaceAllString(words, " ")); words == "" {
			return false
		}
	}
	return r.ack != nil && r.ack.MatchString(words)
}

// needsReply decides from the incoming messages since your last one, newest first. `wrote` says
// whether you ever wrote in the chat.
func needsReply(run []runMsg, wrote, group bool, r *replyMatch) bool {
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
			if m.quoteMe || m.tagsMe {
				return true
			}
		}
		return false
	}
	if !wrote {
		// A stranger's or a business's message: only a short question or greeting to you, not
		// a notice ("please complete your payment").
		for _, m := range run {
			if len(m.text) <= strangerMax && (strings.Contains(m.text, "?") || r.calls(m.text)) {
				return true
			}
		}
		return false
	}
	return true
}

// markNeedsReply sets NeedsReply on each recent chat whose last message is someone else's.
func (b *Bridge) markNeedsReply(chats []Chat) {
	me, profile := "", ""
	if cli := b.client(); cli != nil && cli.Store.ID != nil {
		me, _ = b.ownName(cli.Store.ID.User)
		profile = strings.TrimLeft(cli.Store.PushName, "@")
	}
	rules := b.replyRules.match(profile)
	since := time.Now().Add(-replyWindow).Unix()
	for i := range chats {
		c := &chats[i]
		if c.LastFromMe || c.LastTS < since || c.LastKind == kindCall || c.LastKind == kindRevoked || !replyable(c.JID) {
			continue
		}
		run, wrote, err := b.store.incomingRun(b.ctx, c.JID, me)
		if err != nil {
			b.log.Warnf("needs reply %s: %v", c.JID, err)
			continue
		}
		c.NeedsReply = needsReply(run, wrote, strings.HasSuffix(c.JID, "@g.us"), rules)
	}
}

// replyable is a person or a group: not a broadcast list, a channel or status.
func replyable(jid string) bool {
	return strings.HasSuffix(jid, "@s.whatsapp.net") || strings.HasSuffix(jid, "@lid") || strings.HasSuffix(jid, "@g.us")
}

// incomingRun reads chat jid's messages after your last one, newest first, and whether you ever
// wrote there. `me` is your name as tags show it.
func (s *Store) incomingRun(ctx context.Context, jid, me string) ([]runMsg, bool, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT from_me, kind, CASE WHEN text = '' THEN caption ELSE text END, quote_from_me, mentions
		FROM messages WHERE chat = ? ORDER BY ts DESC, rowid DESC LIMIT ?`, jid, replyRun)
	if err != nil {
		return nil, false, err
	}
	defer rows.Close()
	var run []runMsg
	wrote := false
	for rows.Next() {
		var fromMe bool
		var m runMsg
		var mentions string
		if err := rows.Scan(&fromMe, &m.kind, &m.text, &m.quoteMe, &mentions); err != nil {
			return nil, false, err
		}
		if fromMe {
			wrote = true
			break
		}
		if m.kind == kindRevoked || m.kind == kindCall {
			continue
		}
		m.tagsMe = me != "" && containsLine(mentions, me)
		run = append(run, m)
	}
	if err := rows.Err(); err != nil {
		return nil, false, err
	}
	if !wrote {
		err = s.db.QueryRowContext(ctx, `SELECT EXISTS (SELECT 1 FROM messages WHERE chat = ? AND from_me = 1)`, jid).Scan(&wrote)
	}
	return run, wrote, err
}

func containsLine(lines, want string) bool {
	for _, l := range strings.Split(lines, "\n") {
		if l == want {
			return true
		}
	}
	return false
}
