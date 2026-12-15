package main

import (
	"context"
	"database/sql"
	"os"
	"path/filepath"
	"testing"

	waLog "go.mau.fi/whatsmeow/util/log"

	"keely/bridge/core"
)

// Imports a real wacli archive when WACLI_TEST_DB names one, twice, to check the counts and
// that a second run adds nothing.
func TestImportWacliArchive(t *testing.T) {
	path := os.Getenv("WACLI_TEST_DB")
	if path == "" {
		t.Skip("set WACLI_TEST_DB to a wacli.db")
	}
	ctx := context.Background()
	dbPath := filepath.Join(t.TempDir(), "chats.db")
	db, err := openDB(dbPath)
	if err != nil {
		t.Fatal(err)
	}
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	b := &Bridge{ctx: ctx, log: waLog.Noop, store: st, dirty: make(chan struct{}, 1)}
	src, err := sql.Open("sqlite", "file:"+path+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	n, err := b.importWacliFrom(src, filepath.Join(filepath.Dir(path), "session.db"))
	if err != nil {
		t.Fatal(err)
	}
	var msgs, chats, groups, media, local int
	db.QueryRow(`SELECT COUNT(*), COUNT(DISTINCT chat), SUM(kind <> ''), SUM(file <> '') FROM messages`).Scan(&msgs, &chats, &media, &local)
	db.QueryRow(`SELECT COUNT(DISTINCT chat) FROM messages WHERE chat LIKE '%@g.us'`).Scan(&groups)
	t.Logf("imported %d: %d messages in %d chats (%d groups), %d media, %d using wacli's files", n, msgs, chats, groups, media, local)
	var raw, named int
	db.QueryRow(`SELECT COUNT(*) FROM messages WHERE text GLOB '*@[0-9][0-9][0-9][0-9][0-9]*'`).Scan(&raw)
	db.QueryRow(`SELECT COUNT(*) FROM messages WHERE mentions <> ''`).Scan(&named)
	t.Logf("tags: %d messages named, %d still raw", named, raw)
	db.Exec(`PRAGMA wal_checkpoint(TRUNCATE)`)
	if fi, err := os.Stat(filepath.Join(filepath.Dir(dbPath), "chats.db")); err == nil {
		t.Logf("archive on disk: %.1f MB", float64(fi.Size())/(1<<20))
	}
	list, err := st.Chats(ctx)
	if err != nil || len(list) == 0 {
		t.Fatalf("chat list: %v (%d)", err, len(list))
	}
	again, err := b.importWacliFrom(src, filepath.Join(filepath.Dir(path), "session.db"))
	if err != nil || again != 0 {
		t.Fatalf("second import: %d %v", again, err)
	}
}

func TestOthersSent(t *testing.T) {
	own := core.Account{Phone: "628111111111", LID: "11111111111111"}
	group := "120363000000000001@g.us"
	for _, c := range []struct {
		chat, sender string
		own          core.Account
		want         bool
	}{
		{group, "628222222222@s.whatsapp.net", own, true},
		{group, "123456789@lid", own, true},
		{group, "628111111111@s.whatsapp.net", own, false},
		{group, "11111111111111@lid", own, false},
		{group, "11111111111111", own, false},
		{group, group, own, false},
		{group, "", own, false},
		{"628222222222@s.whatsapp.net", "628222222222@s.whatsapp.net", own, false},
		{group, "628222222222@s.whatsapp.net", core.Account{}, false},
	} {
		if got := othersSent(c.chat, c.sender, c.own); got != c.want {
			t.Errorf("othersSent(%q, %q) = %v, want %v", c.chat, c.sender, got, c.want)
		}
	}
}
