package main

import (
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/store"
	"google.golang.org/protobuf/proto"

	"keely/bridge/core"
)

// uiBridge is an agentBridge whose UI answers each draft event with `answer`.
func uiBridge(t *testing.T, answer func(ev map[string]any) draftAnswer) *Bridge {
	t.Helper()
	b, _ := agentBridge(t)
	r, w := io.Pipe()
	b.out.Reset(w)
	t.Cleanup(func() { w.Close() })
	go func() {
		for dec := json.NewDecoder(r); ; {
			var ev map[string]any
			if dec.Decode(&ev) != nil {
				return
			}
			if ev["t"] == "draft" {
				a := answer(ev)
				b.draftDone(command{ID: ev["id"].(string), Draft: &a})
			}
		}
	}()
	return b
}

func TestAgentDraft(t *testing.T) {
	var ev map[string]any
	b := uiBridge(t, func(e map[string]any) draftAnswer { ev = e; return draftAnswer{Text: "siap mas", Rev: "r1"} })
	res, err := call(t, b, "draft_reply", map[string]any{"jid": budi, "text": "  siap mas  ", "reply_to": "b2"})
	if err != nil || !strings.Contains(string(res), `"rev":"r1"`) {
		t.Fatalf("%s %v", res, err)
	}
	if ev["op"] != "add" || ev["jid"] != budi || ev["text"] != "siap mas" || ev["reply"] != "b2" {
		t.Fatalf("event: %v", ev)
	}
	if _, err := call(t, b, "draft_reply", map[string]any{"jid": budi, "text": "x", "replace_rev": "r1"}); err != nil || ev["op"] != "replace" || ev["rev"] != "r1" {
		t.Fatalf("replace: %v %v", err, ev)
	}
	if _, err := call(t, b, "read_draft", map[string]any{"jid": budi}); err != nil || ev["op"] != "read" {
		t.Fatalf("read: %v %v", err, ev)
	}
	for name, bad := range map[string]map[string]any{
		"empty":                   {"jid": budi, "text": " "},
		"reply from another chat": {"jid": budi, "text": "x", "reply_to": "g1"},
		"relative file":           {"jid": budi, "files": []string{"a.pdf"}},
		"missing file":            {"jid": budi, "files": []string{"/nope/a.pdf"}},
	} {
		if _, err := call(t, b, "draft_reply", bad); err == nil {
			t.Fatalf("accepted: %s", name)
		}
	}
	if _, err := call(t, b, "draft_reply", map[string]any{"jid": ibu, "text": "x"}, "Ibu"); err == nil {
		t.Fatal("drafted into a hidden chat")
	}
	b.offline = true
	if _, err := call(t, b, "draft_reply", map[string]any{"jid": budi, "text": "x"}); err != errAppClosed {
		t.Fatalf("offline draft: %v", err)
	}
}

// A draft the UI refused is reported as refused, not as placed.
func TestAgentDraftRefused(t *testing.T) {
	b := uiBridge(t, func(map[string]any) draftAnswer { return draftAnswer{Error: "The user is editing"} })
	if _, err := call(t, b, "draft_reply", map[string]any{"jid": budi, "text": "x"}); err == nil || err.Error() != "The user is editing" {
		t.Fatalf("refused draft: %v", err)
	}
}

// Keely's own data never leaves as an attachment, except the media it downloaded.
func TestAgentFilesStayOutOfData(t *testing.T) {
	b, _ := agentBridge(t)
	data := t.TempDir()
	b.mediaDir = filepath.Join(data, "media")
	_ = os.MkdirAll(b.mediaDir, 0o700)
	secret, photo := filepath.Join(data, "session.db"), filepath.Join(b.mediaDir, "a.jpg")
	outside := filepath.Join(t.TempDir(), "b.pdf")
	link := filepath.Join(t.TempDir(), "c.pdf")
	for _, p := range []string{secret, photo, outside} {
		_ = os.WriteFile(p, []byte("x"), 0o600)
	}
	_ = os.Symlink(secret, link)
	for p, ok := range map[string]bool{secret: false, link: false, photo: true, outside: true} {
		if err := b.checkFiles([]string{p}); (err == nil) != ok {
			t.Fatalf("%s: %v", p, err)
		}
	}
}

