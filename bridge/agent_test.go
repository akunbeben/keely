package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/store"
	"go.mau.fi/whatsmeow/store/sqlstore"
	"go.mau.fi/whatsmeow/types"
	"google.golang.org/protobuf/proto"
)

const (
	budi  = "62811@s.whatsapp.net"
	ibu   = "62812@s.whatsapp.net"
	group = "1203@g.us"
)

// agentBridge is a bridge with no WhatsApp connection over a store holding three chats.
func agentBridge(t *testing.T) (*Bridge, *bytes.Buffer) {
	t.Helper()
	ctx := context.Background()
	db, err := openDB(filepath.Join(t.TempDir(), "chats.db"))
	if err != nil {
		t.Fatal(err)
	}
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now().Unix()
	for _, c := range []struct{ jid, name string }{{budi, "Budi"}, {ibu, "Ibu"}, {group, "Tim Ops"}} {
		_ = st.SetChatName(ctx, c.jid, c.name)
	}
	ins := func(chat string, m Msg) {
		if _, err := st.Insert(ctx, chat, m); err != nil {
			t.Fatal(err)
		}
	}
	ins(budi, Msg{ID: "b1", FromMe: true, TS: now - 300, Text: "is the server up yet", Status: statusRead})
	ins(budi, Msg{ID: "b2", TS: now - 200, Text: "100% beres? cek invoice_2 ya", Status: statusUnread})
	ins(ibu, Msg{ID: "i1", TS: now - 100, Text: "invoice rahasia keluarga", Status: statusUnread})
	ins(group, Msg{ID: "g1", TS: now - 50, Kind: kindImage, Text: "invoice bulan ini", Sender: "62813@s.whatsapp.net", SenderName: "Sari", Status: statusRead})
	out := &bytes.Buffer{}
	return &Bridge{ctx: ctx, log: stderrLog{module: "test"}, store: st, out: bufio.NewWriter(out),
		schedWake: make(chan struct{}, 1), contactsStale: true}, out
}

func call(t *testing.T, b *Bridge, tool string, args any, hide ...string) (json.RawMessage, error) {
	t.Helper()
	raw, _ := json.Marshal(args)
	return b.agentCall(agentReq{Tool: tool, Args: raw, Hide: hide}, false)
}

func TestAgentListChatsHidesChats(t *testing.T) {
	b, _ := agentBridge(t)
	res, err := call(t, b, "list_chats", map[string]any{}, "ibu")
	if err != nil {
		t.Fatal(err)
	}
	var chats []agentChat
	_ = json.Unmarshal(res, &chats)
	if len(chats) != 2 || chats[0].JID != group || chats[1].JID != budi {
		t.Fatalf("chats: %s", res)
	}
	if chats[0].LastMessage != "[photo] invoice bulan ini" || !chats[0].Group || chats[1].Unread != 1 {
		t.Fatalf("chat fields: %s", res)
	}
	res, _ = call(t, b, "list_chats", map[string]any{"filter": "needs_reply"})
	_ = json.Unmarshal(res, &chats)
	for _, c := range chats {
		if !c.NeedsReply {
			t.Fatalf("needs_reply filter let through %s", c.JID)
		}
	}
	if _, err := call(t, b, "list_chats", map[string]any{"filter": "x"}); err == nil {
		t.Fatal("bad filter accepted")
	}
}

func TestAgentReadMessagesKeepsUnread(t *testing.T) {
	b, _ := agentBridge(t)
	res, err := call(t, b, "read_messages", map[string]any{"jid": budi})
	if err != nil {
		t.Fatal(err)
	}
	var got struct {
		Name     string     `json:"name"`
		Messages []agentMsg `json:"messages"`
	}
	_ = json.Unmarshal(res, &got)
	if got.Name != "Budi" || len(got.Messages) != 2 || got.Messages[0].From != "me" || got.Messages[1].From != "Budi" {
		t.Fatalf("messages: %s", res)
	}
	if u, _ := b.store.Unread(b.ctx, budi); len(u) == 0 {
		t.Fatal("reading for an agent marked the chat read")
	}
	if _, err := call(t, b, "read_messages", map[string]any{"jid": ibu}, "62812@s.whatsapp.net"); err == nil || !strings.Contains(err.Error(), "unknown chat") {
		t.Fatalf("hidden chat readable: %v", err)
	}
}

