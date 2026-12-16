package core

import (
	"errors"
	"slices"
	"strings"
	"time"
)

// The life of a scheduled message. Each function takes the message as stored and returns it as
// it should be next, or why that can't happen. The bridge saves the result only if nobody
// changed the message meanwhile (its Rev), and decides again from the new version otherwise. So
// these rules hold whoever asks: the user, an agent or the clock.

// Scheduled message states. A sent one is deleted: the real messages take its place.
const (
	SchedWaiting = "waiting"
	SchedSending = "sending" // claimed: its parts are going out
	SchedMissed  = "missed"  // its time passed while the app was closed or offline
	SchedFailed  = "failed"  // a part didn't go; sending again resumes from it
	SchedUnknown = "unknown" // the app stopped while sending a part: it may or may not have gone
)

// SchedGrace is how late a message may still go on its own: a late "selamat pagi" is worse than
// none, so past it the user decides.
const SchedGrace = 10 * time.Minute

// Scheduled is a message to send later: its files, the first carrying the text as caption, or
// the text alone. Or it forwards a message, as that one was when it was scheduled, and then
// sends its text, if any, as a reply that quotes the forward.
type Scheduled struct {
	ID       string   `json:"id"`
	JID      string   `json:"jid"`
	Text     string   `json:"text"`
	Reply    string   `json:"reply,omitempty"`
	Mentions []Member `json:"mentions,omitempty"`
	Files    []string `json:"files,omitempty"`
	Forward  *Msg     `json:"forward,omitempty"`
	At       int64    `json:"at"`
	State    string   `json:"state"`
	Part     int      `json:"-"` // parts already sent, so a retry never repeats one
	MsgID    string   `json:"-"` // the part in flight
	Rev      int64    `json:"-"` // grows with each change
}

var (
	ErrEmpty     = errors.New("the message is empty")
	ErrForward   = errors.New("a forward takes only a text")
	ErrPast      = errors.New("the time has passed")
	ErrSending   = errors.New("the message is being sent")
	ErrMaybeSent = errors.New("the message may have been sent")
	ErrPartSent  = errors.New("part of the message was sent")
	ErrChanged   = errors.New("the message changed")
)

// Parts is how many messages it sends.
func (m Scheduled) Parts() int {
	if m.Forward != nil && m.Text != "" {
		return 2
	}
	return max(len(m.Files), 1)
}

// Done reports that every part went.
func (m Scheduled) Done() bool { return m.Part >= m.Parts() }

// NewScheduled checks a message before it is queued.
func NewScheduled(m Scheduled) (Scheduled, error) {
	m.Text = strings.TrimSpace(m.Text)
	switch {
	case m.Forward != nil && (len(m.Files) > 0 || m.Reply != ""):
		return m, ErrForward
	case m.Forward != nil:
		if err := m.Forward.ForwardError(); err != nil {
			return m, err
		}
	case m.Text == "" && len(m.Files) == 0:
		return m, ErrEmpty
	}
	m.State, m.Part, m.MsgID, m.Rev = SchedWaiting, 0, "", 0
	return m, nil
}

// Rewrite is the user's edit: everything but the chat may change, until a part goes. The user
// sees the message's state, so one that may have been sent is theirs to queue again. What a
// forward forwards stays.
func (m Scheduled) Rewrite(to Scheduled) (Scheduled, error) {
	if m.State == SchedSending {
		return m, ErrSending
	}
	if m.Part > 0 {
		return m, ErrPartSent
	}
	to.Forward = m.Forward
	next, err := NewScheduled(to)
	next.ID, next.JID, next.Rev = m.ID, m.JID, m.Rev
	return next, err
}

// Seen is an agent's claim on a message: it may change only the version it read, and only one
// that can't have gone out.
func (m Scheduled) Seen(rev int64) error {
	switch {
	case m.State == SchedSending:
		return ErrSending
	case m.State == SchedUnknown:
		return ErrMaybeSent
	case m.Rev != rev:
		return ErrChanged
	}
	return nil
}

// Revision is an agent's edit. What is nil stays.
type Revision struct {
	Text *string
	Tags []Member // who the new text tags
	At   *int64
}

// Revise applies an agent's edit of version `rev`. The files and the reply stay.
func (m Scheduled) Revise(rev int64, r Revision, now time.Time) (Scheduled, error) {
	if err := m.Seen(rev); err != nil {
		return m, err
	}
	if m.Part > 0 {
		return m, ErrPartSent
	}
	if r.Text != nil {
		m.Text, m.Mentions = *r.Text, r.Tags
	}
	if r.At != nil {
		m.At = *r.At
	}
	if m.At <= now.Unix() {
		return m, ErrPast
	}
	next, err := NewScheduled(m)
	next.Rev = m.Rev
	return next, err
}

// SendNow makes the message due, whatever happened to it before. One that stopped midway goes on
// from there.
func (m Scheduled) SendNow(now time.Time) (Scheduled, error) {
	if m.State == SchedSending {
		return m, ErrSending
	}
	m.At, m.State, m.MsgID = now.Unix(), SchedWaiting, ""
	return m, nil
}

// Discard is the user's cancel.
func (m Scheduled) Discard() error {
	if m.State == SchedSending {
		return ErrSending
	}
	return nil
}

// Missed reports a message too late to go on its own.
func (m Scheduled) Missed(now time.Time) bool {
	return m.State == SchedWaiting && m.At < now.Add(-SchedGrace).Unix()
}

// Tick is what the clock does to a message: too late, it is missed; due while online, it starts
// sending. changed is false when it keeps waiting.
func (m Scheduled) Tick(now time.Time, online bool) (next Scheduled, changed bool) {
	switch {
	case m.Missed(now):
		m.State = SchedMissed
	case m.State == SchedWaiting && online && m.At <= now.Unix():
		m.State = SchedSending
	default:
		return m, false
	}
	return m, true
}

// Sending records the part about to go, as message `id`.
func (m Scheduled) Sending(id string) Scheduled { m.MsgID = id; return m }

// Sent records that the part in flight went. A forward's text replies to it.
func (m Scheduled) Sent() Scheduled {
	if m.Forward != nil && m.Part == 0 {
		m.Reply = m.MsgID
	}
	m.Part++
	m.MsgID = ""
	return m
}

// Failed records that the part in flight didn't go.
func (m Scheduled) Failed() Scheduled { m.State, m.MsgID = SchedFailed, ""; return m }

// Recover settles a message a previous run left sending. `took` says WhatsApp confirmed the part
// in flight: then it counts as sent. One it may not have taken is unknown, for the user to check.
func (m Scheduled) Recover(took bool) Scheduled {
	switch {
	case m.MsgID == "":
		return m.Failed()
	case took:
		m = m.Sent()
		m.State = SchedFailed
		return m
	}
	m = m.Failed()
	m.State = SchedUnknown
	return m
}

// Piece is one message of a scheduled one. Its zero fields send nothing.
type Piece struct {
	Forward     *Msg
	File        string
	Text, Reply string
	Tags        []Member
}

// Next is the part to send now. Text, reply and tags go with the first file. The text of a
// forward follows it, as a reply that quotes it.
func (m Scheduled) Next() Piece {
	if m.Forward != nil && m.Part == 0 {
		return Piece{Forward: m.Forward}
	}
	var p Piece
	if m.Part < len(m.Files) {
		p.File = m.Files[m.Part]
	}
	if m.Part == 0 || m.Forward != nil {
		p.Text, p.Reply, p.Tags = m.Text, m.Reply, slices.Clone(m.Mentions)
	}
	return p
}
