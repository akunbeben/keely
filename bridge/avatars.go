package main

import (
	"errors"
	"io"
	"net/http"
	"os"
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

// avatarLoop fetches pictures one at a time, gently, so a long chat list doesn't flood WhatsApp.
func (b *Bridge) avatarLoop() {
	for chat := range b.avatarQ {
		b.mu.Lock()
		delete(b.avatarQueued, chat)
		b.mu.Unlock()
		if b.fetchAvatar(chat) {
			b.markDirty()
		}
		time.Sleep(250 * time.Millisecond)
	}
}

// fetchAvatar checks one chat's picture and returns whether it changed.
func (b *Bridge) fetchAvatar(chat string) bool {
	cli := b.client()
	jid, err := types.ParseJID(chat)
	if cli == nil || err != nil || !cli.IsLoggedIn() {
		return false
	}
	oldFile, oldID := b.store.Avatar(b.ctx, chat)
	now := time.Now().Unix()
	info, err := cli.GetProfilePictureInfo(b.ctx, jid, &whatsmeow.GetProfilePictureParams{Preview: true, ExistingID: oldID})
	switch {
	case errors.Is(err, whatsmeow.ErrProfilePictureNotSet), errors.Is(err, whatsmeow.ErrProfilePictureUnauthorized):
		_ = b.store.SetAvatar(b.ctx, chat, "", "", now)
		if oldFile != "" {
			_ = os.Remove(oldFile)
			return true
		}
		return false
	case err != nil:
		b.log.Warnf("picture %s: %v", chat, err)
		return false
	case info == nil:
		// Unchanged since ExistingID.
		_ = b.store.SetAvatar(b.ctx, chat, oldFile, oldID, now)
		return false
	}
	resp, err := avatarHTTP.Get(info.URL)
	if err != nil {
		b.log.Warnf("picture download: %v", err)
		return false
	}
	defer resp.Body.Close()
	data, err := io.ReadAll(io.LimitReader(resp.Body, 4<<20))
	if err != nil || resp.StatusCode != http.StatusOK {
		return false
	}
	path := b.mediaPath(chat, "avatar_"+info.ID, ".jpg")
	if err := os.WriteFile(path, data, 0o600); err != nil {
		return false
	}
	if oldFile != "" && oldFile != path {
		_ = os.Remove(oldFile)
	}
	_ = b.store.SetAvatar(b.ctx, chat, path, info.ID, now)
	return true
}
