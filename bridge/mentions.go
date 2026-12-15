package main

import (
	"regexp"
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"

	"go.mau.fi/whatsmeow/types"
)

// A tag in raw WhatsApp text: "@" and the tagged person's number or LID.
var mentionRe = regexp.MustCompile(`@(\d{8,})`)

// mentionName names the person a raw "@<digits>" tag points at, by phone number or LID.
// It reports false when the digits are an unknown LID, so the tag stays as it was.
func (b *Bridge) mentionName(user string) (string, bool) {
	if name, ok := b.ownName(user); ok {
		return name, true
	}
	jid := types.NewJID(user, types.DefaultUserServer)
	b.mu.Lock()
	pn, known := b.wacliLIDs[user]
	b.mu.Unlock()
	if known {
		if name, ok := b.ownName(pn); ok {
			return name, true
		}
		jid = types.NewJID(pn, types.DefaultUserServer)
	} else if cli := b.client(); cli != nil {
		if p, err := cli.Store.LIDs.GetPNForLID(b.ctx, types.NewJID(user, types.HiddenUserServer)); err == nil && !p.IsEmpty() {
			jid, known = p.ToNonAD(), true
		}
	}
	name := b.personName(jid, "")
	if name == phoneLabel(jid) {
		b.mu.Lock()
		if n := b.wacliNames[jid.User]; n != "" {
			name = n
		}
		b.mu.Unlock()
	}
	// Without a name or a known LID, "@<digits>" may be anything (an amount, a code, an unknown
	// LID): leave it as written.
	if name == phoneLabel(jid) && !known {
		return "", false
	}
	return strings.TrimLeft(name, "@"), true
}

// ownName names the account itself, by its phone number or LID, with its profile name.
func (b *Bridge) ownName(user string) (string, bool) {
	cli := b.client()
	if cli == nil || cli.Store.ID == nil || (user != cli.Store.ID.User && user != cli.Store.LID.User) {
		return "", false
	}
	if name := strings.TrimLeft(cli.Store.PushName, "@"); name != "" {
		return name, true
	}
	return "You", true
}

// resolveMentions turns raw "@<digits>" tags into "@Name", as WhatsApp shows them, and adds the
// names to `names` so the UI can highlight them.
func (b *Bridge) resolveMentions(text string, names []string) (string, []string) {
	if !strings.Contains(text, "@") {
		return text, names
	}
	out := mentionRe.ReplaceAllStringFunc(text, func(tag string) string {
		name, ok := b.mentionName(tag[1:])
		if !ok {
			return tag
		}
		names = append(names, name)
		return "@" + name
	})
	return out, names
}

// fixMentions resolves raw tags left in stored messages: imported history, or messages that
// arrived before a name was known.
func (b *Bridge) fixMentions() {
	rows, err := b.store.db.QueryContext(b.ctx, `SELECT chat, id, text, mentions, quote_text FROM messages
		WHERE (text GLOB '*@[0-9][0-9][0-9][0-9][0-9]*' AND kind IN ('', 'image', 'video'))
			OR quote_text GLOB '*@[0-9][0-9][0-9][0-9][0-9]*'`)
	if err != nil {
		return
	}
	type fix struct{ chat, id, text, mentions, quote string }
	var fixes []fix
	for rows.Next() {
		var f fix
		if rows.Scan(&f.chat, &f.id, &f.text, &f.mentions, &f.quote) != nil {
			continue
		}
		var names []string
		if f.mentions != "" {
			names = strings.Split(f.mentions, "\n")
		}
		text, names := b.resolveMentions(f.text, names)
		quote := b.plainMentions(f.quote)
		if text != f.text || quote != f.quote {
			fixes = append(fixes, fix{f.chat, f.id, text, strings.Join(names, "\n"), quote})
		}
	}
	rows.Close()
	for _, f := range fixes {
		_, _ = b.store.db.ExecContext(b.ctx, `UPDATE messages SET text = ?, mentions = ?, quote_text = ? WHERE chat = ? AND id = ?`,
			f.text, f.mentions, f.quote, f.chat, f.id)
	}
	if len(fixes) > 0 {
		b.log.Infof("resolved tags in %d messages", len(fixes))
		b.markDirty()
		b.mu.Lock()
		open := b.open
		b.mu.Unlock()
		b.sendHistory(open)
	}
}

func (b *Bridge) plainMentions(text string) string {
	out, _ := b.resolveMentions(text, nil)
	return out
}

// findTags finds "@Name" tags of members in text, as the composer does (find_tags in main.rs):
// ignoring case, longest names first so "@Jordan Lee" wins over "@Jordan". It returns the text
// with each tag spelled as the member's name, and the members tagged, longest names first, as
// tagWire replaces them in that order.
func findTags(text string, members []member) (string, []member) {
	members = slices.DeleteFunc(slices.Clone(members), func(m member) bool { return strings.TrimSpace(m.Name) == "" })
	slices.SortStableFunc(members, func(x, y member) int {
		return utf8.RuneCountInString(y.Name) - utf8.RuneCountInString(x.Name)
	})
	tagged := make([]bool, len(members))
	var out strings.Builder
	prev := ' '
	for i := 0; i < len(text); {
		c, n := utf8.DecodeRuneInString(text[i:])
		if c == '@' && !wordRune(prev) {
			k := slices.IndexFunc(members, func(m member) bool { return tagLen(text[i+1:], m.Name) > 0 })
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
	var tags []member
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
