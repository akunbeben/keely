package main

import (
	"context"
	"database/sql"
	"errors"
	"slices"
	"strings"

	"keely/bridge/core"
)

// The core's values, which the bridge stores and shows as they are.
type (
	Msg       = core.Msg
	Chat      = core.Chat
	Scheduled = core.Scheduled
	member    = core.Member
)

// Store keeps 1:1 chats and their messages. WhatsApp itself keeps no history for a linked device.
type Store struct{ db *sql.DB }

const schema = `
CREATE TABLE IF NOT EXISTS chats (
	jid TEXT PRIMARY KEY,
	name TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS messages (
	chat TEXT NOT NULL,
	id TEXT NOT NULL,
	from_me INTEGER NOT NULL,
	ts INTEGER NOT NULL,
	text TEXT NOT NULL,
	status INTEGER NOT NULL,
	PRIMARY KEY (chat, id)
);
CREATE INDEX IF NOT EXISTS messages_chat_ts ON messages (chat, ts);
`

// Columns added after the first release; adding one twice fails harmlessly.
var migrations = []string{
	`ALTER TABLE messages ADD COLUMN kind TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN media BLOB`,
	`ALTER TABLE messages ADD COLUMN w INTEGER NOT NULL DEFAULT 0`,
	`ALTER TABLE messages ADD COLUMN h INTEGER NOT NULL DEFAULT 0`,
	`ALTER TABLE messages ADD COLUMN file TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN thumb TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN edited INTEGER NOT NULL DEFAULT 0`,
	`ALTER TABLE messages ADD COLUMN quote_id TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN quote_text TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN quote_from_me INTEGER NOT NULL DEFAULT 0`,
	`ALTER TABLE messages ADD COLUMN forwarded INTEGER NOT NULL DEFAULT 0`,
	`ALTER TABLE chats ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0`,
	`ALTER TABLE chats ADD COLUMN archived INTEGER NOT NULL DEFAULT 0`,
	`ALTER TABLE chats ADD COLUMN marked_unread INTEGER NOT NULL DEFAULT 0`,
	`CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL)`,
	`ALTER TABLE messages ADD COLUMN sender TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN sender_name TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN quote_name TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN mentions TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE chats ADD COLUMN avatar TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE chats ADD COLUMN avatar_id TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE chats ADD COLUMN avatar_at INTEGER NOT NULL DEFAULT 0`,
	`ALTER TABLE messages ADD COLUMN caption TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN size INTEGER NOT NULL DEFAULT 0`,
	`CREATE INDEX IF NOT EXISTS messages_unread ON messages (chat) WHERE from_me = 0 AND status = 0`,
	`CREATE TABLE IF NOT EXISTS scheduled (
		id TEXT PRIMARY KEY,
		chat TEXT NOT NULL,
		text TEXT NOT NULL,
		reply TEXT NOT NULL DEFAULT '',
		mentions TEXT NOT NULL DEFAULT '',
		at INTEGER NOT NULL,
		state TEXT NOT NULL,
		msg_id TEXT NOT NULL DEFAULT ''
	)`,
	`ALTER TABLE scheduled ADD COLUMN files TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE scheduled ADD COLUMN part INTEGER NOT NULL DEFAULT 0`,
	`ALTER TABLE messages ADD COLUMN mention_jids TEXT NOT NULL DEFAULT ''`,
	// Counts a scheduled message's edits, so an agent never changes a version it hasn't seen.
	`ALTER TABLE scheduled ADD COLUMN rev INTEGER NOT NULL DEFAULT 0`,
	// A message to forward, as it was when scheduled. Never changes.
	`ALTER TABLE scheduled ADD COLUMN forward TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE scheduled ADD COLUMN forward_media BLOB`,
	// When an agent started the chat: it shows in the list before its first message.
	`ALTER TABLE chats ADD COLUMN started INTEGER NOT NULL DEFAULT 0`,
	// What an imported archive knew about people: the phone number behind a LID, and names.
	`CREATE TABLE IF NOT EXISTS imported_lids (lid TEXT PRIMARY KEY, phone TEXT NOT NULL)`,
	`CREATE TABLE IF NOT EXISTS imported_names (phone TEXT PRIMARY KEY, name TEXT NOT NULL)`,
	// The emoji people put under a message. Its columns are named apart from a message's, so a
	// message query can read them without an alias. who is "me" for the user.
	`CREATE TABLE IF NOT EXISTS reactions (
		rchat TEXT NOT NULL,
		rmsg TEXT NOT NULL,
		who TEXT NOT NULL,
		emoji TEXT NOT NULL,
		rts INTEGER NOT NULL DEFAULT 0,
		PRIMARY KEY (rchat, rmsg, who)
	)`,
	// The pictures of people who write in groups, apart from the chats they may have.
	`ALTER TABLE messages ADD COLUMN link TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN link_title TEXT NOT NULL DEFAULT ''`,
	`ALTER TABLE messages ADD COLUMN link_text TEXT NOT NULL DEFAULT ''`,
	`CREATE TABLE IF NOT EXISTS faces (
		jid TEXT PRIMARY KEY,
		file TEXT NOT NULL DEFAULT '',
		pic_id TEXT NOT NULL DEFAULT '',
		at INTEGER NOT NULL DEFAULT 0
	)`,
}

