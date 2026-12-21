package main

import (
	"context"
	"fmt"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"go.mau.fi/whatsmeow/proto/waE2E"
	"google.golang.org/protobuf/proto"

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
	db.Exec(`DELETE FROM meta WHERE k IN ('labels', 'quote_colons')`)
	if err := st.englishLabels(ctx); err != nil {
		t.Fatal(err)
	}
	if err := st.quoteColons(ctx); err != nil {
		t.Fatal(err)
	}
	want := map[string]string{
		"c1": "Missed video call|", "c2": "Voice call|No answer", "v": "[Voice message]|",
		"k": "[Contact] Sari|", "q": "ok|Photo: invoice", "t": "Panggilan suara|",
	}
	for id, w := range want {
		var text, other string
		db.QueryRow(`SELECT text, CASE WHEN kind = 'call' THEN caption ELSE quote_text END FROM messages WHERE id = ?`, id).Scan(&text, &other)
		if got := text + "|" + other; got != w {
			t.Errorf("%s: got %q, want %q", id, got, w)
		}
	}
}

func TestReactionsComeWithTheirMessage(t *testing.T) {
	ctx := context.Background()
	db, err := openDB(filepath.Join(t.TempDir(), "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	chat := "1@s.whatsapp.net"
	for i, id := range []string{"m1", "m2"} {
		if _, err := st.Insert(ctx, chat, Msg{ID: id, TS: int64(10 + i), Text: id}); err != nil {
			t.Fatal(err)
		}
	}
	set := func(who, emoji string, ts int64) {
		t.Helper()
		if err := st.SetReaction(ctx, chat, "m1", who, emoji, ts); err != nil {
			t.Fatal(err)
		}
	}
	set("2@s.whatsapp.net", "👍", 1)
	set(core.Me, "❤️", 2)
	set("3@s.whatsapp.net", "👍", 3)
	// One person has one reaction: a new one replaces it, and "" takes it back.
	set(core.Me, "👍", 4)
	msgs, err := st.Recent(ctx, chat, 10)
	if err != nil || len(msgs) != 2 {
		t.Fatalf("recent = %v, %v", msgs, err)
	}
	if r := msgs[0].Reactions; len(r) != 1 || r[0] != (core.Reaction{Emoji: "👍", N: 3, Mine: true}) {
		t.Errorf("reactions = %+v", r)
	}
	if len(msgs[1].Reactions) != 0 {
		t.Errorf("m2 has reactions: %+v", msgs[1].Reactions)
	}
	if st.MyReaction(ctx, chat, "m1") != "👍" {
		t.Error("my reaction")
	}
	set(core.Me, "", 5)
	m, err := st.Get(ctx, chat, "m1")
	if err != nil || len(m.Reactions) != 1 || m.Reactions[0] != (core.Reaction{Emoji: "👍", N: 2}) {
		t.Errorf("after taking it back = %+v, %v", m, err)
	}
	// A page and a search read them the same way.
	if page, _, err := st.Page(ctx, chat, nil, nil, 10); err != nil || len(page[0].Reactions) != 1 {
		t.Errorf("page = %+v, %v", page, err)
	}
	if found, err := st.Search(ctx, searchFilter{query: "m1"}, 5, func(string) bool { return true }); err != nil || len(found) != 1 || len(found[0].Reactions) != 1 {
		t.Errorf("search = %+v, %v", found, err)
	}
}

func TestOldVoiceMessagesGetTheirLength(t *testing.T) {
	ctx := context.Background()
	db, err := openDB(filepath.Join(t.TempDir(), "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	media, _ := proto.Marshal(&waE2E.AudioMessage{Seconds: proto.Uint32(65)})
	chat := "1@s.whatsapp.net"
	for _, m := range []Msg{
		{ID: "old", Kind: core.KindAudio, Text: "[Voice message]", Media: media},
		{ID: "bare", Kind: core.KindAudio, Text: "[Voice message]"},
		{ID: "new", Kind: core.KindAudio, Text: "[Voice message]", Caption: "0:09", Media: media},
	} {
		if _, err := st.Insert(ctx, chat, m); err != nil {
			t.Fatal(err)
		}
	}
	// As at the next start after the update.
	if err := st.SetMeta(ctx, "audio_lengths", ""); err != nil {
		t.Fatal(err)
	}
	if err := st.audioLengths(ctx); err != nil {
		t.Fatal(err)
	}
	for id, want := range map[string]string{"old": "1:05", "bare": "", "new": "0:09"} {
		if m, err := st.Get(ctx, chat, id); err != nil || m.Caption != want {
			t.Errorf("%s: caption = %q, %v; want %q", id, m.Caption, err, want)
		}
	}
}

func TestGalleryListsEachPart(t *testing.T) {
	ctx := context.Background()
	db, err := openDB(filepath.Join(t.TempDir(), "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	chat := "1@s.whatsapp.net"
	for i, m := range []Msg{
		{ID: "p", Kind: core.KindImage},
		{ID: "v", Kind: core.KindVideo},
		{ID: "d", Kind: core.KindDocument, Text: "a.pdf"},
		{ID: "l", Text: "cek https://a.id ya"},
		{ID: "t", Text: "halo"},
	} {
		m.TS = int64(i + 1)
		if _, err := st.Insert(ctx, chat, m); err != nil {
			t.Fatal(err)
		}
	}
	for part, want := range map[string]string{core.GalleryMedia: "v,p", core.GalleryDocs: "d", core.GalleryLinks: "l"} {
		msgs, err := st.Gallery(ctx, chat, part, 10)
		var ids []string
		for _, m := range msgs {
			ids = append(ids, m.ID)
		}
		if got := strings.Join(ids, ","); err != nil || got != want {
			t.Errorf("%s = %q, %v; want %q", part, got, err, want)
		}
	}
	me := core.Account{Phone: "62811"}
	tagged := Msg{MentionJIDs: []string{"62811@s.whatsapp.net"}}
	if !core.MentionsMe(tagged, chat, me) || core.MentionsMe(Msg{QuoteFromMe: true}, chat, me) || !core.MentionsMe(Msg{QuoteFromMe: true}, "1@g.us", me) {
		t.Error("mentions me")
	}
}

// A group member's picture is kept apart from chats, and a new check replaces the old one.
func TestFacesAreKeptPerPerson(t *testing.T) {
	ctx := context.Background()
	db, err := openDB(filepath.Join(t.TempDir(), "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	if file, id, at := st.Face(ctx, "1@lid"); file != "" || id != "" || at != 0 {
		t.Fatalf("unknown face: %q %q %d", file, id, at)
	}
	if err := st.SetFace(ctx, "1@lid", "/a.jpg", "p1", 10); err != nil {
		t.Fatal(err)
	}
	if err := st.SetFace(ctx, "1@lid", "/b.jpg", "p2", 20); err != nil {
		t.Fatal(err)
	}
	if file, id, at := st.Face(ctx, "1@lid"); file != "/b.jpg" || id != "p2" || at != 20 {
		t.Fatalf("face: %q %q %d", file, id, at)
	}
}
