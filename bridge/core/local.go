package core

import (
	"encoding/json"
	"strings"
)

// Local is what the app keeps for the user alone, in local.json: mutes, reminders, chats marked
// as handled, mentions and saved messages. The app owns the file and writes it; the bridge only
// reads it, so agents see chats as the app does.
type Local struct {
	Muted     []string         `json:"muted"`
	Snoozed   map[string]int64 `json:"snoozed"`
	Handled   map[string]int64 `json:"handled"`
	Mentioned []string         `json:"mentioned"`
	Saved     []SavedMsg       `json:"saved"`
}

// SavedMsg is a message the user kept, with when to bring it up again.
type SavedMsg struct {
	JID    string `json:"jid"`
	ID     string `json:"id"`
	Chat   string `json:"chat"`
	Line   string `json:"line"`
	TS     int64  `json:"ts"`
	Remind *int64 `json:"remind"`
}

// ParseLocal reads local.json's content. A broken file is empty, as it is for the app.
func ParseLocal(data []byte) Local {
	var l Local
	if json.Unmarshal(data, &l) != nil {
		return Local{}
	}
	return l
}

func contains(list []string, s string) bool {
	for _, v := range list {
		if v == s {
			return true
		}
	}
	return false
}

func (l Local) IsMuted(jid string) bool     { return contains(l.Muted, jid) }
func (l Local) IsMentioned(jid string) bool { return contains(l.Mentioned, jid) }

// RemindAt is when chat jid comes back, 0 for no reminder.
func (l Local) RemindAt(jid string) int64 { return l.Snoozed[jid] }

// Waiting reports whether chat c waits for the user, as the app's Reply filter shows it: a due
// reminder, or someone who seems to wait for an answer, unless the chat is put aside or was
// marked as handled since. The app's local.rs decides the same way.
func (l Local) Waiting(c Chat, needsReply bool, now int64) bool {
	at, snoozed := l.Snoozed[c.JID]
	if snoozed && at <= now {
		return true
	}
	if !needsReply || (snoozed && at > now) {
		return false
	}
	handled, ok := l.Handled[c.JID]
	return !ok || c.LastTS > handled
}

// Unanswered reports whether the user asked something in chat c a day or more ago and nobody
// answered: a personal chat whose last message is the user's own text with a question mark,
// from one to fourteen days ago, unless it was marked as handled since.
func (l Local) Unanswered(c Chat, now int64) bool {
	const day = 24 * 60 * 60
	age := now - c.LastTS
	if !c.LastFromMe || c.Archived || IsGroup(c.JID) || c.LastKind != "" || !strings.Contains(c.LastText, "?") || age < day || age >= 14*day {
		return false
	}
	handled, ok := l.Handled[c.JID]
	return !ok || c.LastTS > handled
}
