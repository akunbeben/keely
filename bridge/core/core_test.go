package core

import (
	"errors"
	"go/ast"
	"go/parser"
	"go/token"
	"reflect"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"
)

// The core takes the world as arguments. An import that could reach it, or a look at the clock,
// puts a decision back where it can't be tested.
func TestCoreIsPure(t *testing.T) {
	allowed := []string{"encoding/json", "errors", "fmt", "html", "net/url", "path", "regexp", "slices", "strings", "time", "unicode", "unicode/utf8"}
	pkgs, err := parser.ParseDir(token.NewFileSet(), ".", nil, 0)
	if err != nil {
		t.Fatal(err)
	}
	for name, f := range pkgs["core"].Files {
		if strings.HasSuffix(name, "_test.go") {
			continue
		}
		for _, imp := range f.Imports {
			if path, _ := strconv.Unquote(imp.Path.Value); !slices.Contains(allowed, path) {
				t.Errorf("%s imports %s", name, path)
			}
		}
		ast.Inspect(f, func(n ast.Node) bool {
			if s, ok := n.(*ast.SelectorExpr); ok {
				if x, ok := s.X.(*ast.Ident); ok && x.Name == "time" && slices.Contains([]string{"Now", "Since", "Until", "Sleep", "After", "Tick", "NewTimer", "NewTicker", "Local"}, s.Sel.Name) {
					t.Errorf("%s uses time.%s", name, s.Sel.Name)
				}
			}
			return true
		})
	}
}

const (
	budi  = "62811@s.whatsapp.net"
	group = "1203@g.us"
)

var facts = Facts{
	Me: Account{Phone: "62899", LID: "77700000", Name: "Benny"},
	People: map[string]Person{
		"62811":     {Name: "Budi"},
		"555000111": {Phone: "62811", Name: "Budi"},
		"555000222": {Phone: "62822"},
		"555000333": {},
	},
}

// One person is one chat, however WhatsApp names them.
func TestChatIsThePhoneNumber(t *testing.T) {
	for _, c := range []struct {
		ref  Ref
		chat string
		ok   bool
	}{
		{Ref{JID: budi}, budi, true},
		{Ref{JID: "555000111@lid"}, budi, true},
		{Ref{JID: "9@lid", Alt: budi}, budi, true},
		{Ref{JID: "555000333@lid"}, "555000333@lid", true},
		{Ref{JID: group}, group, true},
		{Ref{JID: "status@broadcast"}, "", false},
		{Ref{JID: "1@newsletter"}, "", false},
	} {
		if chat, ok := facts.Chat(c.ref); chat != c.chat || ok != c.ok {
			t.Errorf("%+v: %q %v", c.ref, chat, ok)
		}
	}
	for _, r := range []Ref{{JID: "9@lid", Alt: budi}, {JID: "9@lid"}, {JID: budi}} {
		if got := AccountJID(r, "62811"); got != budi {
			t.Errorf("account %+v: %s", r, got)
		}
	}
}

func TestChatName(t *testing.T) {
	for _, c := range []struct {
		chat Chat
		who  Contact
		want string
	}{
		{Chat{JID: budi, Name: "dari WA"}, Contact{Full: "Mas Budi", Push: "bud"}, "Mas Budi"},
		{Chat{JID: budi, Name: "dari WA"}, Contact{Push: "bud"}, "dari WA"},
		{Chat{JID: budi, Name: "+62∙∙11"}, Contact{Push: "bud"}, "bud"},
		{Chat{JID: budi}, Contact{}, "+62811"},
		{Chat{JID: "62899@s.whatsapp.net"}, Contact{Full: "Aku"}, "Benny (You)"},
		{Chat{JID: group, Name: "Tim Ops"}, Contact{}, "Tim Ops"},
	} {
		if got := ChatName(c.chat, c.who, facts.Me); got != c.want {
			t.Errorf("%+v: %q, want %q", c.chat, got, c.want)
		}
	}
}

