package main

import (
	"strings"

	"go.mau.fi/whatsmeow/proto/waE2E"
	"google.golang.org/protobuf/proto"
)

// contentOf turns a message into what the chat shows: text, or a photo or sticker to download
// with its caption. Other media show as a short label and caption. Kind and text both empty
// means the message shows nothing.
func contentOf(m *waE2E.Message) Msg {
	if m == nil {
		return Msg{}
	}
	if t := m.GetConversation(); t != "" {
		return Msg{Text: t}
	}
	if e := m.GetExtendedTextMessage(); e != nil {
		return Msg{Text: e.GetText()}
	}
	label := func(name, caption string) Msg {
		if caption = strings.TrimSpace(caption); caption != "" {
			return Msg{Text: name + " · " + caption}
		}
		return Msg{Text: name}
	}
	if img := m.GetImageMessage(); img != nil {
		media, _ := proto.Marshal(img)
		return Msg{Kind: kindImage, Text: img.GetCaption(), W: int(img.GetWidth()), H: int(img.GetHeight()),
			media: media, thumbData: img.GetJPEGThumbnail()}
	}
	if st := m.GetStickerMessage(); st != nil {
		media, _ := proto.Marshal(st)
		return Msg{Kind: kindSticker, W: int(st.GetWidth()), H: int(st.GetHeight()), media: media, thumbData: st.GetPngThumbnail()}
	}
	if v := m.GetVideoMessage(); v != nil {
		media, _ := proto.Marshal(v)
		return Msg{Kind: kindVideo, Text: v.GetCaption(), W: int(v.GetWidth()), H: int(v.GetHeight()),
			Size: int64(v.GetFileLength()), media: media, thumbData: v.GetJPEGThumbnail()}
	}
	if d := m.GetDocumentMessage(); d != nil {
		media, _ := proto.Marshal(d)
		name := d.GetFileName()
		if name == "" {
			name = d.GetTitle()
		}
		if name == "" {
			name = "Document"
		}
		return Msg{Kind: kindDocument, Text: name, Caption: d.GetCaption(), Size: int64(d.GetFileLength()),
			media: media, thumbData: d.GetJPEGThumbnail()}
	}
	if t := businessText(m); t != "" {
		return Msg{Text: t}
	}
	if a := m.GetAudioMessage(); a != nil {
		media, _ := proto.Marshal(a)
		return Msg{Kind: kindAudio, Text: "[Voice message]", Size: int64(a.GetFileLength()), media: media}
	}
	switch {
	case m.GetDocumentWithCaptionMessage() != nil:
		return contentOf(m.GetDocumentWithCaptionMessage().GetMessage())
	case m.GetLocationMessage() != nil:
		return Msg{Text: "[Location]"}
	case m.GetContactMessage() != nil:
		return label("[Contact]", m.GetContactMessage().GetDisplayName())
	}
	return Msg{}
}

func (m Msg) empty() bool { return m.Kind == "" && m.Text == "" }

// businessText reads the message kinds businesses and bots send (templates, buttons, lists,
// interactive cards) and polls, as WhatsApp shows them: bold title, body, italic footer.
func businessText(m *waE2E.Message) string {
	card := func(title, body, footer string) string {
		var parts []string
		if title = strings.TrimSpace(title); title != "" {
			parts = append(parts, "*"+title+"*")
		}
		if body = strings.TrimSpace(body); body != "" {
			parts = append(parts, body)
		}
		if footer = strings.TrimSpace(footer); footer != "" {
			parts = append(parts, "_"+footer+"_")
		}
		return strings.Join(parts, "\n\n")
	}
	if t := m.GetTemplateMessage(); t != nil {
		if h := t.GetHydratedTemplate(); h != nil {
			return card(h.GetHydratedTitleText(), h.GetHydratedContentText(), h.GetHydratedFooterText())
		}
		if h := t.GetHydratedFourRowTemplate(); h != nil {
			return card(h.GetHydratedTitleText(), h.GetHydratedContentText(), h.GetHydratedFooterText())
		}
		if i := t.GetInteractiveMessageTemplate(); i != nil {
			return card(i.GetHeader().GetTitle(), i.GetBody().GetText(), i.GetFooter().GetText())
		}
	}
	if i := m.GetInteractiveMessage(); i != nil {
		return card(i.GetHeader().GetTitle(), i.GetBody().GetText(), i.GetFooter().GetText())
	}
	if b := m.GetButtonsMessage(); b != nil {
		return card(b.GetText(), b.GetContentText(), b.GetFooterText())
	}
	if l := m.GetListMessage(); l != nil {
		return card(l.GetTitle(), l.GetDescription(), "")
	}
	if r := m.GetButtonsResponseMessage(); r != nil {
		return r.GetSelectedDisplayText()
	}
	if r := m.GetTemplateButtonReplyMessage(); r != nil {
		return r.GetSelectedDisplayText()
	}
	if r := m.GetListResponseMessage(); r != nil {
		return r.GetTitle()
	}
	if r := m.GetInteractiveResponseMessage(); r != nil {
		return r.GetBody().GetText()
	}
	poll := m.GetPollCreationMessage()
	if poll == nil {
		poll = m.GetPollCreationMessageV3()
	}
	if poll != nil {
		lines := []string{"📊 *" + poll.GetName() + "*"}
		for _, o := range poll.GetOptions() {
			lines = append(lines, "◦ "+o.GetOptionName())
		}
		return strings.Join(lines, "\n")
	}
	return ""
}
