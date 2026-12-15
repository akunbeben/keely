package main

import (
	"context"
	"crypto/rand"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/types"
)

// Scheduled message states. A sent one is deleted: the real messages take its place.
const (
	schedWaiting = "waiting"
	schedSending = "sending" // claimed: its parts are going out
	schedMissed  = "missed"  // its time passed while the app was closed or offline
	schedFailed  = "failed"  // a part didn't go; sending again resumes from it
	schedUnknown = "unknown" // the app stopped while sending a part: it may or may not have gone
)

// A message waiting more than this past its time is not sent on its own: a late "selamat
// pagi" is worse than none, so the user decides.
const schedGrace = 10 * time.Minute

// Scheduled is a message to send later: its files, the first carrying the text as caption, or
// the text alone. `part` counts the parts already sent, so a retry never repeats one.
type Scheduled struct {
	ID       string   `json:"id"`
	JID      string   `json:"jid"`
	Text     string   `json:"text"`
	Reply    string   `json:"reply,omitempty"`
	Mentions []member `json:"mentions,omitempty"`
	Files    []string `json:"files,omitempty"`
	At       int64    `json:"at"`
	State    string   `json:"state"`
	part     int
	msgID    string // the part in flight
}

func (m Scheduled) parts() int { return max(len(m.Files), 1) }

func (s *Store) AddScheduled(ctx context.Context, m Scheduled) error {
	mentions, _ := json.Marshal(m.Mentions)
	files, _ := json.Marshal(m.Files)
	_, err := s.db.ExecContext(ctx, `INSERT INTO scheduled (id, chat, text, reply, mentions, files, at, state) VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
		m.ID, m.JID, m.Text, m.Reply, string(mentions), string(files), m.At, schedWaiting)
	return err
}

// UpdateScheduled rewrites a message not yet started, as waiting at its new time.
func (s *Store) UpdateScheduled(ctx context.Context, m Scheduled) (bool, error) {
	mentions, _ := json.Marshal(m.Mentions)
	files, _ := json.Marshal(m.Files)
	res, err := s.db.ExecContext(ctx, `UPDATE scheduled SET text = ?, reply = ?, mentions = ?, files = ?, at = ?, state = ?, msg_id = ''
		WHERE id = ? AND state != ? AND part = 0`, m.Text, m.Reply, string(mentions), string(files), m.At, schedWaiting, m.ID, schedSending)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	return n == 1, nil
}

const schedCols = `id, chat, text, reply, mentions, files, at, state, msg_id, part`

func scanScheduled(row interface{ Scan(...any) error }) (Scheduled, error) {
	var m Scheduled
	var mentions, files string
	err := row.Scan(&m.ID, &m.JID, &m.Text, &m.Reply, &mentions, &files, &m.At, &m.State, &m.msgID, &m.part)
	_ = json.Unmarshal([]byte(mentions), &m.Mentions)
	_ = json.Unmarshal([]byte(files), &m.Files)
	return m, err
}

// ListScheduled returns scheduled messages, soonest first; with `state`, only those in it.
func (s *Store) ListScheduled(ctx context.Context, state string) ([]Scheduled, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+schedCols+` FROM scheduled WHERE ? = '' OR state = ? ORDER BY at, id`, state, state)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Scheduled{}
	for rows.Next() {
		m, err := scanScheduled(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, m)
	}
	return out, rows.Err()
}

func (s *Store) GetScheduled(ctx context.Context, id string) (*Scheduled, error) {
	m, err := scanScheduled(s.db.QueryRowContext(ctx, `SELECT `+schedCols+` FROM scheduled WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	return &m, err
}

// ClaimScheduled moves a waiting message to sending. Only one caller wins, so a message is
// never sent twice on its own.
func (s *Store) ClaimScheduled(ctx context.Context, id string) (bool, error) {
	res, err := s.db.ExecContext(ctx, `UPDATE scheduled SET state = ? WHERE id = ? AND state = ?`, schedSending, id, schedWaiting)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	return n == 1, nil
}

// SetSchedPart records progress: `part` parts sent, and the ID of the one in flight ("" for none).
func (s *Store) SetSchedPart(ctx context.Context, id string, part int, msgID string) error {
	_, err := s.db.ExecContext(ctx, `UPDATE scheduled SET part = ?, msg_id = ? WHERE id = ?`, part, msgID, id)
	return err
}

// MissOverdue marks waiting messages whose time passed before `cutoff` as missed.
func (s *Store) MissOverdue(ctx context.Context, cutoff int64) (int64, error) {
	res, err := s.db.ExecContext(ctx, `UPDATE scheduled SET state = ? WHERE state = ? AND at < ?`, schedMissed, schedWaiting, cutoff)
	if err != nil {
		return 0, err
	}
	return res.RowsAffected()
}

func (s *Store) SetScheduledState(ctx context.Context, id, state string) error {
	_, err := s.db.ExecContext(ctx, `UPDATE scheduled SET state = ? WHERE id = ?`, state, id)
	return err
}

// SendScheduledNow makes a message due now, whatever happened to it before, unless it's sending.
func (s *Store) SendScheduledNow(ctx context.Context, id string, now int64) (bool, error) {
	res, err := s.db.ExecContext(ctx, `UPDATE scheduled SET at = ?, state = ?, msg_id = '' WHERE id = ? AND state != ?`, now, schedWaiting, id, schedSending)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	return n == 1, nil
}

// DeleteScheduled removes a scheduled message, unless it's sending. `force` removes it anyway,
// once it was sent.
func (s *Store) DeleteScheduled(ctx context.Context, id string, force bool) (bool, error) {
	res, err := s.db.ExecContext(ctx, `DELETE FROM scheduled WHERE id = ? AND (? OR state != ?)`, id, force, schedSending)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	return n == 1, nil
}

// msgDir is where a scheduled message keeps its files.
func (b *Bridge) msgDir(id string) string { return filepath.Join(b.schedDir, id) }

// keepFiles copies the files a scheduled message sends into its folder, so moving or deleting
// the originals before it goes changes nothing. Files already there stay; the rest of the
// folder is removed.
func (b *Bridge) keepFiles(id string, paths []string) ([]string, error) {
	dir := b.msgDir(id)
	out := make([]string, 0, len(paths))
	kept := map[string]bool{}
	stamp := time.Now().UnixNano()
	for i, p := range paths {
		if rel, err := filepath.Rel(dir, p); err == nil && !strings.HasPrefix(rel, "..") {
			out = append(out, p)
			kept[strings.SplitN(rel, string(os.PathSeparator), 2)[0]] = true
			continue
		}
		if err := checkUpload(p); err != nil {
			return nil, fmt.Errorf("%s: %w", filepath.Base(p), err)
		}
		sub := fmt.Sprintf("%d-%d", stamp, i)
		dst := filepath.Join(dir, sub, filepath.Base(p))
		if err := copyFile(p, dst); err != nil {
			return nil, fmt.Errorf("Couldn't save %s.", filepath.Base(p))
		}
		kept[sub] = true
		out = append(out, dst)
	}
	entries, _ := os.ReadDir(dir)
	for _, e := range entries {
		if !kept[e.Name()] {
			_ = os.RemoveAll(filepath.Join(dir, e.Name()))
		}
	}
	return out, nil
}

func copyFile(src, dst string) error {
	if err := os.MkdirAll(filepath.Dir(dst), 0o700); err != nil {
		return err
	}
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(dst, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o600)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		return err
	}
	return out.Close()
}