func TestReceive(t *testing.T) {
	in := Incoming{ID: "m1", Chat: Ref{JID: group}, Sender: Ref{JID: "555000111@lid"}, TS: 5, PushName: "bud",
		Content: Msg{Text: "@77700000 @555000222 cek 100000000 @123456789"}, Tagged: []string{"77700000@lid", "555000222@lid"},
		QuoteID: "q1", Quote: Msg{Kind: KindImage, Text: "nota"}, QuoteFrom: "77700000@lid"}
	for _, u := range []string{"555000111", "77700000", "555000222", "123456789"} {
		if !slices.Contains(in.Refs(), u) {
			t.Errorf("Refs misses %s: %v", u, in.Refs())
		}
	}
	got := Receive(in, facts, "")
	want := Received{Do: Add, Chat: group, Msg: Msg{ID: "m1", TS: 5, Text: "@Benny @+62822 cek 100000000 @123456789", Sender: budi, SenderName: "Budi",
		Mentions: []string{"Benny", "+62822"}, MentionJIDs: []string{"77700000@lid", "555000222@lid"},
		QuoteID: "q1", QuoteText: "Photo: nota", QuoteFromMe: true}}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("got  %+v\nwant %+v", got, want)
	}

	dm := Incoming{ID: "m2", Chat: Ref{JID: budi}, Content: Msg{Kind: KindImage}}
	with := func(f func(*Incoming)) Incoming { i := dm; f(&i); return i }
	for name, c := range map[string]struct {
		in     Incoming
		active string
		check  func(Received) bool
	}{
		"unseen":          {dm, "", func(r Received) bool { return r.Msg.Status == StatusUnread && !r.Read && r.Fetch }},
		"in front of you": {dm, budi, func(r Received) bool { return r.Msg.Status == StatusRead && r.Read }},
		"mine":            {with(func(i *Incoming) { i.FromMe = true }), budi, func(r Received) bool { return r.Msg.Status == StatusSent && !r.Read }},
		"history":         {with(func(i *Incoming) { i.History = true }), budi, func(r Received) bool { return r.Msg.Status == StatusRead && !r.Read && !r.Fetch }},
		"my history": {with(func(i *Incoming) { i.History, i.FromMe, i.HistoryStatus = true, true, StatusDelivered }), "",
			func(r Received) bool { return r.Msg.Status == StatusDelivered }},
		"revoke":     {with(func(i *Incoming) { i.Revokes, i.Target = true, "m1" }), "", func(r Received) bool { return r.Do == Revoke && r.Target == "m1" }},
		"edit":       {with(func(i *Incoming) { i.Edits, i.Target, i.Content = true, "m1", Msg{Text: "baru"} }), "", func(r Received) bool { return r.Do == Edit && r.Text == "baru" }},
		"empty edit": {with(func(i *Incoming) { i.Edits, i.Content = true, Msg{} }), "", func(r Received) bool { return r.Do == Ignore }},
		"nothing":    {with(func(i *Incoming) { i.Content = Msg{} }), "", func(r Received) bool { return r.Do == Ignore }},
		"status":     {with(func(i *Incoming) { i.Chat.JID = "status@broadcast" }), "", func(r Received) bool { return r.Do == Ignore }},
	} {
		if r := Receive(c.in, facts, c.active); !c.check(r) {
			t.Errorf("%s: %+v", name, r)
		}
	}
}

func TestReceiptAndUnread(t *testing.T) {
	for _, c := range []struct {
		r      Receipt
		status int
		mine   bool
		ok     bool
	}{
		{Receipt{Got: true}, StatusDelivered, true, true},
		{Receipt{Read: true}, StatusRead, true, true},
		{Receipt{Played: true}, StatusRead, true, true},
		{Receipt{Read: true, Group: true}, StatusDelivered, true, true},
		{Receipt{Read: true, FromMe: true}, StatusRead, false, true},
		{Receipt{Got: true, FromMe: true}, StatusRead, false, false},
		{Receipt{}, 0, false, false},
	} {
		if s, mine, ok := c.r.Status(); ok != c.ok || (ok && (s != c.status || mine != c.mine)) {
			t.Errorf("%+v: %d %v %v", c.r, s, mine, ok)
		}
	}
	msgs := []Incoming{{ID: "a", TS: 1}, {ID: "b", TS: 3}, {ID: "me", TS: 4, FromMe: true}, {ID: "c", TS: 2}}
	if got := StillUnread(msgs, 2); !slices.Equal(got, []string{"b", "c"}) {
		t.Errorf("unread: %v", got)
	}
	if got := StillUnread(msgs, 9); len(got) != 3 {
		t.Errorf("more unread than messages: %v", got)
	}
}

