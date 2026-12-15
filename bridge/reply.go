package main

import (
	"context"
	"strings"
	"time"

	"keely/bridge/core"
)

// markNeedsReply sets NeedsReply on each recent chat whose last message is someone else's.
func (b *Bridge) markNeedsReply(chats []Chat) {
	account := b.account()
	me := ""
	if account.Phone != "" {
		me = account.TagName()
	}
	rules := b.replyRules.Match(strings.TrimLeft(account.Name, "@"))
	now := time.Now()
	for i := range chats {
		c := &chats[i]
		if !c.Waits(now) {
			continue
		}
		run, wrote, err := b.store.incomingRun(b.ctx, c.JID, me)
		if err != nil {
			b.log.Warnf("needs reply %s: %v", c.JID, err)
			continue
		}
		c.NeedsReply = core.NeedsReply(run, wrote, core.IsGroup(c.JID), rules)
	}
}

// incomingRun reads chat jid's messages after your last one, newest first, and whether you ever
// wrote there. `me` is your name as tags show it.
func (s *Store) incomingRun(ctx context.Context, jid, me string) ([]core.RunMsg, bool, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT from_me, kind, CASE WHEN text = '' THEN caption ELSE text END, quote_from_me, mentions
		FROM messages WHERE chat = ? ORDER BY ts DESC, rowid DESC LIMIT ?`, jid, core.ReplyRun)
	if err != nil {
		return nil, false, err
	}
	defer rows.Close()
	var run []core.RunMsg
	wrote := false
	for rows.Next() {
		var fromMe bool
		var m core.RunMsg
		var mentions string
		if err := rows.Scan(&fromMe, &m.Kind, &m.Text, &m.QuoteMe, &mentions); err != nil {
			return nil, false, err
		}
		if fromMe {
			wrote = true
			break
		}
		if m.Kind == core.KindRevoked || m.Kind == core.KindCall {
			continue
		}
		m.TagsMe = me != "" && containsLine(mentions, me)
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
