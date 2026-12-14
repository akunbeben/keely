package main

import (
	"context"
	"os"
	"path/filepath"
	"testing"
)

func testStore(t *testing.T) *Store {
	t.Helper()
	db, err := openDB(filepath.Join(t.TempDir(), "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	st, err := openStore(context.Background(), db)
	if err != nil {
		t.Fatal(err)
	}
	return st
}

func TestScheduledClaimIsOnce(t *testing.T) {
	ctx, st := context.Background(), testStore(t)
	if err := st.AddScheduled(ctx, Scheduled{ID: "s1", JID: "628@s.whatsapp.net", Text: "halo", At: 100}); err != nil {
		t.Fatal(err)
	}
	if ok, _ := st.ClaimScheduled(ctx, "s1"); !ok {
		t.Fatal("first claim lost")
	}
	if ok, _ := st.ClaimScheduled(ctx, "s1"); ok {
		t.Fatal("second claim won: the message would go twice")
	}
	if ok, _ := st.DeleteScheduled(ctx, "s1", false); ok {
		t.Fatal("a sending message was cancelled")
	}
	if ok, _ := st.SendScheduledNow(ctx, "s1", 200); ok {
		t.Fatal("a sending message was made due again")
	}
	if ok, _ := st.UpdateScheduled(ctx, Scheduled{ID: "s1", Text: "baru", At: 300}); ok {
		t.Fatal("a sending message was edited")
	}
}

func TestScheduledEditOnlyBeforeAnyPartWent(t *testing.T) {
	ctx, st := context.Background(), testStore(t)
	_ = st.AddScheduled(ctx, Scheduled{ID: "s1", JID: "628@s.whatsapp.net", Text: "halo", Files: []string{"/a", "/b"}, At: 100})
	if ok, _ := st.UpdateScheduled(ctx, Scheduled{ID: "s1", Text: "halo lagi", Files: []string{"/c"}, At: 200}); !ok {
		t.Fatal("a waiting message can't be edited")
	}
	got, _ := st.GetScheduled(ctx, "s1")
	if got.Text != "halo lagi" || len(got.Files) != 1 || got.At != 200 {
		t.Fatalf("after edit: %+v", got)
	}
	_ = st.SetSchedPart(ctx, "s1", 1, "")
	_ = st.SetScheduledState(ctx, "s1", schedFailed)
	if ok, _ := st.UpdateScheduled(ctx, Scheduled{ID: "s1", Text: "x", At: 300}); ok {
		t.Fatal("a message with a part sent was edited")
	}
}

func TestKeepFilesCopiesAndPrunes(t *testing.T) {
	tmp := t.TempDir()
	b := &Bridge{schedDir: filepath.Join(tmp, "scheduled")}
	src := filepath.Join(tmp, "laporan.pdf")
	other := filepath.Join(tmp, "foto.jpg")
	_ = os.WriteFile(src, []byte("pdf"), 0o600)
	_ = os.WriteFile(other, []byte("jpg"), 0o600)
	first, err := b.keepFiles("s1", []string{src, other})
	if err != nil || len(first) != 2 || filepath.Base(first[0]) != "laporan.pdf" {
		t.Fatalf("keep: %v %v", first, err)
	}
	_ = os.Remove(src) // the original moves away: the copy must still be there
	if data, err := os.ReadFile(first[0]); err != nil || string(data) != "pdf" {
		t.Fatalf("copy: %q %v", data, err)
	}
	// An edit keeps the first copy and drops the second.
	second, err := b.keepFiles("s1", []string{first[0]})
	if err != nil || len(second) != 1 || second[0] != first[0] {
		t.Fatalf("edit: %v %v", second, err)
	}
	if _, err := os.Stat(first[1]); !os.IsNotExist(err) {
		t.Fatal("a dropped file stayed")
	}
}

func TestScheduledMissedAfterGrace(t *testing.T) {
	ctx, st := context.Background(), testStore(t)
	_ = st.AddScheduled(ctx, Scheduled{ID: "old", JID: "628@s.whatsapp.net", Text: "pagi", At: 100})
	_ = st.AddScheduled(ctx, Scheduled{ID: "new", JID: "628@s.whatsapp.net", Text: "sore", At: 500})
	if n, _ := st.MissOverdue(ctx, 300); n != 1 {
		t.Fatalf("missed %d, want 1", n)
	}
	items, _ := st.ListScheduled(ctx, "")
	if items[0].State != schedMissed || items[1].State != schedWaiting {
		t.Fatalf("states %s %s", items[0].State, items[1].State)
	}
	if ok, _ := st.SendScheduledNow(ctx, "old", 600); !ok {
		t.Fatal("a missed message can't be sent now")
	}
}

func TestRecoverScheduledChecksTheMessage(t *testing.T) {
	ctx, st := context.Background(), testStore(t)
	b := &Bridge{ctx: ctx, store: st, log: stderrLog{module: "test"}, schedDir: t.TempDir()}
	chat := "628@s.whatsapp.net"
	for _, id := range []string{"sent", "lost"} {
		_ = st.AddScheduled(ctx, Scheduled{ID: id, JID: chat, Text: id, At: 100})
		_, _ = st.ClaimScheduled(ctx, id)
		_ = st.SetSchedPart(ctx, id, 0, "m-"+id)
	}
	// Two files, the first sent, the second never started: it resumes from the second.
	_ = st.AddScheduled(ctx, Scheduled{ID: "half", JID: chat, Files: []string{"/a", "/b"}, At: 100})
	_, _ = st.ClaimScheduled(ctx, "half")
	_ = st.SetSchedPart(ctx, "half", 1, "")
	_, _ = st.Insert(ctx, chat, Msg{ID: "m-sent", FromMe: true, TS: 100, Text: "sent", Status: statusSent})
	_, _ = st.Insert(ctx, chat, Msg{ID: "m-lost", FromMe: true, TS: 100, Text: "lost", Status: statusPending})
	b.recoverScheduled()
	items, _ := st.ListScheduled(ctx, "")
	if len(items) != 2 {
		t.Fatalf("after recovery: %+v", items)
	}
	for _, m := range items {
		switch {
		case m.ID == "lost" && m.State == schedUnknown && m.part == 0:
		case m.ID == "half" && m.State == schedFailed && m.part == 1:
		default:
			t.Fatalf("after recovery: %+v", m)
		}
	}
}