// Text and files carry a reply and tags the same way, in the chat and on the wire.
func TestCompose(t *testing.T) {
	reply := &Msg{ID: "q1", Sender: "62822@s.whatsapp.net", SenderName: "Ana", Kind: KindVideo, Text: "demo"}
	for _, f := range []*File{nil, {Kind: KindImage, Name: "a.jpg", Path: "/m/a.jpg", W: 3, H: 2, Size: 9}, {Kind: KindDocument, Name: "a.pdf", Path: "/m/a.pdf", Size: 9}} {
		o := Compose(Draft{ID: "m1", TS: 5, Chat: group, Text: " cc @Ana ", Tags: []Member{{"1@lid", "Ana"}}, ReplyTo: reply, File: f}, facts.Me)
		if o.Wire != "cc @1" || !slices.Equal(o.Tagged, []string{"1@lid"}) || o.Quote.ID != "q1" || o.Quote.From != reply.Sender {
			t.Errorf("wire %v: %+v", f, o)
		}
		m := o.Msg
		if m.QuoteID != "q1" || m.QuoteText != "Video: demo" || m.QuoteName != "Ana" || !slices.Equal(m.Mentions, []string{"Ana"}) || !m.FromMe || m.Status != StatusPending {
			t.Errorf("shown %v: %+v", f, m)
		}
		switch {
		case f == nil && m.Text != "cc @Ana",
			f != nil && f.Kind == KindImage && (m.Text != "cc @Ana" || m.W != 3 || m.Size != 0),
			f != nil && f.Kind == KindDocument && (m.Text != "a.pdf" || m.Caption != "cc @Ana" || m.Size != 9):
			t.Errorf("content %v: %+v", f, m)
		}
	}
	if o := Compose(Draft{Chat: budi, Text: "x", ReplyTo: &Msg{ID: "q", FromMe: true}}, facts.Me); o.Quote.From != facts.Me.JID() || !o.Msg.QuoteFromMe {
		t.Errorf("a reply to yourself: %+v", o)
	}
	if o := Compose(Draft{Chat: budi, Text: "x", ReplyTo: &Msg{ID: "q"}}, facts.Me); o.Quote.From != budi {
		t.Errorf("a reply in a 1:1 chat: %+v", o)
	}
}

func TestCallMessage(t *testing.T) {
	for _, c := range []struct {
		c             Call
		text, caption string
		ok            bool
	}{
		{Call{Result: CallConnected, Secs: 135}, "Voice call", "2:15", true},
		{Call{Result: CallConnected, Incoming: true, Video: true, Secs: 3729}, "Video call", "1:02:09", true},
		{Call{Result: CallMissed, Incoming: true}, "Missed voice call", "", true},
		{Call{Result: CallMissed, Video: true}, "Video call", "No answer", true},
		{Call{Result: CallDeclined, Incoming: true}, "Declined voice call", "", true},
		{Call{Result: CallDeclined}, "Voice call", "Declined", true},
		{Call{Result: CallFailed, Incoming: true}, "Missed voice call", "", true},
		{Call{Result: CallFailed}, "Voice call", "Failed", true},
		{Call{Result: CallElsewhere, Incoming: true}, "Voice call", "Answered on another device", true},
		{Call{Result: CallOngoing}, "", "", false},
	} {
		if m, ok := c.c.Message(); m.Text != c.text || m.Caption != c.caption || ok != c.ok {
			t.Errorf("%+v: %q %q %v", c.c, m.Text, m.Caption, ok)
		}
	}
}