// sweepFiles removes folders of scheduled messages that are gone: cancelled into a draft in
// an earlier run, whose draft didn't outlive it.
func (b *Bridge) sweepFiles() {
	entries, err := os.ReadDir(b.schedDir)
	if err != nil {
		return
	}
	for _, e := range entries {
		if m, err := b.store.GetScheduled(b.ctx, e.Name()); err == nil && m == nil {
			_ = os.RemoveAll(filepath.Join(b.schedDir, e.Name()))
		}
	}
}

// recoverScheduled settles messages a previous run left sending. A part WhatsApp took counts
// as sent; one it may not have makes the message unknown, for the user to check.
func (b *Bridge) recoverScheduled() {
	items, err := b.store.ListScheduled(b.ctx, schedSending)
	if err != nil {
		b.log.Errorf("scheduled: %v", err)
		return
	}
	for _, m := range items {
		part, state := m.part, schedFailed
		if m.msgID != "" {
			if got, err := b.store.Get(b.ctx, m.JID, m.msgID); err == nil && got != nil && got.Status >= statusSent {
				part++
			} else {
				state = schedUnknown
			}
		}
		if part >= m.parts() {
			b.dropScheduled(m.ID)
			continue
		}
		_ = b.store.SetSchedPart(b.ctx, m.ID, part, "")
		_ = b.store.SetScheduledState(b.ctx, m.ID, state)
	}
}

// dropScheduled deletes a sent message's row and files.
func (b *Bridge) dropScheduled(id string) {
	_, _ = b.store.DeleteScheduled(b.ctx, id, true)
	_ = os.RemoveAll(b.msgDir(id))
}

func (b *Bridge) wakeSchedule() {
	select {
	case b.schedWake <- struct{}{}:
	default:
	}
}

// scheduleLoop sends due messages while connected. It runs once per bridge, so only it
// claims and sends messages, one at a time, in order.
func (b *Bridge) scheduleLoop() {
	b.recoverScheduled()
	b.sweepFiles()
	b.emitScheduled()
	tick := time.NewTicker(15 * time.Second)
	defer tick.Stop()
	for {
		b.runSchedule(time.Now())
		select {
		case <-tick.C:
		case <-b.schedWake:
		}
	}
}

