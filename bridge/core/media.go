package core

import (
	"slices"
	"strings"
)

// AutoFetchMax is the largest video, document or voice message downloaded as it arrives. WhatsApp
// drops media from its servers after a while, so a file left for later may be gone.
const AutoFetchMax = 64 << 20

// AutoFetch reports media to download as soon as its message arrives. Larger files wait for a click.
func (m Msg) AutoFetch() bool {
	switch m.Kind {
	case KindImage, KindSticker:
		return true
	case KindVideo, KindDocument, KindAudio:
		return m.Size > 0 && m.Size <= AutoFetchMax
	}
	return false
}

// MediaName names a message's media file, without its extension. IDs come from the network, so
// only safe characters reach the file name.
func MediaName(chat, id string) string { return safeName(User(chat)) + "_" + safeName(id) }

func safeName(s string) string {
	return strings.Map(func(r rune) rune {
		if r >= 'a' && r <= 'z' || r >= 'A' && r <= 'Z' || r >= '0' && r <= '9' || r == '-' || r == '_' {
			return r
		}
		return '_'
	}, s)
}

// SafeExt keeps a short extension of letters and digits, and drops any other. Extensions of files
// from another archive go through it.
func SafeExt(ext string) string {
	if len(ext) < 2 || len(ext) > 9 || ext[0] != '.' || safeName(ext[1:]) != ext[1:] || strings.ContainsAny(ext[1:], "-_") {
		return ""
	}
	return ext
}

// Outside reports a stored media path that is not in the media folder: a file an imported archive
// still holds. `sep` is the system's path separator.
func Outside(file, mediaDir, sep string) bool {
	if file == "" {
		return false
	}
	rest, in := strings.CutPrefix(file, mediaDir+sep)
	return !in || slices.Contains(strings.Split(rest, sep), "..")
}

// Adoption is what to do with a file an imported archive holds, to give it a place in the media folder.
type Adoption int

const (
	AdoptCopy     Adoption = iota // copy it in, then point the message at the copy
	AdoptReuse                    // an earlier run copied it: only point the message at it
	AdoptConflict                 // another file has its place: leave the message as it is
)

// Adopt decides from the place a file would take: whether a file is there, and whether it has the
// same content.
func Adopt(taken, same bool) Adoption {
	switch {
	case !taken:
		return AdoptCopy
	case same:
		return AdoptReuse
	}
	return AdoptConflict
}

// Owns reports whether an archive kept for `owner`, a phone number, belongs to this account. An
// archive with no owner yet is anyone's.
func (a Account) Owns(owner string) bool { return owner == "" || owner == a.Phone }