// A misspelled or unknown argument fails instead of being ignored.
func TestAgentRejectsUnknownArgs(t *testing.T) {
	b, _ := agentBridge(t)
	if _, err := call(t, b, "read_messages", map[string]any{"chat": budi}); err == nil || !strings.Contains(err.Error(), `unknown field "chat"`) {
		t.Fatalf("unknown arg: %v", err)
	}
	if _, err := call(t, b, "read_messages", map[string]any{}); err == nil || !strings.Contains(err.Error(), "jid is required") {
		t.Fatalf("missing jid: %v", err)
	}
}

func TestAgentMessageFields(t *testing.T) {
	b, _ := agentBridge(t)
	file := filepath.Join(t.TempDir(), "q3.pdf")
	_ = os.WriteFile(file, []byte("%PDF"), 0o600)
	doc, _ := proto.Marshal(&waE2E.DocumentMessage{Mimetype: proto.String("application/pdf"), FileName: proto.String("q3.pdf")})
	_, _ = b.store.Insert(b.ctx, group, Msg{ID: "g2", TS: time.Now().Unix(), Kind: kindDocument, Text: "q3.pdf", Caption: "cek ya",
		File: file, media: doc, Sender: "62814@s.whatsapp.net", SenderName: "Andi", QuoteID: "g1", QuoteText: "invoice bulan ini"})
	var got struct {
		Messages []agentMsg `json:"messages"`
	}
	res, _ := call(t, b, "read_messages", map[string]any{"jid": group})
	_ = json.Unmarshal(res, &got)
	want := agentMsg{ID: "g2", From: "Andi", SenderJID: "62814@s.whatsapp.net", SenderName: "Andi", Text: "[document: q3.pdf] cek ya",
		Kind: kindDocument, Mime: "application/pdf", Caption: "cek ya", Filename: "q3.pdf", File: file, QuoteID: "g1", QuoteText: "invoice bulan ini"}
	if len(got.Messages) != 2 {
		t.Fatalf("messages: %s", res)
	}
	g := got.Messages[1]
	g.At = ""
	if !reflect.DeepEqual(g, want) {
		t.Fatalf("got  %+v\nwant %+v", g, want)
	}
	if g := got.Messages[0]; g.Kind != kindImage || g.Caption != "invoice bulan ini" || g.File != "" {
		t.Fatalf("photo without a file: %+v", g)
	}
	// In a 1:1 chat the other person is the sender. from_me is always present.
	res, _ = call(t, b, "read_messages", map[string]any{"jid": budi})
	if !strings.Contains(string(res), `"from_me":false,"from":"Budi","sender_jid":"`+budi+`","sender_name":"Budi"`) ||
		!strings.Contains(string(res), `"from_me":true,"from":"me"`) {
		t.Fatalf("1:1 senders: %s", res)
	}
}

func TestAgentReadMessagesPages(t *testing.T) {
	b, _ := agentBridge(t)
	base := time.Now().Unix() - 10000
	for i := range 5 {
		// Two messages share each second, so pages must break ties by arrival.
		_, _ = b.store.Insert(b.ctx, ibu, Msg{ID: fmt.Sprintf("p%d", i), TS: base + int64(i/2), Text: "x", Status: statusRead})
	}
	type page struct {
		Messages []agentMsg `json:"messages"`
		HasMore  bool       `json:"has_more"`
	}
	read := func(args map[string]any) (ids string, more bool) {
		t.Helper()
		args["jid"] = ibu
		res, err := call(t, b, "read_messages", args)
		if err != nil {
			t.Fatal(err)
		}
		var p page
		_ = json.Unmarshal(res, &p)
		for _, m := range p.Messages {
			ids += m.ID + " "
		}
		return strings.TrimSpace(ids), p.HasMore
	}
	for _, c := range []struct {
		args map[string]any
		ids  string
		more bool
	}{
		{map[string]any{"limit": 2}, "p4 i1", true},
		{map[string]any{"limit": 2, "before": "p4"}, "p2 p3", true},
		{map[string]any{"limit": 2, "before": "p2"}, "p0 p1", false},
		{map[string]any{"limit": 2, "after": "p0"}, "p1 p2", true},
		{map[string]any{"limit": 9, "after": "p2"}, "p3 p4 i1", false},
		{map[string]any{"after": "p0", "before": "p3"}, "p1 p2", false},
		{map[string]any{"after": time.Unix(base, 0).Format(time.RFC3339), "before": time.Unix(base+2, 0).Format(time.RFC3339)}, "p2 p3", false},
	} {
		if ids, more := read(c.args); ids != c.ids || more != c.more {
			t.Fatalf("%v: got %q more=%v, want %q more=%v", c.args, ids, more, c.ids, c.more)
		}
	}
	if _, err := call(t, b, "read_messages", map[string]any{"jid": ibu, "before": "b1"}); err == nil {
		t.Fatal("accepted a message id from another chat")
	}
}

