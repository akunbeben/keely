package main

import (
	"context"

	"go.mau.fi/whatsmeow/proto/waE2E"
	"google.golang.org/protobuf/proto"

	"keely/bridge/core"
)

// audioLengths gives, once, the voice messages stored before their length was kept the length
// their media part still holds.
func (s *Store) audioLengths(ctx context.Context) error {
	if s.Meta(ctx, "audio_lengths") != "" {
		return nil
	}
	rows, err := s.db.QueryContext(ctx, `SELECT chat, id, media FROM messages WHERE kind = ? AND caption = '' AND media IS NOT NULL`, core.KindAudio)
	if err != nil {
		return err
	}
	type length struct{ chat, id, caption string }
	var found []length
	for rows.Next() {
		var l length
		var media []byte
		var am waE2E.AudioMessage
		if rows.Scan(&l.chat, &l.id, &media) != nil || proto.Unmarshal(media, &am) != nil {
			continue
		}
		if l.caption = core.Clock(int64(am.GetSeconds())); l.caption != "" {
			found = append(found, l)
		}
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return err
	}
	for _, l := range found {
		if _, err := s.db.ExecContext(ctx, `UPDATE messages SET caption = ? WHERE chat = ? AND id = ?`, l.caption, l.chat, l.id); err != nil {
			return err
		}
	}
	return s.SetMeta(ctx, "audio_lengths", "1")
}

// quoteColons rewrites, once, the quotes of media stored as "Photo · caption" to the
// "Photo: caption" the app shows now.
func (s *Store) quoteColons(ctx context.Context) error {
	if s.Meta(ctx, "quote_colons") != "" {
		return nil
	}
	for _, label := range []string{"Photo", "Video", "Document"} {
		old := label + " · "
		if _, err := s.db.ExecContext(ctx, `UPDATE messages SET quote_text = ? || substr(quote_text, ?) WHERE quote_text LIKE ?`,
			label+": ", len([]rune(old))+1, old+"%"); err != nil {
			return err
		}
	}
	return s.SetMeta(ctx, "quote_colons", "1")
}
