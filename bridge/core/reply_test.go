package core

import (
	"encoding/json"
	"os"
	"strings"
	"testing"
)

type replyCase struct {
	name         string
	run          []RunMsg
	wrote, group bool
	want         bool
}

func msg(text string) RunMsg { return RunMsg{Text: text} }

func checkReplies(t *testing.T, r *Matcher, cases []replyCase) {
	t.Helper()
	for _, c := range cases {
		if got := NeedsReply(c.run, c.wrote, c.group, r); got != c.want {
			t.Errorf("%s: got %v, want %v", c.name, got, c.want)
		}
	}
}

func TestNeedsReplyDefaults(t *testing.T) {
	r := DefaultReplyRules.Match("Sam Taylor")
	checkReplies(t, r, []replyCase{
		{"acknowledgement", []RunMsg{msg("ok thanks!")}, true, false, false},
		{"thanks with name", []RunMsg{msg("Thanks so much Sam")}, true, false, false},
		{"courtesy", []RunMsg{msg("you're welcome")}, true, false, false},
		{"lone emoji", []RunMsg{msg("❤")}, true, false, false},
		{"sticker", []RunMsg{{Kind: "sticker"}}, true, false, false},
		{"question", []RunMsg{msg("is the server up?")}, true, false, true},
		{"question without mark", []RunMsg{msg("how are things")}, true, false, true},
		{"ack after a question", []RunMsg{msg("cool"), msg("can you check now")}, true, false, false},
		{"name alone", []RunMsg{msg("Sam")}, true, false, true},
		{"photo", []RunMsg{{Kind: "image"}}, true, false, true},
		{"stranger notice", []RunMsg{msg("Please complete your payment by Friday. Ignore this if you already paid.")}, false, false, false},
		{"stranger long", []RunMsg{msg("Hello " + strings.Repeat("x", 300) + "?")}, false, false, false},
		{"stranger greeting", []RunMsg{msg("Good morning, quick one about the invoice")}, false, false, true},
		{"stranger names you", []RunMsg{msg("is this sam from the meetup")}, false, false, true},
		{"group chatter", []RunMsg{msg("who deployed just now?")}, true, true, false},
		{"group answers you", []RunMsg{{Text: "done, all good", QuoteMe: true}}, true, true, false},
		{"group asks you", []RunMsg{{Text: "can you check this", TagsMe: true}}, true, true, true},
		{"empty", nil, true, false, false},
	})
}

// The Indonesian example rules replace the defaults and keep their structure.
func TestNeedsReplyExampleRules(t *testing.T) {
	raw, err := os.ReadFile("../../examples/reply-rules.id.json")
	if err != nil {
		t.Fatal(err)
	}
	var file ReplyRules
	if err := json.Unmarshal(raw, &file); err != nil {
		t.Fatal(err)
	}
	rules, err := DefaultReplyRules.Merge(file)
	if err != nil {
		t.Fatal(err)
	}
	r := rules.Match("Budi Santoso")
	checkReplies(t, r, []replyCase{
		{"acknowledgement", []RunMsg{msg("oke siap mas 🙏")}, true, false, false},
		{"thanks with name", []RunMsg{msg("Makasih banyak mas Budi")}, true, false, false},
		{"courtesy", []RunMsg{msg("sama sama mas")}, true, false, false},
		{"question", []RunMsg{msg("mas, server nya sudah up?")}, true, false, true},
		{"emoji after a question", []RunMsg{msg("❤"), msg("jadi besok?")}, true, false, false},
		{"report", []RunMsg{msg("masih gagal kak")}, true, false, true},
		{"stranger notice", []RunMsg{msg("Yth. pelanggan, tagihan bulan ini sudah terbit. Mohon segera melakukan pembayaran.")}, false, false, false},
		{"stranger greeting", []RunMsg{msg("selamat siang perkenalkan saya andri")}, false, false, true},
		{"stranger asks", []RunMsg{msg("ini dengan siapa ya?")}, false, false, true},
	})
}
