package core

import (
	"slices"
	"strings"
)

// Me is how a reaction of the account itself is stored, whatever its number.
const Me = "me"

// Reacted is one person's reaction to a message.
type Reacted struct{ Emoji, Who string }

// Reaction is an emoji under a message, with how many gave it and whether the user did.
type Reaction struct {
	Emoji string `json:"emoji"`
	N     int    `json:"n"`
	Mine  bool   `json:"mine,omitempty"`
}

// Tally counts a message's reactions by emoji: the most given first, then as they came.
func Tally(all []Reacted) []Reaction {
	var out []Reaction
	for _, r := range all {
		if r.Emoji == "" {
			continue
		}
		i := slices.IndexFunc(out, func(o Reaction) bool { return o.Emoji == r.Emoji })
		if i < 0 {
			out = append(out, Reaction{Emoji: r.Emoji})
			i = len(out) - 1
		}
		out[i].N++
		out[i].Mine = out[i].Mine || r.Who == Me
	}
	slices.SortStableFunc(out, func(a, b Reaction) int { return b.N - a.N })
	return out
}

// reactedSep separates the reactions of one message in a stored line, and an emoji from who gave it.
const (
	reactedSep = "\x1e"
	whoSep     = "\x1f"
)

// ParseReacted reads a message's reactions as the store joins them.
func ParseReacted(line string) []Reacted {
	if line == "" {
		return nil
	}
	var out []Reacted
	for _, part := range strings.Split(line, reactedSep) {
		if emoji, who, ok := strings.Cut(part, whoSep); ok {
			out = append(out, Reacted{Emoji: emoji, Who: who})
		}
	}
	return out
}

// Toggle is the reaction to send when the user picks `emoji` on a message they reacted to with
// `mine` ("" for none): the same one again takes it back, which WhatsApp sends as "".
func Toggle(mine, emoji string) string {
	if mine == emoji {
		return ""
	}
	return emoji
}

// MentionsMe reports a message that calls for the user by name: it tags them, or in a group it
// answers one of their messages.
func MentionsMe(m Msg, chat string, me Account) bool {
	if m.FromMe {
		return false
	}
	if IsGroup(chat) && m.QuoteFromMe {
		return true
	}
	return slices.ContainsFunc(m.MentionJIDs, func(j string) bool { return me.Is(User(j)) })
}

// The parts of a chat its gallery lists.
const (
	GalleryMedia = "media"
	GalleryDocs  = "docs"
	GalleryLinks = "links"
)