type schedRes struct {
	Scheduled agentSched `json:"scheduled"`
}

func inOneHour() string { return time.Now().Add(time.Hour).Format(time.RFC3339) }

func scheduleOne(t *testing.T, b *Bridge, args map[string]any) agentSched {
	t.Helper()
	res, err := call(t, b, "schedule_message", args)
	if err != nil {
		t.Fatal(err)
	}
	var got schedRes
	_ = json.Unmarshal(res, &got)
	return got.Scheduled
}

func listScheduled(t *testing.T, b *Bridge, hide ...string) []agentSched {
	t.Helper()
	res, err := call(t, b, "list_scheduled", map[string]any{}, hide...)
	if err != nil {
		t.Fatal(err)
	}
	var out []agentSched
	_ = json.Unmarshal(res, &out)
	return out
}

func TestAgentUpdateScheduled(t *testing.T) {
	b, _ := agentBridge(t)
	b.schedDir = filepath.Join(t.TempDir(), "scheduled")
	b.testMembers = []member{{"3@lid", "Ana"}}
	src := filepath.Join(t.TempDir(), "a.pdf")
	_ = os.WriteFile(src, []byte("x"), 0o600)
	s := scheduleOne(t, b, map[string]any{"jid": group, "text": "pagi", "at": inOneHour(), "files": []string{src}, "reply_to": "g1"})
	later := time.Now().Add(2 * time.Hour).Truncate(time.Second)
	res, err := call(t, b, "update_scheduled", map[string]any{"id": s.ID, "rev": s.Rev, "text": "sore @ana"})
	if err != nil || !strings.Contains(string(res), "Tagged: Ana.") {
		t.Fatalf("%s %v", res, err)
	}
	// The agent's old rev no longer counts: someone changed the message since.
	if _, err := call(t, b, "update_scheduled", map[string]any{"id": s.ID, "rev": s.Rev, "text": "x"}); err == nil || !strings.Contains(err.Error(), "changed since") {
		t.Fatalf("stale rev: %v", err)
	}
	if _, err := call(t, b, "update_scheduled", map[string]any{"id": s.ID, "rev": s.Rev + 1, "at": later.Format(time.RFC3339)}); err != nil {
		t.Fatal(err)
	}
	m, _ := b.store.GetScheduled(b.ctx, s.ID)
	if m.Text != "sore @Ana" || m.At != later.Unix() || len(m.Mentions) != 1 || len(m.Files) != 1 || m.Reply != "g1" || m.State != core.SchedWaiting {
		t.Fatalf("after both edits: %+v", m)
	}
	if _, err := os.Stat(m.Files[0]); err != nil {
		t.Fatalf("the file went: %v", err)
	}
	// An edit in the app also makes the agent read again.
	b.scheduleCmd(command{C: "schedule_update", ID: s.ID, JID: group, Text: "malam", At: later.Unix(), Files: m.Files})
	if m, _ := b.store.GetScheduled(b.ctx, s.ID); m.Text != "malam" || len(m.Files) != 1 {
		t.Fatalf("the app's edit: %+v", m)
	}
	if _, err := call(t, b, "cancel_scheduled", map[string]any{"id": s.ID, "rev": s.Rev + 2}); err == nil {
		t.Fatal("cancelled over the user's edit")
	}
	if _, err := call(t, b, "cancel_scheduled", map[string]any{"id": s.ID, "rev": s.Rev + 3}); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(b.msgDir(s.ID)); !os.IsNotExist(err) || len(listScheduled(t, b)) != 0 {
		t.Fatal("a cancelled message left something behind")
	}
}