func TestAgentReadNew(t *testing.T) {
	b, _ := agentBridge(t)
	type feed struct {
		Messages []chatMsg `json:"messages"`
		Next     string    `json:"next_cursor"`
		HasMore  bool      `json:"has_more"`
	}
	read := func(args map[string]any, hide ...string) (ids string, f feed) {
		t.Helper()
		res, err := call(t, b, "read_new", args, hide...)
		if err != nil {
			t.Fatal(err)
		}
		_ = json.Unmarshal(res, &f)
		for _, m := range f.Messages {
			ids += m.ID + " "
		}
		return strings.TrimSpace(ids), f
	}
	// Without a cursor: nothing yet, only where to start.
	ids, start := read(map[string]any{})
	if ids != "" || start.Next == "" || start.HasMore {
		t.Fatalf("start: %+v", start)
	}
	old := time.Now().Unix() - 86400
	ins := func(chat string, m Msg) {
		if _, err := b.store.Insert(b.ctx, chat, m); err != nil {
			t.Fatal(err)
		}
	}
	// A message delivered late, with an old timestamp, still comes after the cursor.
	ins(budi, Msg{ID: "n1", TS: old, Text: "telat"})
	ins(budi, Msg{ID: "n2", TS: old + 1, Text: "dari aku", FromMe: true})
	ins(ibu, Msg{ID: "n3", TS: old + 2, Text: "rahasia"})
	ins(group, Msg{ID: "n4", TS: old + 3, Text: "rapat", Sender: "62813@s.whatsapp.net", SenderName: "Sari"})
	_ = b.store.PutCall(b.ctx, budi, Msg{ID: "n5", TS: old + 4, Kind: kindCall, Text: "Missed voice call"})

	if ids, f := read(map[string]any{"after_cursor": start.Next}, "Ibu"); ids != "n1 n4 n5" || f.HasMore || f.Messages[1].Chat != "Tim Ops" || f.Messages[1].JID != group {
		t.Fatalf("feed: %q %+v", ids, f)
	}
	if ids, _ := read(map[string]any{"after_cursor": start.Next, "include_from_me": true, "chats": []string{budi}}); ids != "n1 n2 n5" {
		t.Fatalf("one chat with mine: %q", ids)
	}
	// Pages: the cursor of a full page moves past the hidden message too.
	ids, p1 := read(map[string]any{"after_cursor": start.Next, "limit": 2}, "Ibu")
	if ids != "n1" || !p1.HasMore {
		t.Fatalf("page 1: %q %+v", ids, p1)
	}
	ids, p2 := read(map[string]any{"after_cursor": p1.Next, "limit": 2}, "Ibu")
	if ids != "n4 n5" || p2.HasMore {
		t.Fatalf("page 2: %q %+v", ids, p2)
	}
	if ids, _ := read(map[string]any{"after_cursor": p2.Next}); ids != "" {
		t.Fatalf("after the end: %q", ids)
	}
	// A replayed message isn't new, and a cleared store keeps counting up.
	ins(budi, Msg{ID: "n1", TS: old, Text: "telat"})
	_ = b.store.Clear(b.ctx)
	ins(budi, Msg{ID: "n6", TS: old, Text: "setelah logout"})
	if ids, _ := read(map[string]any{"after_cursor": p2.Next}); ids != "n6" {
		t.Fatalf("after clear: %q", ids)
	}
	for _, bad := range []map[string]any{{"after_cursor": "x"}, {"after_cursor": "999999"}, {"chats": []string{"nope@s.whatsapp.net"}}} {
		if _, err := call(t, b, "read_new", bad); err == nil {
			t.Fatalf("accepted %v", bad)
		}
	}
}

