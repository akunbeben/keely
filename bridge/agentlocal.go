package main

// What agents see and change of what Keely keeps for the user alone (local.json): mutes,
// reminders, chats marked as handled and saved messages, and reactions. The app owns local.json:
// the bridge reads it, and asks the app to change it.

import (
	"errors"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"go.mau.fi/whatsmeow/types"

	"keely/bridge/core"
)

// local reads local.json, as the app last wrote it.
func (b *Bridge) local() core.Local {
	data, err := os.ReadFile(filepath.Join(b.dataDir, "local.json"))
	if err != nil {
		return core.Local{}
	}
	return core.ParseLocal(data)
}

type agentSaved struct {
	JID      string `json:"jid"`
	Chat     string `json:"chat"`
	ID       string `json:"id"`
	Text     string `json:"text"`
	At       string `json:"at"`
	RemindAt string `json:"remind_at,omitempty"`
}

// agentListSaved lists the messages the user kept to come back to, newest kept first.
func (b *Bridge) agentListSaved(req agentReq) (any, error) {
	if err := parseArgs(req, &struct{}{}); err != nil {
		return nil, err
	}
	chats, err := b.visibleChats(req.Hide)
	if err != nil {
		return nil, err
	}
	names := map[string]string{}
	for _, c := range chats {
		names[c.JID] = c.Name
	}
	out := []agentSaved{}
	for _, m := range b.local().Saved {
		name, ok := names[m.JID]
		if !ok {
			continue // a hidden chat, or one that's gone
		}
		s := agentSaved{JID: m.JID, Chat: name, ID: m.ID, Text: m.Line, At: stamp(m.TS)}
		if m.Remind != nil {
			s.RemindAt = stamp(*m.Remind)
		}
		out = append(out, s)
	}
	return out, nil
}

// keepActions are what the keep tool does, as the app names them.
var keepActions = []string{"mute", "unmute", "mark_handled", "remind", "clear_reminder", "save", "unsave"}

// agentKeep changes what Keely keeps for the user alone. It never reaches WhatsApp.
func (b *Bridge) agentKeep(req agentReq) (any, error) {
	var a struct {
		JID       string `json:"jid"`
		Action    string `json:"action"`
		MessageID string `json:"message_id"`
		At        string `json:"at"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	if b.offline {
		return nil, errAppClosed
	}
	known := false
	for _, k := range keepActions {
		known = known || k == a.Action
	}
	if !known {
		return nil, errors.New("action must be one of " + strings.Join(keepActions, ", "))
	}
	c, err := b.findChat(a.JID, req.Hide)
	if err != nil {
		return nil, err
	}
	ev := map[string]any{"op": a.Action, "jid": c.JID, "name": c.Name}
	needsMsg := a.Action == "save" || a.Action == "unsave"
	if a.MessageID != "" || needsMsg {
		if a.MessageID == "" {
			return nil, errors.New("message_id is required: use an id from read_messages")
		}
		m, err := b.store.Get(b.ctx, c.JID, a.MessageID)
		if err != nil || m == nil {
			return nil, errors.New("unknown message: use an id from read_messages in this chat")
		}
		ev["id"], ev["line"], ev["ts"] = m.ID, describe(m.Kind, m.Text, m.Caption), m.TS
	}
	if a.Action == "remind" {
		at, err := time.Parse(time.RFC3339, a.At)
		if err != nil {
			return nil, errors.New("at must be an RFC 3339 time with an offset, such as 2026-12-18T08:00:00+07:00")
		}
		if !at.After(time.Now()) {
			return nil, errors.New("at must be in the future")
		}
		ev["at"] = at.Unix()
	}
	if err := b.askLocal(ev); err != nil {
		return nil, err
	}
	return map[string]any{"jid": c.JID, "status": "Done in Keely for " + c.Name + ". This stays on this device and doesn't reach WhatsApp."}, nil
}

// askLocal asks the app to change local.json and waits for its answer.
func (b *Bridge) askLocal(ev map[string]any) error {
	ch := make(chan string, 1)
	b.draftMu.Lock()
	b.draftSeq++
	id := strconv.Itoa(b.draftSeq)
	if b.localWait == nil {
		b.localWait = map[string]chan string{}
	}
	b.localWait[id] = ch
	b.draftMu.Unlock()
	defer func() {
		b.draftMu.Lock()
		delete(b.localWait, id)
		b.draftMu.Unlock()
	}()
	ev["t"], ev["req"] = "local", id
	b.emit(ev)
	select {
	case e := <-ch:
		if e != "" {
			return errors.New(e)
		}
		return nil
	case <-time.After(agentWait):
		return errors.New("Keely did not answer, so the change may or may not have happened. Check with list_chats or list_saved before trying again")
	}
}

func (b *Bridge) localDone(c command) {
	b.draftMu.Lock()
	ch := b.localWait[c.ID]
	delete(b.localWait, c.ID)
	b.draftMu.Unlock()
	if ch != nil {
		ch <- c.Error
	}
}

// agentReact puts an emoji under a message, or takes the user's back with "". Everyone in the
// chat sees it, so it's offered only with -react.
func (b *Bridge) agentReact(req agentReq) (any, error) {
	var a struct {
		JID       string `json:"jid"`
		MessageID string `json:"message_id"`
		Emoji     string `json:"emoji"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	if b.offline {
		return nil, errAppClosed
	}
	c, err := b.findChat(a.JID, req.Hide)
	if err != nil {
		return nil, err
	}
	m, err := b.store.Get(b.ctx, c.JID, a.MessageID)
	if err != nil || m == nil {
		return nil, errors.New("unknown message: use an id from read_messages in this chat")
	}
	if m.Kind == core.KindRevoked || m.Kind == core.KindCall {
		return nil, errors.New("a deleted message or a call can't take a reaction")
	}
	cli := b.client()
	jid, err := types.ParseJID(c.JID)
	if cli == nil || err != nil || !cli.IsLoggedIn() {
		return nil, errors.New("Keely is not connected to WhatsApp. Try again once it is")
	}
	sender := jid
	switch {
	case m.FromMe && cli.Store.ID != nil:
		sender = cli.Store.ID.ToNonAD()
	case m.Sender != "":
		if sender, err = types.ParseJID(m.Sender); err != nil {
			return nil, err
		}
	}
	emoji := strings.TrimSpace(a.Emoji)
	if _, err := cli.SendMessage(b.ctx, jid, cli.BuildReaction(jid, sender, m.ID, emoji)); err != nil {
		return nil, errors.New("WhatsApp refused the reaction: " + err.Error())
	}
	if err := b.store.SetReaction(b.ctx, c.JID, m.ID, core.Me, emoji, time.Now().Unix()); err == nil {
		if m, err := b.store.Get(b.ctx, c.JID, m.ID); err == nil && m != nil {
			b.emitMsg(c.JID, m)
		}
	}
	if emoji == "" {
		return map[string]any{"status": "Took the user's reaction back from that message in " + c.Name + "."}, nil
	}
	return map[string]any{"status": "Reacted " + emoji + " to that message in " + c.Name + ". Everyone in the chat sees it."}, nil
}