// A message that is going out, or may have gone, is out of the agent's hands.
func TestAgentScheduledStates(t *testing.T) {
	b, _ := agentBridge(t)
	for state, ok := range map[string]bool{core.SchedWaiting: true, core.SchedMissed: true, core.SchedFailed: true, core.SchedSending: false, core.SchedUnknown: false} {
		for _, tool := range []string{"update_scheduled", "cancel_scheduled"} {
			id := tool + state
			_ = b.store.AddScheduled(b.ctx, Scheduled{ID: id, JID: budi, Text: "pagi", At: time.Now().Unix() + 3600, State: state})
			args := map[string]any{"id": id, "rev": 0}
			if tool == "update_scheduled" {
				args["text"] = "siang"
			}
			if _, err := call(t, b, tool, args); (err == nil) != ok {
				t.Fatalf("%s while %s: %v", tool, state, err)
			}
		}
	}
	// A missed message needs a new time before it waits again.
	_ = b.store.AddScheduled(b.ctx, Scheduled{ID: "late", JID: budi, Text: "pagi", At: 100, State: core.SchedMissed})
	if _, err := call(t, b, "update_scheduled", map[string]any{"id": "late", "rev": 0, "text": "siang"}); err == nil || !strings.Contains(err.Error(), "new at") {
		t.Fatalf("missed without a time: %v", err)
	}
	// Some files went: it can stop, but not change.
	_ = b.store.AddScheduled(b.ctx, Scheduled{ID: "half", JID: budi, Files: []string{"/a", "/b"}, At: 100, State: core.SchedFailed, Part: 1})
	if _, err := call(t, b, "update_scheduled", map[string]any{"id": "half", "rev": 0, "at": inOneHour()}); err == nil {
		t.Fatal("changed a message that partly went")
	}
	if res, err := call(t, b, "cancel_scheduled", map[string]any{"id": "half", "rev": 0}); err != nil || !strings.Contains(string(res), "1 of its 2 parts") {
		t.Fatalf("%s %v", res, err)
	}
}

// A scheduled forward keeps the message as it was, whatever happens to the original.
func TestAgentScheduleForward(t *testing.T) {
	b, _ := agentBridge(t)
	img, _ := proto.Marshal(&waE2E.ImageMessage{Caption: proto.String("invoice bulan ini"), DirectPath: proto.String("/x")})
	_ = b.store.SetMedia(b.ctx, group, "g1", img)
	args := func(jid, id string) map[string]any {
		return map[string]any{"jid": budi, "at": inOneHour(), "forward": map[string]any{"jid": jid, "id": id}}
	}
	s := scheduleOne(t, b, args(group, "g1"))
	if s.Forwards != "[photo] invoice bulan ini" || s.Text != "" {
		t.Fatalf("%+v", s)
	}
	_, _ = b.store.DeleteMsg(b.ctx, group, "g1")
	m, _ := b.store.GetScheduled(b.ctx, s.ID)
	if m.Forward == nil || m.Forward.Text != "invoice bulan ini" {
		t.Fatalf("stored: %+v", m)
	}
	msg, err := forwardProto(*m.Forward)
	if im := msg.GetImageMessage(); err != nil || im.GetDirectPath() != "/x" || !im.GetContextInfo().GetIsForwarded() {
		t.Fatalf("proto: %+v %v", msg, err)
	}
	if _, err := call(t, b, "update_scheduled", map[string]any{"id": s.ID, "rev": s.Rev, "text": "cek ini", "at": inOneHour()}); err != nil {
		t.Fatal(err)
	}
	if m, _ = b.store.GetScheduled(b.ctx, s.ID); m.Forward == nil || len(m.Forward.Media) == 0 || m.Text != "cek ini" || m.Parts() != 2 {
		t.Fatalf("after the edit: %+v", m)
	}
	with := args(budi, "b2")
	with["reply_to"] = "b1"
	for name, bad := range map[string]map[string]any{"gone": args(group, "g1"), "wrong chat": args(ibu, "b2"), "with a reply": with} {
		if _, err := call(t, b, "schedule_message", bad); err == nil {
			t.Fatalf("accepted: %s", name)
		}
	}
	if _, err := call(t, b, "schedule_message", args(ibu, "i1"), "Ibu"); err == nil || !strings.Contains(err.Error(), "unknown chat") {
		t.Fatalf("forwarded out of a hidden chat: %v", err)
	}
	b.scheduleCmd(command{C: "schedule_forward", JID: ibu, From: budi, ID: "b2", Text: "liat bu", At: time.Now().Unix() + 60})
	if got := listScheduled(t, b); got[0].JID != ibu || got[0].Text != "liat bu" || !strings.Contains(got[0].Forwards, "beres?") {
		t.Fatalf("from the app: %+v", got)
	}
}