func TestChatActOutcome(t *testing.T) {
	for _, c := range []struct {
		a    ChatAct
		want Outcome
	}{
		{ChatAct{Do: PinChat, On: true, TS: 7}, Outcome{Flags: []Flag{{"pinned", 7}}}},
		{ChatAct{Do: PinChat, TS: 7}, Outcome{Flags: []Flag{{"pinned", 0}}}},
		{ChatAct{Do: ArchiveChat, On: true}, Outcome{Flags: []Flag{{"archived", 1}, {"pinned", 0}}}},
		{ChatAct{Do: ArchiveChat}, Outcome{Flags: []Flag{{"archived", 0}}}},
		{ChatAct{Do: MarkChat, On: true}, Outcome{Read: true}},
		{ChatAct{Do: MarkChat}, Outcome{Flags: []Flag{{"marked_unread", 1}}}},
		{ChatAct{Do: ClearChat}, Outcome{Delete: true}},
		{ChatAct{Do: "?"}, Outcome{}},
	} {
		if got := c.a.Outcome(); !reflect.DeepEqual(got, c.want) {
			t.Errorf("%+v: %+v", c.a, got)
		}
	}
}

// Who may do what to a scheduled message, in every state.
func TestScheduledRules(t *testing.T) {
	now := time.Unix(1000, 0)
	later, text := int64(5000), "baru"
	for _, c := range []struct {
		state                 string
		part                  int
		user, agent, withdraw error
	}{
		{SchedWaiting, 0, nil, nil, nil},
		{SchedMissed, 0, nil, nil, nil},
		{SchedFailed, 0, nil, nil, nil},
		{SchedFailed, 1, ErrPartSent, ErrPartSent, nil},
		{SchedUnknown, 0, nil, ErrMaybeSent, ErrMaybeSent},
		{SchedSending, 0, ErrSending, ErrSending, ErrSending},
	} {
		m := Scheduled{ID: "s", JID: budi, Text: "lama", Files: []string{"/a", "/b"}, Reply: "r", At: 4000, State: c.state, Part: c.part, Rev: 3}
		if got, err := m.Rewrite(Scheduled{Text: "x", At: later}); !errors.Is(err, c.user) || (err == nil && (got.State != SchedWaiting || got.ID != "s" || got.JID != budi || got.Rev != 3)) {
			t.Errorf("%s/%d user: %+v %v", c.state, c.part, got, err)
		}
		got, err := m.Revise(3, Revision{Text: &text, At: &later}, now)
		if !errors.Is(err, c.agent) || (err == nil && (got.Text != text || got.At != later || len(got.Files) != 2 || got.Reply != "r" || got.State != SchedWaiting || got.Rev != 3)) {
			t.Errorf("%s/%d agent: %+v %v", c.state, c.part, got, err)
		}
		if err := m.Seen(3); !errors.Is(err, c.withdraw) {
			t.Errorf("%s/%d withdraw: %v", c.state, c.part, err)
		}
		if err := m.Discard(); (err != nil) != (c.state == SchedSending) {
			t.Errorf("%s discard: %v", c.state, err)
		}
		if got, err := m.SendNow(now); (err != nil) != (c.state == SchedSending) || (err == nil && (got.At != 1000 || got.Part != c.part || got.State != SchedWaiting)) {
			t.Errorf("%s send now: %+v %v", c.state, got, err)
		}
	}
	m := Scheduled{Text: "a", At: 900, State: SchedMissed, Rev: 3}
	if _, err := m.Revise(2, Revision{Text: &text}, now); !errors.Is(err, ErrChanged) {
		t.Errorf("stale: %v", err)
	}
	if _, err := m.Revise(3, Revision{Text: &text}, now); !errors.Is(err, ErrPast) {
		t.Errorf("past: %v", err)
	}
	empty := " "
	if _, err := m.Revise(3, Revision{Text: &empty, At: &later}, now); !errors.Is(err, ErrEmpty) {
		t.Errorf("empty: %v", err)
	}
}

