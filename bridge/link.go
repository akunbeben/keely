package main

// Link previews: the card a link in the composer shows, and the preview a sent message carries.

import (
	"bytes"
	"crypto/sha1"
	"encoding/hex"
	"errors"
	"fmt"
	"image"
	"image/color"
	_ "image/gif"
	"image/jpeg"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/proto/waE2E"

	"keely/bridge/core"
)

// linkPreview is a fetched preview, kept for this run.
type linkPreview struct {
	core.LinkPage
	Thumb []byte // the small JPEG inside the message
	Large []byte // a bigger JPEG, uploaded for the wide card
	W, H  int    // Large's size
	File  string // Large on disk, for the composer
}

const (
	linkPageMax  = 1 << 20 // HTML read for the tags
	linkImageMax = 8 << 20
	linksKept    = 64
)

var linkHTTP = &http.Client{Timeout: 12 * time.Second}

// linkPreview returns the preview of a link as typed: from this run's cache, else fetched.
// A failure is not kept, so asking again tries again.
func (b *Bridge) linkPreview(typed string) (*linkPreview, error) {
	addr, ok := core.LinkURL(typed)
	if !ok {
		return nil, errors.New("not a web link")
	}
	b.mu.Lock()
	p := b.links[addr]
	b.mu.Unlock()
	if p != nil {
		return p, nil
	}
	p, err := b.fetchLink(addr)
	if err != nil {
		return nil, err
	}
	b.mu.Lock()
	if b.links == nil || len(b.links) >= linksKept {
		b.links = map[string]*linkPreview{}
	}
	b.links[addr] = p
	b.mu.Unlock()
	return p, nil
}

func (b *Bridge) fetchLink(addr string) (*linkPreview, error) {
	body, final, ctype, err := httpGet(addr, "text/html,application/xhtml+xml;q=0.9,*/*;q=0.5", linkImageMax)
	if err != nil {
		return nil, err
	}
	host := strings.TrimPrefix(final.Hostname(), "www.")
	p := &linkPreview{}
	var pic []byte
	if strings.HasPrefix(ctype, "image/") {
		// A link straight to a picture shows the picture.
		p.Title, pic = host, body
	} else {
		p.LinkPage = core.ParseLinkPage(string(body[:min(len(body), linkPageMax)]), final.String())
		if p.Empty() {
			return nil, errors.New("the page has no preview")
		}
		if p.Title == "" {
			p.Title = host
		}
		if p.Image != "" {
			// A picture that fails to load leaves a preview without one.
			pic, _, _, _ = httpGet(p.Image, "image/jpeg,image/png,image/gif;q=0.9,*/*;q=0.5", linkImageMax)
		}
	}
	if img, _, err := image.Decode(bytes.NewReader(pic)); err == nil {
		p.Thumb, _, _ = shrinkJPEG(img, 160, 70)
		p.Large, p.W, p.H = shrinkJPEG(img, 720, 80)
	}
	if len(p.Large) > 0 && b.dataDir != "" {
		sum := sha1.Sum([]byte(addr))
		file := filepath.Join(b.dataDir, "links", hex.EncodeToString(sum[:8])+".jpg")
		if os.MkdirAll(filepath.Dir(file), 0o700) == nil && os.WriteFile(file, p.Large, 0o600) == nil {
			p.File = file
		}
	}
	return p, nil
}

// httpGet reads up to `max` bytes of a web address, with the address it ended at after
// redirects and its content type.
func httpGet(addr, accept string, max int64) ([]byte, *url.URL, string, error) {
	req, err := http.NewRequest(http.MethodGet, addr, nil)
	if err != nil {
		return nil, nil, "", err
	}
	// Many sites give their preview tags only to link-preview clients like WhatsApp's.
	req.Header.Set("User-Agent", "WhatsApp/2.24 Keely")
	req.Header.Set("Accept", accept)
	resp, err := linkHTTP.Do(req)
	if err != nil {
		return nil, nil, "", err
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode > 299 {
		return nil, nil, "", fmt.Errorf("%s answered %s", resp.Request.URL.Host, resp.Status)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, max))
	ctype, _, _ := strings.Cut(resp.Header.Get("Content-Type"), ";")
	return body, resp.Request.URL, strings.ToLower(strings.TrimSpace(ctype)), err
}

