package main

import (
	"bytes"
	"errors"
	"image"
	"image/jpeg"
	_ "image/png"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/types"
	"google.golang.org/protobuf/proto"
)

// WhatsApp's own limits: media up to 100 MB on most clients, documents up to 2 GB. Keep it to
// what a linked device can upload in one piece without holding too much in memory.
const maxUpload = 100 << 20

// sendFile uploads a photo, video or other file and sends it, with an optional caption.
func (b *Bridge) sendFile(c command) {
	cli := b.client()
	to, err := types.ParseJID(c.JID)
	if cli == nil || err != nil || !cli.IsLoggedIn() {
		b.fail("Not connected. The file wasn't sent.")
		return
	}
	if err := b.sendFileAs(cli, to, c.Path, c.Text, c.Reply, c.Mentions, cli.GenerateMessageID()); err != nil {
		b.fail(err.Error())
	}
}

// checkUpload says why a file can't be sent, if it can't.
func checkUpload(path string) error {
	info, err := os.Stat(path)
	if err != nil || info.IsDir() {
		return errors.New("Can't open the file.")
	}
	if info.Size() > maxUpload {
		return errors.New("The file is over 100 MB.")
	}
	return nil
}

// sendFileAs sends a file as message `id` and returns once WhatsApp took it or refused it.
// Its error is a sentence for the user.
func (b *Bridge) sendFileAs(cli *whatsmeow.Client, to types.JID, path, caption, reply string, mentions []member, id string) error {
	chat := to.String()
	if err := checkUpload(path); err != nil {
		return err
	}
	data, err := os.ReadFile(path)
	if err != nil {
		return errors.New("Can't read the file.")
	}
	size := int64(len(data))
	name := filepath.Base(path)
	mt := mimeOf(name, data)
	kind := kindDocument
	switch {
	case mt == "image/jpeg" || mt == "image/png":
		kind = kindImage
	case strings.HasPrefix(mt, "video/mp4") || mt == "video/quicktime" || mt == "video/3gpp":
		kind = kindVideo
	}
	caption = strings.TrimSpace(caption)
	wire, tagged, names := tagWire(caption, mentions)
	// Keep a copy beside the downloaded media, so the bubble outlives the original file.
	local := b.mediaPath(chat, id, filepath.Ext(name))
	if err := os.WriteFile(local, data, 0o600); err != nil {
		return errors.New("Couldn't save the file.")
	}
	m := Msg{ID: id, FromMe: true, TS: time.Now().Unix(), Text: caption, Status: statusPending, Kind: kind, File: local, Mentions: names}
	if kind == kindDocument {
		m.Text = name
		m.Caption = caption
	}
	var thumb []byte
	if kind == kindImage {
		m.W, m.H, thumb = imageInfo(data)
	}
	if kind != kindImage {
		m.Size = size
	}

	// Show it at once as pending; the upload can take a while.
	if err := b.showOutgoing(chat, &m); err != nil {
		return err
	}

	appInfo := map[string]whatsmeow.MediaType{kindImage: whatsmeow.MediaImage, kindVideo: whatsmeow.MediaVideo, kindDocument: whatsmeow.MediaDocument}[kind]
	up, err := cli.Upload(b.ctx, data, appInfo)
	if err != nil {
		b.log.Warnf("upload: %v", err)
		b.markFailed(chat, id)
		return errors.New("Couldn't upload the file.")
	}
	var ci *waE2E.ContextInfo
	if reply != "" {
		ci, _ = b.quoteOf(cli, to, reply)
	}
	if len(tagged) > 0 {
		if ci == nil {
			ci = &waE2E.ContextInfo{}
		}
		ci.MentionedJID = tagged
	}
	var msg *waE2E.Message
	switch kind {
	case kindImage:
		im := &waE2E.ImageMessage{URL: &up.URL, DirectPath: &up.DirectPath, MediaKey: up.MediaKey, Mimetype: &mt,
			FileEncSHA256: up.FileEncSHA256, FileSHA256: up.FileSHA256, FileLength: &up.FileLength,
			Width: proto.Uint32(uint32(m.W)), Height: proto.Uint32(uint32(m.H)), JPEGThumbnail: thumb, ContextInfo: ci}
		if wire != "" {
			im.Caption = &wire
		}
		msg = &waE2E.Message{ImageMessage: im}
		m.media, _ = proto.Marshal(im)
	case kindVideo:
		vm := &waE2E.VideoMessage{URL: &up.URL, DirectPath: &up.DirectPath, MediaKey: up.MediaKey, Mimetype: &mt,
			FileEncSHA256: up.FileEncSHA256, FileSHA256: up.FileSHA256, FileLength: &up.FileLength, ContextInfo: ci}
		if wire != "" {
			vm.Caption = &wire
		}
		msg = &waE2E.Message{VideoMessage: vm}
		m.media, _ = proto.Marshal(vm)
	default:
		dm := &waE2E.DocumentMessage{URL: &up.URL, DirectPath: &up.DirectPath, MediaKey: up.MediaKey, Mimetype: &mt,
			FileEncSHA256: up.FileEncSHA256, FileSHA256: up.FileSHA256, FileLength: &up.FileLength,
			FileName: &name, Title: &name, ContextInfo: ci}
		if wire != "" {
			dm.Caption = &wire
		}
		msg = &waE2E.Message{DocumentMessage: dm}
		m.media, _ = proto.Marshal(dm)
	}
	_ = b.store.SetMedia(b.ctx, chat, id, m.media)
	if err := b.deliver(cli, to, id, msg); err != nil {
		return errors.New("The file wasn't sent.")
	}
	return nil
}

func (b *Bridge) markFailed(chat, id string) {
	if got, err := b.store.SetStatus(b.ctx, chat, id, statusFailed); err == nil && got != nil {
		b.emitMsg(chat, got)
	}
	b.markDirty()
}

func mimeOf(name string, data []byte) string {
	if t := mime.TypeByExtension(strings.ToLower(filepath.Ext(name))); t != "" {
		t, _, _ = strings.Cut(t, ";")
		return t
	}
	t, _, _ := strings.Cut(http.DetectContentType(data), ";")
	return t
}

// imageInfo returns a photo's size and the small JPEG preview WhatsApp shows before download.
func imageInfo(data []byte) (w, h int, thumb []byte) {
	img, _, err := image.Decode(bytes.NewReader(data))
	if err != nil {
		return 0, 0, nil
	}
	r := img.Bounds()
	w, h = r.Dx(), r.Dy()
	const side = 72
	tw, th := side, side*h/max(w, 1)
	if h > w {
		tw, th = side*w/max(h, 1), side
	}
	small := image.NewRGBA(image.Rect(0, 0, max(tw, 1), max(th, 1)))
	for y := 0; y < small.Bounds().Dy(); y++ {
		for x := 0; x < small.Bounds().Dx(); x++ {
			small.Set(x, y, img.At(r.Min.X+x*w/max(tw, 1), r.Min.Y+y*h/max(th, 1)))
		}
	}
	var buf bytes.Buffer
	if jpeg.Encode(&buf, small, &jpeg.Options{Quality: 60}) == nil {
		thumb = buf.Bytes()
	}
	return w, h, thumb
}
