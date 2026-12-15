package main

import (
	"testing"

	"go.mau.fi/whatsmeow/proto/waE2E"
	"google.golang.org/protobuf/proto"
)

// Businesses such as BPJS send template and interactive cards, not plain text.
func TestBusinessMessagesShowTheirText(t *testing.T) {
	tpl := &waE2E.Message{TemplateMessage: &waE2E.TemplateMessage{HydratedTemplate: &waE2E.TemplateMessage_HydratedFourRowTemplate{
		Title: &waE2E.TemplateMessage_HydratedFourRowTemplate_HydratedTitleText{HydratedTitleText: "Info"}, HydratedContentText: proto.String("Yth. Bapak/Ibu"), HydratedFooterText: proto.String("BPJS"),
	}}}
	if got := contentOf(tpl).Text; got != "*Info*\n\nYth. Bapak/Ibu\n\n_BPJS_" {
		t.Fatalf("template: %q", got)
	}
	inter := &waE2E.Message{InteractiveMessage: &waE2E.InteractiveMessage{Body: &waE2E.InteractiveMessage_Body{Text: proto.String("Pilih layanan")}}}
	if got := contentOf(inter).Text; got != "Pilih layanan" {
		t.Fatalf("interactive: %q", got)
	}
}

func TestTagWire(t *testing.T) {
	wire, jids, names := tagWire("cc @Jordan Lee @Ana", []member{{"62811@s.whatsapp.net", "Jordan Lee"}, {"123@lid", "Ana"}, {"9@lid", "Budi"}})
	if wire != "cc @62811 @123" || len(jids) != 2 || jids[1] != "123@lid" || names[0] != "Jordan Lee" {
		t.Fatalf("got %q %v %v", wire, jids, names)
	}
}

// The same cases as find_tags in main.rs.
func TestFindTags(t *testing.T) {
	ms := []member{{"1@lid", "Jordan"}, {"2@lid", "Jordan Lee"}, {"3@lid", "Ana"}}
	text, tags := findTags("halo @jordan lee dan @ana, cc @Jordan. mail a@ana.id @anas", ms)
	if text != "halo @Jordan Lee dan @Ana, cc @Jordan. mail a@ana.id @anas" {
		t.Fatalf("text %q", text)
	}
	if len(tags) != 3 || tags[0].JID != "2@lid" || tags[1].JID != "1@lid" || tags[2].JID != "3@lid" {
		t.Fatalf("tags %+v", tags)
	}
	if text, tags := findTags("harga @50rb", ms); text != "harga @50rb" || len(tags) != 0 {
		t.Fatalf("no tags: %q %+v", text, tags)
	}
}
