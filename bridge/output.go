package main

// WhatsApp as output: what the core composed, as the protos WhatsApp takes.

import (
	"errors"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/appstate"
	"go.mau.fi/whatsmeow/proto/waCommon"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/proto/waSyncAction"
	"go.mau.fi/whatsmeow/types"
	"google.golang.org/protobuf/proto"

	"keely/bridge/core"
)

// contextProto is the reply and tags a message carries, nil for none.
func contextProto(o core.Outgoing) *waE2E.ContextInfo {
	if o.Quote == nil && len(o.Tagged) == 0 {
		return nil
	}
	ci := &waE2E.ContextInfo{MentionedJID: o.Tagged}
	if q := o.Quote; q != nil {
		ci.StanzaID, ci.Participant = &q.ID, &q.From
		ci.QuotedMessage = &waE2E.Message{Conversation: &q.Msg.Text}
		var im waE2E.ImageMessage
		if q.Msg.Kind == core.KindImage && proto.Unmarshal(q.Msg.Media, &im) == nil {
			ci.QuotedMessage = &waE2E.Message{ImageMessage: &im}
		}
	}
	return ci
}

func textProto(o core.Outgoing) *waE2E.Message {
	if ci := contextProto(o); ci != nil {
		return &waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: &o.Wire, ContextInfo: ci}}
	}
	return &waE2E.Message{Conversation: &o.Wire}
}

// linkProto is a text message carrying the preview of `link`. `up` is the uploaded wide
// picture, nil for none.
func linkProto(o core.Outgoing, link string, p *linkPreview, up *whatsmeow.UploadResponse, at time.Time) *waE2E.Message {
	e := &waE2E.ExtendedTextMessage{Text: &o.Wire, MatchedText: &link, ContextInfo: contextProto(o),
		PreviewType: waE2E.ExtendedTextMessage_NONE.Enum(), JPEGThumbnail: p.Thumb}
	if p.Title != "" {
		e.Title = &p.Title
	}
	if p.Description != "" {
		e.Description = &p.Description
	}
	if up != nil {
		e.ThumbnailDirectPath, e.ThumbnailSHA256, e.ThumbnailEncSHA256 = &up.DirectPath, up.FileSHA256, up.FileEncSHA256
		e.MediaKey, e.MediaKeyTimestamp = up.MediaKey, proto.Int64(at.Unix())
		e.ThumbnailWidth, e.ThumbnailHeight = proto.Uint32(uint32(p.W)), proto.Uint32(uint32(p.H))
	}
	return &waE2E.Message{ExtendedTextMessage: e}
}

// fileProto is a message with an uploaded file, and the file's own part, to keep for forwarding
// and replies.
func fileProto(o core.Outgoing, up whatsmeow.UploadResponse, mime string, thumb []byte) (*waE2E.Message, []byte) {
	ci := contextProto(o)
	var caption *string
	if o.Wire != "" {
		caption = &o.Wire
	}
	var msg waE2E.Message
	var part proto.Message
	switch o.Msg.Kind {
	case core.KindImage:
		msg.ImageMessage = &waE2E.ImageMessage{URL: &up.URL, DirectPath: &up.DirectPath, MediaKey: up.MediaKey, Mimetype: &mime,
			FileEncSHA256: up.FileEncSHA256, FileSHA256: up.FileSHA256, FileLength: &up.FileLength, Caption: caption,
			Width: proto.Uint32(uint32(o.Msg.W)), Height: proto.Uint32(uint32(o.Msg.H)), JPEGThumbnail: thumb, ContextInfo: ci}
		part = msg.ImageMessage
	case core.KindVideo:
		msg.VideoMessage = &waE2E.VideoMessage{URL: &up.URL, DirectPath: &up.DirectPath, MediaKey: up.MediaKey, Mimetype: &mime,
			FileEncSHA256: up.FileEncSHA256, FileSHA256: up.FileSHA256, FileLength: &up.FileLength, Caption: caption, ContextInfo: ci}
		part = msg.VideoMessage
	default:
		msg.DocumentMessage = &waE2E.DocumentMessage{URL: &up.URL, DirectPath: &up.DirectPath, MediaKey: up.MediaKey, Mimetype: &mime,
			FileEncSHA256: up.FileEncSHA256, FileSHA256: up.FileSHA256, FileLength: &up.FileLength, Caption: caption,
			FileName: &o.Msg.Text, Title: &o.Msg.Text, ContextInfo: ci}
		part = msg.DocumentMessage
	}
	media, _ := proto.Marshal(part)
	return &msg, media
}

