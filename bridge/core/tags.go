package core

import (
	"regexp"
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"
)

// TagWire turns "@Name" tags of `mentions` in text into the wire's "@<number>", with the JIDs
// and names tagged. The stored text keeps "@Name".
func TagWire(text string, mentions []Member) (wire string, jids, names []string) {
	wire = text
	for _, mb := range mentions {
		if !strings.Contains(text, "@"+mb.Name) {
			continue
		}
		wire = strings.ReplaceAll(wire, "@"+mb.Name, "@"+User(mb.JID))
		jids = append(jids, mb.JID)
		names = append(names, mb.Name)
	}
	return wire, jids, names
}

// FindTags finds "@Name" tags of members in text, as the composer does (find_tags in main.rs):
// ignoring case, longest names first so "@Jordan Lee" wins over "@Jordan". It returns the text
// with each tag spelled as the member's name, and the members tagged, longest names first, as
// TagWire replaces them in that order.
func FindTags(text string, members []Member) (string, []Member) {
	members = slices.DeleteFunc(slices.Clone(members), func(m Member) bool { return strings.TrimSpace(m.Name) == "" })
	slices.SortStableFunc(members, func(x, y Member) int {
		return utf8.RuneCountInString(y.Name) - utf8.RuneCountInString(x.Name)
	})
	tagged := make([]bool, len(members))
	var out strings.Builder
	prev := ' '
	for i := 0; i < len(text); {
		c, n := utf8.DecodeRuneInString(text[i:])
		if c == '@' && !wordRune(prev) {
			k := slices.IndexFunc(members, func(m Member) bool { return tagLen(text[i+1:], m.Name) > 0 })
			if k >= 0 {
				n += tagLen(text[i+1:], members[k].Name)
				out.WriteString("@" + members[k].Name)
				tagged[k] = true
				prev, _ = utf8.DecodeLastRuneInString(text[:i+n])
				i += n
				continue
			}
		}
		out.WriteString(text[i : i+n])
		prev = c
		i += n
	}
	var tags []Member
	for k, m := range members {
		if tagged[k] {
			tags = append(tags, m)
		}
	}
	return out.String(), tags
}

// tagLen is how many bytes of rest spell name, ignoring case, as a whole word; 0 when it doesn't.
func tagLen(rest, name string) int {
	end := 0
	for _, n := range name {
		c, size := utf8.DecodeRuneInString(rest[end:])
		if size == 0 || unicode.ToLower(c) != unicode.ToLower(n) {
			return 0
		}
		end += size
	}
	if next, size := utf8.DecodeRuneInString(rest[end:]); size > 0 && wordRune(next) {
		return 0
	}
	return end
}

func wordRune(r rune) bool { return unicode.IsLetter(r) || unicode.IsNumber(r) }

// tagStartRe matches an "@" that may start a tag: not one inside a word, such as an email address.
var tagStartRe = regexp.MustCompile(`(^|[^\pL\pN])@[^\s@]`)

// HasTag reports text that may tag someone, so it needs the group's members.
func HasTag(text string) bool { return tagStartRe.MatchString(text) }