func TestAgentScheduledHidesChats(t *testing.T) {
	b, _ := agentBridge(t)
	s := scheduleOne(t, b, map[string]any{"jid": ibu, "text": "rahasia", "at": inOneHour()})
	if got := listScheduled(t, b, "Ibu"); len(got) != 0 {
		t.Fatalf("hidden chat listed: %+v", got)
	}
	if _, err := call(t, b, "cancel_scheduled", map[string]any{"id": s.ID, "rev": s.Rev}, "Ibu"); err == nil || strings.Contains(err.Error(), "Ibu") {
		t.Fatalf("hidden chat: %v", err)
	}
	// A chat whose messages were deleted still shows what is scheduled for it.
	_, _ = b.store.DeleteUpTo(b.ctx, ibu, 0)
	if got := listScheduled(t, b); len(got) != 1 || got[0].Chat != "Ibu" {
		t.Fatalf("empty chat: %+v", got)
	}
	// With the app closed, a message past its time won't go by itself.
	_ = b.store.AddScheduled(b.ctx, Scheduled{ID: "late", JID: budi, Text: "pagi", At: 100, State: core.SchedWaiting})
	b.offline = true
	if got := listScheduled(t, b); got[0].ID != "late" || got[0].State != core.SchedMissed {
		t.Fatalf("offline: %+v", got)
	}
}

func TestAgentSearchFilters(t *testing.T) {
	b, _ := agentBridge(t)
	now := time.Now()
	for _, c := range []struct {
		args map[string]any
		ids  string
	}{
		{map[string]any{"from": "me"}, "b1"},
		{map[string]any{"from": "budi"}, "b2"},
		{map[string]any{"from": budi}, "b2"},
		{map[string]any{"from": "sari"}, "g1"},
		{map[string]any{"from": "62813@s.whatsapp.net"}, "g1"},
		{map[string]any{"kind": "image"}, "g1"},
		{map[string]any{"kind": "text", "query": "invoice"}, "i1 b2"},
		{map[string]any{"after": now.Add(-250 * time.Second).Format(time.RFC3339), "before": now.Add(-70 * time.Second).Format(time.RFC3339)}, "i1 b2"},
	} {
		res, err := call(t, b, "search_messages", c.args)
		var hits []chatMsg
		_ = json.Unmarshal(res, &hits)
		ids := []string{}
		for _, h := range hits {
			ids = append(ids, h.ID)
		}
		if err != nil || strings.Join(ids, " ") != c.ids {
			t.Fatalf("%v: got %v, want %s (%v)", c.args, ids, c.ids, err)
		}
	}
	for _, bad := range []map[string]any{{}, {"kind": "x"}, {"after": "kemarin"}} {
		if _, err := call(t, b, "search_messages", bad); err == nil {
			t.Fatalf("accepted %v", bad)
		}
	}
}