func (b *Bridge) runSchedule(now time.Time) {
	changed := false
	if n, err := b.store.MissOverdue(b.ctx, now.Add(-schedGrace).Unix()); err != nil {
		b.log.Errorf("scheduled: %v", err)
	} else if n > 0 {
		changed = true
	}
	cli := b.client()
	if cli != nil && cli.IsLoggedIn() {
		items, err := b.store.ListScheduled(b.ctx, schedWaiting)
		if err != nil {
			b.log.Errorf("scheduled: %v", err)
		}
		for _, s := range items {
			if s.At > now.Unix() {
				break
			}
			if ok, err := b.store.ClaimScheduled(b.ctx, s.ID); err != nil || !ok {
				continue
			}
			b.emitScheduled()
			b.sendScheduled(cli, s)
			changed = true
		}
	}
	if changed {
		b.emitScheduled()
	}
}

// sendScheduled sends a claimed message's remaining parts in order, recording each before it
// goes and after WhatsApp takes it.
func (b *Bridge) sendScheduled(cli *whatsmeow.Client, s Scheduled) {
	jid, err := types.ParseJID(s.JID)
	if err != nil {
		_ = b.store.SetScheduledState(b.ctx, s.ID, schedFailed)
		return
	}
	for i := s.part; i < s.parts(); i++ {
		id := cli.GenerateMessageID()
		if err := b.store.SetSchedPart(b.ctx, s.ID, i, id); err != nil {
			_ = b.store.SetScheduledState(b.ctx, s.ID, schedFailed)
			return
		}
		// The text goes with the first part: as its caption, or alone.
		text, reply, mentions := "", "", []member(nil)
		if i == 0 {
			text, reply, mentions = s.Text, s.Reply, s.Mentions
		}
		if len(s.Files) == 0 {
			m, msg := b.buildText(cli, jid, text, reply, mentions)
			m.ID = id
			if err = b.showOutgoing(s.JID, &m); err == nil {
				err = b.deliver(cli, jid, id, msg)
			}
		} else {
			err = b.sendFileAs(cli, jid, s.Files[i], text, reply, mentions, id)
		}
		if err != nil {
			_ = b.store.SetSchedPart(b.ctx, s.ID, i, "")
			_ = b.store.SetScheduledState(b.ctx, s.ID, schedFailed)
			b.fail("Scheduled message failed: " + err.Error())
			return
		}
		_ = b.store.SetSchedPart(b.ctx, s.ID, i+1, "")
	}
	b.dropScheduled(s.ID)
}

func (b *Bridge) emitScheduled() {
	items, err := b.store.ListScheduled(b.ctx, "")
	if err != nil {
		b.log.Errorf("scheduled: %v", err)
		return
	}
	b.emit(map[string]any{"t": "scheduled", "items": items})
}

// scheduleCmd runs the UI's schedule, schedule_update, schedule_send and schedule_cancel
// commands. Cancel with `on` keeps the files: they went back into the draft.
func (b *Bridge) scheduleCmd(c command) {
	switch c.C {
	case "schedule", "schedule_update":
		if _, err := types.ParseJID(c.JID); err != nil || (strings.TrimSpace(c.Text) == "" && len(c.Files) == 0) {
			return
		}
		m := Scheduled{ID: c.ID, JID: c.JID, Text: strings.TrimSpace(c.Text), Reply: c.Reply, Mentions: c.Mentions, At: c.At}
		if c.C == "schedule" {
			raw := make([]byte, 8)
			_, _ = rand.Read(raw)
			m.ID = hex.EncodeToString(raw)
		} else if cur, err := b.store.GetScheduled(b.ctx, c.ID); err != nil || cur == nil || cur.State == schedSending || cur.part > 0 {
			b.fail("This message has already started sending.")
			return
		}
		files, err := b.keepFiles(m.ID, c.Files)
		if err != nil {
			if c.C == "schedule" {
				_ = os.RemoveAll(b.msgDir(m.ID))
			}
			b.fail(err.Error())
			return
		}
		m.Files = files
		if c.C == "schedule" {
			err = b.store.AddScheduled(b.ctx, m)
		} else if ok, uerr := b.store.UpdateScheduled(b.ctx, m); uerr != nil || !ok {
			err = errors.New("this message has already started sending")
		}
		if err != nil {
			b.fail("Couldn't save the schedule: " + err.Error())
			return
		}
	case "schedule_send":
		if ok, err := b.store.SendScheduledNow(b.ctx, c.ID, time.Now().Unix()); err != nil || !ok {
			b.fail("This message is being sent.")
			return
		}
	case "schedule_cancel":
		if ok, err := b.store.DeleteScheduled(b.ctx, c.ID, false); err != nil || !ok {
			b.fail("This message was already sent.")
			return
		}
		if !c.On {
			_ = os.RemoveAll(b.msgDir(c.ID))
		}
	}
	b.emitScheduled()
	b.wakeSchedule()
}
