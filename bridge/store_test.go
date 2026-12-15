package main

import (
	"context"
	"fmt"
	"path/filepath"
	"testing"
	"time"

	"keely/bridge/core"
)

// A history sync can bring hundreds of chats and many thousands of messages; the chat list is
// rebuilt after every change, so it must stay cheap at that size.
func TestChatsStaysFastWithLargeHistory(t *testing.T) {
	ctx := context.Background()
	db, err := openDB(filepath.Join(t.TempDir(), "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	const chats, perChat = 300, 400
	tx, _ := db.Begin()
	for c := 0; c < chats; c++ {
		jid := fmt.Sprintf("62800%04d@s.whatsapp.net", c)
		tx.Exec(`INSERT INTO chats (jid, name) VALUES (?, ?)`, jid, fmt.Sprint("Chat ", c))
		for i := 0; i < perChat; i++ {
			tx.Exec(`INSERT INTO messages (chat, id, from_me, ts, text, status) VALUES (?, ?, ?, ?, ?, ?)`,
				jid, fmt.Sprint("m", i), i%2, int64(c*perChat+i), "halo", i%4)
		}
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	if _, err := st.Chats(ctx); err != nil { // warm the page cache
		t.Fatal(err)
	}
	start := time.Now()
	got, err := st.Chats(ctx)
	took := time.Since(start)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("Chats() over %d messages: %v", chats*perChat, took)
	if len(got) != chats {
		t.Fatalf("got %d chats, want %d", len(got), chats)
	}
	if got[0].LastTS != int64(chats*perChat-1) {
		t.Fatalf("newest chat first: got last_ts %d", got[0].LastTS)
	}
	if got[0].Unread != perChat/4 {
		t.Fatalf("unread: got %d, want %d", got[0].Unread, perChat/4)
	}
	if took > 50*time.Millisecond {
		t.Fatalf("Chats() took %v", took)
	}
}

// Labels an older version stored in Indonesian read in English after the next start.
func TestEnglishLabels(t *testing.T) {
	ctx := context.Background()
	db, err := openDB(filepath.Join(t.TempDir(), "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	old := []Msg{
		{ID: "c1", Kind: core.KindCall, Text: "Panggilan video tak terjawab"},
		{ID: "c2", Kind: core.KindCall, Text: "Panggilan suara", Caption: "Tidak dijawab"},
		{ID: "v", Text: "[Pesan suara]"},
		{ID: "k", Text: "[Kontak] Sari"},
		{ID: "q", Text: "ok", QuoteText: "Foto · invoice"},
		{ID: "t", Text: "Panggilan suara"},
	}
	for _, m := range old {
		st.Insert(ctx, "1@s.whatsapp.net", m)
	}
	db.Exec(`DELETE FROM meta WHERE k = 'labels'`)
	if err := st.englishLabels(ctx); err != nil {
		t.Fatal(err)
	}
	want := map[string]string{
		"c1": "Missed video call|", "c2": "Voice call|No answer", "v": "[Voice message]|",
		"k": "[Contact] Sari|", "q": "ok|Photo · invoice", "t": "Panggilan suara|",
	}
	for id, w := range want {
		var text, other string
		db.QueryRow(`SELECT text, CASE WHEN kind = 'call' THEN caption ELSE quote_text END FROM messages WHERE id = ?`, id).Scan(&text, &other)
		if got := text + "|" + other; got != w {
			t.Errorf("%s: got %q, want %q", id, got, w)
		}
	}
}