func TestAgentListChatsQueryAndStatus(t *testing.T) {
	b, _ := agentBridge(t)
	_ = b.store.SetFlag(b.ctx, budi, "archived", 1)
	for q, want := range map[string]string{"BUD": budi, "+62 811": budi, "ops": group, "62": "", "zzz": ""} {
		res, _ := call(t, b, "list_chats", map[string]any{"query": q})
		var chats []agentChat
		_ = json.Unmarshal(res, &chats)
		if (want == "" && len(chats) != 0) || (want != "" && (len(chats) != 1 || chats[0].JID != want)) {
			t.Fatalf("%q: %s", q, res)
		}
	}
	res, _ := call(t, b, "read_messages", map[string]any{"jid": budi})
	if strings.Count(string(res), `"status":"read"`) != 1 {
		t.Fatalf("only the user's own message has a status: %s", res)
	}
}

func TestAgentMembersAndMedia(t *testing.T) {
	b, _ := agentBridge(t)
	b.testMembers = []member{{"62813@s.whatsapp.net", "Sari"}}
	if res, err := call(t, b, "list_members", map[string]any{"jid": group}); err != nil || !strings.Contains(string(res), `"name":"Sari"`) {
		t.Fatalf("%s %v", res, err)
	}
	if _, err := call(t, b, "list_members", map[string]any{"jid": budi}); err == nil {
		t.Fatal("listed the members of a 1:1 chat")
	}
	if _, err := call(t, b, "download_media", map[string]any{"jid": budi, "id": "b2"}); err == nil || !strings.Contains(err.Error(), "no media") {
		t.Fatalf("text: %v", err)
	}
	if _, err := call(t, b, "download_media", map[string]any{"jid": group, "id": "g1"}); err == nil || !strings.Contains(err.Error(), "no download details") {
		t.Fatalf("no blob: %v", err)
	}
	file := filepath.Join(t.TempDir(), "a.jpg")
	_ = os.WriteFile(file, []byte("x"), 0o600)
	_, _ = b.store.SetFile(b.ctx, group, "g1", file)
	if res, err := call(t, b, "download_media", map[string]any{"jid": group, "id": "g1"}); err != nil || !strings.Contains(string(res), file) {
		t.Fatalf("on disk: %s %v", res, err)
	}
}

// A started chat is listed and takes a schedule before its first message. Deleting it ends that.
func TestStartedChatIsListed(t *testing.T) {
	b, _ := agentBridge(t)
	const baru = "62899@s.whatsapp.net"
	_ = b.store.StartChat(b.ctx, baru, time.Now().Unix())
	chats, _ := b.visibleChats(nil)
	if chats[0].JID != baru || chats[0].NeedsReply {
		t.Fatalf("chats: %+v", chats)
	}
	scheduleOne(t, b, map[string]any{"jid": baru, "text": "halo", "at": inOneHour()})
	_, _ = b.store.DeleteUpTo(b.ctx, baru, 0)
	if _, err := b.findChat(baru, nil); err == nil {
		t.Fatal("a deleted chat stayed")
	}
}

// Chats can be there before an account is linked, as after a wacli import.
func TestNamesWithoutAnAccount(t *testing.T) {
	b, _ := agentBridge(t)
	b.cli = whatsmeow.NewClient(&store.Device{}, nil)
	if chats, err := b.visibleChats(nil); err != nil || len(chats) != 3 {
		t.Fatalf("chats: %+v %v", chats, err)
	}
	if got := b.personName(core.Ref{JID: budi}, ""); got != "+62811" {
		t.Fatalf("name %q", got)
	}
}

