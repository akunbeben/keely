package main

import (
	"bytes"
	"context"
	"database/sql"
	"os"
	"path/filepath"
	"strings"
	"testing"

	waLog "go.mau.fi/whatsmeow/util/log"
)

const wacliSchema = `
CREATE TABLE chats (jid TEXT PRIMARY KEY, name TEXT);
CREATE TABLE contacts (jid TEXT PRIMARY KEY, full_name TEXT, first_name TEXT, push_name TEXT, business_name TEXT);
CREATE TABLE messages (chat_jid TEXT, msg_id TEXT, from_me INTEGER, ts INTEGER, text TEXT, display_text TEXT,
	media_type TEXT, media_caption TEXT, filename TEXT, mime_type TEXT, direct_path TEXT, media_key BLOB,
	file_sha256 BLOB, file_enc_sha256 BLOB, file_length INTEGER, local_path TEXT, revoked INTEGER DEFAULT 0,
	edited INTEGER DEFAULT 0, is_forwarded INTEGER DEFAULT 0, sender_jid TEXT, sender_name TEXT, quoted_msg_id TEXT,
	reaction_to_id TEXT, deleted_for_me INTEGER DEFAULT 0, deleted_at INTEGER);
`

// A wacli store with one text message and two photos, and a Keely data folder to migrate into.
func wacliFixture(t *testing.T) (data, src string, w *sql.DB) {
	t.Helper()
	root := t.TempDir()
	data, src = filepath.Join(root, "keely"), filepath.Join(root, "wacli")
	for _, d := range []string{data, filepath.Join(src, "media")} {
		if err := os.MkdirAll(d, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	db, err := openDB(filepath.Join(data, "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := openStore(context.Background(), db); err != nil {
		t.Fatal(err)
	}
	db.Close()
	w, err = sql.Open("sqlite", "file:"+filepath.Join(src, "wacli.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { w.Close() })
	if _, err := w.Exec(wacliSchema); err != nil {
		t.Fatal(err)
	}
	chat := "628222222222@s.whatsapp.net"
	w.Exec(`INSERT INTO contacts (jid, full_name) VALUES (?, 'Budi')`, chat)
	w.Exec(`INSERT INTO messages (chat_jid, msg_id, from_me, ts, text) VALUES (?, 'T1', 0, 100, 'halo')`, chat)
	for _, id := range []string{"P1", "P2"} {
		addWacliPhoto(t, w, src, chat, id, "photo "+id)
	}
	return data, src, w
}

func addWacliPhoto(t *testing.T, w *sql.DB, src, chat, id, content string) string {
	t.Helper()
	path := filepath.Join(src, "media", id+".jfif")
	if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := w.Exec(`INSERT INTO messages (chat_jid, msg_id, from_me, ts, media_type, mime_type, direct_path, media_key, local_path)
		VALUES (?, ?, 0, 200, 'image', 'image/jpeg', '/v/x', x'01', ?)`, chat, id, path); err != nil {
		t.Fatal(err)
	}
	return path
}

func migrate(t *testing.T, data, src string) (string, error) {
	t.Helper()
	var out bytes.Buffer
	err := runMigrate([]string{"-data", data, "-wacli", src}, &out)
	return out.String(), err
}

// files maps each message id to its stored file.
func storedFiles(t *testing.T, data string) map[string]string {
	t.Helper()
	db, err := sql.Open("sqlite", "file:"+filepath.Join(data, "chats.db")+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	rows, err := db.Query(`SELECT id, file FROM messages`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	out := map[string]string{}
	for rows.Next() {
		var id, file string
		rows.Scan(&id, &file)
		out[id] = file
	}
	return out
}

// wacli keeps its databases in WAL mode. Once it has stopped, their "-shm" files are gone.
func TestMigrateStoppedWacli(t *testing.T) {
	data, src, w := wacliFixture(t)
	sess, err := sql.Open("sqlite", "file:"+filepath.Join(src, "session.db"))
	if err != nil {
		t.Fatal(err)
	}
	sess.Exec(`PRAGMA journal_mode = WAL`)
	sess.Exec(`CREATE TABLE whatsmeow_lid_map (lid TEXT PRIMARY KEY, pn TEXT)`)
	sess.Exec(`INSERT INTO whatsmeow_lid_map VALUES ('111', '628222222222')`)
	sess.Close()
	w.Exec(`PRAGMA journal_mode = WAL`)
	w.Exec(`INSERT INTO messages (chat_jid, msg_id, from_me, ts, text) VALUES ('111@lid', 'L1', 0, 400, 'hai')`)
	w.Close()
	if err := os.Chmod(src, 0o500); err != nil { // nothing may be written beside the store
		t.Fatal(err)
	}
	t.Cleanup(func() { os.Chmod(src, 0o700) })
	out, err := migrate(t, data, src)
	if err != nil || !strings.Contains(out, "messages imported: 4") || !strings.Contains(out, "2 copied") {
		t.Fatalf("migrate: %v\n%s", err, out)
	}
	db, _ := openDB(filepath.Join(data, "chats.db"))
	defer db.Close()
	var chat string
	db.QueryRow(`SELECT chat FROM messages WHERE id = 'L1'`).Scan(&chat)
	if lids, _ := (&Store{db}).Imported(context.Background()); lids["111"] != "628222222222" || chat != "628222222222@s.whatsapp.net" {
		t.Errorf("LID map not read: %v, chat %q", lids, chat)
	}
}

func TestMigrateWacli(t *testing.T) {
	data, src, w := wacliFixture(t)
	out, err := migrate(t, data, src)
	if err != nil {
		t.Fatalf("migrate: %v\n%s", err, out)
	}
	files := storedFiles(t, data)
	if len(files) != 3 || files["T1"] != "" {
		t.Fatalf("messages: %v", files)
	}
	media := filepath.Join(data, "media")
	for _, id := range []string{"P1", "P2"} {
		if filepath.Dir(files[id]) != media {
			t.Errorf("%s still at %s", id, files[id])
		}
		got, _ := os.ReadFile(files[id])
		if string(got) != "photo "+id {
			t.Errorf("%s copied as %q", id, got)
		}
		// The source stays: wacli's store is the way back.
		if _, err := os.Stat(filepath.Join(src, "media", id+".jfif")); err != nil {
			t.Errorf("source of %s: %v", id, err)
		}
	}
	if !strings.Contains(out, "2 copied") {
		t.Errorf("first run: %s", out)
	}
	if b, _ := filepath.Glob(filepath.Join(data, "backup", "*", "chats.db")); len(b) != 1 {
		t.Errorf("backups: %v", b)
	}

	// Keely no longer needs the store: with it gone, the names it knew are still there.
	db, _ := openDB(filepath.Join(data, "chats.db"))
	_, names := (&Store{db}).Imported(context.Background())
	db.Close()
	if names["628222222222"] != "Budi" {
		t.Errorf("imported names: %v", names)
	}

	// A file wacli downloads after its message was imported is picked up by the next run.
	w.Exec(`INSERT INTO messages (chat_jid, msg_id, from_me, ts, media_type, mime_type, direct_path, media_key)
		VALUES ('628222222222@s.whatsapp.net', 'P3', 0, 300, 'image', 'image/jpeg', '/v/x', x'01')`)
	if out, err := migrate(t, data, src); err != nil || !strings.Contains(out, "0 copied") {
		t.Fatalf("second run: %v\n%s", err, out)
	}
	late := filepath.Join(src, "media", "P3.jfif")
	os.WriteFile(late, []byte("photo P3"), 0o600)
	w.Exec(`UPDATE messages SET local_path = ? WHERE msg_id = 'P3'`, late)
	out, err = migrate(t, data, src)
	if err != nil || !strings.Contains(out, "1 copied") {
		t.Fatalf("third run: %v\n%s", err, out)
	}
	if f := storedFiles(t, data)["P3"]; filepath.Dir(f) != media {
		t.Errorf("late file at %q", f)
	}
}

// A run that stopped between copying a file and recording it finishes on the next run, and a
// half-written copy is never taken for the file.
func TestAdoptAfterInterruption(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	media := filepath.Join(dir, "media")
	os.MkdirAll(media, 0o700)
	db, err := openDB(filepath.Join(dir, "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	b := &Bridge{ctx: ctx, log: waLog.Noop, store: st, mediaDir: media}
	chat := "628222222222@s.whatsapp.net"
	src := filepath.Join(dir, "elsewhere")
	os.MkdirAll(src, 0o700)
	job := func(id, content string) adoptJob {
		p := filepath.Join(src, id+".jfif")
		os.WriteFile(p, []byte(content), 0o600)
		db.Exec(`INSERT INTO messages (chat, id, from_me, ts, text, status, kind, file) VALUES (?, ?, 0, 1, '', 1, 'image', ?)`, chat, id, p)
		return adoptJob{chat: chat, id: id, file: p, src: p}
	}
	file := func(id string) (f string) {
		db.QueryRow(`SELECT file FROM messages WHERE id = ?`, id).Scan(&f)
		return f
	}

	copied, torn, taken, gone := job("A", "aaa"), job("B", "bbb"), job("C", "ccc"), job("D", "ddd")
	os.WriteFile(b.mediaPath(chat, "A", ".jfif"), []byte("aaa"), 0o600)    // copied, not yet recorded
	os.WriteFile(b.mediaPath(chat, "B", ".jfif.part"), []byte("b"), 0o600) // stopped mid-copy
	os.WriteFile(b.mediaPath(chat, "C", ".jfif"), []byte("other"), 0o600)  // another file has the name
	os.Remove(gone.src)

	var n adoptCount
	for _, j := range []adoptJob{copied, torn, taken, gone} {
		if err := b.adopt(j, &n); err != nil {
			t.Fatal(err)
		}
	}
	if n != (adoptCount{copied: 1, reused: 1, missing: 1, conflicts: 1}) {
		t.Errorf("counts: %+v", n)
	}
	if got, _ := os.ReadFile(file("B")); string(got) != "bbb" || filepath.Dir(file("B")) != media {
		t.Errorf("torn copy: %q at %s", got, file("B"))
	}
	if filepath.Dir(file("A")) != media {
		t.Errorf("A at %s", file("A"))
	}
	// What could not be placed keeps pointing at its source.
	if file("C") != taken.src || file("D") != gone.src {
		t.Errorf("C at %s, D at %s", file("C"), file("D"))
	}
	if got, _ := os.ReadFile(b.mediaPath(chat, "C", ".jfif")); string(got) != "other" {
		t.Errorf("the file in C's place was overwritten: %q", got)
	}
	if left, total, _ := b.outsideFiles(); left != 2 || total != 4 {
		t.Errorf("outside %d of %d", left, total)
	}
}

// The archive outlives a link WhatsApp ended, and goes only when another account links.
func TestClaimArchive(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	media := filepath.Join(dir, "media")
	os.MkdirAll(media, 0o700)
	db, err := openDB(filepath.Join(dir, "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	b := &Bridge{ctx: ctx, log: waLog.Noop, store: st, mediaDir: media, dirty: make(chan struct{}, 1)}
	db.Exec(`INSERT INTO messages (chat, id, from_me, ts, text, status) VALUES ('628222222222@s.whatsapp.net', 'T1', 0, 1, 'halo', 1)`)
	os.WriteFile(filepath.Join(media, "x.jpg"), []byte("x"), 0o600)
	count := func() (n int) { db.QueryRow(`SELECT COUNT(*) FROM messages`).Scan(&n); return n }

	b.claimArchive("628111111111") // first link: the archive, imported or not, becomes this account's
	b.claimArchive("628111111111") // linked again after WhatsApp ended the link
	if count() != 1 || st.Meta(ctx, "owner") != "628111111111" {
		t.Fatalf("same account: %d messages, owner %q", count(), st.Meta(ctx, "owner"))
	}
	b.claimArchive("628333333333")
	if _, err := os.Stat(filepath.Join(media, "x.jpg")); count() != 0 || err == nil || st.Meta(ctx, "owner") != "628333333333" {
		t.Fatalf("other account: %d messages, media err %v, owner %q", count(), err, st.Meta(ctx, "owner"))
	}
}
