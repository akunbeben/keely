package main

import (
	"context"
	"fmt"
	"strings"

	"go.mau.fi/whatsmeow/proto/waSyncAction"
	"go.mau.fi/whatsmeow/types"
)

// kindCall marks a call in a chat's history. WhatsApp sends no message for a call: the phone
// syncs a call log record to every linked device once the call ends, whichever device took it.
// Text says what kind of call it was ("Missed voice call"); Caption, how it went
// (its length, or "No answer"). Empty Caption on an incoming call means it was missed.
const kindCall = "call"

func (b *Bridge) onCallLog(r *waSyncAction.CallLogRecord) {
	if r == nil || r.GetCallID() == "" || r.GetIsCallLink() {
		return
	}
	chat, ok := b.callChat(r)
	if !ok {
		return
	}
	text, caption, ok := callLabel(r)
	if !ok {
		return
	}
	m := Msg{ID: "call-" + r.GetCallID(), FromMe: !r.GetIsIncoming(), TS: r.GetStartTime(), Text: text, Caption: caption, Status: statusRead, Kind: kindCall}
	if err := b.store.PutCall(b.ctx, chat, m); err != nil {
		b.log.Errorf("store call: %v", err)
		return
	}
	b.emitMsg(chat, &m)
	b.markDirty()
}

// callChat is the chat a call belongs to: its group, or the other person's 1:1 chat.
func (b *Bridge) callChat(r *waSyncAction.CallLogRecord) (string, bool) {
	if g := r.GetGroupJID(); g != "" {
		jid, err := types.ParseJID(g)
		return jid.ToNonAD().String(), err == nil && jid.Server == types.GroupServer
	}
	peer := r.GetCallCreatorJID()
	if !r.GetIsIncoming() {
		if len(r.GetParticipants()) == 0 {
			return "", false
		}
		peer = r.GetParticipants()[0].GetUserJID()
	}
	jid, err := types.ParseJID(peer)
	if err != nil {
		return "", false
	}
	// Chats are keyed by phone number, as chatOf keys them.
	if jid = b.phoneJID(jid.ToNonAD(), types.EmptyJID); jid.Server != types.DefaultUserServer {
		return "", false
	}
	return jid.String(), true
}

// callLabel words a finished call; a call still ringing or going on waits for its final record.
func callLabel(r *waSyncAction.CallLogRecord) (text, caption string, ok bool) {
	kind := "voice call"
	if r.GetIsVideo() {
		kind = "video call"
	}
	text = strings.ToUpper(kind[:1]) + kind[1:]
	in := r.GetIsIncoming()
	switch r.GetCallResult() {
	case waSyncAction.CallLogRecord_ONGOING, waSyncAction.CallLogRecord_UPCOMING:
		return "", "", false
	case waSyncAction.CallLogRecord_CONNECTED:
		return text, duration(r.GetDuration()), true
	case waSyncAction.CallLogRecord_ACCEPTEDELSEWHERE:
		return text, "Answered on another device", true
	case waSyncAction.CallLogRecord_REJECTED:
		if in {
			return "Declined " + kind, "", true
		}
		return text, "Declined", true
	case waSyncAction.CallLogRecord_FAILED, waSyncAction.CallLogRecord_UNAVAILABLE, waSyncAction.CallLogRecord_INVALID:
		if in {
			return "Missed " + kind, "", true
		}
		return text, "Failed", true
	}
	if in {
		return "Missed " + kind, "", true
	}
	return text, "No answer", true
}

// duration as WhatsApp shows a call's length: 0:42, 12:05, 1:02:09.
func duration(secs int64) string {
	h, m, s := secs/3600, secs/60%60, secs%60
	if h > 0 {
		return fmt.Sprintf("%d:%02d:%02d", h, m, s)
	}
	return fmt.Sprintf("%d:%02d", m, s)
}

// PutCall saves a call, or updates it when a later record for the same call says more.
func (s *Store) PutCall(ctx context.Context, chat string, m Msg) error {
	_, err := s.db.ExecContext(ctx,
		`INSERT INTO messages (chat, id, from_me, ts, text, status, kind, caption) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (chat, id) DO UPDATE SET ts = excluded.ts, text = excluded.text, caption = excluded.caption`,
		chat, m.ID, m.FromMe, m.TS, m.Text, m.Status, m.Kind, m.Caption)
	if err != nil {
		return err
	}
	_, err = s.db.ExecContext(ctx, `INSERT OR IGNORE INTO chats (jid) VALUES (?)`, chat)
	return err
}