// What the core composed reaches the proto whole, with a file or without.
func TestOutgoingProtos(t *testing.T) {
	b, _ := agentBridge(t)
	img, _ := proto.Marshal(&waE2E.ImageMessage{Caption: proto.String("invoice bulan ini")})
	_ = b.store.SetMedia(b.ctx, group, "g1", img)
	d := core.Draft{ID: "m1", Chat: group, Text: "cc @Ana", Tags: []member{{JID: "1@lid", Name: "Ana"}}}
	check := func(name string, ci *waE2E.ContextInfo, text string) {
		t.Helper()
		if text != "cc @1" || ci.GetStanzaID() != "g1" || ci.GetParticipant() != "62813@s.whatsapp.net" || len(ci.GetMentionedJID()) != 1 || ci.GetQuotedMessage().GetImageMessage() == nil {
			t.Errorf("%s: %q %+v", name, text, ci)
		}
	}
	msg := textProto(b.compose(d, "g1"))
	check("text", msg.GetExtendedTextMessage().GetContextInfo(), msg.GetExtendedTextMessage().GetText())
	for _, kind := range []string{core.KindImage, core.KindVideo, core.KindDocument} {
		d.File = &core.File{Kind: kind, Name: "a.bin"}
		out := b.compose(d, "g1")
		msg, part := fileProto(out, whatsmeow.UploadResponse{DirectPath: "/x"}, "a/b", nil)
		text := contentOf(msg).Text
		if kind == core.KindDocument {
			text = contentOf(msg).Caption
		}
		check(kind, contextOf(msg), text)
		if len(part) == 0 || out.Msg.QuoteID != "g1" {
			t.Errorf("%s: stored %+v", kind, out.Msg)
		}
	}
	d = core.Draft{ID: "m2", Chat: budi, Text: "polos"}
	if msg := textProto(b.compose(d, "")); msg.GetConversation() != "polos" {
		t.Errorf("plain text: %+v", msg)
	}
}

func TestOrganizeIsOptIn(t *testing.T) {
	has := func(s mcpServer) bool {
		for _, tool := range s.tools() {
			if tool.Name == "organize_chat" {
				return true
			}
		}
		return false
	}
	if has(mcpServer{}) || !has(mcpServer{organize: true}) || has(mcpServer{organize: true, readOnly: true}) {
		t.Fatal("organize_chat must need -organize, and never be read-only")
	}
	b, _ := agentBridge(t)
	if _, err := call(t, b, "organize_chat", map[string]any{"jid": budi, "action": "delete"}); err == nil || !strings.Contains(err.Error(), "action must be") {
		t.Fatalf("unknown action: %v", err)
	}
	if _, err := call(t, b, "organize_chat", map[string]any{"jid": budi, "action": "archive"}); err == nil || err.Error() != "Not connected." {
		t.Fatalf("offline archive: %v", err)
	}
}

