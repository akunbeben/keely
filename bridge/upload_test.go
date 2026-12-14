package main

import (
	"bytes"
	"image"
	"image/color"
	"image/jpeg"
	"testing"
)

func TestImageInfoMakesSmallPreview(t *testing.T) {
	src := image.NewRGBA(image.Rect(0, 0, 1600, 900))
	for x := 0; x < 1600; x++ {
		src.Set(x, 450, color.White)
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, src, nil); err != nil {
		t.Fatal(err)
	}
	w, h, thumb := imageInfo(buf.Bytes())
	if w != 1600 || h != 900 {
		t.Fatalf("size %dx%d", w, h)
	}
	cfg, _, err := image.DecodeConfig(bytes.NewReader(thumb))
	if err != nil || cfg.Width != 72 || cfg.Height != 40 {
		t.Fatalf("thumb %v %+v", err, cfg)
	}
}

func TestMimeOf(t *testing.T) {
	for name, want := range map[string]string{"a.JPG": "image/jpeg", "b.pdf": "application/pdf", "c.mp4": "video/mp4"} {
		if got := mimeOf(name, nil); got != want {
			t.Errorf("%s: got %s want %s", name, got, want)
		}
	}
}
