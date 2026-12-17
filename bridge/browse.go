package main

// What the app asks to look through the archive: older pages of a chat, the messages around
// one, a search across chats, and the contacts a new chat can start with.

import (
	"context"
	"sort"
	"strings"

	"go.mau.fi/whatsmeow/types"

	"keely/bridge/core"
)

const (
	// olderPage is how many messages one step back in a chat loads.
	olderPage = 300
	// aroundEach is how many messages load on each side of one jumped to.
	aroundEach = 150
	// searchLimit is how many messages a search shows.
	searchLimit = 60
	// galleryLimit is how many items a chat's gallery lists.
	galleryLimit = 300
)

// sendOlder sends the page of chat's messages before message `before`.
func (b *Bridge) sendOlder(chat, before string) {
	key, ok, err := b.store.Key(b.ctx, chat, before)
	if err != nil || !ok {
		b.emit(map[string]any{"t": "older", "jid": chat, "messages": []Msg{}, "more": false})
		return
	}
	msgs, more, err := b.store.Page(b.ctx, chat, nil, &key, olderPage)
	if err != nil {
		b.log.Errorf("older: %v", err)
		msgs, more = []Msg{}, false
	}
	b.emit(map[string]any{"t": "older", "jid": chat, "messages": msgs, "more": more})
	b.fetchMissing(chat, msgs)
}

// sendAround sends the messages around message `id` of a chat, which the app then shows in place
// of what it had: a search result or a quoted message from long ago.
func (b *Bridge) sendAround(chat, id string) {
	key, ok, err := b.store.Key(b.ctx, chat, id)
	m, _ := b.store.Get(b.ctx, chat, id)
	if err != nil || !ok || m == nil {
		b.fail("That message is no longer here.")
		return
	}
	before, _, err1 := b.store.Page(b.ctx, chat, nil, &key, aroundEach)
	after, newer, err2 := b.store.Page(b.ctx, chat, &key, nil, aroundEach)
	if err1 != nil || err2 != nil {
		b.fail("Couldn't load that message.")
		return
	}
	msgs := append(append(before, *m), after...)
	// newer: the chat goes on past these, so the app isn't at its end.
	b.emit(map[string]any{"t": "around", "jid": chat, "id": id, "messages": msgs, "newer": newer})
	b.fetchMissing(chat, msgs)
}

// hit is a message a search found, with the chat it is in.
type hit struct {
	JID  string `json:"jid"`
	Name string `json:"name"`
	Msg  Msg    `json:"msg"`
}

// search finds messages by their text, in one chat or in all of them, newest first.
func (b *Bridge) search(query, chat string) {
	query = strings.TrimSpace(query)
	out := []hit{}
	if query != "" {
		found, err := b.store.Search(b.ctx, searchFilter{query: query, chat: chat}, searchLimit, func(string) bool { return true })
		if err != nil {
			b.log.Errorf("search: %v", err)
		}
		names := map[string]string{}
		for _, f := range found {
			if _, ok := names[f.chat]; !ok {
				names[f.chat] = b.nameOf(f.chat)
			}
			out = append(out, hit{JID: f.chat, Name: names[f.chat], Msg: f.Msg})
		}
	}
	b.emit(map[string]any{"t": "found", "query": query, "jid": chat, "items": out})
}

// sendContacts sends the address book: who a new chat can start with by name.
func (b *Bridge) sendContacts() {
	cli := b.client()
	out := []member{}
	if cli != nil {
		for jid, info := range b.allContacts(cli) {
			if jid.Server != types.DefaultUserServer {
				continue
			}
			if name := contactOf(info).Name(); name != "" {
				out = append(out, member{JID: jid.String(), Name: name})
			}
		}
	}
	sort.Slice(out, func(i, j int) bool { return strings.ToLower(out[i].Name) < strings.ToLower(out[j].Name) })
	b.emit(map[string]any{"t": "contacts", "items": out})
}

// Gallery lists one part of a chat, newest first: its photos and videos, its documents, or the
// messages that hold a link.
func (s *Store) Gallery(ctx context.Context, chat, part string, limit int) ([]Msg, error) {
	cond := `kind IN (?, ?)`
	args := []any{chat, core.KindImage, core.KindVideo}
	switch part {
	case core.GalleryDocs:
		cond, args = `kind = ?`, []any{chat, core.KindDocument}
	case core.GalleryLinks:
		cond, args = `kind = '' AND (text LIKE '%http://%' OR text LIKE '%https://%')`, []any{chat}
	}
	rows, err := s.db.QueryContext(ctx, `SELECT `+msgCols+` FROM messages WHERE chat = ? AND `+cond+` ORDER BY ts DESC, rowid DESC LIMIT ?`, append(args, limit)...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Msg{}
	for rows.Next() {
		m, err := scanMsg(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, m)
	}
	return out, rows.Err()
}

// sendGallery sends one part of a chat's gallery.
func (b *Bridge) sendGallery(chat, part string) {
	msgs, err := b.store.Gallery(b.ctx, chat, part, galleryLimit)
	if err != nil {
		b.log.Errorf("gallery: %v", err)
		msgs = []Msg{}
	}
	b.emit(map[string]any{"t": "gallery", "jid": chat, "part": part, "items": msgs})
}
