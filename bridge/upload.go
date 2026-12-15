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

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/types"

	"keely/bridge/core"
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
	name := filepath.Base(path)
	mt := mimeOf(name, data)
	kind := core.KindDocument
	switch {
	case mt == "image/jpeg" || mt == "image/png":
		kind = core.KindImage
	case strings.HasPrefix(mt, "video/mp4") || mt == "video/quicktime" || mt == "video/3gpp":
		kind = core.KindVideo
	}
	// Keep a copy beside the downloaded media, so the bubble outlives the original file.
	local := b.mediaPath(chat, id, filepath.Ext(name))
	if err := os.WriteFile(local, data, 0o600); err != nil {
		return errors.New("Couldn't save the file.")
	}
	f := &core.File{Kind: kind, Name: name, Path: local, Size: int64(len(data))}
	var thumb []byte
	if kind == core.KindImage {
		f.W, f.H, thumb = imageInfo(data)
	}
	out := b.compose(core.Draft{ID: id, Chat: chat, Text: caption, Tags: mentions, File: f}, reply)

	// Show it at once as pending; the upload can take a while.
	if err := b.showOutgoing(chat, &out.Msg); err != nil {
		return err
	}
	media := map[string]whatsmeow.MediaType{core.KindImage: whatsmeow.MediaImage, core.KindVideo: whatsmeow.MediaVideo, core.KindDocument: whatsmeow.MediaDocument}[kind]
	up, err := cli.Upload(b.ctx, data, media)
	if err != nil {
		b.log.Warnf("upload: %v", err)
		b.markFailed(chat, id)
		return errors.New("Couldn't upload the file.")
	}
	msg, part := fileProto(out, up, mt, thumb)
	_ = b.store.SetMedia(b.ctx, chat, id, part)
	if err := b.deliver(cli, to, id, msg); err != nil {
		return errors.New("The file wasn't sent.")
	}
	return nil
}

func (b *Bridge) markFailed(chat, id string) {
	if got, err := b.store.SetStatus(b.ctx, chat, id, core.StatusFailed); err == nil && got != nil {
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