func openStore(ctx context.Context, db *sql.DB) (*Store, error) {
	if _, err := db.ExecContext(ctx, schema); err != nil {
		return nil, err
	}
	for _, m := range migrations {
		if _, err := db.ExecContext(ctx, m); err != nil && !strings.Contains(err.Error(), "duplicate column") {
			return nil, err
		}
	}
	st := &Store{db}
	if err := st.englishLabels(ctx); err != nil {
		return nil, err
	}
	if err := st.audioKind(ctx); err != nil {
		return nil, err
	}
	if err := st.audioLengths(ctx); err != nil {
		return nil, err
	}
	if err := st.quoteColons(ctx); err != nil {
		return nil, err
	}
	if err := st.arrivalOrder(ctx); err != nil {
		return nil, err
	}
	return st, nil
}

// audioKind marks, once, the voice messages older versions stored as plain text.
func (s *Store) audioKind(ctx context.Context) error {
	if s.Meta(ctx, "audio_kind") != "" {
		return nil
	}
	if _, err := s.db.ExecContext(ctx, `UPDATE messages SET kind = ? WHERE kind = '' AND text = '[Voice message]'`, core.KindAudio); err != nil {
		return err
	}
	return s.SetMeta(ctx, "audio_kind", "1")
}

// arrivalOrder records each message as it is stored, in arrivals, so agents can read what arrived
// since they last looked, whatever its timestamp. A trigger records every insert, from any path.
// AUTOINCREMENT never hands out a number twice, even after deletes. Messages stored before this
// existed are recorded once, in stored order.
func (s *Store) arrivalOrder(ctx context.Context) error {
	if s.Meta(ctx, "arrivals") != "" {
		return nil
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, q := range []string{
		`CREATE TABLE IF NOT EXISTS arrivals (seq INTEGER PRIMARY KEY AUTOINCREMENT, msg_chat TEXT NOT NULL, msg_id TEXT NOT NULL)`,
		`INSERT INTO arrivals (msg_chat, msg_id) SELECT chat, id FROM messages ORDER BY rowid`,
		`CREATE TRIGGER IF NOT EXISTS messages_arrival AFTER INSERT ON messages BEGIN
			INSERT INTO arrivals (msg_chat, msg_id) VALUES (NEW.chat, NEW.id);
		END`,
		`INSERT INTO meta (k, v) VALUES ('arrivals', '1')`,
	} {
		if _, err := tx.ExecContext(ctx, q); err != nil {
			return err
		}
	}
	return tx.Commit()
}

var errCursorAhead = errors.New("after_cursor is ahead of this Keely's messages, so its data was reset. Call read_new without after_cursor to start again")

// Arrived returns messages stored after arrival number `after`, oldest first, up to `limit`, with
// their chats, and the arrival number to continue from. Only messages from others unless fromMe;
// only the given chats, if any. All of it comes from one snapshot, so a message stored meanwhile
// is left for the next call, never skipped. With after < 0 it returns no messages, only the
// newest arrival number.
func (s *Store) Arrived(ctx context.Context, after int64, chats []string, fromMe bool, limit int) (out []found, next int64, more bool, err error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return nil, 0, false, err
	}
	defer tx.Rollback()
	var top int64
	if err := tx.QueryRowContext(ctx, `SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'arrivals'), 0)`).Scan(&top); err != nil {
		return nil, 0, false, err
	}
	if after < 0 {
		return nil, top, false, nil
	}
	if after > top {
		return nil, 0, false, errCursorAhead
	}
	// A message deleted since it arrived drops out of the join.
	q := `SELECT seq, chat, ` + msgCols + ` FROM arrivals JOIN messages ON chat = msg_chat AND id = msg_id
		WHERE seq > ? AND seq <= ?`
	args := []any{after, top}
	if !fromMe {
		q += ` AND from_me = 0`
	}
	if len(chats) > 0 {
		q += ` AND msg_chat IN (?` + strings.Repeat(`, ?`, len(chats)-1) + `)`
		for _, c := range chats {
			args = append(args, c)
		}
	}
	rows, err := tx.QueryContext(ctx, q+` ORDER BY seq LIMIT ?`, append(args, limit+1)...)
	if err != nil {
		return nil, 0, false, err
	}
	defer rows.Close()
	var seqs []int64
	for rows.Next() {
		var f found
		var seq int64
		f.Msg, err = scanMsg(rowScan(func(dest ...any) error { return rows.Scan(append([]any{&seq, &f.chat}, dest...)...) }))
		if err != nil {
			return nil, 0, false, err
		}
		out, seqs = append(out, f), append(seqs, seq)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, false, err
	}
	if len(out) > limit {
		return out[:limit], seqs[limit-1], true, nil
	}
	return out, top, false, nil
}