func TestScheduledClock(t *testing.T) {
	now := time.Unix(100_000, 0)
	grace := int64(SchedGrace / time.Second)
	for _, c := range []struct {
		at     int64
		online bool
		want   string
	}{
		{now.Unix() + 1, true, SchedWaiting},
		{now.Unix(), true, SchedSending},
		{now.Unix(), false, SchedWaiting},
		{now.Unix() - grace, true, SchedSending},
		{now.Unix() - grace - 1, true, SchedMissed},
		{now.Unix() - grace - 1, false, SchedMissed},
	} {
		next, changed := Scheduled{At: c.at, State: SchedWaiting}.Tick(now, c.online)
		if next.State != c.want || changed != (c.want != SchedWaiting) {
			t.Errorf("at %d online %v: %s %v", c.at-now.Unix(), c.online, next.State, changed)
		}
	}
	if _, changed := (Scheduled{State: SchedFailed}).Tick(now, true); changed {
		t.Error("a failed message went on its own")
	}
}

// After a crash: what WhatsApp took counts, what it may not have is for the user to check.
func TestScheduledRecover(t *testing.T) {
	two := Scheduled{Files: []string{"/a", "/b"}, State: SchedSending}
	between := two
	between.Part = 1
	if m := two.Sending("x").Recover(true); m.Part != 1 || m.State != SchedFailed || m.Done() {
		t.Errorf("first of two went: %+v", m)
	}
	if m := between.Sending("x").Recover(true); !m.Done() {
		t.Errorf("the last went: %+v", m)
	}
	if m := two.Sending("x").Recover(false); m.State != SchedUnknown || m.Part != 0 || m.MsgID != "" {
		t.Errorf("in flight: %+v", m)
	}
	if m := between.Recover(false); m.State != SchedFailed || m.Part != 1 {
		t.Errorf("between parts: %+v", m)
	}
	m := Scheduled{Text: "a", Reply: "r", Files: []string{"/a", "/b"}}
	if p := m.Next(); p.File != "/a" || p.Text != "a" || p.Reply != "r" {
		t.Error("the text and the reply go with the first file")
	}
	if p := m.Sent().Next(); p.File != "/b" || p.Text != "" || p.Reply != "" {
		t.Error("the second file repeats the text")
	}
}

// A forward goes first, then its text, quoting it.
func TestScheduledForward(t *testing.T) {
	now, later, text, none := time.Unix(1000, 0), int64(5000), "x", ""
	src := &Msg{ID: "m1", Kind: KindImage, Text: "nota", Media: []byte{1}}
	m, err := NewScheduled(Scheduled{JID: budi, Forward: src, At: 4000})
	if err != nil || m.Parts() != 1 || m.Next().Forward != src || !m.Sending("f1").Sent().Done() {
		t.Fatalf("%+v %v", m, err)
	}
	noted, err := NewScheduled(Scheduled{JID: budi, Forward: src, Text: "cek ini", Mentions: []Member{{"1@lid", "Ana"}}, At: 4000})
	if err != nil || noted.Parts() != 2 || noted.Next().Text != "" {
		t.Fatalf("with text: %+v %v", noted, err)
	}
	// Also when the app stopped between the two.
	for name, half := range map[string]Scheduled{"sent": noted.Sending("f1").Sent(), "recovered": noted.Sending("f1").Recover(true)} {
		if p := half.Next(); half.Done() || p.Forward != nil || p.Text != "cek ini" || p.Reply != "f1" || len(p.Tags) != 1 || !half.Sending("t1").Sent().Done() {
			t.Errorf("%s: %+v", name, half)
		}
	}
	for name, bad := range map[string]Scheduled{
		"with a file": {Forward: src, Files: []string{"/a"}}, "with a reply": {Forward: src, Reply: "q"},
		"deleted": {Forward: &Msg{Kind: KindRevoked}}, "a call": {Forward: &Msg{Kind: KindCall, Text: "Voice call"}},
		"media without details": {Forward: &Msg{Kind: KindAudio, Text: "[Voice message]"}}, "nothing": {Forward: &Msg{}},
	} {
		if _, err := NewScheduled(bad); err == nil {
			t.Errorf("scheduled a forward %s", name)
		}
	}
	if got, err := m.Rewrite(Scheduled{Text: "x", At: later}); err != nil || got.Forward != src || got.Text != "x" || got.At != later {
		t.Errorf("user: %+v %v", got, err)
	}
	if got, err := noted.Revise(0, Revision{Text: &none, At: &later}, now); err != nil || got.Forward != src || got.Parts() != 1 {
		t.Errorf("agent takes the text off: %+v %v", got, err)
	}
	if got, err := m.Revise(0, Revision{Text: &text}, now); err != nil || got.Parts() != 2 {
		t.Errorf("agent adds a text: %+v %v", got, err)
	}
}

