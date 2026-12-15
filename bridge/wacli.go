package main

import (
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	"go.mau.fi/whatsmeow/proto/waE2E"
	"google.golang.org/protobuf/proto"
)

// wacli (wacli.sh) keeps a WhatsApp archive of the same account in SQLite. Its messages fill in
// history this device never received: text is copied (a few MB), media is used where wacli
// keeps it, never copied. The archive is opened read-only and only new rows are read each start.

func wacliPath() string {
	if p := os.Getenv("KEELY_WACLI"); p != "" {
		return p
	}
	home, _ := os.UserHomeDir()
	return filepath.Join(home, ".wacli", "wacli.db")
}

// importWacli copies messages added to wacli's archive since the last import.
func (b *Bridge) importWacli() {
	path := wacliPath()
	if _, err := os.Stat(path); err != nil {
		return
	}
	src, err := sql.Open("sqlite", "file:"+path+"?mode=ro&_pragma=busy_timeout(5000)")
	if err != nil {
		return
	}
	defer src.Close()
	n, err := b.importWacliFrom(src, filepath.Join(filepath.Dir(path), "session.db"))
	if err != nil {
		b.log.Warnf("wacli import: %v", err)
		return
	}
	if n > 0 {
		b.log.Infof("wacli import: %d messages", n)
		b.markDirty()
	}
}

