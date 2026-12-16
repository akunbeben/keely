package main

// Scheduled messages: the bridge keeps them, and sends them at their time. What may happen to
// one is the core's to say (core/schedule.go); every change goes through changeScheduled.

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
	"slices"
	"strings"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/types"

	"keely/bridge/core"
)

func (s *Store) AddScheduled(ctx context.Context, m Scheduled) error {
	mentions, _ := json.Marshal(m.Mentions)
	files, _ := json.Marshal(m.Files)
	var forward, media []byte
	if m.Forward != nil {
		forward, _ = json.Marshal(m.Forward)
		media = m.Forward.Media
	}
	_, err := s.db.ExecContext(ctx, `INSERT INTO scheduled (id, chat, text, reply, mentions, files, at, state, part, msg_id, rev, forward, forward_media)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		m.ID, m.JID, m.Text, m.Reply, string(mentions), string(files), m.At, m.State, m.Part, m.MsgID, m.Rev, string(forward), media)
	return err
}

// SaveScheduled stores a message changed from version m.Rev, as the next one. ok is false when
// someone else changed or deleted it meanwhile, and nothing is stored.
func (s *Store) SaveScheduled(ctx context.Context, m Scheduled) (next Scheduled, ok bool, err error) {
	mentions, _ := json.Marshal(m.Mentions)
	files, _ := json.Marshal(m.Files)
	res, err := s.db.ExecContext(ctx, `UPDATE scheduled SET text = ?, reply = ?, mentions = ?, files = ?, at = ?, state = ?, part = ?, msg_id = ?, rev = rev + 1
		WHERE id = ? AND rev = ?`, m.Text, m.Reply, string(mentions), string(files), m.At, m.State, m.Part, m.MsgID, m.ID, m.Rev)
	if err != nil {
		return m, false, err
	}
	n, _ := res.RowsAffected()
	if n == 1 {
		m.Rev++
	}
	return m, n == 1, nil
}

// DeleteScheduled removes a message still at version m.Rev.
func (s *Store) DeleteScheduled(ctx context.Context, m Scheduled) (bool, error) {
	res, err := s.db.ExecContext(ctx, `DELETE FROM scheduled WHERE id = ? AND rev = ?`, m.ID, m.Rev)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	return n == 1, nil
}

const schedCols = `id, chat, text, reply, mentions, files, at, state, msg_id, part, rev, forward, forward_media`

func scanScheduled(row interface{ Scan(...any) error }) (Scheduled, error) {
	var m Scheduled
	var mentions, files, forward string
	var media []byte
	err := row.Scan(&m.ID, &m.JID, &m.Text, &m.Reply, &mentions, &files, &m.At, &m.State, &m.MsgID, &m.Part, &m.Rev, &forward, &media)
	_ = json.Unmarshal([]byte(mentions), &m.Mentions)
	_ = json.Unmarshal([]byte(files), &m.Files)
	if err == nil && forward != "" {
		m.Forward = &Msg{Media: media}
		err = json.Unmarshal([]byte(forward), m.Forward)
	}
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

// errSchedGone means no scheduled message has the id: it was sent or cancelled.
var errSchedGone = errors.New("this message was already sent or cancelled")

// changeScheduled stores what `decide` makes of a message. When someone changes the message
// first, it decides again from the new version.
func (b *Bridge) changeScheduled(id string, decide func(Scheduled) (Scheduled, error)) (Scheduled, error) {
	return b.settleScheduled(id, func(m Scheduled) (Scheduled, bool, error) {
		next, err := decide(m)
		if err != nil {
			return m, false, err
		}
		return b.store.SaveScheduled(b.ctx, next)
	})
}

// removeScheduled deletes a message unless `refuse` objects, and returns it as it was. Its files stay.
func (b *Bridge) removeScheduled(id string, refuse func(Scheduled) error) (Scheduled, error) {
	return b.settleScheduled(id, func(m Scheduled) (Scheduled, bool, error) {
		if err := refuse(m); err != nil {
			return m, false, err
		}
		ok, err := b.store.DeleteScheduled(b.ctx, m)
		return m, ok, err
	})
}

func (b *Bridge) settleScheduled(id string, try func(Scheduled) (Scheduled, bool, error)) (Scheduled, error) {
	for {
		m, err := b.store.GetScheduled(b.ctx, id)
		if err != nil {
			return Scheduled{}, err
		}
		if m == nil {
			return Scheduled{}, errSchedGone
		}
		if next, ok, err := try(*m); ok || err != nil {
			return next, err
		}
	}
}

// msgDir is where a scheduled message keeps its files.
func (b *Bridge) msgDir(id string) string { return filepath.Join(b.schedDir, id) }

// keepFiles copies the files a scheduled message sends into its folder, so moving or deleting
// the originals before it goes changes nothing. Files already there stay.
func (b *Bridge) keepFiles(id string, paths []string) ([]string, error) {
	dir := b.msgDir(id)
	out := make([]string, 0, len(paths))
	stamp := time.Now().UnixNano()
	for i, p := range paths {
		if rel, err := filepath.Rel(dir, p); err == nil && !strings.HasPrefix(rel, "..") {
			out = append(out, p)
			continue
		}
		if err := checkUpload(p); err != nil {
			return nil, fmt.Errorf("%s: %w", filepath.Base(p), err)
		}
		dst := filepath.Join(dir, fmt.Sprintf("%d-%d", stamp, i), filepath.Base(p))
		if err := copyFile(p, dst); err != nil {
			return nil, fmt.Errorf("Couldn't save %s.", filepath.Base(p))
		}
		out = append(out, dst)
	}
	return out, nil
}

// pruneFiles removes what a message's folder holds besides its files, once those are stored.
func (b *Bridge) pruneFiles(m Scheduled) {
	dir := b.msgDir(m.ID)
	entries, _ := os.ReadDir(dir)
	for _, e := range entries {
		sub := filepath.Join(dir, e.Name())
		if !slices.ContainsFunc(m.Files, func(f string) bool { return filepath.Dir(f) == sub }) {
			_ = os.RemoveAll(sub)
		}
	}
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

// recoverScheduled settles messages a previous run left sending.
func (b *Bridge) recoverScheduled() {
	items, err := b.store.ListScheduled(b.ctx, core.SchedSending)
	if err != nil {
		b.log.Errorf("scheduled: %v", err)
		return
	}
	for _, m := range items {
		took := false
		if m.MsgID != "" {
			got, err := b.store.Get(b.ctx, m.JID, m.MsgID)
			took = err == nil && got != nil && got.Status >= core.StatusSent
		}
		b.finishScheduled(m.Recover(took))
	}
}

// finishScheduled stores a message that stopped sending, or drops it with its files when all of
// it went.
func (b *Bridge) finishScheduled(m Scheduled) {
	var err error
	if m.Done() {
		var ok bool
		if ok, err = b.store.DeleteScheduled(b.ctx, m); ok {
			_ = os.RemoveAll(b.msgDir(m.ID))
		}
	} else {
		_, _, err = b.store.SaveScheduled(b.ctx, m)
	}
	if err != nil {
		b.log.Errorf("scheduled %s: %v", m.ID, err)
	}
}

func (b *Bridge) wakeSchedule() {
	select {
	case b.schedWake <- struct{}{}:
	default:
	}
}

// scheduleLoop sends due messages while connected. It runs once per bridge, so only it claims
// and sends messages, one at a time, in order.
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
	items, err := b.store.ListScheduled(b.ctx, core.SchedWaiting)
	if err != nil {
		b.log.Errorf("scheduled: %v", err)
		return
	}
	changed := false
	for _, m := range items {
		cli := b.client()
		next, acts := m.Tick(now, cli != nil && cli.IsLoggedIn())
		if !acts {
			continue
		}
		// Only one caller claims a version, so a message is never sent twice on its own, and one
		// edited since the list was read goes as it is now, on the next run.
		next, ok, err := b.store.SaveScheduled(b.ctx, next)
		if err != nil {
			b.log.Errorf("scheduled: %v", err)
			continue
		}
		if !ok {
			b.wakeSchedule()
			continue
		}
		changed = true
		if next.State == core.SchedSending {
			b.emitScheduled()
			b.sendScheduled(cli, next)
		}
	}
	if changed {
		b.emitScheduled()
	}
}

// sendScheduled sends a claimed message's remaining parts in order, recording each before it
// goes and after WhatsApp takes it. When a record can't be stored it stops: at the next start,
// recovery looks at what WhatsApp took.
func (b *Bridge) sendScheduled(cli *whatsmeow.Client, m Scheduled) {
	jid, err := types.ParseJID(m.JID)
	if err != nil {
		b.finishScheduled(m.Failed())
		return
	}
	save := func(next Scheduled) bool {
		saved, ok, err := b.store.SaveScheduled(b.ctx, next)
		if !ok {
			b.log.Errorf("scheduled %s not recorded: %v", m.ID, err)
			return false
		}
		m = saved
		return true
	}
	for !m.Done() {
		id := cli.GenerateMessageID()
		if !save(m.Sending(id)) {
			return
		}
		switch p := m.Next(); {
		case p.Forward != nil:
			err = b.forwardAs(cli, jid, *p.Forward, id)
		case p.File != "":
			err = b.sendFileAs(cli, jid, p.File, p.Text, p.Reply, p.Tags, id)
		default:
			err = b.sendTextAs(cli, jid, p.Text, p.Reply, p.Tags, id)
		}
		if err != nil {
			b.finishScheduled(m.Failed())
			b.fail("Scheduled message failed: " + err.Error())
			return
		}
		if !save(m.Sent()) {
			return
		}
	}
	b.finishScheduled(m)
}

func (b *Bridge) emitScheduled() {
	items, err := b.store.ListScheduled(b.ctx, "")
	if err != nil {
		b.log.Errorf("scheduled: %v", err)
		return
	}
	b.emit(map[string]any{"t": "scheduled", "items": items})
}

// addScheduled queues a message, with copies of its files.
func (b *Bridge) addScheduled(m Scheduled) (Scheduled, error) {
	m, err := core.NewScheduled(m)
	if err != nil {
		return m, err
	}
	raw := make([]byte, 8)
	_, _ = rand.Read(raw)
	m.ID = hex.EncodeToString(raw)
	if len(m.Files) > 0 {
		m.Files, err = b.keepFiles(m.ID, m.Files)
	}
	if err == nil {
		err = b.store.AddScheduled(b.ctx, m)
	}
	if err != nil {
		_ = os.RemoveAll(b.msgDir(m.ID))
		return m, err
	}
	b.scheduleChanged()
	return m, nil
}

// scheduleChanged shows the list as it is now and lets due messages go.
func (b *Bridge) scheduleChanged() {
	b.emitScheduled()
	b.wakeSchedule()
}

// scheduleCmd runs the UI's schedule, schedule_forward, schedule_update, schedule_send and schedule_cancel
// commands. Cancel with `on` keeps the files: they went back into the draft.
func (b *Bridge) scheduleCmd(c command) {
	to := Scheduled{JID: c.JID, Text: c.Text, Reply: c.Reply, Mentions: c.Mentions, Files: c.Files, At: c.At}
	var err error
	switch c.C {
	case "schedule":
		_, err = b.addScheduled(to)
	case "schedule_forward":
		to = Scheduled{JID: c.JID, At: c.At}
		if to.Forward, err = b.forwardable(c.From, c.ID); err == nil {
			if to.Text, to.Mentions, _, err = b.tagText(c.JID, c.Text); err == nil {
				_, err = b.addScheduled(to)
			}
		}
	case "schedule_update":
		// A forward's text comes from a field that knows no members.
		if m, gerr := b.store.GetScheduled(b.ctx, c.ID); gerr == nil && m != nil && m.Forward != nil {
			if to.Text, to.Mentions, _, err = b.tagText(c.JID, c.Text); err != nil {
				break
			}
		}
		kept := false
		_, err = b.changeScheduled(c.ID, func(m Scheduled) (Scheduled, error) {
			next, err := m.Rewrite(to)
			if err == nil && !kept {
				if to.Files, err = b.keepFiles(c.ID, to.Files); err == nil {
					next.Files, kept = to.Files, true
				}
			}
			return next, err
		})
		// Saved or not, keep only the files of the message as it is stored.
		if m, gerr := b.store.GetScheduled(b.ctx, c.ID); gerr == nil && m != nil {
			b.pruneFiles(*m)
		}
	case "schedule_send":
		_, err = b.changeScheduled(c.ID, func(m Scheduled) (Scheduled, error) { return m.SendNow(time.Now()) })
	case "schedule_cancel":
		if _, err = b.removeScheduled(c.ID, Scheduled.Discard); err == nil && !c.On {
			_ = os.RemoveAll(b.msgDir(c.ID))
		}
	}
	switch {
	case errors.Is(err, core.ErrSending):
		b.fail("This message is being sent.")
	case errors.Is(err, core.ErrPartSent):
		b.fail("Part of this message was already sent.")
	case errors.Is(err, errSchedGone):
		b.fail("This message was already sent.")
	case err != nil:
		b.fail(err.Error())
	default:
		b.scheduleChanged()
	}
}
