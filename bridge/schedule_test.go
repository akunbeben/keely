package main

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"keely/bridge/core"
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

// Only one of two changes made from the same version is stored: the rest of the rules are the core's.
func TestScheduledSavesOneChangePerVersion(t *testing.T) {
	ctx, st := context.Background(), testStore(t)
	m := Scheduled{ID: "s1", JID: "628@s.whatsapp.net", Text: "halo", At: 100, State: core.SchedWaiting}
	if err := st.AddScheduled(ctx, m); err != nil {
		t.Fatal(err)
	}
	claimed, _ := m.Tick(time.Unix(100, 0), true)
	saved, ok, err := st.SaveScheduled(ctx, claimed)
	if err != nil || !ok || saved.Rev != 1 {
		t.Fatalf("claim: %+v %v %v", saved, ok, err)
	}
	if _, ok, _ := st.SaveScheduled(ctx, claimed); ok {
		t.Fatal("a second claim won: the message would go twice")
	}
	edited := m
	edited.Text = "baru"
	if _, ok, _ := st.SaveScheduled(ctx, edited); ok {
		t.Fatal("an edit of the old version was stored over the claim")
	}
	if ok, _ := st.DeleteScheduled(ctx, m); ok {
		t.Fatal("a sending message was deleted")
	}
	got, _ := st.GetScheduled(ctx, "s1")
	if got.Text != "halo" || got.State != core.SchedSending {
		t.Fatalf("after: %+v", got)
	}
	if ok, _ := st.DeleteScheduled(ctx, saved); !ok {
		t.Fatal("the current version can't be deleted")
	}
}

// A change that loses the race is decided again from the version that won.
func TestChangeScheduledDecidesAgain(t *testing.T) {
	ctx, st := context.Background(), testStore(t)
	b := &Bridge{ctx: ctx, store: st, log: stderrLog{module: "test"}}
	_ = st.AddScheduled(ctx, Scheduled{ID: "s1", JID: "628@s.whatsapp.net", Text: "halo", At: 100, State: core.SchedWaiting})
	tries := 0
	_, err := b.changeScheduled("s1", func(m Scheduled) (Scheduled, error) {
		if tries++; tries == 1 { // the scheduler claims it between the read and the save
			claimed, _ := m.Tick(time.Unix(100, 0), true)
			_, _, _ = st.SaveScheduled(ctx, claimed)
		}
		return m.Rewrite(Scheduled{Text: "baru", At: 300})
	})
	if !errors.Is(err, core.ErrSending) || tries != 2 {
		t.Fatalf("%v after %d tries", err, tries)
	}
	if _, err := b.changeScheduled("nope", nil); !errors.Is(err, errSchedGone) {
		t.Fatalf("unknown id: %v", err)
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
	b.pruneFiles(Scheduled{ID: "s1", Files: second})
	if err != nil || len(second) != 1 || second[0] != first[0] {
		t.Fatalf("edit: %v %v", second, err)
	}
	if _, err := os.Stat(first[1]); !os.IsNotExist(err) {
		t.Fatal("a dropped file stayed")
	}
}

func TestRecoverScheduledChecksTheMessage(t *testing.T) {
	ctx, st := context.Background(), testStore(t)
	b := &Bridge{ctx: ctx, store: st, log: stderrLog{module: "test"}, schedDir: t.TempDir()}
	chat := "628@s.whatsapp.net"
	for _, id := range []string{"sent", "lost"} {
		_ = st.AddScheduled(ctx, Scheduled{ID: id, JID: chat, Text: id, At: 100, State: core.SchedSending, MsgID: "m-" + id})
	}
	// Two files, the first sent, the second never started: it resumes from the second.
	_ = st.AddScheduled(ctx, Scheduled{ID: "half", JID: chat, Files: []string{"/a", "/b"}, At: 100, State: core.SchedSending, Part: 1})
	_, _ = st.Insert(ctx, chat, Msg{ID: "m-sent", FromMe: true, TS: 100, Text: "sent", Status: core.StatusSent})
	_, _ = st.Insert(ctx, chat, Msg{ID: "m-lost", FromMe: true, TS: 100, Text: "lost", Status: core.StatusPending})
	b.recoverScheduled()
	items, _ := st.ListScheduled(ctx, "")
	if len(items) != 2 {
		t.Fatalf("after recovery: %+v", items)
	}
	for _, m := range items {
		switch {
		case m.ID == "lost" && m.State == core.SchedUnknown && m.Part == 0:
		case m.ID == "half" && m.State == core.SchedFailed && m.Part == 1:
		default:
			t.Fatalf("after recovery: %+v", m)
		}
	}
}
