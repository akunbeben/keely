package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"image"
	"image/color"
	"image/png"
	"net/http"
	"net/http/httptest"
	"os"
	"sync/atomic"
	"testing"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"google.golang.org/protobuf/proto"

	"keely/bridge/core"
)

func TestLinkPreviewFetchesCachesAndRetries(t *testing.T) {
	var pages, down atomic.Int32
	down.Store(1)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/post":
			pages.Add(1)
			if down.Load() == 1 {
				http.Error(w, "busy", http.StatusServiceUnavailable)
				return
			}
			w.Header().Set("Content-Type", "text/html; charset=utf-8")
			w.Write([]byte(`<meta property="og:title" content="Post"><meta property="og:description" content="About it"><meta property="og:image" content="/card.png">`))
		case "/card.png":
			img := image.NewRGBA(image.Rect(0, 0, 1200, 630))
			for i := range img.Pix {
				img.Pix[i] = 200
			}
			img.Set(0, 0, color.Black)
			png.Encode(w, img)
		}
	}))
	defer srv.Close()
	out := &bytes.Buffer{}
	b := &Bridge{ctx: context.Background(), log: stderrLog{module: "test"}, out: bufio.NewWriter(out), dataDir: t.TempDir()}
	link := srv.URL + "/post"

	// A failure says so and is not kept: asking again fetches again.
	b.sendLinkPreview(link)
	var ev map[string]any
	if err := json.Unmarshal(out.Bytes(), &ev); err != nil || ev["t"] != "link_preview" || ev["link"] != link || ev["failed"] != true {
		t.Fatalf("event %s, %v", out.Bytes(), err)
	}
	down.Store(0)
	p, err := b.linkPreview(link)
	if err != nil {
		t.Fatal(err)
	}
	if p.Title != "Post" || p.Description != "About it" || len(p.Thumb) == 0 || p.W != 720 || p.H != 378 {
		t.Fatalf("preview %+v", p.LinkPage)
	}
	if _, err := os.Stat(p.File); err != nil {
		t.Fatalf("picture for the composer: %v", err)
	}
	if again, _ := b.linkPreview(link); again != p || pages.Load() != 2 {
		t.Fatalf("not kept: %d page loads", pages.Load())
	}

	// The message carries the preview, and the wide picture once uploaded.
	o := core.Outgoing{Wire: "cek " + link}
	m := linkProto(o, link, p, &whatsmeow.UploadResponse{DirectPath: "/v/t", MediaKey: []byte{1}}, time.Unix(9, 0)).GetExtendedTextMessage()
	if m.GetText() != o.Wire || m.GetMatchedText() != link || m.GetTitle() != "Post" || m.GetDescription() != "About it" ||
		len(m.GetJPEGThumbnail()) == 0 || m.GetThumbnailDirectPath() != "/v/t" || m.GetThumbnailWidth() != 720 || m.GetMediaKeyTimestamp() != 9 {
		t.Fatalf("message %v", m)
	}
	if m := linkProto(o, link, p, nil, time.Unix(9, 0)).GetExtendedTextMessage(); m.GetThumbnailDirectPath() != "" || len(m.GetJPEGThumbnail()) == 0 {
		t.Fatalf("without upload %v", m)
	}
}

func TestLinkPreviewIsKeptOnTheMessage(t *testing.T) {
	b, _ := agentBridge(t)
	b.mediaDir = t.TempDir()
	ctx := context.Background()

	// A sent message keeps its preview and picture, as the bubble shows it.
	p := &linkPreview{LinkPage: core.LinkPage{Title: "Post", Description: "About it"}, Large: []byte{0xff, 0xd8, 1}}
	m := Msg{ID: "s1", FromMe: true, TS: 1, Text: "cek www.a.id"}
	b.giveLink(budi, &m, "www.a.id", p)
	if _, err := b.store.Insert(ctx, budi, m); err != nil {
		t.Fatal(err)
	}
	got, err := b.store.Get(ctx, budi, "s1")
	if err != nil || got.Link != "www.a.id" || got.LinkTitle != "Post" || got.LinkText != "About it" || got.Thumb == "" {
		t.Fatalf("stored %+v, %v", got, err)
	}
	if data, _ := os.ReadFile(got.Thumb); !bytes.Equal(data, p.Large) {
		t.Fatal("the picture wasn't saved")
	}

	// One sent before its preview loaded gets it later.
	if _, err := b.store.Insert(ctx, budi, Msg{ID: "s2", FromMe: true, TS: 2, Text: "www.a.id"}); err != nil {
		t.Fatal(err)
	}
	late := Msg{ID: "s2"}
	b.giveLink(budi, &late, "www.a.id", p)
	if got, err := b.store.SetLink(ctx, budi, late); err != nil || got.LinkTitle != "Post" || got.Text != "www.a.id" || got.Thumb == "" {
		t.Fatalf("set later %+v, %v", got, err)
	}

	// A received one shows the preview it carries.
	in := contentOf(&waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: proto.String("lihat https://b.id"),
		MatchedText: proto.String("https://b.id"), Title: proto.String("B"), JPEGThumbnail: []byte{1}}})
	if in.Link != "https://b.id" || in.LinkTitle != "B" || len(in.Preview) != 1 {
		t.Fatalf("received %+v", in)
	}
	if in := contentOf(&waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: proto.String("x"), MatchedText: proto.String("https://b.id")}}); in.Link != "" {
		t.Fatalf("a link without a preview: %+v", in)
	}
}
