package core

import (
	"path/filepath"
	"testing"
)

func TestAutoFetch(t *testing.T) {
	for _, c := range []struct {
		m    Msg
		want bool
	}{
		{Msg{Kind: KindImage}, true},
		{Msg{Kind: KindSticker}, true},
		{Msg{Kind: KindVideo, Size: 1 << 20}, true},
		{Msg{Kind: KindAudio, Size: AutoFetchMax}, true},
		{Msg{Kind: KindDocument, Size: AutoFetchMax + 1}, false},
		{Msg{Kind: KindVideo}, false}, // size unknown: it could be anything
		{Msg{Text: "hi"}, false},
		{Msg{Kind: KindRevoked}, false},
	} {
		if got := c.m.AutoFetch(); got != c.want {
			t.Errorf("AutoFetch(%s, %d) = %v, want %v", c.m.Kind, c.m.Size, got, c.want)
		}
	}
}

func TestMediaNames(t *testing.T) {
	if got := MediaName("628111@s.whatsapp.net", "3EB0/../x"); got != "628111_3EB0____x" {
		t.Errorf("MediaName = %q", got)
	}
	for ext, want := range map[string]string{".jfif": ".jfif", ".m4v": ".m4v", "": "", ".": "", ".a/b": "", ".tar.gz": "", ".averylongext": "", "jpg": ""} {
		if got := SafeExt(ext); got != want {
			t.Errorf("SafeExt(%q) = %q, want %q", ext, got, want)
		}
	}
}

func TestOutside(t *testing.T) {
	media := filepath.Join("/data", "keely", "media")
	for file, want := range map[string]bool{
		"":                            false,
		filepath.Join(media, "a.jpg"): false,
		filepath.Join("/data", "keely", "mediaX", "a.jpg"): true,
		filepath.Join("/data", "keely", "a.jpg"):           true,
		filepath.Join("/home", ".wacli", "media", "a.jpg"): true,
		media + "/../a.jpg":                                true,
	} {
		if got := Outside(file, media, string(filepath.Separator)); got != want {
			t.Errorf("Outside(%q) = %v, want %v", file, got, want)
		}
	}
}

func TestAdopt(t *testing.T) {
	if Adopt(false, false) != AdoptCopy || Adopt(true, true) != AdoptReuse || Adopt(true, false) != AdoptConflict {
		t.Error("Adopt: wrong decision")
	}
}

func TestOwns(t *testing.T) {
	me := Account{Phone: "628111"}
	if !me.Owns("") || !me.Owns("628111") || me.Owns("628222") {
		t.Error("Owns: wrong owner")
	}
}