func (b *Bridge) importWacliFrom(src *sql.DB, sessionPath string) (int, error) {
	since, _ := strconv.ParseInt(b.store.Meta(b.ctx, "wacli_rowid"), 10, 64)
	// wacli writes "(message)" for kinds it can't read; earlier imports kept that placeholder.
	b.store.db.ExecContext(b.ctx, `DELETE FROM messages WHERE kind = '' AND text = '(message)'`)

	// wacli keys some 1:1 chats by LID; this archive keys them by phone number where known.
	lids := map[string]string{}
	if attachSession(b, src, sessionPath) {
		if rows, err := src.QueryContext(b.ctx, `SELECT lid, pn FROM sess.whatsmeow_lid_map`); err == nil {
			for rows.Next() {
				var lid, pn string
				if rows.Scan(&lid, &pn) == nil {
					lids[lid] = pn
				}
			}
			rows.Close()
		}
	}
	names := map[string]string{}
	if crows, err := src.QueryContext(b.ctx, `SELECT jid, COALESCE(NULLIF(full_name, ''), NULLIF(first_name, ''),
		NULLIF(push_name, ''), NULLIF(business_name, ''), '') FROM contacts`); err == nil {
		for crows.Next() {
			var jid, name string
			if crows.Scan(&jid, &name) == nil && name != "" && !redacted(name) {
				user, _, _ := strings.Cut(jid, "@")
				names[user] = name
			}
		}
		crows.Close()
	}
	b.mu.Lock()
	b.wacliLIDs, b.wacliNames = lids, names
	b.mu.Unlock()
	b.retagImported(src, chatOfFn(lids))
	own := b.ownUsers()
	b.fixImportedFromMe(src, chatOfFn(lids), own)
	chatOf := func(jid string) (string, bool) {
		user, server, ok := strings.Cut(jid, "@")
		switch {
		case !ok:
			return "", false
		case server == "g.us" || server == "s.whatsapp.net":
			return jid, true
		case server == "lid":
			if pn, ok := lids[user]; ok {
				return pn + "@s.whatsapp.net", true
			}
			return jid, true
		}
		return "", false // broadcasts, channels, bots
	}

	rows, err := src.QueryContext(b.ctx, `
		SELECT m.rowid, m.chat_jid, m.msg_id, m.from_me, m.ts,
			COALESCE(NULLIF(m.text, ''), NULLIF(m.display_text, '(message)'), ''), COALESCE(m.media_type, ''), COALESCE(m.media_caption, ''),
			COALESCE(m.filename, ''), COALESCE(m.mime_type, ''), COALESCE(m.direct_path, ''), m.media_key,
			m.file_sha256, m.file_enc_sha256, COALESCE(m.file_length, 0), COALESCE(m.local_path, ''),
			m.revoked, m.edited, m.is_forwarded, COALESCE(m.sender_jid, ''), COALESCE(m.sender_name, ''),
			COALESCE(m.quoted_msg_id, ''), COALESCE(q.from_me, 0),
			COALESCE(NULLIF(q.text, ''), q.media_caption, q.media_type, ''), COALESCE(q.sender_name, '')
		FROM messages m
		LEFT JOIN messages q ON q.chat_jid = m.chat_jid AND q.msg_id = m.quoted_msg_id
		WHERE m.rowid > ? AND COALESCE(m.reaction_to_id, '') = '' AND m.deleted_for_me = 0 AND m.deleted_at IS NULL
		ORDER BY m.rowid`, since)
	if err != nil {
		return 0, err
	}
	defer rows.Close()

	tx, err := b.store.db.BeginTx(b.ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	insChat, _ := tx.PrepareContext(b.ctx, `INSERT OR IGNORE INTO chats (jid) VALUES (?)`)
	insMsg, err := tx.PrepareContext(b.ctx, `INSERT OR IGNORE INTO messages (chat, id, from_me, ts, text, status, kind,
		media, w, h, file, edited, quote_id, quote_text, quote_from_me, quote_name, forwarded, sender, sender_name, caption, size, mentions)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, 0, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`)
	if err != nil {
		return 0, err
	}
	imported, last := 0, since
	for rows.Next() {
		var (
			rowid, ts, size                                      int64
			chatJID, id, text, mtype, caption, name, mime, dpath string
			key, sha, encSHA                                     []byte
			local, senderJID, senderName, quoteID, quoteText     string
			quoteName                                            string
			fromMe, revoked, edited, fwd, quoteFromMe            bool
		)
		if err := rows.Scan(&rowid, &chatJID, &id, &fromMe, &ts, &text, &mtype, &caption, &name, &mime, &dpath, &key,
			&sha, &encSHA, &size, &local, &revoked, &edited, &fwd, &senderJID, &senderName,
			&quoteID, &quoteFromMe, &quoteText, &quoteName); err != nil {
			return imported, err
		}
		last = rowid
		chat, ok := chatOf(chatJID)
		if !ok {
			continue
		}
		if fromMe && othersSent(chatJID, senderJID, own) {
			fromMe = false
		}
		m := wacliMsg(text, mtype, caption, name, mime, dpath, key, sha, encSHA, size, local)
		if revoked {
			m = Msg{Kind: kindRevoked}
		}
		m.Text, m.Mentions = b.resolveMentions(m.Text, nil)
		if m.empty() {
			continue
		}
		status := statusRead // old incoming messages count as read
		if fromMe {
			status = statusDelivered
		}
		if !strings.HasSuffix(chat, "@g.us") || fromMe {
			senderJID, senderName = "", ""
		} else if s, ok := chatOf(senderJID); ok {
			senderJID = s
		}
		if _, err := insChat.ExecContext(b.ctx, chat); err != nil {
			return imported, err
		}
		res, err := insMsg.ExecContext(b.ctx, chat, id, fromMe, ts, m.Text, status, m.Kind, m.media, m.File, edited,
			quoteID, b.plainMentions(shortQuote(quoteText)), quoteFromMe, quoteName, fwd, senderJID, senderName, m.Caption, m.Size,
			strings.Join(m.Mentions, "\n"))
		if err != nil {
			return imported, err
		}
		if n, _ := res.RowsAffected(); n > 0 {
			imported++
		}
	}
	if err := rows.Err(); err != nil {
		return imported, err
	}
	// Chat names wacli knows fill only chats that have none yet.
	if names, err := src.QueryContext(b.ctx, `SELECT jid, COALESCE(name, '') FROM chats WHERE COALESCE(name, '') <> ''`); err == nil {
		for names.Next() {
			var jid, name string
			if names.Scan(&jid, &name) == nil {
				if chat, ok := chatOf(jid); ok {
					tx.ExecContext(b.ctx, `UPDATE chats SET name = ? WHERE jid = ? AND name = ''`, name, chat)
				}
			}
		}
		names.Close()
	}
	if _, err := tx.ExecContext(b.ctx, `INSERT INTO meta (k, v) VALUES ('wacli_rowid', ?)
		ON CONFLICT (k) DO UPDATE SET v = excluded.v`, fmt.Sprint(last)); err != nil {
		return imported, err
	}
	return imported, tx.Commit()
}

// attachSession attaches wacli's session store, for its LID to phone number map.
func attachSession(b *Bridge, src *sql.DB, path string) bool {
	if _, err := os.Stat(path); err != nil {
		return false
	}
	_, err := src.ExecContext(b.ctx, `ATTACH DATABASE ? AS sess`, "file:"+path+"?mode=ro")
	return err == nil
}

func shortQuote(s string) string {
	switch s {
	case "image":
		return "Photo"
	case "video":
		return "Video"
	case "sticker":
		return "Sticker"
	case "audio":
		return "Voice message"
	case "document":
		return "Document"
	}
	return s
}

// wacliMsg rebuilds a message from wacli's columns: media gets the proto our downloader reads,
// and the file wacli already has, if it's still there.
func wacliMsg(text, mtype, caption, name, mime, dpath string, key, sha, encSHA []byte, size int64, local string) Msg {
	if local != "" {
		if _, err := os.Stat(local); err != nil {
			local = ""
		}
	}
	length := uint64(size)
	var media proto.Message
	m := Msg{File: local, Size: size}
	switch mtype {
	case "":
		return Msg{Text: text}
	case "image":
		m.Kind, m.Text, m.Size = kindImage, caption, 0
		media = &waE2E.ImageMessage{DirectPath: &dpath, MediaKey: key, FileSHA256: sha, FileEncSHA256: encSHA, FileLength: &length, Mimetype: &mime}
	case "sticker":
		m.Kind, m.Size = kindSticker, 0
		media = &waE2E.StickerMessage{DirectPath: &dpath, MediaKey: key, FileSHA256: sha, FileEncSHA256: encSHA, FileLength: &length, Mimetype: &mime}
	case "video":
		m.Kind, m.Text = kindVideo, caption
		media = &waE2E.VideoMessage{DirectPath: &dpath, MediaKey: key, FileSHA256: sha, FileEncSHA256: encSHA, FileLength: &length, Mimetype: &mime}
	case "document":
		if name == "" {
			name = "Document"
		}
		m.Kind, m.Text, m.Caption = kindDocument, name, caption
		media = &waE2E.DocumentMessage{DirectPath: &dpath, MediaKey: key, FileSHA256: sha, FileEncSHA256: encSHA, FileLength: &length, Mimetype: &mime, FileName: &name}
	case "audio":
		m.Kind, m.Text = kindAudio, "[Voice message]"
		media = &waE2E.AudioMessage{DirectPath: &dpath, MediaKey: key, FileSHA256: sha, FileEncSHA256: encSHA, FileLength: &length, Mimetype: &mime}
	default:
		return Msg{Text: text}
	}
	if dpath != "" && len(key) > 0 {
		m.media, _ = proto.Marshal(media)
	}
	return m
}

// chatOfFn maps a wacli chat JID to this archive's, as importWacliFrom does.
func chatOfFn(lids map[string]string) func(string) (string, bool) {
	return func(jid string) (string, bool) {
		user, server, ok := strings.Cut(jid, "@")
		switch {
		case !ok:
			return "", false
		case server == "g.us" || server == "s.whatsapp.net":
			return jid, true
		case server == "lid":
			if pn, ok := lids[user]; ok {
				return pn + "@s.whatsapp.net", true
			}
			return jid, true
		}
		return "", false
	}
}

// ownUsers returns the user part of the account's phone number and LID, or nil before linking.
func (b *Bridge) ownUsers() map[string]bool {
	cli := b.client()
	if cli == nil || cli.Store.ID == nil {
		return nil
	}
	own := map[string]bool{cli.Store.ID.User: true}
	if lid := cli.Store.GetLID(); !lid.IsEmpty() {
		own[lid.User] = true
	}
	return own
}

// othersSent reports a group message wacli marks as yours that another member sent. wacli does
// this for messages their sender later edited. With `own` unknown it trusts wacli.
func othersSent(chat, sender string, own map[string]bool) bool {
	user, server, _ := strings.Cut(sender, "@")
	return own != nil && strings.HasSuffix(chat, "@g.us") && (server == "s.whatsapp.net" || server == "lid") && !own[user]
}

// fixImportedFromMe gives back to their senders the group messages an earlier version imported
// as yours (see othersSent). Runs once, after the account is known.
func (b *Bridge) fixImportedFromMe(src *sql.DB, chatOf func(string) (string, bool), own map[string]bool) {
	if b.store.Meta(b.ctx, "wacli_from_me") == "1" || b.store.Meta(b.ctx, "wacli_rowid") == "" {
		_ = b.store.SetMeta(b.ctx, "wacli_from_me", "1")
		return
	}
	if own == nil {
		return
	}
	rows, err := src.QueryContext(b.ctx, `SELECT chat_jid, msg_id, COALESCE(sender_jid, ''), COALESCE(sender_name, '')
		FROM messages WHERE from_me = 1 AND chat_jid LIKE '%@g.us'`)
	if err != nil {
		b.log.Warnf("wacli from_me fix: %v", err)
		return
	}
	type fix struct{ chat, id, sender, name string }
	var fixes []fix
	for rows.Next() {
		var chat, id, sender, name string
		if rows.Scan(&chat, &id, &sender, &name) != nil || !othersSent(chat, sender, own) {
			continue
		}
		if s, ok := chatOf(sender); ok {
			fixes = append(fixes, fix{chat, id, s, name})
		}
	}
	rows.Close()
	fixed := 0
	for _, f := range fixes {
		res, err := b.store.db.ExecContext(b.ctx, `UPDATE messages SET from_me = 0, sender = ?, sender_name = ?, status = ?
			WHERE chat = ? AND id = ? AND from_me = 1`, f.sender, f.name, statusRead, f.chat, f.id)
		if err != nil {
			b.log.Warnf("wacli from_me fix: %v", err)
			return
		}
		n, _ := res.RowsAffected()
		fixed += int(n)
	}
	if fixed > 0 {
		b.log.Infof("wacli import: %d messages given back to their senders", fixed)
		b.markDirty()
	}
	_ = b.store.SetMeta(b.ctx, "wacli_from_me", "1")
}

// retagImported redoes tags in messages an earlier version imported, from wacli's original
// text: they named you by your contact entry and doubled the "@". Runs once.
func (b *Bridge) retagImported(src *sql.DB, chatOf func(string) (string, bool)) {
	if b.store.Meta(b.ctx, "wacli_tags") == "2" || b.store.Meta(b.ctx, "wacli_rowid") == "" {
		_ = b.store.SetMeta(b.ctx, "wacli_tags", "2")
		return
	}
	rows, err := src.QueryContext(b.ctx, `SELECT chat_jid, msg_id, text FROM messages WHERE text GLOB '*@[0-9][0-9][0-9][0-9][0-9]*'`)
	if err != nil {
		return
	}
	type fix struct{ chat, id, text, mentions string }
	var fixes []fix
	for rows.Next() {
		var jid, id, text string
		if rows.Scan(&jid, &id, &text) != nil {
			continue
		}
		if chat, ok := chatOf(jid); ok {
			t, names := b.resolveMentions(text, nil)
			fixes = append(fixes, fix{chat, id, t, strings.Join(names, "\n")})
		}
	}
	rows.Close()
	for _, f := range fixes {
		_, _ = b.store.db.ExecContext(b.ctx, `UPDATE messages SET text = ?, mentions = ? WHERE chat = ? AND id = ? AND kind = ''`,
			f.text, f.mentions, f.chat, f.id)
	}
	_ = b.store.SetMeta(b.ctx, "wacli_tags", "2")
}