// shrinkJPEG fits a picture within `side` pixels, averaging the pixels each one covers, and
// encodes it.
func shrinkJPEG(img image.Image, side, quality int) ([]byte, int, int) {
	r := img.Bounds()
	w, h := r.Dx(), r.Dy()
	if w == 0 || h == 0 {
		return nil, 0, 0
	}
	tw, th := w, h
	if w > side || h > side {
		if w >= h {
			tw, th = side, max(1, side*h/w)
		} else {
			tw, th = max(1, side*w/h), side
		}
	}
	out := image.NewRGBA(image.Rect(0, 0, tw, th))
	for y := range th {
		y0, y1 := r.Min.Y+y*h/th, r.Min.Y+max((y+1)*h/th, y*h/th+1)
		for x := range tw {
			x0, x1 := r.Min.X+x*w/tw, r.Min.X+max((x+1)*w/tw, x*w/tw+1)
			var sr, sg, sb, n uint64
			for sy := y0; sy < y1; sy++ {
				for sx := x0; sx < x1; sx++ {
					cr, cg, cb, ca := img.At(sx, sy).RGBA()
					// Transparent parts show on white, as WhatsApp shows them.
					sr += uint64(cr + 0xffff - ca)
					sg += uint64(cg + 0xffff - ca)
					sb += uint64(cb + 0xffff - ca)
					n++
				}
			}
			out.Set(x, y, color.RGBA64{R: uint16(min(sr/n, 0xffff)), G: uint16(min(sg/n, 0xffff)), B: uint16(min(sb/n, 0xffff)), A: 0xffff})
		}
	}
	var buf bytes.Buffer
	if jpeg.Encode(&buf, out, &jpeg.Options{Quality: quality}) != nil {
		return nil, 0, 0
	}
	return buf.Bytes(), tw, th
}

// sendLinkPreview answers the composer's ask for the preview of a link as typed.
func (b *Bridge) sendLinkPreview(typed string) {
	ev := map[string]any{"t": "link_preview", "link": typed}
	if p, err := b.linkPreview(typed); err != nil {
		b.log.Infof("link preview %s: %v", typed, err)
		ev["failed"] = true
	} else {
		ev["title"], ev["description"], ev["image"] = p.Title, p.Description, p.File
	}
	b.emit(ev)
}

// withPreview is the text message with the preview of `link`. The wide picture goes up first;
// if that fails, the preview keeps its small one.
func (b *Bridge) withPreview(cli *whatsmeow.Client, o core.Outgoing, link string, p *linkPreview) *waE2E.Message {
	var up *whatsmeow.UploadResponse
	if len(p.Large) > 0 {
		if r, err := cli.Upload(b.ctx, p.Large, whatsmeow.MediaLinkThumbnail); err == nil {
			up = &r
		} else {
			b.log.Warnf("link picture upload: %v", err)
		}
	}
	return linkProto(o, link, p, up, time.Now())
}

// cachedLink is the preview of a link as typed if this run fetched it, else nil.
func (b *Bridge) cachedLink(typed string) *linkPreview {
	addr, ok := core.LinkURL(typed)
	if !ok {
		return nil
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.links[addr]
}

// giveLink puts the preview of `link` on a sent message, its picture beside its media.
func (b *Bridge) giveLink(chat string, m *Msg, link string, p *linkPreview) {
	*m = m.WithLink(link, p.LinkPage)
	m.Preview = p.Large
	if len(m.Preview) == 0 {
		m.Preview = p.Thumb
	}
	if b.mediaDir != "" {
		b.saveThumb(chat, m)
	}
}