// englishLabels rewords, once, the labels older versions stored in Indonesian: calls, voice
// messages, locations, contacts and quotes of media.
func (s *Store) englishLabels(ctx context.Context) error {
	if s.Meta(ctx, "labels") == "en" {
		return nil
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, q := range []string{
		`UPDATE messages SET
			text = CASE text
				WHEN 'Panggilan suara' THEN 'Voice call' WHEN 'Panggilan video' THEN 'Video call'
				WHEN 'Panggilan suara tak terjawab' THEN 'Missed voice call' WHEN 'Panggilan video tak terjawab' THEN 'Missed video call'
				WHEN 'Panggilan suara ditolak' THEN 'Declined voice call' WHEN 'Panggilan video ditolak' THEN 'Declined video call'
				ELSE text END,
			caption = CASE caption
				WHEN 'Tidak dijawab' THEN 'No answer' WHEN 'Ditolak' THEN 'Declined' WHEN 'Gagal' THEN 'Failed'
				WHEN 'Dijawab di perangkat lain' THEN 'Answered on another device'
				ELSE caption END
			WHERE kind = 'call'`,
		`UPDATE messages SET text = CASE text WHEN '[Pesan suara]' THEN '[Voice message]' WHEN '[Lokasi]' THEN '[Location]' ELSE text END
			WHERE text IN ('[Pesan suara]', '[Lokasi]')`,
		`UPDATE messages SET text = '[Contact]' || substr(text, 9) WHERE text LIKE '[Kontak]%'`,
		`UPDATE messages SET text = 'Document' WHERE kind = 'document' AND text = 'Dokumen'`,
		`UPDATE messages SET quote_text = CASE
				WHEN quote_text = 'Foto' THEN 'Photo' WHEN quote_text = 'Stiker' THEN 'Sticker'
				WHEN quote_text = 'Pesan suara' THEN 'Voice message' WHEN quote_text = 'Dokumen' THEN 'Document'
				WHEN quote_text LIKE 'Foto · %' THEN 'Photo' || substr(quote_text, 5)
				WHEN quote_text LIKE 'Dokumen · %' THEN 'Document' || substr(quote_text, 8)
				ELSE quote_text END
			WHERE quote_text IN ('Foto', 'Stiker', 'Pesan suara', 'Dokumen') OR quote_text LIKE 'Foto · %' OR quote_text LIKE 'Dokumen · %'`,
		`INSERT INTO meta (k, v) VALUES ('labels', 'en') ON CONFLICT (k) DO UPDATE SET v = excluded.v`,
	} {
		if _, err := tx.ExecContext(ctx, q); err != nil {
			return err
		}
	}
	return tx.Commit()
}

const msgCols = `id, from_me, ts, text, status, kind, w, h, file, thumb, edited, quote_id, quote_text, quote_from_me, forwarded,
	quote_name, sender, sender_name, mentions, caption, size, mention_jids, link, link_title, link_text,
	COALESCE((SELECT group_concat(emoji || char(31) || who, char(30)) FROM (SELECT emoji, who FROM reactions WHERE rchat = chat AND rmsg = id ORDER BY rts)), '')`

func scanMsg(row interface{ Scan(...any) error }) (Msg, error) {
	var m Msg
	var mentions, mentionJIDs, reacted string
	err := row.Scan(&m.ID, &m.FromMe, &m.TS, &m.Text, &m.Status, &m.Kind, &m.W, &m.H, &m.File, &m.Thumb, &m.Edited,
		&m.QuoteID, &m.QuoteText, &m.QuoteFromMe, &m.Forwarded, &m.QuoteName, &m.Sender, &m.SenderName, &mentions, &m.Caption, &m.Size, &mentionJIDs,
		&m.Link, &m.LinkTitle, &m.LinkText, &reacted)
	m.Reactions = core.Tally(core.ParseReacted(reacted))
	if mentions != "" {
		m.Mentions = strings.Split(mentions, "\n")
	}
	if mentionJIDs != "" {
		m.MentionJIDs = strings.Split(mentionJIDs, "\n")
	}
	return m, err
}

// Insert adds a message once; a repeated ID (history sync replays) changes nothing.
func (s *Store) Insert(ctx context.Context, chat string, m Msg) (bool, error) {
	res, err := s.db.ExecContext(ctx,
		`INSERT OR IGNORE INTO messages (chat, id, from_me, ts, text, status, kind, media, w, h, thumb, file,
			quote_id, quote_text, quote_from_me, forwarded, quote_name, sender, sender_name, mentions, caption, size, mention_jids,
			link, link_title, link_text)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		chat, m.ID, m.FromMe, m.TS, m.Text, m.Status, m.Kind, m.Media, m.W, m.H, m.Thumb, m.File,
		m.QuoteID, m.QuoteText, m.QuoteFromMe, m.Forwarded, m.QuoteName, m.Sender, m.SenderName, strings.Join(m.Mentions, "\n"), m.Caption, m.Size,
		strings.Join(m.MentionJIDs, "\n"), m.Link, m.LinkTitle, m.LinkText)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	if n == 0 {
		return false, nil
	}
	_, err = s.db.ExecContext(ctx, `INSERT OR IGNORE INTO chats (jid) VALUES (?)`, chat)
	return true, err
}

func (s *Store) SetName(ctx context.Context, chat, name string) error {
	if name == "" {
		return nil
	}
	_, err := s.db.ExecContext(ctx, `UPDATE chats SET name = ? WHERE jid = ?`, name, chat)
	return err
}

// Edit rewrites a message's text after an edit.
func (s *Store) Edit(ctx context.Context, chat, id, text string) (*Msg, error) {
	if _, err := s.db.ExecContext(ctx, `UPDATE messages SET text = ?, edited = 1 WHERE chat = ? AND id = ?`, text, chat, id); err != nil {
		return nil, err
	}
	return s.Get(ctx, chat, id)
}

// EditTagged is Edit for the user's own message, which also replaces who it tags.
func (s *Store) EditTagged(ctx context.Context, chat, id, text string, names, jids []string) (*Msg, error) {
	if _, err := s.db.ExecContext(ctx, `UPDATE messages SET text = ?, edited = 1, mentions = ?, mention_jids = ? WHERE chat = ? AND id = ?`,
		text, strings.Join(names, "\n"), strings.Join(jids, "\n"), chat, id); err != nil {
		return nil, err
	}
	return s.Get(ctx, chat, id)
}

// Revoke empties a message deleted for everyone.
func (s *Store) Revoke(ctx context.Context, chat, id string) (*Msg, error) {
	if _, err := s.db.ExecContext(ctx, `UPDATE messages SET text = '', kind = ?, media = NULL, file = '', thumb = ''
		WHERE chat = ? AND id = ?`, core.KindRevoked, chat, id); err != nil {
		return nil, err
	}
	return s.Get(ctx, chat, id)
}

// SetMedia stores a sent message's media proto once its upload is done, for forwarding and replies.
func (s *Store) SetMedia(ctx context.Context, chat, id string, media []byte) error {
	_, err := s.db.ExecContext(ctx, `UPDATE messages SET media = ? WHERE chat = ? AND id = ?`, media, chat, id)
	return err
}

// SetLink gives a message the link preview it was sent with, and its picture.
func (s *Store) SetLink(ctx context.Context, chat string, m Msg) (*Msg, error) {
	if _, err := s.db.ExecContext(ctx, `UPDATE messages SET link = ?, link_title = ?, link_text = ?, thumb = ? WHERE chat = ? AND id = ?`,
		m.Link, m.LinkTitle, m.LinkText, m.Thumb, chat, m.ID); err != nil {
		return nil, err
	}
	return s.Get(ctx, chat, m.ID)
}

func (s *Store) SetFile(ctx context.Context, chat, id, file string) (*Msg, error) {
	if _, err := s.db.ExecContext(ctx, `UPDATE messages SET file = ? WHERE chat = ? AND id = ?`, file, chat, id); err != nil {
		return nil, err
	}
	return s.Get(ctx, chat, id)
}

// GetWithMedia is Get with the media's details too.
func (s *Store) GetWithMedia(ctx context.Context, chat, id string) (*Msg, error) {
	m, err := s.Get(ctx, chat, id)
	if err == nil && m != nil {
		_, m.Media, err = s.Media(ctx, chat, id)
	}
	return m, err
}

// SetIncomingStatus marks messages from others as read or unread.
func (s *Store) SetIncomingStatus(ctx context.Context, chat string, ids []string, status int) error {
	for _, id := range ids {
		if _, err := s.db.ExecContext(ctx, `UPDATE messages SET status = ? WHERE chat = ? AND id = ? AND from_me = 0`, status, chat, id); err != nil {
			return err
		}
	}
	return nil
}

// Media returns a media message's kind, serialized proto and mimetype-free details.
func (s *Store) Media(ctx context.Context, chat, id string) (kind string, media []byte, err error) {
	err = s.db.QueryRowContext(ctx, `SELECT kind, media FROM messages WHERE chat = ? AND id = ?`, chat, id).Scan(&kind, &media)
	return
}

// SetStatus raises an outgoing message's status. Receipts can arrive out of order, so it never lowers it.
func (s *Store) SetStatus(ctx context.Context, chat, id string, status int) (*Msg, error) {
	q := `UPDATE messages SET status = MAX(status, ?) WHERE chat = ? AND id = ? AND status >= 0`
	if status == core.StatusFailed {
		q = `UPDATE messages SET status = ? WHERE chat = ? AND id = ?`
	}
	if _, err := s.db.ExecContext(ctx, q, status, chat, id); err != nil {
		return nil, err
	}
	return s.Get(ctx, chat, id)
}

func (s *Store) Get(ctx context.Context, chat, id string) (*Msg, error) {
	m, err := scanMsg(s.db.QueryRowContext(ctx, `SELECT `+msgCols+` FROM messages WHERE chat = ? AND id = ?`, chat, id))
	if err == sql.ErrNoRows {
		return nil, nil
	}
	return &m, err
}

// Recent returns the newest `limit` messages of a chat, oldest first.
func (s *Store) Recent(ctx context.Context, chat string, limit int) ([]Msg, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+msgCols+` FROM
		(SELECT rowid AS r, * FROM messages WHERE chat = ? ORDER BY ts DESC, rowid DESC LIMIT ?) ORDER BY ts, r`, chat, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Msg{}
	for rows.Next() {
		m, err := scanMsg(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, m)
	}
	return out, rows.Err()
}

// msgKey is a place in a chat's order, which is (ts, rowid).
type msgKey struct{ ts, rowid int64 }

// Page returns up to `limit` messages of a chat between after and before (both exclusive, nil for
// no bound), oldest first. With after set it takes the oldest ones past it, else the newest. more
// says whether messages remain past the page in that direction.
func (s *Store) Page(ctx context.Context, chat string, after, before *msgKey, limit int) (msgs []Msg, more bool, err error) {
	q := `SELECT rowid, ` + msgCols + ` FROM messages WHERE chat = ?`
	args := []any{chat}
	if after != nil {
		q += ` AND (ts, rowid) > (?, ?)`
		args = append(args, after.ts, after.rowid)
	}
	if before != nil {
		q += ` AND (ts, rowid) < (?, ?)`
		args = append(args, before.ts, before.rowid)
	}
	if after != nil {
		q += ` ORDER BY ts, rowid LIMIT ?`
	} else {
		q += ` ORDER BY ts DESC, rowid DESC LIMIT ?`
	}
	rows, err := s.db.QueryContext(ctx, q, append(args, limit+1)...)
	if err != nil {
		return nil, false, err
	}
	defer rows.Close()
	msgs = []Msg{}
	for rows.Next() {
		var rowid int64
		m, err := scanMsg(rowScan(func(dest ...any) error { return rows.Scan(append([]any{&rowid}, dest...)...) }))
		if err != nil {
			return nil, false, err
		}
		msgs = append(msgs, m)
	}
	if err := rows.Err(); err != nil {
		return nil, false, err
	}
	if more = len(msgs) > limit; more {
		msgs = msgs[:limit]
	}
	if after == nil {
		slices.Reverse(msgs)
	}
	return msgs, more, nil
}

type rowScan func(dest ...any) error

func (f rowScan) Scan(dest ...any) error { return f(dest...) }

// Key finds a message's place in its chat. ok is false for an unknown id.
func (s *Store) Key(ctx context.Context, chat, id string) (k msgKey, ok bool, err error) {
	err = s.db.QueryRowContext(ctx, `SELECT ts, rowid FROM messages WHERE chat = ? AND id = ?`, chat, id).Scan(&k.ts, &k.rowid)
	if err == sql.ErrNoRows {
		return k, false, nil
	}
	return k, err == nil, err
}

// Unread lists the incoming messages not yet read in a chat, by sender ("" in a 1:1 chat).
func (s *Store) Unread(ctx context.Context, chat string) (map[string][]string, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, sender FROM messages WHERE chat = ? AND from_me = 0 AND status = ?`, chat, core.StatusUnread)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string][]string{}
	for rows.Next() {
		var id, sender string
		if err := rows.Scan(&id, &sender); err != nil {
			return nil, err
		}
		out[sender] = append(out[sender], id)
	}
	return out, rows.Err()
}

