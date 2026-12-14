package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

type replyCase struct {
	name         string
	run          []runMsg
	wrote, group bool
	want         bool
}

func msg(text string) runMsg { return runMsg{text: text} }

func checkReplies(t *testing.T, r *replyMatch, cases []replyCase) {
	t.Helper()
	for _, c := range cases {
		if got := needsReply(c.run, c.wrote, c.group, r); got != c.want {
			t.Errorf("%s: got %v, want %v", c.name, got, c.want)
		}
	}
}

func TestNeedsReplyDefaults(t *testing.T) {
	r := defaultReplyRules.match("Sam Taylor")
	checkReplies(t, r, []replyCase{
		{"acknowledgement", []runMsg{msg("ok thanks!")}, true, false, false},
		{"thanks with name", []runMsg{msg("Thanks so much Sam")}, true, false, false},
		{"courtesy", []runMsg{msg("you're welcome")}, true, false, false},
		{"lone emoji", []runMsg{msg("❤")}, true, false, false},
		{"sticker", []runMsg{{kind: "sticker"}}, true, false, false},
		{"question", []runMsg{msg("is the server up?")}, true, false, true},
		{"question without mark", []runMsg{msg("how are things")}, true, false, true},
		{"ack after a question", []runMsg{msg("cool"), msg("can you check now")}, true, false, false},
		{"name alone", []runMsg{msg("Sam")}, true, false, true},
		{"photo", []runMsg{{kind: "image"}}, true, false, true},
		{"stranger notice", []runMsg{msg("Please complete your payment by Friday. Ignore this if you already paid.")}, false, false, false},
		{"stranger long", []runMsg{msg("Hello " + strings.Repeat("x", 300) + "?")}, false, false, false},
		{"stranger greeting", []runMsg{msg("Good morning, quick one about the invoice")}, false, false, true},
		{"stranger names you", []runMsg{msg("is this sam from the meetup")}, false, false, true},
		{"group chatter", []runMsg{msg("who deployed just now?")}, true, true, false},
		{"group answers you", []runMsg{{text: "done, all good", quoteMe: true}}, true, true, false},
		{"group asks you", []runMsg{{text: "can you check this", tagsMe: true}}, true, true, true},
		{"empty", nil, true, false, false},
	})
}

// The Indonesian example rules replace the defaults and keep their structure.
func TestNeedsReplyExampleRules(t *testing.T) {
	dir := t.TempDir()
	raw, err := os.ReadFile("../examples/reply-rules.id.json")
	if err != nil {
		t.Fatal(err)
	}
	os.WriteFile(filepath.Join(dir, replyRulesFile), raw, 0o600)
	rules, err := loadReplyRules(dir)
	if err != nil {
		t.Fatal(err)
	}
	r := rules.match("Budi Santoso")
	checkReplies(t, r, []replyCase{
		{"acknowledgement", []runMsg{msg("oke siap mas 🙏")}, true, false, false},
		{"thanks with name", []runMsg{msg("Makasih banyak mas Budi")}, true, false, false},
		{"courtesy", []runMsg{msg("sama sama mas")}, true, false, false},
		{"question", []runMsg{msg("mas, server nya sudah up?")}, true, false, true},
		{"emoji after a question", []runMsg{msg("❤"), msg("jadi besok?")}, true, false, false},
		{"report", []runMsg{msg("masih gagal kak")}, true, false, true},
		{"stranger notice", []runMsg{msg("Yth. pelanggan, tagihan bulan ini sudah terbit. Mohon segera melakukan pembayaran.")}, false, false, false},
		{"stranger greeting", []runMsg{msg("selamat siang perkenalkan saya andri")}, false, false, true},
		{"stranger asks", []runMsg{msg("ini dengan siapa ya?")}, false, false, true},
	})
}

func TestReplyRulesFile(t *testing.T) {
	dir := t.TempDir()
	if r, err := loadReplyRules(dir); err != nil || len(r.Acks) == 0 {
		t.Fatalf("no file: %v %v", r, err)
	}
	write := func(s string) { os.WriteFile(filepath.Join(dir, replyRulesFile), []byte(s), 0o600) }
	write(`{"names": ["boss man"]}`)
	r, err := loadReplyRules(dir)
	if err != nil || len(r.Acks) != len(defaultReplyRules.Acks) || !r.match("").calls("hey boss man") {
		t.Fatalf("a list given replaces only that list: %v %v", r, err)
	}
	write(`{"acks": ["(ok"]}`)
	if _, err := loadReplyRules(dir); err == nil {
		t.Fatal("a broken expression is an error")
	}
	write(`{acks}`)
	if _, err := loadReplyRules(dir); err == nil {
		t.Fatal("broken JSON is an error")
	}
}
