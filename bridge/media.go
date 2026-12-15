package main

import (
	"os"
	"path/filepath"
	"strings"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"google.golang.org/protobuf/proto"

	"keely/bridge/core"
)

// mediaPath names a media file for a message. IDs come from the network, so only safe
// characters reach the file name.
func (b *Bridge) mediaPath(chat, id, ext string) string {
	safe := func(s string) string {
		return strings.Map(func(r rune) rune {
			if r >= 'a' && r <= 'z' || r >= 'A' && r <= 'Z' || r >= '0' && r <= '9' || r == '-' || r == '_' {
				return r
			}
			return '_'
		}, s)
	}
	user, _, _ := strings.Cut(chat, "@")
	return filepath.Join(b.mediaDir, safe(user)+"_"+safe(id)+ext)
}

// saveThumb writes the preview a photo carries, so the bubble shows something before the
// download finishes.
func (b *Bridge) saveThumb(chat string, m *Msg) {
	if len(m.Preview) == 0 {
		return
	}
	ext := ".thumb.jpg"
	if len(m.Preview) > 0 && m.Preview[0] == 0x89 {
		ext = ".thumb.png"
	}
	if m.Kind == core.KindSticker {
		ext = ".thumb.png"
	}
	path := b.mediaPath(chat, m.ID, ext)
	if err := os.WriteFile(path, m.Preview, 0o600); err != nil {
		b.log.Warnf("thumb: %v", err)
		return
	}
	m.Thumb = path
}

// fetch downloads a message's media once, in the background, and sends the
// updated message when the file is there.
func (b *Bridge) fetch(chat, id string) {
	key := chat + "/" + id
	b.mu.Lock()
	if b.fetching[key] || b.failed[key] {
		b.mu.Unlock()
		return
	}
	b.fetching[key] = true
	b.mu.Unlock()
	go func() {
		b.sem <- struct{}{}
		ok := false
		defer func() {
			<-b.sem
			b.mu.Lock()
			delete(b.fetching, key)
			if !ok {
				b.failed[key] = true
			}
			b.mu.Unlock()
		}()
		cli := b.client()
		kind, blob, err := b.store.Media(b.ctx, chat, id)
		if cli == nil || err != nil || len(blob) == 0 {
			return
		}
		var dm whatsmeow.DownloadableMessage
		ext := ".jpg"
		switch kind {
		case core.KindImage:
			var im waE2E.ImageMessage
			if proto.Unmarshal(blob, &im) != nil {
				return
			}
			if strings.Contains(im.GetMimetype(), "png") {
				ext = ".png"
			}
			dm = &im
		case core.KindSticker:
			var sm waE2E.StickerMessage
			if proto.Unmarshal(blob, &sm) != nil {
				return
			}
			ext = ".webp"
			dm = &sm
		case core.KindVideo:
			var vm waE2E.VideoMessage
			if proto.Unmarshal(blob, &vm) != nil {
				return
			}
			ext = ".mp4"
			dm = &vm
		case core.KindDocument:
			var d waE2E.DocumentMessage
			if proto.Unmarshal(blob, &d) != nil {
				return
			}
			ext = filepath.Ext(d.GetFileName())
			dm = &d
		case core.KindAudio:
			var am waE2E.AudioMessage
			if proto.Unmarshal(blob, &am) != nil {
				return
			}
			switch mime := am.GetMimetype(); {
			case strings.Contains(mime, "mpeg"):
				ext = ".mp3"
			case strings.Contains(mime, "mp4"), strings.Contains(mime, "aac"):
				ext = ".m4a"
			default:
				ext = ".ogg"
			}
			dm = &am
		default:
			return
		}
		data, err := cli.Download(b.ctx, dm)
		if err != nil {
			b.log.Warnf("download %s: %v", id, err)
			return
		}
		path := b.mediaPath(chat, id, ext)
		if err := os.WriteFile(path, data, 0o600); err != nil {
			b.log.Warnf("save %s: %v", id, err)
			return
		}
		ok = true
		if m, err := b.store.SetFile(b.ctx, chat, id, path); err == nil && m != nil {
			b.emitMsg(chat, m)
		}
	}()
}

// clearMedia deletes every downloaded file, after a logout.
func (b *Bridge) clearMedia() {
	entries, _ := os.ReadDir(b.mediaDir)
	for _, e := range entries {
		_ = os.Remove(filepath.Join(b.mediaDir, e.Name()))
	}
}
