package main

import "strings"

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
		text, names := b.resolveTags(f.text, names)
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
	out, _ := b.resolveTags(text, nil)
	return out
}
