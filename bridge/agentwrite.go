package main

// The tools that prepare messages or change something. None of them sends: a draft waits for the
// user, and a scheduled message shows in the app until its time.

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"go.mau.fi/whatsmeow/types"

	"keely/bridge/core"
)

// agentWait bounds a tool's wait on WhatsApp or the UI, well inside the socket's minute.
const agentWait = 20 * time.Second

// replyTarget checks a chat the agent writes to: visible, and a person or a group.
func (b *Bridge) replyTarget(jid string, hide []string) (Chat, error) {
	if b.offline {
		return Chat{}, errAppClosed
	}
	c, err := b.findChat(jid, hide)
	if err != nil {
		return Chat{}, err
	}
	if !core.Replyable(c.JID) {
		return Chat{}, errors.New("this chat takes no messages")
	}
	return c, nil
}

// checkReply checks the message a new one replies to. An empty id replies to nothing.
func (b *Bridge) checkReply(chat, id string) error {
	if id == "" {
		return nil
	}
	m, err := b.store.Get(b.ctx, chat, id)
	if err != nil {
		return err
	}
	if m == nil {
		return errors.New("reply_to must be a message id from this chat")
	}
	return m.AnswerError()
}

// checkFiles checks the files an agent attaches. Keely's own data holds the WhatsApp session
// keys and every chat, so only its downloaded media may go out.
func (b *Bridge) checkFiles(paths []string) error {
	for _, p := range paths {
		if !filepath.IsAbs(p) {
			return fmt.Errorf("files must be absolute paths, not %q", p)
		}
		if err := checkUpload(p); err != nil {
			return fmt.Errorf("%s: %w", filepath.Base(p), err)
		}
		real, err := filepath.EvalSymlinks(p)
		if err != nil {
			return err
		}
		if b.privateFile(real) {
			return fmt.Errorf("%s is Keely's private data and can't be attached", filepath.Base(p))
		}
	}
	return nil
}

// privateFile reports a file in the data folder, outside its media. It compares folders by
// identity, as macOS ignores case in paths.
func (b *Bridge) privateFile(path string) bool {
	media, err1 := os.Stat(b.mediaDir)
	data, err2 := os.Stat(filepath.Dir(b.mediaDir))
	if b.mediaDir == "" || err1 != nil || err2 != nil {
		return false
	}
	for dir := filepath.Dir(path); ; dir = filepath.Dir(dir) {
		if fi, err := os.Stat(dir); err == nil {
			if os.SameFile(fi, media) {
				return false
			}
			if os.SameFile(fi, data) {
				return true
			}
		}
		if dir == filepath.Dir(dir) {
			return false
		}
	}
}

// draftAnswer is the UI's answer to a draft event: the composer as it is now, or why it didn't
// change. Drafts live in the UI, so only it can say whether one landed.
type draftAnswer struct {
	Text  string   `json:"text"`
	Reply string   `json:"reply"`
	Files []string `json:"files"`
	Rev   string   `json:"rev"`
	Error string   `json:"error"`
}

// askDraft sends a draft event and waits for the UI's answer.
func (b *Bridge) askDraft(ev map[string]any) (draftAnswer, error) {
	ch := make(chan draftAnswer, 1)
	b.draftMu.Lock()
	b.draftSeq++
	id := strconv.Itoa(b.draftSeq)
	if b.draftWait == nil {
		b.draftWait = map[string]chan draftAnswer{}
	}
	b.draftWait[id] = ch
	b.draftMu.Unlock()
	defer func() {
		b.draftMu.Lock()
		delete(b.draftWait, id)
		b.draftMu.Unlock()
	}()
	ev["t"], ev["id"] = "draft", id
	b.emit(ev)
	select {
	case a := <-ch:
		if a.Error != "" {
			return a, errors.New(a.Error)
		}
		return a, nil
	case <-time.After(agentWait):
		return draftAnswer{}, errors.New("Keely did not answer, so the composer may or may not have changed. Check it with read_draft before trying again")
	}
}

func (b *Bridge) draftDone(c command) {
	b.draftMu.Lock()
	ch := b.draftWait[c.ID]
	delete(b.draftWait, c.ID)
	b.draftMu.Unlock()
	if ch != nil && c.Draft != nil {
		ch <- *c.Draft
	}
}