// SetChatName stores a chat's name, creating the chat row so the name is ready for its first message.
func (s *Store) SetChatName(ctx context.Context, chat, name string) error {
	if name == "" {
		return nil
	}
	_, err := s.db.ExecContext(ctx, `INSERT INTO chats (jid, name) VALUES (?, ?) ON CONFLICT (jid) DO UPDATE SET name = excluded.name`, chat, name)
	return err
}

func (s *Store) MarkRead(ctx context.Context, chat string) error {
	_, err := s.db.ExecContext(ctx, `UPDATE messages SET status = ? WHERE chat = ? AND from_me = 0 AND status = ?`, core.StatusRead, chat, core.StatusUnread)
	if err == nil {
		_, err = s.db.ExecContext(ctx, `UPDATE chats SET marked_unread = 0 WHERE jid = ?`, chat)
	}
	return err
}

// StartChat lists a chat that has no messages yet.
func (s *Store) StartChat(ctx context.Context, chat string, at int64) error {
	_, err := s.db.ExecContext(ctx, `INSERT INTO chats (jid, started) VALUES (?, ?) ON CONFLICT (jid) DO UPDATE SET started = excluded.started`, chat, at)
	return err
}

// SetFlag sets a chat's pinned (as the pin time, 0 for none), archived or marked_unread column.
func (s *Store) SetFlag(ctx context.Context, chat, col string, v int64) error {
	switch col {
	case "pinned", "archived", "marked_unread":
	default:
		panic("unknown chat flag " + col)
	}
	_, err := s.db.ExecContext(ctx, `UPDATE chats SET `+col+` = ? WHERE jid = ?`, v, chat)
	return err
}