// Messages stored before arrival numbers existed are numbered once, in stored order.
func TestArrivalOrderBackfill(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "chats.db")
	db, _ := openDB(path)
	st, err := openStore(ctx, db)
	if err != nil {
		t.Fatal(err)
	}
	_, _ = st.Insert(ctx, budi, Msg{ID: "a", TS: 20, Text: "x"})
	_, _ = st.Insert(ctx, budi, Msg{ID: "b", TS: 10, Text: "y"})
	// As an older version left it: no trigger, no counter, no numbers.
	for _, q := range []string{`DROP TRIGGER messages_arrival`, `DROP TABLE arrivals`, `DELETE FROM meta WHERE k = 'arrivals'`} {
		if _, err := db.Exec(q); err != nil {
			t.Fatal(err)
		}
	}
	if st, err = openStore(ctx, db); err != nil {
		t.Fatal(err)
	}
	_, _ = st.Insert(ctx, budi, Msg{ID: "c", TS: 5, Text: "z"})
	got, next, _, err := st.Arrived(ctx, 0, nil, true, 10)
	if err != nil || len(got) != 3 || got[0].ID != "a" || got[1].ID != "b" || got[2].ID != "c" || next != 3 {
		t.Fatalf("backfill: %v next=%d %+v", err, next, got)
	}
}

func TestAgentWhoamiAndMentions(t *testing.T) {
	b, _ := agentBridge(t)
	if _, err := call(t, b, "whoami", map[string]any{}); err == nil || !strings.Contains(err.Error(), "no WhatsApp account") {
		t.Fatalf("whoami unlinked: %v", err)
	}
	me := types.NewJID("62899", types.DefaultUserServer)
	me.Device = 3
	b.cli = whatsmeow.NewClient(&store.Device{ID: &me, LID: types.NewJID("777", types.HiddenUserServer), PushName: "Benny"}, nil)
	res, err := call(t, b, "whoami", map[string]any{})
	if err != nil || string(res) != `{"jid":"62899@s.whatsapp.net","lid":"777@lid","name":"Benny"}` {
		t.Fatalf("whoami: %v %s", err, res)
	}
	if _, err := call(t, b, "whoami", map[string]any{"x": 1}); err == nil {
		t.Fatal("whoami took an unknown argument")
	}
	// A tag by LID counts as a mention of the user; a tag of someone else doesn't.
	m := Msg{ID: "g3", TS: time.Now().Unix(), Text: "@777 cek", Sender: "62813@s.whatsapp.net"}
	b.applyContext(&m, &waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: proto.String("@777 cek"),
		ContextInfo: &waE2E.ContextInfo{MentionedJID: []string{"777@lid"}}}})
	// Stored and read back, as read_messages and read_new do.
	_, _ = b.store.Insert(b.ctx, group, m)
	stored, _ := b.store.Get(b.ctx, group, "g3")
	c := Chat{JID: group, Name: "Tim Ops"}
	if got := b.toAgentMsg(c, *stored); !got.MentionsMe || len(got.MentionJIDs) != 1 || got.MentionJIDs[0] != "777@lid" {
		t.Fatalf("mention of me: %+v", got)
	}
	if got := b.toAgentMsg(c, Msg{ID: "g4", Text: "@Sari", MentionJIDs: []string{"62813@s.whatsapp.net"}}); got.MentionsMe {
		t.Fatalf("mention of someone else: %+v", got)
	}
}

// Voice messages carry kind audio and their mimetype; old ones stored as text are marked once.
func TestAgentAudio(t *testing.T) {
	b, _ := agentBridge(t)
	m := contentOf(&waE2E.Message{AudioMessage: &waE2E.AudioMessage{Mimetype: proto.String("audio/ogg; codecs=opus"), PTT: proto.Bool(true)}})
	m.ID, m.TS = "v1", time.Now().Unix()
	_, _ = b.store.Insert(b.ctx, budi, m)
	_, _ = b.store.Insert(b.ctx, budi, Msg{ID: "v0", TS: time.Now().Unix() - 1, Text: "[Voice message]"})
	_ = b.store.SetMeta(b.ctx, "audio_kind", "")
	if err := b.store.audioKind(b.ctx); err != nil {
		t.Fatal(err)
	}
	var got struct {
		Messages []agentMsg `json:"messages"`
	}
	res, _ := call(t, b, "read_messages", map[string]any{"jid": budi, "limit": 2})
	_ = json.Unmarshal(res, &got)
	if len(got.Messages) != 2 {
		t.Fatalf("messages: %s", res)
	}
	old, voice := got.Messages[0], got.Messages[1]
	if old.Kind != kindAudio || old.Text != "[Voice message]" || voice.Kind != kindAudio || voice.Mime != "audio/ogg; codecs=opus" || voice.Text != "[Voice message]" {
		t.Fatalf("audio: %s", res)
	}
}