// Agents see chats as the app does: local.json decides who waits, what's muted and mentioned.
func TestAgentSeesWhatKeelyKeeps(t *testing.T) {
	b, _ := agentBridge(t)
	b.dataDir = t.TempDir()
	now := time.Now().Unix()
	write := func(body string) {
		t.Helper()
		if err := os.WriteFile(filepath.Join(b.dataDir, "local.json"), []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	list := func(filter string) map[string]agentChat {
		t.Helper()
		res, err := call(t, b, "list_chats", map[string]any{"filter": filter})
		if err != nil {
			t.Fatal(err)
		}
		var chats []agentChat
		_ = json.Unmarshal(res, &chats)
		out := map[string]agentChat{}
		for _, c := range chats {
			out[c.JID] = c
		}
		return out
	}
	if waits := list("needs_reply"); len(waits) == 0 {
		t.Fatal("someone should wait for a reply")
	}
	// Every chat marked handled since its last message: nobody waits any more.
	handled := map[string]int64{budi: now, ibu: now, group: now}
	body, _ := json.Marshal(map[string]any{"handled": handled, "muted": []string{group}, "mentioned": []string{ibu}, "snoozed": map[string]int64{budi: now + 3600},
		"saved": []map[string]any{{"jid": budi, "id": "b2", "chat": "Budi", "line": "cek", "ts": now, "remind": now + 60}, {"jid": ibu, "id": "i1", "line": "x", "ts": now}}})
	write(string(body))
	if waits := list("needs_reply"); len(waits) != 0 {
		t.Fatalf("handled chats still wait: %v", waits)
	}
	all := list("all")
	if !all[group].Muted || all[budi].RemindAt == "" || !all[ibu].MentionsMe || all[budi].Muted {
		t.Fatalf("marks: %+v", all)
	}
	if m := list("mentions"); len(m) != 1 || m[ibu].JID == "" {
		t.Fatalf("mentions: %v", m)
	}
	// Saved messages, without the hidden chat's.
	raw, _ := json.Marshal(map[string]any{})
	res, err := b.agentCall(agentReq{Tool: "list_saved", Args: raw, Hide: []string{"Ibu"}}, false)
	var saved []agentSaved
	_ = json.Unmarshal(res, &saved)
	if err != nil || len(saved) != 1 || saved[0].ID != "b2" || saved[0].RemindAt == "" {
		t.Fatalf("saved: %s %v", res, err)
	}
}

// keep asks the app, which owns local.json, and checks what it asks first.
func TestAgentKeepAsksTheApp(t *testing.T) {
	b, _ := agentBridge(t)
	r, w := io.Pipe()
	b.out.Reset(w)
	t.Cleanup(func() { w.Close() })
	var got []map[string]any
	go func() {
		for dec := json.NewDecoder(r); ; {
			var ev map[string]any
			if dec.Decode(&ev) != nil {
				return
			}
			if ev["t"] == "local" {
				got = append(got, ev)
				b.localDone(command{ID: ev["req"].(string)})
			}
		}
	}()
	at := time.Now().Add(time.Hour).Truncate(time.Second)
	if _, err := call(t, b, "keep", map[string]any{"jid": budi, "action": "remind", "message_id": "b2", "at": at.Format(time.RFC3339)}); err != nil {
		t.Fatal(err)
	}
	ev := got[0]
	if ev["op"] != "remind" || ev["jid"] != budi || ev["id"] != "b2" || ev["line"] == "" || int64(ev["at"].(float64)) != at.Unix() {
		t.Fatalf("event %v", ev)
	}
	for name, bad := range map[string]map[string]any{
		"unknown action":  {"jid": budi, "action": "delete"},
		"save without id": {"jid": budi, "action": "save"},
		"past reminder":   {"jid": budi, "action": "remind", "at": time.Now().Add(-time.Hour).Format(time.RFC3339)},
		"hidden chat":     {"jid": "nobody@s.whatsapp.net", "action": "mute"},
		"unknown message": {"jid": budi, "action": "save", "message_id": "g1"},
	} {
		if _, err := call(t, b, "keep", bad); err == nil {
			t.Errorf("%s: accepted", name)
		}
	}
	if len(got) != 1 {
		t.Fatalf("a refused call reached the app: %v", got)
	}
}

func TestAgentReadsReactions(t *testing.T) {
	b, _ := agentBridge(t)
	if err := b.store.SetReaction(b.ctx, budi, "b2", core.Me, "👍", 1); err != nil {
		t.Fatal(err)
	}
	res, err := call(t, b, "read_messages", map[string]any{"jid": budi})
	if err != nil || !strings.Contains(string(res), `"reactions":[{"emoji":"👍","n":1,"mine":true}]`) {
		t.Fatalf("%s %v", res, err)
	}
	// react is offered only with -react, and refused while the app is closed.
	b.offline = true
	if _, err := call(t, b, "react", map[string]any{"jid": budi, "message_id": "b2", "emoji": "👍"}); err != errAppClosed {
		t.Fatalf("offline react: %v", err)
	}
	if slices.ContainsFunc((&mcpServer{}).tools(), func(t mcpTool) bool { return t.Name == "react" }) ||
		!slices.ContainsFunc((&mcpServer{react: true}).tools(), func(t mcpTool) bool { return t.Name == "react" }) {
		t.Fatal("react without -react")
	}
}
