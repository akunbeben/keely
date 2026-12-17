package main

// Reactions: the emoji people put under a message.

import (
	"context"
	"time"

	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/proto/waWeb"
	"go.mau.fi/whatsmeow/types"
	"go.mau.fi/whatsmeow/types/events"

	"keely/bridge/core"
)

// SetReaction stores who's reaction to a message, or removes it when emoji is "".
func (s *Store) SetReaction(ctx context.Context, chat, msg, who, emoji string, ts int64) error {
	if emoji == "" {
		_, err := s.db.ExecContext(ctx, `DELETE FROM reactions WHERE rchat = ? AND rmsg = ? AND who = ?`, chat, msg, who)
		return err
	}
	_, err := s.db.ExecContext(ctx, `INSERT INTO reactions (rchat, rmsg, who, emoji, rts) VALUES (?, ?, ?, ?, ?)
		ON CONFLICT (rchat, rmsg, who) DO UPDATE SET emoji = excluded.emoji, rts = excluded.rts`, chat, msg, who, emoji, ts)
	return err
}

// MyReaction is the user's own reaction to a message, "" for none.
func (s *Store) MyReaction(ctx context.Context, chat, msg string) string {
	var emoji string
	_ = s.db.QueryRowContext(ctx, `SELECT emoji FROM reactions WHERE rchat = ? AND rmsg = ? AND who = ?`, chat, msg, core.Me).Scan(&emoji)
	return emoji
}

// onReaction stores a reaction that arrived and shows its message again.
func (b *Bridge) onReaction(e *events.Message, rm *waE2E.ReactionMessage, history bool) {
	in := incoming(e, history)
	f := b.facts(in.Refs()...)
	// The chat and the person are named as their messages are: a LID as the number behind it.
	chat, ok := f.Chat(in.Chat)
	if !ok {
		return
	}
	who := f.Person(in.Sender)
	if in.FromMe {
		who = core.Me
	}
	id := rm.GetKey().GetID()
	if id == "" {
		return
	}
	if err := b.store.SetReaction(b.ctx, chat, id, who, rm.GetText(), e.Info.Timestamp.Unix()); err != nil {
		b.log.Warnf("reaction: %v", err)
		return
	}
	if history {
		return
	}
	if m, err := b.store.Get(b.ctx, chat, id); err == nil && m != nil {
		b.emitMsg(chat, m)
	}
}

// historyReactions stores the reactions a synced message came with. A history sync doesn't send
// them as messages of their own.
func (b *Bridge) historyReactions(chat, id string, reactions []*waWeb.Reaction) {
	for _, r := range reactions {
		who := core.Me
		if !r.GetKey().GetFromMe() {
			from := r.GetKey().GetParticipant()
			if from == "" {
				from = r.GetKey().GetRemoteJID()
			}
			who = b.facts(core.User(from)).Person(core.Ref{JID: plainJID(from)})
		}
		if who == "" || r.GetText() == "" {
			continue
		}
		if err := b.store.SetReaction(b.ctx, chat, id, who, r.GetText(), r.GetSenderTimestampMS()/1000); err != nil {
			b.log.Warnf("reaction: %v", err)
		}
	}
}

// react puts the user's emoji under a message, or takes it back when it's the one already there.
func (b *Bridge) react(c command) {
	cli := b.client()
	jid, err := types.ParseJID(c.JID)
	if cli == nil || err != nil || !cli.IsLoggedIn() {
		b.fail("Not connected.")
		return
	}
	m, err := b.store.Get(b.ctx, c.JID, c.ID)
	if err != nil || m == nil || m.Kind == core.KindRevoked || m.Kind == core.KindCall {
		return
	}
	// A reaction names who wrote the message: the user, the other person, or a group's member.
	sender := jid
	switch {
	case m.FromMe:
		if cli.Store.ID == nil {
			return
		}
		sender = cli.Store.ID.ToNonAD()
	case m.Sender != "":
		if sender, err = types.ParseJID(m.Sender); err != nil {
			return
		}
	}
	emoji := core.Toggle(b.store.MyReaction(b.ctx, c.JID, c.ID), c.Text)
	if _, err := cli.SendMessage(b.ctx, jid, cli.BuildReaction(jid, sender, c.ID, emoji)); err != nil {
		b.log.Warnf("react: %v", err)
		b.fail("Couldn't send the reaction.")
		return
	}
	if err := b.store.SetReaction(b.ctx, c.JID, c.ID, core.Me, emoji, time.Now().Unix()); err != nil {
		b.log.Warnf("reaction: %v", err)
	}
	if m, err := b.store.Get(b.ctx, c.JID, c.ID); err == nil && m != nil {
		b.emitMsg(c.JID, m)
	}
}