func TestAgentSearch(t *testing.T) {
	b, _ := agentBridge(t)
	res, err := call(t, b, "search_messages", map[string]any{"query": "INVOICE"}, "Ibu")
	if err != nil {
		t.Fatal(err)
	}
	var hits []struct {
		JID  string `json:"jid"`
		From string `json:"from"`
	}
	_ = json.Unmarshal(res, &hits)
	if len(hits) != 2 || hits[0].JID != group || hits[0].From != "Sari" || hits[1].JID != budi {
		t.Fatalf("hits: %s", res)
	}
	// LIKE wildcards in the query match literally.
	for q, want := range map[string]int{"100%": 1, "invoice_2": 1, "e_b": 0} {
		res, _ := call(t, b, "search_messages", map[string]any{"query": q})
		_ = json.Unmarshal(res, &hits)
		if len(hits) != want {
			t.Fatalf("%q: %d hits, want %d", q, len(hits), want)
		}
	}
}

func TestAgentDraft(t *testing.T) {
	b, out := agentBridge(t)
	if _, err := call(t, b, "draft_reply", map[string]any{"jid": budi, "text": "  siap mas  "}); err != nil {
		t.Fatal(err)
	}
	var ev map[string]string
	_ = json.Unmarshal(out.Bytes(), &ev)
	if ev["t"] != "draft" || ev["jid"] != budi || ev["text"] != "siap mas" {
		t.Fatalf("event: %s", out)
	}
	if _, err := call(t, b, "draft_reply", map[string]any{"jid": ibu, "text": "x"}, "Ibu"); err == nil {
		t.Fatal("drafted into a hidden chat")
	}
	b.offline = true
	if _, err := call(t, b, "draft_reply", map[string]any{"jid": budi, "text": "x"}); err != errAppClosed {
		t.Fatalf("offline draft: %v", err)
	}
}

func TestAgentSchedule(t *testing.T) {
	b, _ := agentBridge(t)
	at := time.Now().Add(time.Hour).Truncate(time.Second)
	if _, err := call(t, b, "schedule_message", map[string]any{"jid": budi, "text": "pagi mas", "at": at.Format(time.RFC3339)}); err != nil {
		t.Fatal(err)
	}
	items, _ := b.store.ListScheduled(b.ctx, "")
	if len(items) != 1 || items[0].JID != budi || items[0].At != at.Unix() || items[0].State != schedWaiting {
		t.Fatalf("scheduled: %+v", items)
	}
	for _, bad := range []string{time.Now().Add(-time.Minute).Format(time.RFC3339), "tomorrow at 8"} {
		if _, err := call(t, b, "schedule_message", map[string]any{"jid": budi, "text": "x", "at": bad}); err == nil {
			t.Fatalf("accepted at %q", bad)
		}
	}
}

// Tags an agent writes in a scheduled group message go out as real mentions.
func TestAgentScheduleTags(t *testing.T) {
	b, _ := agentBridge(t)
	args := func(jid, text string) map[string]any {
		return map[string]any{"jid": jid, "text": text, "at": time.Now().Add(time.Hour).Format(time.RFC3339)}
	}
	// Without the members a tag would go out as plain text: refuse, and queue nothing.
	if _, err := call(t, b, "schedule_message", args(group, "pagi @Ana")); err == nil {
		t.Fatal("scheduled a tag without the group's members")
	}
	if items, _ := b.store.ListScheduled(b.ctx, ""); len(items) != 0 {
		t.Fatalf("scheduled: %+v", items)
	}
	// Text without a tag needs no members.
	if _, err := call(t, b, "schedule_message", args(group, "kirim ke a@ana.id")); err != nil {
		t.Fatal(err)
	}
	b.testMembers = []member{{"1@lid", "Jordan"}, {"2@lid", "Jordan Lee"}, {"3@lid", "Ana"}}
	res, err := call(t, b, "schedule_message", args(group, "pagi @jordan lee dan @Ana"))
	if err != nil || !strings.Contains(string(res), "Tagged: Jordan Lee, Ana.") {
		t.Fatalf("%s %v", res, err)
	}
	items, _ := b.store.ListScheduled(b.ctx, "")
	for _, m := range items {
		if strings.HasPrefix(m.Text, "pagi") {
			wire, jids, _ := tagWire(m.Text, m.Mentions)
			if wire != "pagi @2 dan @3" || !reflect.DeepEqual(jids, []string{"2@lid", "3@lid"}) {
				t.Fatalf("wire %q %v", wire, jids)
			}
			return
		}
	}
	t.Fatalf("tagged message not stored: %+v", items)
}