// forwardProto is a copy of a stored message, marked forwarded.
func forwardProto(src core.Msg) (*waE2E.Message, error) {
	ci := &waE2E.ContextInfo{IsForwarded: proto.Bool(true), ForwardingScore: proto.Uint32(1)}
	if src.Kind == "" && src.Text != "" {
		return &waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: &src.Text, ContextInfo: ci}}, nil
	}
	if len(src.Media) == 0 { // voice messages from older versions kept none
		return nil, errors.New("nothing to forward")
	}
	var msg waE2E.Message
	var err error
	switch src.Kind {
	case core.KindImage:
		msg.ImageMessage = &waE2E.ImageMessage{}
		err = proto.Unmarshal(src.Media, msg.ImageMessage)
		msg.ImageMessage.ContextInfo = ci
	case core.KindSticker:
		msg.StickerMessage = &waE2E.StickerMessage{}
		err = proto.Unmarshal(src.Media, msg.StickerMessage)
		msg.StickerMessage.ContextInfo = ci
	case core.KindVideo:
		msg.VideoMessage = &waE2E.VideoMessage{}
		err = proto.Unmarshal(src.Media, msg.VideoMessage)
		msg.VideoMessage.ContextInfo = ci
	case core.KindDocument:
		msg.DocumentMessage = &waE2E.DocumentMessage{}
		err = proto.Unmarshal(src.Media, msg.DocumentMessage)
		msg.DocumentMessage.ContextInfo = ci
	case core.KindAudio:
		msg.AudioMessage = &waE2E.AudioMessage{}
		err = proto.Unmarshal(src.Media, msg.AudioMessage)
		msg.AudioMessage.ContextInfo = ci
	default:
		err = errors.New("nothing to forward")
	}
	return &msg, err
}

// chatPatch is a chat action for the account's other devices. `last` is the chat's newest
// message, which says up to where it applies.
func chatPatch(chat types.JID, a core.ChatAct, last *core.Msg) appstate.PatchInfo {
	var ts time.Time
	var key *waCommon.MessageKey
	if last != nil {
		ts = time.Unix(last.TS, 0)
		key = &waCommon.MessageKey{RemoteJID: proto.String(chat.String()), FromMe: &last.FromMe, ID: &last.ID}
		if !last.FromMe {
			key.Participant = proto.String(chat.String())
		}
	}
	switch a.Do {
	case core.PinChat:
		return appstate.BuildPin(chat, a.On)
	case core.ArchiveChat:
		return appstate.BuildArchive(chat, a.On, ts, key)
	case core.MarkChat:
		return appstate.BuildMarkChatAsRead(chat, a.On, ts, key)
	case core.DeleteChat:
		return appstate.BuildDeleteChat(chat, ts, key, true)
	}
	return appstate.PatchInfo{Type: appstate.WAPatchRegularHigh, Mutations: []appstate.MutationInfo{{
		Index:   []string{appstate.IndexClearChat, chat.String(), "1", "0"},
		Version: 6,
		Value: &waSyncAction.SyncActionValue{ClearChatAction: &waSyncAction.ClearChatAction{
			MessageRange: &waSyncAction.SyncActionMessageRange{LastMessageTimestamp: proto.Int64(ts.Unix())},
		}},
	}}}
}