// DeleteUpTo deletes a chat's messages sent at or before `ts` (all of them when ts is 0) and
// returns the media files they held.
func (s *Store) DeleteUpTo(ctx context.Context, chat string, ts int64) ([]string, error) {
	if ts <= 0 {
		ts = 1 << 62
	}
	files, err := s.files(ctx, `chat = ? AND ts <= ?`, chat, ts)
	if err != nil {
		return nil, err
	}
	if _, err = s.db.ExecContext(ctx, `DELETE FROM messages WHERE chat = ? AND ts <= ?`, chat, ts); err == nil {
		_, err = s.db.ExecContext(ctx, `UPDATE chats SET started = 0 WHERE jid = ?`, chat)
	}
	return files, err
}

// DeleteMsg deletes one message and returns its media files.
func (s *Store) DeleteMsg(ctx context.Context, chat, id string) ([]string, error) {
	files, err := s.files(ctx, `chat = ? AND id = ?`, chat, id)
	if err != nil {
		return nil, err
	}
	_, err = s.db.ExecContext(ctx, `DELETE FROM messages WHERE chat = ? AND id = ?`, chat, id)
	return files, err
}

func (s *Store) files(ctx context.Context, where string, args ...any) ([]string, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT file, thumb FROM messages WHERE `+where, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var f, t string
		if err := rows.Scan(&f, &t); err != nil {
			return nil, err
		}
		for _, p := range []string{f, t} {
			if p != "" {
				out = append(out, p)
			}
		}
	}
	return out, rows.Err()
}

// Last returns a chat's newest message, for app state patches that name it.
func (s *Store) Last(ctx context.Context, chat string) (*Msg, error) {
	m, err := scanMsg(s.db.QueryRowContext(ctx, `SELECT `+msgCols+` FROM messages WHERE chat = ? ORDER BY ts DESC, rowid DESC LIMIT 1`, chat))
	if err == sql.ErrNoRows {
		return nil, nil
	}
	return &m, err
}

// SetAvatar records a chat's picture check: the file and picture ID ("" for none).
func (s *Store) SetAvatar(ctx context.Context, chat, file, id string, at int64) error {
	_, err := s.db.ExecContext(ctx, `UPDATE chats SET avatar = ?, avatar_id = ?, avatar_at = ? WHERE jid = ?`, file, id, at, chat)
	return err
}

// Avatar returns a chat's picture file and ID.
func (s *Store) Avatar(ctx context.Context, chat string) (file, id string) {
	_ = s.db.QueryRowContext(ctx, `SELECT avatar, avatar_id FROM chats WHERE jid = ?`, chat).Scan(&file, &id)
	return
}

// Face returns a person's picture file, its ID and when it was last checked.
func (s *Store) Face(ctx context.Context, jid string) (file, id string, at int64) {
	_ = s.db.QueryRowContext(ctx, `SELECT file, pic_id, at FROM faces WHERE jid = ?`, jid).Scan(&file, &id, &at)
	return
}

// SetFace records a person's picture check: the file and picture ID ("" for none).
func (s *Store) SetFace(ctx context.Context, jid, file, id string, at int64) error {
	_, err := s.db.ExecContext(ctx, `INSERT INTO faces (jid, file, pic_id, at) VALUES (?, ?, ?, ?)
		ON CONFLICT (jid) DO UPDATE SET file = excluded.file, pic_id = excluded.pic_id, at = excluded.at`, jid, file, id, at)
	return err
}

func (s *Store) Meta(ctx context.Context, k string) string {
	var v string
	_ = s.db.QueryRowContext(ctx, `SELECT v FROM meta WHERE k = ?`, k).Scan(&v)
	return v
}

func (s *Store) SetMeta(ctx context.Context, k, v string) error {
	_, err := s.db.ExecContext(ctx, `INSERT INTO meta (k, v) VALUES (?, ?) ON CONFLICT (k) DO UPDATE SET v = excluded.v`, k, v)
	return err
}

// Chats lists chats with messages, newest first, each with its last message.
func (s *Store) Chats(ctx context.Context) ([]Chat, error) {
	// Each chat's last message comes from the (chat, ts) index and its unread count from the
	// partial unread index, so the list costs about one index probe per chat, not a scan of
	// every message. The literal status 0 lets SQLite match the partial index.
	rows, err := s.db.QueryContext(ctx, `
		SELECT c.jid, c.name, COALESCE(l.ts, c.started), COALESCE(l.text, ''), COALESCE(l.kind, ''),
			COALESCE(l.from_me, 0), COALESCE(l.status, 0), COALESCE(l.sender_name, ''),
			(SELECT COUNT(*) FROM messages u WHERE u.chat = c.jid AND u.from_me = 0 AND u.status = 0),
			c.pinned > 0, c.archived > 0, c.marked_unread > 0, c.avatar, c.avatar_id, c.avatar_at
		FROM chats c
		LEFT JOIN messages l ON l.rowid = (SELECT rowid FROM messages WHERE chat = c.jid ORDER BY ts DESC, rowid DESC LIMIT 1)
		-- A group shows even before its first message here, as WhatsApp lists every group you're in.
		WHERE l.rowid IS NOT NULL OR c.started > 0 OR c.jid LIKE '%@g.us'
		ORDER BY c.pinned DESC, COALESCE(l.ts, c.started) DESC, c.name`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Chat{}
	for rows.Next() {
		var c Chat
		if err := rows.Scan(&c.JID, &c.Name, &c.LastTS, &c.LastText, &c.LastKind, &c.LastFromMe, &c.LastStatus, &c.LastSender, &c.Unread,
			&c.Pinned, &c.Archived, &c.MarkedUnread, &c.Avatar, &c.AvatarID, &c.AvatarAt); err != nil {
			return nil, err
		}
		out = append(out, c)
	}
	return out, rows.Err()
}

// Clear deletes every chat and message, after a logout.
func (s *Store) Clear(ctx context.Context) error {
	// The arrival counter keeps counting, so a cursor from before never skips the messages that follow.
	_, err := s.db.ExecContext(ctx, `DELETE FROM messages; DELETE FROM chats; DELETE FROM meta WHERE k != 'arrivals';
		DELETE FROM scheduled; DELETE FROM arrivals; DELETE FROM imported_lids; DELETE FROM imported_names;`)
	return err
}

// Imported returns what an imported archive knew about people: LID user to phone number, and
// phone number to name. Both are empty when nothing was imported.
func (s *Store) Imported(ctx context.Context) (lids, names map[string]string) {
	read := func(q string) map[string]string {
		out := map[string]string{}
		rows, err := s.db.QueryContext(ctx, q)
		if err != nil {
			return out
		}
		defer rows.Close()
		for rows.Next() {
			var k, v string
			if rows.Scan(&k, &v) == nil {
				out[k] = v
			}
		}
		return out
	}
	return read(`SELECT lid, phone FROM imported_lids`), read(`SELECT phone, name FROM imported_names`)
}

// saveImported keeps an archive's people, as part of the import that read them.
func saveImported(ctx context.Context, tx *sql.Tx, lids, names map[string]string) error {
	for lid, phone := range lids {
		if _, err := tx.ExecContext(ctx, `INSERT OR REPLACE INTO imported_lids (lid, phone) VALUES (?, ?)`, lid, phone); err != nil {
			return err
		}
	}
	for phone, name := range names {
		if _, err := tx.ExecContext(ctx, `INSERT OR REPLACE INTO imported_names (phone, name) VALUES (?, ?)`, phone, name); err != nil {
			return err
		}
	}
	return nil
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