func draftResult(c Chat, a draftAnswer) map[string]any {
	out := map[string]any{"jid": c.JID, "chat": c.Name, "text": a.Text, "rev": a.Rev}
	if a.Reply != "" {
		out["reply_to"] = a.Reply
	}
	if len(a.Files) > 0 {
		out["files"] = a.Files
	}
	return out
}

// agentReadDraft returns what a chat's composer holds, unsent.
func (b *Bridge) agentReadDraft(req agentReq) (any, error) {
	var a struct {
		JID string `json:"jid"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	c, err := b.replyTarget(a.JID, req.Hide)
	if err != nil {
		return nil, err
	}
	d, err := b.askDraft(map[string]any{"op": "read", "jid": c.JID})
	if err != nil {
		return nil, err
	}
	return draftResult(c, d), nil
}

// agentDraft puts a message in the chat's composer. The user reads it there and sends it, or not.
func (b *Bridge) agentDraft(req agentReq) (any, error) {
	var a struct {
		JID     string   `json:"jid"`
		Text    string   `json:"text"`
		ReplyTo string   `json:"reply_to"`
		Files   []string `json:"files"`
		Replace string   `json:"replace_rev"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	c, err := b.replyTarget(a.JID, req.Hide)
	if err != nil {
		return nil, err
	}
	text := strings.TrimSpace(a.Text)
	if text == "" && len(a.Files) == 0 && a.Replace == "" {
		return nil, errors.New("text is empty")
	}
	if err := b.checkReply(c.JID, a.ReplyTo); err != nil {
		return nil, err
	}
	if err := b.checkFiles(a.Files); err != nil {
		return nil, err
	}
	ev := map[string]any{"op": "add", "jid": c.JID, "text": text, "reply": a.ReplyTo, "files": append([]string{}, a.Files...)}
	if a.Replace != "" {
		ev["op"], ev["rev"] = "replace", a.Replace
	}
	d, err := b.askDraft(ev)
	if err != nil {
		return nil, err
	}
	out := draftResult(c, d)
	out["status"] = "This is now in the Keely composer for " + c.Name + ". Nothing was sent: the user reviews and sends it."
	return out, nil
}

type agentSched struct {
	ID      string   `json:"id"`
	Rev     int64    `json:"rev"`
	JID     string   `json:"jid"`
	Chat    string   `json:"chat"`
	Text    string   `json:"text"`
	At      string   `json:"at"`
	State   string   `json:"state"`
	ReplyTo string   `json:"reply_to,omitempty"`
	Files   []string `json:"files,omitempty"`
	Tagged  []string `json:"tagged,omitempty"`
	// The message it forwards, in one line. The text follows it, quoting it.
	Forwards string `json:"forwards,omitempty"`
	// Parts that already went, of a message that stopped midway: files, or a forward before its text.
	PartsSent int `json:"parts_sent,omitempty"`
}

func toAgentSched(c Chat, m Scheduled) agentSched {
	a := agentSched{ID: m.ID, Rev: m.Rev, JID: c.JID, Chat: c.Name, Text: m.Text, At: stamp(m.At), State: m.State,
		ReplyTo: m.Reply, Files: m.Files, PartsSent: m.Part}
	if f := m.Forward; f != nil {
		a.Forwards = describe(f.Kind, f.Text, f.Caption)
	}
	for _, t := range m.Mentions {
		a.Tagged = append(a.Tagged, t.Name)
	}
	return a
}

// schedChat names a scheduled message's chat, which the chat list may lack once its messages
// were deleted. ok is false when the agent may not see it.
func (b *Bridge) schedChat(jid string, hide []string) (Chat, bool) {
	chats := []Chat{{JID: jid}}
	_ = b.store.db.QueryRowContext(b.ctx, `SELECT name FROM chats WHERE jid = ?`, jid).Scan(&chats[0].Name)
	b.nameChats(chats)
	return chats[0], !hidden(chats[0], hide)
}

func (b *Bridge) agentListScheduled(req agentReq) (any, error) {
	var a struct {
		JID string `json:"jid"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	items, err := b.store.ListScheduled(b.ctx, "")
	if err != nil {
		return nil, err
	}
	out := []agentSched{}
	for _, m := range items {
		c, ok := b.schedChat(m.JID, req.Hide)
		if !ok || (a.JID != "" && a.JID != m.JID) {
			continue
		}
		// The app marks these when it opens. Until then they only look as if they will go.
		if b.offline && m.Missed(time.Now()) {
			m.State = core.SchedMissed
		}
		out = append(out, toAgentSched(c, m))
	}
	return out, nil
}

func parseAt(v string) (int64, error) {
	at, err := time.Parse(time.RFC3339, v)
	if err != nil {
		return 0, errors.New("at must be an RFC 3339 time with an offset, such as 2026-12-16T08:00:00+07:00")
	}
	if !at.After(time.Now()) {
		return 0, errors.New("at must be in the future")
	}
	return at.Unix(), nil
}

// tagText finds the members tagged in a message to a group, with a note for an agent on who they are.
func (b *Bridge) tagText(chat, text string) (string, []member, string, error) {
	jid, err := types.ParseJID(chat)
	if err != nil || !core.IsGroup(chat) || !core.HasTag(text) {
		return text, nil, "", nil
	}
	ctx, cancel := context.WithTimeout(b.ctx, agentWait)
	defer cancel()
	members, err := b.groupMembers(ctx, jid)
	if err != nil {
		return "", nil, "", fmt.Errorf("nothing was sent or scheduled: the group's members, needed for the @ tags, could not be loaded: %w", err)
	}
	text, tags := core.FindTags(text, members)
	if len(tags) == 0 {
		return text, nil, " No @ in the text matches a member's name, so nobody is tagged.", nil
	}
	names := make([]string, len(tags))
	for i, t := range tags {
		names[i] = t.Name
	}
	return text, tags, " Tagged: " + strings.Join(names, ", ") + ".", nil
}

// agentSchedule queues a message the app sends at its time. It shows in the scheduled list,
// where the user can edit or cancel it.
func (b *Bridge) agentSchedule(req agentReq) (any, error) {
	var a struct {
		JID     string   `json:"jid"`
		Text    string   `json:"text"`
		At      string   `json:"at"`
		ReplyTo string   `json:"reply_to"`
		Files   []string `json:"files"`
		Forward *struct {
			JID string `json:"jid"`
			ID  string `json:"id"`
		} `json:"forward"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	c, err := b.replyTarget(a.JID, req.Hide)
	if err != nil {
		return nil, err
	}
	text := strings.TrimSpace(a.Text)
	if text == "" && len(a.Files) == 0 && a.Forward == nil {
		return nil, errors.New("text is empty")
	}
	at, err := parseAt(a.At)
	if err != nil {
		return nil, err
	}
	var forward *Msg
	if a.Forward != nil {
		from, err := b.findChat(a.Forward.JID, req.Hide)
		if err != nil {
			return nil, err
		}
		if forward, err = b.forwardable(from.JID, a.Forward.ID); err != nil {
			return nil, fmt.Errorf("forward: %w", err)
		}
	}
	if err := b.checkReply(c.JID, a.ReplyTo); err != nil {
		return nil, err
	}
	if err := b.checkFiles(a.Files); err != nil {
		return nil, err
	}
	text, tags, note, err := b.tagText(c.JID, text)
	if err != nil {
		return nil, err
	}
	m, err := b.addScheduled(Scheduled{JID: c.JID, Text: text, Reply: a.ReplyTo, Mentions: tags, Files: a.Files, Forward: forward, At: at})
	if err != nil {
		return nil, schedError(err)
	}
	return map[string]any{"scheduled": toAgentSched(c, m), "status": "Scheduled for " + c.Name + " at " + stamp(m.At) +
		"." + note + " Keely sends it then if it is open and online."}, nil
}

// schedError words the core's refusals for an agent.
func schedError(err error) error {
	switch {
	case errors.Is(err, errSchedGone):
		return errors.New("no scheduled message has this id: it was sent or cancelled. Check list_scheduled and the chat")
	case errors.Is(err, core.ErrSending):
		return errors.New("this message is being sent now")
	case errors.Is(err, core.ErrMaybeSent):
		return errors.New("this message may already have been sent. Ask the user to check the chat and settle it in Keely")
	case errors.Is(err, core.ErrChanged):
		return errors.New("this message changed since you read it. Read list_scheduled again before changing it")
	case errors.Is(err, core.ErrPartSent):
		return errors.New("part of this message already went, so it can't be changed. It can be cancelled")
	case errors.Is(err, core.ErrForward):
		return errors.New("a forward takes text, but no files or reply_to")
	case errors.Is(err, core.ErrPast):
		return errors.New("the message's time has passed: give a new at")
	}
	return err
}

// findScheduled returns the message an agent wants to change, and its chat.
func (b *Bridge) findScheduled(id string, rev *int64, hide []string) (Chat, Scheduled, error) {
	if b.offline {
		return Chat{}, Scheduled{}, errAppClosed
	}
	if id == "" || rev == nil {
		return Chat{}, Scheduled{}, errors.New("id and rev are required: take both from list_scheduled")
	}
	m, err := b.store.GetScheduled(b.ctx, id)
	if err != nil {
		return Chat{}, Scheduled{}, err
	}
	if m != nil {
		if c, ok := b.schedChat(m.JID, hide); ok {
			return c, *m, nil
		}
	}
	return Chat{}, Scheduled{}, schedError(errSchedGone)
}

// agentUpdateScheduled changes the text, the time or both.
func (b *Bridge) agentUpdateScheduled(req agentReq) (any, error) {
	var a struct {
		ID   string  `json:"id"`
		Rev  *int64  `json:"rev"`
		Text *string `json:"text"`
		At   *string `json:"at"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	if a.Text == nil && a.At == nil {
		return nil, errors.New("give a new text, a new at, or both")
	}
	c, m, err := b.findScheduled(a.ID, a.Rev, req.Hide)
	if err != nil {
		return nil, err
	}
	// Refuse before asking WhatsApp for the members.
	if err := m.Seen(*a.Rev); err != nil {
		return nil, schedError(err)
	}
	var change core.Revision
	note := ""
	if a.At != nil {
		at, err := parseAt(*a.At)
		if err != nil {
			return nil, err
		}
		change.At = &at
	}
	if a.Text != nil {
		text, tags, n, err := b.tagText(c.JID, *a.Text)
		if err != nil {
			return nil, err
		}
		change.Text, change.Tags, note = &text, tags, n
	}
	m, err = b.changeScheduled(m.ID, func(m Scheduled) (Scheduled, error) { return m.Revise(*a.Rev, change, time.Now()) })
	if err != nil {
		return nil, schedError(err)
	}
	b.scheduleChanged()
	return map[string]any{"scheduled": toAgentSched(c, m), "status": "Changed. It goes to " + c.Name + " at " + stamp(m.At) +
		"." + note + " Keely sends it then if it is open and online."}, nil
}

func (b *Bridge) agentCancelScheduled(req agentReq) (any, error) {
	var a struct {
		ID  string `json:"id"`
		Rev *int64 `json:"rev"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	c, m, err := b.findScheduled(a.ID, a.Rev, req.Hide)
	if err != nil {
		return nil, err
	}
	if m, err = b.removeScheduled(m.ID, func(m Scheduled) error { return m.Seen(*a.Rev) }); err != nil {
		return nil, schedError(err)
	}
	if len(m.Files) > 0 {
		_ = os.RemoveAll(b.msgDir(m.ID))
	}
	b.emitScheduled()
	status := "Cancelled. It won't be sent to " + c.Name + "."
	if m.Part > 0 {
		status = fmt.Sprintf("Cancelled the rest. %d of its %d parts had already gone to %s.", m.Part, m.Parts(), c.Name)
	}
	return map[string]any{"cancelled": toAgentSched(c, m), "status": status}, nil
}

// agentListMembers names the people in a group, as tags spell them.
func (b *Bridge) agentListMembers(req agentReq) (any, error) {
	var a struct {
		JID string `json:"jid"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	if b.offline {
		return nil, errAppClosed
	}
	c, err := b.findChat(a.JID, req.Hide)
	if err != nil {
		return nil, err
	}
	jid, err := types.ParseJID(c.JID)
	if err != nil || jid.Server != types.GroupServer {
		return nil, errors.New("this chat is not a group")
	}
	ctx, cancel := context.WithTimeout(b.ctx, agentWait)
	defer cancel()
	members, err := b.groupMembers(ctx, jid)
	if err != nil {
		return nil, fmt.Errorf("the group's members could not be loaded: %w", err)
	}
	out := make([]member, len(members))
	for i, m := range members {
		out[i] = member{JID: b.person(m.JID), Name: m.Name}
	}
	return map[string]any{"jid": c.JID, "name": c.Name, "members": out}, nil
}

// person is the JID stored messages name a sender by.
func (b *Bridge) person(jid string) string {
	r := core.Ref{JID: jid}
	return b.refFacts(r).Person(r)
}

// agentDownload fetches a message's media and returns its path. A download that outlasts the
// call goes on, and calling again picks it up.
func (b *Bridge) agentDownload(req agentReq) (any, error) {
	var a struct {
		JID string `json:"jid"`
		ID  string `json:"id"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	if b.offline {
		return nil, errAppClosed
	}
	c, err := b.findChat(a.JID, req.Hide)
	if err != nil {
		return nil, err
	}
	m, err := b.store.Get(b.ctx, c.JID, a.ID)
	if err != nil {
		return nil, err
	}
	if m == nil {
		return nil, errors.New("id must be a message id from this chat")
	}
	if !m.HasMedia() {
		return nil, errors.New("this message has no media")
	}
	if msg := b.toAgentMsg(c, *m); msg.File != "" {
		return msg, nil
	}
	if _, blob, err := b.store.Media(b.ctx, c.JID, m.ID); err != nil || len(blob) == 0 {
		return nil, errors.New("Keely has no download details for this media: ask the user to open it on the phone")
	}
	if cli := b.client(); cli == nil || !cli.IsLoggedIn() {
		return nil, errors.New("not connected to WhatsApp")
	}
	key := c.JID + "/" + m.ID
	b.mu.Lock()
	delete(b.failed, key)
	b.mu.Unlock()
	b.fetch(c.JID, m.ID)
	for end := time.Now().Add(2 * agentWait); time.Now().Before(end); time.Sleep(200 * time.Millisecond) {
		b.mu.Lock()
		running := b.fetching[key]
		b.mu.Unlock()
		if running {
			continue
		}
		if m, err = b.store.Get(b.ctx, c.JID, a.ID); err == nil && m != nil {
			if msg := b.toAgentMsg(c, *m); msg.File != "" {
				return msg, nil
			}
		}
		return nil, errors.New("the download failed: WhatsApp may no longer have this file. Ask the user to open it on the phone")
	}
	return nil, errors.New("still downloading: call download_media again in a moment")
}

// agentStartChat lists a chat with a phone number that has none yet, so it can take a draft.
func (b *Bridge) agentStartChat(req agentReq) (any, error) {
	var a struct {
		Phone string `json:"phone"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	if b.offline {
		return nil, errAppClosed
	}
	ctx, cancel := context.WithTimeout(b.ctx, agentWait)
	defer cancel()
	jid, err := b.resolvePhone(ctx, a.Phone)
	if err != nil {
		return nil, err
	}
	c, ok := b.schedChat(jid, req.Hide)
	if !ok {
		return nil, errors.New("this chat is not available")
	}
	if _, err := b.findChat(c.JID, req.Hide); err == nil {
		return map[string]any{"jid": c.JID, "name": c.Name, "status": "This chat already exists."}, nil
	}
	if err := b.store.StartChat(b.ctx, c.JID, time.Now().Unix()); err != nil {
		return nil, err
	}
	b.markDirty()
	return map[string]any{"jid": c.JID, "name": c.Name, "status": "The chat is in Keely's list. Nothing was sent."}, nil
}

// organizeActions maps an action to what the core calls it.
var organizeActions = map[string]core.ChatAct{
	"mark_read":   {Do: core.MarkChat, On: true},
	"mark_unread": {Do: core.MarkChat},
	"archive":     {Do: core.ArchiveChat, On: true},
	"unarchive":   {Do: core.ArchiveChat},
	"pin":         {Do: core.PinChat, On: true},
	"unpin":       {Do: core.PinChat},
}

// agentOrganize changes a chat's place in the list, here and on the user's other devices.
func (b *Bridge) agentOrganize(req agentReq) (any, error) {
	var a struct {
		JID    string `json:"jid"`
		Action string `json:"action"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	if b.offline {
		return nil, errAppClosed
	}
	act, ok := organizeActions[a.Action]
	if !ok {
		return nil, errors.New("action must be mark_read, mark_unread, archive, unarchive, pin or unpin")
	}
	c, err := b.findChat(a.JID, req.Hide)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(b.ctx, 2*agentWait)
	defer cancel()
	if err := b.chatAction(ctx, c.JID, act); err != nil {
		return nil, err
	}
	return map[string]any{"jid": c.JID, "status": "Done for " + c.Name + ", here and on the user's phone."}, nil
}