func TestPlaceAndContactCard(t *testing.T) {
	if got := Place("Kantor", "Jl. Sudirman 1", -6.2, 106.8); got != "📍 Kantor\nJl. Sudirman 1\nhttps://maps.google.com/?q=-6.200000,106.800000" {
		t.Errorf("place = %q", got)
	}
	if got := Place("", "", 0, 0); got != "📍 Location" {
		t.Errorf("empty place = %q", got)
	}
	card := "BEGIN:VCARD\nVERSION:3.0\nFN:Sari\nitem1.TEL;waid=6281234567890:+62 812-3456-7890\nTEL;type=HOME:(021) 555 0100\nEND:VCARD"
	if got := ContactCard("Sari", card); got != "👤 Sari\n+6281234567890\n0215550100" {
		t.Errorf("card = %q", got)
	}
	if Clock(65) != "1:05" || Clock(0) != "" {
		t.Errorf("clock = %q, %q", Clock(65), Clock(0))
	}
}

func TestTallyAndToggle(t *testing.T) {
	line := "👍\x1f1@s.whatsapp.net\x1e❤️\x1fme\x1e👍\x1f2@s.whatsapp.net"
	got := Tally(ParseReacted(line))
	if len(got) != 2 || got[0] != (Reaction{Emoji: "👍", N: 2}) || got[1] != (Reaction{Emoji: "❤️", N: 1, Mine: true}) {
		t.Errorf("tally = %+v", got)
	}
	if Tally(ParseReacted("")) != nil {
		t.Error("no reactions should be nil")
	}
	if Toggle("👍", "👍") != "" || Toggle("👍", "❤️") != "❤️" || Toggle("", "👍") != "👍" {
		t.Error("toggle")
	}
}

// The same cases as local.rs: agents and the app must agree on who waits.
func TestLocalAgreesWithTheApp(t *testing.T) {
	const day = 86400
	now := int64(100 * day)
	c := Chat{JID: "a", LastTS: 100}
	l := Local{}
	if !l.Waiting(c, true, 200) {
		t.Error("someone waits")
	}
	l.Handled = map[string]int64{"a": 100}
	if l.Waiting(c, true, 200) || !l.Waiting(Chat{JID: "a", LastTS: 150}, true, 200) {
		t.Error("handled until a newer message")
	}
	l = Local{Snoozed: map[string]int64{"a": 500}}
	if l.Waiting(c, true, 400) || !l.Waiting(c, false, 500) {
		t.Error("a snoozed chat hides, then its reminder makes it wait")
	}
	asked := func(ago int64, text string) Chat {
		return Chat{JID: "b", LastFromMe: true, LastTS: now - ago, LastText: text}
	}
	l = Local{}
	if !l.Unanswered(asked(2*day, "sudah dicek kah mas?"), now) || l.Unanswered(asked(3600, "sudah?"), now) ||
		l.Unanswered(asked(2*day, "siap"), now) || l.Unanswered(asked(20*day, "sudah?"), now) {
		t.Error("unanswered")
	}
	got := ParseLocal([]byte(`{"muted":["g"],"snoozed":{"a":9},"saved":[{"jid":"a","id":"m","line":"cek","ts":1,"remind":5}],"snippets":{"x":"y"}}`))
	if !got.IsMuted("g") || got.RemindAt("a") != 9 || len(got.Saved) != 1 || *got.Saved[0].Remind != 5 {
		t.Errorf("read %+v", got)
	}
	if l := ParseLocal([]byte("{")); l.IsMuted("g") || len(l.Saved) != 0 {
		t.Error("a broken file is empty")
	}
}