// The MCP process reaches the running bridge over the socket.
func TestAgentSocket(t *testing.T) {
	b, _ := agentBridge(t)
	dir, err := os.MkdirTemp("", "wa") // a Unix socket path must stay short
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(dir)
	if _, ok, _ := callAgentSocket(dir, false, agentReq{Tool: "list_chats"}); ok {
		t.Fatal("reached a bridge that isn't there")
	}
	ln, err := b.serveAgents(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	if fi, _ := os.Stat(filepath.Join(dir, agentSock)); fi.Mode().Perm() != 0o600 {
		t.Fatalf("socket mode %v", fi.Mode().Perm())
	}
	if _, err := b.serveAgents(dir); err == nil {
		t.Fatal("a second bridge took over the socket")
	}
	res, ok, err := callAgentSocket(dir, false, agentReq{Tool: "list_chats", Hide: []string{"Budi"}})
	if !ok || err != nil || strings.Contains(string(res), budi) || !strings.Contains(string(res), ibu) {
		t.Fatalf("socket call: ok=%v err=%v %s", ok, err, res)
	}
	if _, _, err := callAgentSocket(dir, false, agentReq{Tool: "nope"}); err == nil {
		t.Fatal("unknown tool answered")
	}
	// The read-only socket reads but refuses to write.
	if fi, _ := os.Stat(filepath.Join(dir, agentROSock)); fi.Mode().Perm() != 0o600 {
		t.Fatalf("read-only socket mode %v", fi.Mode().Perm())
	}
	if _, _, err := callAgentSocket(dir, true, agentReq{Tool: "list_chats"}); err != nil {
		t.Fatalf("read-only read: %v", err)
	}
	for _, tool := range []string{"draft_reply", "schedule_message"} {
		args, _ := json.Marshal(map[string]any{"jid": budi, "text": "x", "at": time.Now().Add(time.Hour).Format(time.RFC3339)})
		if _, _, err := callAgentSocket(dir, true, agentReq{Tool: tool, Args: args}); err == nil || !strings.Contains(err.Error(), "read-only") {
			t.Fatalf("read-only %s: %v", tool, err)
		}
	}
	if items, _ := b.store.ListScheduled(b.ctx, ""); len(items) != 0 {
		t.Fatal("read-only socket scheduled a message")
	}
	// A request with a misspelled top-level field is refused.
	c, _ := net.Dial("unix", filepath.Join(dir, agentSock))
	_, _ = c.Write([]byte(`{"tool":"list_chats","arguments":{}}` + "\n"))
	var resp agentResp
	_ = json.NewDecoder(c).Decode(&resp)
	c.Close()
	if !strings.Contains(resp.Error, `unknown field "arguments"`) {
		t.Fatalf("misspelled request field: %+v", resp)
	}
}

func TestMCPServer(t *testing.T) {
	var got agentReq
	s := &mcpServer{hide: []string{"Ibu"}, call: func(r agentReq) (json.RawMessage, error) {
		got = r
		return json.RawMessage(`[]`), nil
	}}
	in := strings.Join([]string{
		`{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}`,
		`{"jsonrpc":"2.0","method":"notifications/initialized"}`,
		`{"jsonrpc":"2.0","id":2,"method":"tools/list"}`,
		`{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_chats","arguments":{"filter":"unread"}}}`,
		`{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"send_now","arguments":{}}}`,
		`{"jsonrpc":"2.0","id":5,"method":"bogus"}`,
	}, "\n")
	var out bytes.Buffer
	if err := s.serve(strings.NewReader(in), &out); err != nil {
		t.Fatal(err)
	}
	lines := strings.Split(strings.TrimSpace(out.String()), "\n")
	if len(lines) != 5 {
		t.Fatalf("want 5 answers (none for the notification), got %d:\n%s", len(lines), out.String())
	}
	var init struct {
		Result struct {
			ProtocolVersion string `json:"protocolVersion"`
		} `json:"result"`
	}
	_ = json.Unmarshal([]byte(lines[0]), &init)
	if init.Result.ProtocolVersion != "2025-06-18" {
		t.Fatalf("initialize: %s", lines[0])
	}
	var list struct {
		Result struct {
			Tools []mcpTool `json:"tools"`
		} `json:"result"`
	}
	_ = json.Unmarshal([]byte(lines[1]), &list)
	if len(list.Result.Tools) != 7 {
		t.Fatalf("tools: %s", lines[1])
	}
	if !strings.Contains(lines[2], `"isError":false`) || got.Tool != "list_chats" || string(got.Args) != `{"filter":"unread"}` || got.Hide[0] != "Ibu" {
		t.Fatalf("tools/call: %s, forwarded %+v", lines[2], got)
	}
	if !strings.Contains(lines[3], `"code":-32602`) || !strings.Contains(lines[4], `"code":-32601`) {
		t.Fatalf("errors: %s / %s", lines[3], lines[4])
	}

	// A read-only server neither lists nor calls the tools that write.
	s.readOnly, got = true, agentReq{}
	in = strings.Join([]string{
		`{"jsonrpc":"2.0","id":1,"method":"tools/list"}`,
		`{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"draft_reply","arguments":{"jid":"x","text":"y"}}}`,
	}, "\n")
	out.Reset()
	if err := s.serve(strings.NewReader(in), &out); err != nil {
		t.Fatal(err)
	}
	lines = strings.Split(strings.TrimSpace(out.String()), "\n")
	_ = json.Unmarshal([]byte(lines[0]), &list)
	for _, tool := range list.Result.Tools {
		if !readTool(tool.Name) {
			t.Fatalf("read-only server lists %s", tool.Name)
		}
	}
	if len(list.Result.Tools) != 5 || !strings.Contains(lines[1], `"code":-32602`) || got.Tool != "" {
		t.Fatalf("read-only: %s / %s, forwarded %+v", lines[0], lines[1], got)
	}
}

// With the app closed, read tools open the stores read-only and writes are refused.
func TestAgentOffline(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	if _, _, err := openOffline(dir); err == nil {
		t.Fatal("opened a folder with no data")
	}
	session, _ := openDB(filepath.Join(dir, "session.db"))
	if err := sqlstore.NewWithDB(session, "sqlite3", stderrLog{}).Upgrade(ctx); err != nil {
		t.Fatal(err)
	}
	chats, _ := openDB(filepath.Join(dir, "chats.db"))
	st, err := openStore(ctx, chats)
	if err != nil {
		t.Fatal(err)
	}
	_ = st.SetChatName(ctx, budi, "Budi")
	_, _ = st.Insert(ctx, budi, Msg{ID: "b1", TS: time.Now().Unix(), Text: "halo", Status: statusUnread})
	read := func(when string) *Bridge {
		b, closeAll, err := openOffline(dir)
		if err != nil {
			t.Fatalf("%s: %v", when, err)
		}
		defer closeAll()
		res, err := call(t, b, "read_messages", map[string]any{"jid": budi})
		if err != nil || !strings.Contains(string(res), "halo") {
			t.Fatalf("%s: %v %s", when, err, res)
		}
		return b
	}
	// The app is still open: its WAL holds the rows.
	read("app open")
	// The app closed cleanly: no WAL or shared-memory file is left.
	session.Close()
	chats.Close()
	if _, err := os.Stat(filepath.Join(dir, "chats.db-wal")); err == nil {
		t.Fatal("WAL left behind")
	}
	b := read("app closed")
	if _, err := call(t, b, "schedule_message", map[string]any{"jid": budi, "text": "x", "at": time.Now().Add(time.Hour).Format(time.RFC3339)}); err != errAppClosed {
		t.Fatalf("offline schedule: %v", err)
	}
}
