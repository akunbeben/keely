package main

import (
	"context"
	"errors"
	"io"
	"net/http"
	"os"
	"strings"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/types"
)

// A picture is checked again after this long, or at once when WhatsApp says it changed.
const avatarFresh = 24 * time.Hour

var avatarHTTP = &http.Client{Timeout: 20 * time.Second}

// queueAvatars asks the avatar worker to check the chats whose picture is stale.
func (b *Bridge) queueAvatars(chats []Chat) {
	stale := time.Now().Add(-avatarFresh).Unix()
	for _, c := range chats {
		if c.AvatarAt < stale {
			b.queueAvatar(c.JID)
		}
	}
}

func (b *Bridge) queueAvatar(chat string) {
	b.mu.Lock()
	if b.avatarQueued[chat] {
		b.mu.Unlock()
		return
	}
	b.avatarQueued[chat] = true
	b.mu.Unlock()
	select {
	case b.avatarQ <- chat:
	default:
		b.mu.Lock()
		delete(b.avatarQueued, chat)
		b.mu.Unlock()
	}
}

// A queued person's picture, apart from a chat's: "face:" and their JID.
const facePrefix = "face:"

// queueFaces sends the pictures already known for the people who wrote `msgs` in a group,
// and asks the worker to check the stale ones.
func (b *Bridge) queueFaces(chat string, msgs []Msg) {
	if !strings.HasSuffix(chat, "@"+types.GroupServer) {
		return
	}
	stale := time.Now().Add(-avatarFresh).Unix()
	known := map[string]string{}
	for _, m := range msgs {
		if m.FromMe || m.Sender == "" {
			continue
		}
		if _, seen := known[m.Sender]; seen {
			continue
		}
		file, _, at := b.store.Face(b.ctx, m.Sender)
		known[m.Sender] = file
		if at < stale {
			b.queueAvatar(facePrefix + m.Sender)
		}
	}
	for jid, file := range known {
		if file == "" {
			delete(known, jid)
		}
	}
	if len(known) > 0 {
		b.emit(map[string]any{"t": "faces", "items": known})
	}
}

// avatarLoop fetches pictures one at a time, gently, so a long chat list doesn't flood WhatsApp.
func (b *Bridge) avatarLoop() {
	for key := range b.avatarQ {
		b.mu.Lock()
		delete(b.avatarQueued, key)
		b.mu.Unlock()
		if jid, ok := strings.CutPrefix(key, facePrefix); ok {
			if file, changed := b.fetchPicture(jid, "face_", b.store.Face, b.store.SetFace); changed {
				b.emit(map[string]any{"t": "faces", "items": map[string]string{jid: file}})
			}
		} else if _, changed := b.fetchPicture(key, "avatar_", b.chatAvatar, b.store.SetAvatar); changed {
			b.markDirty()
		}
		time.Sleep(250 * time.Millisecond)
	}
}

func (b *Bridge) chatAvatar(ctx context.Context, chat string) (file, id string, at int64) {
	file, id = b.store.Avatar(ctx, chat)
	return file, id, 0
}

// fetchPicture checks the picture of `jid` and returns its file ("" for none) and whether it
// changed. load and save read and record the last check.
func (b *Bridge) fetchPicture(jid string, prefix string, load func(context.Context, string) (string, string, int64),
	save func(context.Context, string, string, string, int64) error) (string, bool) {
	cli := b.client()
	parsed, err := types.ParseJID(jid)
	if cli == nil || err != nil || !cli.IsLoggedIn() {
		return "", false
	}
	oldFile, oldID, _ := load(b.ctx, jid)
	now := time.Now().Unix()
	info, err := cli.GetProfilePictureInfo(b.ctx, parsed, &whatsmeow.GetProfilePictureParams{Preview: true, ExistingID: oldID})
	switch {
	case errors.Is(err, whatsmeow.ErrProfilePictureNotSet), errors.Is(err, whatsmeow.ErrProfilePictureUnauthorized):
		_ = save(b.ctx, jid, "", "", now)
		if oldFile != "" {
			_ = os.Remove(oldFile)
			return "", true
		}
		return "", false
	case err != nil:
		b.log.Warnf("picture %s: %v", jid, err)
		return oldFile, false
	case info == nil:
		// Unchanged since ExistingID.
		_ = save(b.ctx, jid, oldFile, oldID, now)
		return oldFile, false
	}
	resp, err := avatarHTTP.Get(info.URL)
	if err != nil {
		b.log.Warnf("picture download: %v", err)
		return oldFile, false
	}
	defer resp.Body.Close()
	data, err := io.ReadAll(io.LimitReader(resp.Body, 4<<20))
	if err != nil || resp.StatusCode != http.StatusOK {
		return oldFile, false
	}
	path := b.mediaPath(jid, prefix+info.ID, ".jpg")
	if err := os.WriteFile(path, data, 0o600); err != nil {
		return oldFile, false
	}
	if oldFile != "" && oldFile != path {
		_ = os.Remove(oldFile)
	}
	_ = save(b.ctx, jid, path, info.ID, now)
	return path, true
}
