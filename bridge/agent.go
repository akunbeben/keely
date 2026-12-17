package main

// AI agents reach WhatsApp through `keely-bridge mcp` (mcp.go). That process never connects to
// WhatsApp itself: a linked device has one connection, and the running bridge owns it. So the
// bridge listens on a Unix socket in the data folder and answers one request per connection.
// With the app closed, `keely-bridge mcp` answers read tools itself from a read-only copy of the
// stores (openOffline); tools that change something need the app.

import (
	"bufio"
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/store/sqlstore"
	"google.golang.org/protobuf/proto"

	"keely/bridge/core"
)

// agent.sock serves every tool. agent-ro.sock serves only the read tools, for agents that must
// never change anything, such as automations.
const (
	agentSock   = "agent.sock"
	agentROSock = "agent-ro.sock"
)

type agentReq struct {
	Tool string          `json:"tool"`
	Args json.RawMessage `json:"args"`
	// Chats the agent may not see or touch, by JID or exact name.
	Hide []string `json:"hide,omitempty"`
}

type agentResp struct {
	Result json.RawMessage `json:"result,omitempty"`
	Error  string          `json:"error,omitempty"`
}

var errAppClosed = errors.New("Keely is not running. Ask the user to open it, then try again")

type listeners []net.Listener

func (ls listeners) Close() error {
	for _, l := range ls {
		l.Close()
	}
	return nil
}

// serveAgents listens for `keely-bridge mcp` on the data folder's sockets. A live socket means
// another bridge runs on this data folder: it keeps it.
func (b *Bridge) serveAgents(data string) (io.Closer, error) {
	var ls listeners
	for _, name := range []string{agentSock, agentROSock} {
		ln, err := listenAgents(filepath.Join(data, name))
		if err != nil {
			ls.Close()
			return nil, err
		}
		ls = append(ls, ln)
		readOnly := name == agentROSock
		go func() {
			for {
				c, err := ln.Accept()
				if err != nil {
					return
				}
				go b.serveAgent(c, readOnly)
			}
		}()
	}
	return ls, nil
}

func listenAgents(path string) (net.Listener, error) {
	if c, err := net.DialTimeout("unix", path, time.Second); err == nil {
		c.Close()
		return nil, errors.New("another bridge already serves agents")
	}
	_ = os.Remove(path) // left by a bridge that was killed
	ln, err := net.Listen("unix", path)
	if err != nil {
		return nil, err
	}
	// Only this user may drive the account.
	if err := os.Chmod(path, 0o600); err != nil {
		ln.Close()
		return nil, err
	}
	return ln, nil
}

func (b *Bridge) serveAgent(c net.Conn, readOnly bool) {
	defer c.Close()
	_ = c.SetDeadline(time.Now().Add(time.Minute))
	in := bufio.NewReader(c)
	line, err := in.ReadBytes('\n')
	if err != nil && len(line) == 0 {
		return
	}
	var req agentReq
	resp := agentResp{}
	if err := strictJSON(line, &req); err != nil {
		resp.Error = "bad request: " + err.Error()
	} else if res, err := b.agentCall(req, readOnly); err != nil {
		resp.Error = err.Error()
	} else {
		resp.Result = res
	}
	_ = json.NewEncoder(c).Encode(resp)
}

// callAgentSocket sends one request to the running bridge, on the read-only socket when readOnly.
// ok is false when no bridge listens.
func callAgentSocket(data string, readOnly bool, req agentReq) (res json.RawMessage, ok bool, err error) {
	sock := agentSock
	if readOnly {
		sock = agentROSock
	}
	c, err := net.DialTimeout("unix", filepath.Join(data, sock), time.Second)
	if err != nil {
		return nil, false, nil
	}
	defer c.Close()
	_ = c.SetDeadline(time.Now().Add(time.Minute))
	if err := json.NewEncoder(c).Encode(req); err != nil {
		return nil, true, err
	}
	var resp agentResp
	if err := json.NewDecoder(c).Decode(&resp); err != nil {
		return nil, true, fmt.Errorf("Keely did not answer: %w", err)
	}
	if resp.Error != "" {
		return nil, true, errors.New(resp.Error)
	}
	return resp.Result, true, nil
}

// openOffline opens the stores read-only, for read tools while the app is closed.
func openOffline(data string) (*Bridge, func(), error) {
	chatPath, sessionPath := filepath.Join(data, "chats.db"), filepath.Join(data, "session.db")
	for _, p := range []string{chatPath, sessionPath} {
		if _, err := os.Stat(p); err != nil {
			return nil, nil, errors.New("no WhatsApp data in " + data + ": open Keely and link the phone first")
		}
	}
	ro := func(p string) (*sql.DB, error) {
		db, err := sql.Open("sqlite", "file:"+p+"?mode=ro&_pragma=busy_timeout(10000)")
		if err == nil {
			db.SetMaxOpenConns(1)
		}
		return db, err
	}
	chatDB, err := ro(chatPath)
	if err != nil {
		return nil, nil, err
	}
	sessionDB, err := ro(sessionPath)
	if err != nil {
		chatDB.Close()
		return nil, nil, err
	}
	closeAll := func() { chatDB.Close(); sessionDB.Close() }
	ctx := context.Background()
	log := stderrLog{module: "mcp"}
	b := &Bridge{ctx: ctx, log: log, store: &Store{chatDB}, offline: true, contactsStale: true, dataDir: data}
	b.importedLIDs, b.importedNames = b.store.Imported(ctx)
	if b.replyRules, err = loadReplyRules(data); err != nil {
		log.Warnf("%v", err)
	}
	// Contact names and the account's own number live in the session store. Without them
	// chats show as numbers, which is still usable.
	container := sqlstore.NewWithDB(sessionDB, "sqlite3", log.Sub("store"))
	if dev, err := container.GetFirstDevice(ctx); err == nil && dev.ID != nil {
		b.cli = whatsmeow.NewClient(dev, log.Sub("client"))
	}
	return b, closeAll, nil
}

// agentCall runs one tool and returns its result as JSON. A read-only caller gets only the read tools.
func (b *Bridge) agentCall(req agentReq, readOnly bool) (json.RawMessage, error) {
	if readOnly && !readTool(req.Tool) {
		return nil, fmt.Errorf("%s is not available: this connection is read-only", req.Tool)
	}
	var res any
	var err error
	switch req.Tool {
	case "list_chats":
		res, err = b.agentListChats(req)
	case "read_messages":
		res, err = b.agentReadMessages(req)
	case "search_messages":
		res, err = b.agentSearch(req)
	case "read_new":
		res, err = b.agentReadNew(req)
	case "whoami":
		res, err = b.agentWhoami(req)
	case "list_members":
		res, err = b.agentListMembers(req)
	case "list_scheduled":
		res, err = b.agentListScheduled(req)
	case "read_draft":
		res, err = b.agentReadDraft(req)
	case "draft_reply":
		res, err = b.agentDraft(req)
	case "update_scheduled":
		res, err = b.agentUpdateScheduled(req)
	case "cancel_scheduled":
		res, err = b.agentCancelScheduled(req)
	case "download_media":
		res, err = b.agentDownload(req)
	case "start_chat":
		res, err = b.agentStartChat(req)
	case "organize_chat":
		res, err = b.agentOrganize(req)
	case "list_saved":
		res, err = b.agentListSaved(req)
	case "keep":
		res, err = b.agentKeep(req)
	case "react":
		res, err = b.agentReact(req)
	case "schedule_message":
		res, err = b.agentSchedule(req)
	default:
		return nil, fmt.Errorf("unknown tool %q", req.Tool)
	}
	if err != nil {
		return nil, err
	}
	return json.Marshal(res)
}

func parseArgs(req agentReq, v any) error {
	if len(req.Args) == 0 {
		return nil
	}
	if err := strictJSON(req.Args, v); err != nil {
		return fmt.Errorf("bad arguments: %v", err)
	}
	return nil
}

// strictJSON decodes data and refuses fields v doesn't have, so a misspelled argument fails
// instead of being ignored.
func strictJSON(data []byte, v any) error {
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.DisallowUnknownFields()
	return dec.Decode(v)
}

// visibleChats is the chat list as the UI names it, without the hidden chats.
func (b *Bridge) visibleChats(hide []string) ([]Chat, error) {
	chats, err := b.store.Chats(b.ctx)
	if err != nil {
		return nil, err
	}
	b.nameChats(chats)
	b.markNeedsReply(chats)
	out := chats[:0]
	for _, c := range chats {
		if !hidden(c, hide) {
			out = append(out, c)
		}
	}
	return out, nil
}

func hidden(c Chat, hide []string) bool {
	for _, h := range hide {
		if h = strings.TrimSpace(h); h != "" && (strings.EqualFold(h, c.JID) || strings.EqualFold(h, c.Name)) {
			return true
		}
	}
	return false
}

// findChat returns a visible chat. A hidden chat reads as unknown, so its existence doesn't leak.
func (b *Bridge) findChat(jid string, hide []string) (Chat, error) {
	if jid == "" {
		return Chat{}, errors.New("jid is required: use a jid from list_chats")
	}
	chats, err := b.visibleChats(hide)
	if err != nil {
		return Chat{}, err
	}
	for _, c := range chats {
		if c.JID == jid {
			return c, nil
		}
	}
	return Chat{}, fmt.Errorf("unknown chat %q: use a jid from list_chats", jid)
}

type agentChat struct {
	JID         string `json:"jid"`
	Name        string `json:"name"`
	Group       bool   `json:"group,omitempty"`
	LastMessage string `json:"last_message"`
	LastFromMe  bool   `json:"last_from_me,omitempty"`
	LastSender  string `json:"last_sender,omitempty"`
	LastAt      string `json:"last_at,omitempty"`
	Unread      int    `json:"unread,omitempty"`
	// Marked unread by hand, with no unread message.
	MarkedUnread bool `json:"marked_unread,omitempty"`
	NeedsReply   bool `json:"needs_reply,omitempty"`
	Pinned       bool `json:"pinned,omitempty"`
	Archived     bool `json:"archived,omitempty"`
	// Kept by Keely alone, never on WhatsApp.
	Muted bool `json:"muted,omitempty"`
	// When the user asked to be reminded of the chat.
	RemindAt string `json:"remind_at,omitempty"`
	// Someone tagged the user, or answered them in a group, since they last opened it.
	MentionsMe bool `json:"mentions_me,omitempty"`
	// The user asked something a day or more ago and nobody answered.
	Unanswered bool `json:"unanswered,omitempty"`
}

func (b *Bridge) agentListChats(req agentReq) (any, error) {
	var a struct {
		Filter   string `json:"filter"`
		Query    string `json:"query"`
		Archived bool   `json:"include_archived"`
		Limit    int    `json:"limit"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	switch a.Filter {
	case "", "all", "unread", "needs_reply", "mentions", "unanswered":
	default:
		return nil, fmt.Errorf("filter must be all, unread, needs_reply, mentions or unanswered")
	}
	local := b.local()
	now := time.Now().Unix()
	chats, err := b.visibleChats(req.Hide)
	if err != nil {
		return nil, err
	}
	limit := clamp(a.Limit, 50, 500)
	out := []agentChat{}
	for _, c := range chats {
		// A search finds archived chats too, as it does in the app.
		// Waiting follows the app's Reply filter: a chat marked as handled or put aside doesn't wait.
		waits := local.Waiting(c, c.NeedsReply, now)
		unanswered := local.Unanswered(c, now)
		if (a.Query != "" && !c.Matches(a.Query)) || (c.Archived && !a.Archived && a.Query == "") || (a.Filter == "unread" && c.Unread == 0 && !c.MarkedUnread) ||
			(a.Filter == "needs_reply" && !waits) || (a.Filter == "mentions" && !local.IsMentioned(c.JID)) || (a.Filter == "unanswered" && !unanswered) {
			continue
		}
		if len(out) == limit {
			break
		}
		out = append(out, agentChat{JID: c.JID, Name: c.Name, Group: strings.HasSuffix(c.JID, "@g.us"),
			LastMessage: describe(c.LastKind, c.LastText, ""), LastFromMe: c.LastFromMe, LastSender: c.LastSender,
			LastAt: stamp(c.LastTS), Unread: c.Unread, MarkedUnread: c.MarkedUnread, NeedsReply: waits, Pinned: c.Pinned, Archived: c.Archived,
			Muted: local.IsMuted(c.JID), MentionsMe: local.IsMentioned(c.JID), Unanswered: unanswered})
		if at := local.RemindAt(c.JID); at != 0 {
			out[len(out)-1].RemindAt = stamp(at)
		}
	}
	return out, nil
}

type agentMsg struct {
	ID     string `json:"id"`
	At     string `json:"at"`
	FromMe bool   `json:"from_me"`
	// A display name: "me", the sender's name, or the chat's name in a 1:1 chat.
	From       string `json:"from"`
	SenderJID  string `json:"sender_jid,omitempty"`
	SenderName string `json:"sender_name,omitempty"`
	// The message as one line of text, media named in brackets, such as "[photo] caption".
	Text     string `json:"text"`
	Kind     string `json:"kind,omitempty"`
	Mime     string `json:"mime,omitempty"`
	Caption  string `json:"caption,omitempty"`
	Filename string `json:"filename,omitempty"`
	// The downloaded media file, an absolute path, when it is on disk.
	File      string   `json:"file,omitempty"`
	QuoteID   string   `json:"quote_id,omitempty"`
	QuoteText string   `json:"quote_text,omitempty"`
	Mentions  []string `json:"mentions,omitempty"`
	// The JIDs tagged, as WhatsApp sent them (a phone number or a LID); only for messages
	// received since Keely kept them.
	MentionJIDs []string `json:"mention_jids,omitempty"`
	MentionsMe  bool     `json:"mentions_me,omitempty"`
	Edited      bool     `json:"edited,omitempty"`
	Forwarded   bool     `json:"forwarded,omitempty"`
	// How far the user's own message got: pending, sent, delivered, read or failed.
	Status string `json:"status,omitempty"`
	// The emoji under it, the most given first; mine marks the user's own.
	Reactions []core.Reaction `json:"reactions,omitempty"`
}

var statusNames = map[int]string{core.StatusFailed: "failed", core.StatusPending: "pending", core.StatusSent: "sent", core.StatusDelivered: "delivered", core.StatusRead: "read"}

func (b *Bridge) toAgentMsg(c Chat, m Msg) agentMsg {
	a := agentMsg{ID: m.ID, At: stamp(m.TS), FromMe: m.FromMe, Text: describe(m.Kind, m.Text, m.Caption), Kind: m.Kind,
		QuoteID: m.QuoteID, QuoteText: m.QuoteText, Mentions: m.Mentions, MentionJIDs: m.MentionJIDs, Edited: m.Edited, Forwarded: m.Forwarded, Reactions: m.Reactions}
	me := b.account()
	a.MentionsMe = slices.ContainsFunc(m.MentionJIDs, func(j string) bool { return me.Is(core.User(j)) })
	switch {
	case m.FromMe:
		a.From = "me"
		if m.Kind != core.KindCall {
			a.Status = statusNames[m.Status]
		}
		if me.Phone != "" {
			a.SenderJID, a.SenderName = me.JID(), me.Name
		}
	case m.Sender != "":
		a.SenderJID, a.SenderName, a.From = m.Sender, m.SenderName, m.SenderName
		if a.From == "" {
			a.From = m.Sender
		}
	case !strings.HasSuffix(c.JID, "@g.us"):
		a.SenderJID, a.SenderName, a.From = c.JID, c.Name, c.Name
	default:
		a.From = c.Name
	}
	switch m.Kind {
	case core.KindImage, core.KindVideo:
		a.Caption = m.Text
	case core.KindDocument:
		a.Filename, a.Caption = m.Text, m.Caption
	}
	if m.HasMedia() {
		if _, blob, err := b.store.Media(b.ctx, c.JID, m.ID); err == nil {
			a.Mime = storedMime(m.Kind, blob)
		}
	}
	if m.File != "" && filepath.IsAbs(m.File) {
		if fi, err := os.Stat(m.File); err == nil && fi.Mode().IsRegular() {
			a.File = m.File
		}
	}
	return a
}

// storedMime reads the mimetype from a stored media message.
func storedMime(kind string, blob []byte) string {
	if len(blob) == 0 {
		return ""
	}
	var m interface {
		proto.Message
		GetMimetype() string
	}
	switch kind {
	case core.KindImage:
		m = &waE2E.ImageMessage{}
	case core.KindVideo:
		m = &waE2E.VideoMessage{}
	case core.KindDocument:
		m = &waE2E.DocumentMessage{}
	case core.KindSticker:
		m = &waE2E.StickerMessage{}
	case core.KindAudio:
		m = &waE2E.AudioMessage{}
	default:
		return ""
	}
	if proto.Unmarshal(blob, m) != nil {
		return ""
	}
	return m.GetMimetype()
}

func (b *Bridge) agentReadMessages(req agentReq) (any, error) {
	var a struct {
		JID    string `json:"jid"`
		Limit  int    `json:"limit"`
		Before string `json:"before"`
		After  string `json:"after"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	c, err := b.findChat(a.JID, req.Hide)
	if err != nil {
		return nil, err
	}
	after, err := b.pageBound(c.JID, "after", a.After)
	if err != nil {
		return nil, err
	}
	before, err := b.pageBound(c.JID, "before", a.Before)
	if err != nil {
		return nil, err
	}
	// Reading for an agent marks nothing read: the user hasn't seen these messages.
	msgs, more, err := b.store.Page(b.ctx, c.JID, after, before, clamp(a.Limit, 30, 200))
	if err != nil {
		return nil, err
	}
	out := make([]agentMsg, 0, len(msgs))
	for _, m := range msgs {
		out = append(out, b.toAgentMsg(c, m))
	}
	return map[string]any{"jid": c.JID, "name": c.Name, "messages": out, "has_more": more}, nil
}

// pageBound reads a before or after argument: a message id from this chat, or an RFC 3339 time.
// Messages sent within the bound's second fall outside it either way.
func (b *Bridge) pageBound(chat, name, v string) (*msgKey, error) {
	if v == "" {
		return nil, nil
	}
	if t, err := time.Parse(time.RFC3339, v); err == nil {
		if name == "after" {
			return &msgKey{t.Unix(), math.MaxInt64}, nil
		}
		return &msgKey{t.Unix(), math.MinInt64}, nil
	}
	k, ok, err := b.store.Key(b.ctx, chat, v)
	if err != nil {
		return nil, err
	}
	if !ok {
		return nil, fmt.Errorf("%s must be a message id from this chat or an RFC 3339 time", name)
	}
	return &k, nil
}

// agentWhoami names the linked account: its phone JID, its LID and its WhatsApp name.
func (b *Bridge) agentWhoami(req agentReq) (any, error) {
	if err := parseArgs(req, &struct{}{}); err != nil {
		return nil, err
	}
	me := b.account()
	if me.Phone == "" {
		return nil, errors.New("no WhatsApp account is linked: open Keely and link the phone first")
	}
	out := map[string]string{"jid": me.JID(), "name": me.Name}
	if me.LID != "" {
		out["lid"] = me.LID + "@lid"
	}
	return out, nil
}

// chatMsg is a message with the chat it belongs to, for results that span chats.
type chatMsg struct {
	agentMsg
	JID  string `json:"jid"`
	Chat string `json:"chat"`
}

// agentReadNew returns the messages stored since a cursor, across chats, in the order they arrived.
func (b *Bridge) agentReadNew(req agentReq) (any, error) {
	var a struct {
		After  string   `json:"after_cursor"`
		Chats  []string `json:"chats"`
		FromMe bool     `json:"include_from_me"`
		Limit  int      `json:"limit"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	after := int64(-1)
	if a.After != "" {
		n, err := strconv.ParseInt(a.After, 10, 64)
		if err != nil || n < 0 {
			return nil, errors.New("after_cursor must be a next_cursor from read_new")
		}
		after = n
	}
	chats, err := b.visibleChats(req.Hide)
	if err != nil {
		return nil, err
	}
	byJID := make(map[string]Chat, len(chats))
	for _, c := range chats {
		byJID[c.JID] = c
	}
	for _, j := range a.Chats {
		if _, ok := byJID[j]; !ok {
			return nil, fmt.Errorf("unknown chat %q: use a jid from list_chats", j)
		}
	}
	found, next, more, err := b.store.Arrived(b.ctx, after, a.Chats, a.FromMe, clamp(a.Limit, 100, 500))
	if err != nil {
		return nil, err
	}
	out := []chatMsg{}
	for _, f := range found {
		// Hidden chats are skipped here; the cursor still moves past their messages.
		if c, ok := byJID[f.chat]; ok {
			out = append(out, chatMsg{b.toAgentMsg(c, f.Msg), c.JID, c.Name})
		}
	}
	return map[string]any{"messages": out, "next_cursor": strconv.FormatInt(next, 10), "has_more": more}, nil
}

func (b *Bridge) agentSearch(req agentReq) (any, error) {
	var a struct {
		Query  string `json:"query"`
		JID    string `json:"jid"`
		From   string `json:"from"`
		Kind   string `json:"kind"`
		After  string `json:"after"`
		Before string `json:"before"`
		Limit  int    `json:"limit"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	f := searchFilter{query: strings.TrimSpace(a.Query), chat: a.JID, kind: a.Kind}
	if f.query == "" && a.From == "" && a.Kind == "" && a.After == "" && a.Before == "" {
		return nil, errors.New("give a query or a filter")
	}
	if a.Kind != "" && !slices.Contains(searchKinds, a.Kind) {
		return nil, errors.New("kind must be one of " + strings.Join(searchKinds, ", "))
	}
	for _, t := range []struct {
		name, v string
		to      *int64
	}{{"after", a.After, &f.after}, {"before", a.Before, &f.before}} {
		if t.v == "" {
			continue
		}
		at, err := time.Parse(time.RFC3339, t.v)
		if err != nil {
			return nil, errors.New(t.name + " must be an RFC 3339 time with an offset, such as 2026-12-16T08:00:00+07:00")
		}
		*t.to = at.Unix()
	}
	chats, err := b.visibleChats(req.Hide)
	if err != nil {
		return nil, err
	}
	byJID := make(map[string]Chat, len(chats))
	for _, c := range chats {
		byJID[c.JID] = c
	}
	if a.JID != "" {
		if _, ok := byJID[a.JID]; !ok {
			return nil, fmt.Errorf("unknown chat %q: use a jid from list_chats", a.JID)
		}
	}
	switch from := strings.TrimSpace(a.From); {
	case from == "":
	case strings.EqualFold(from, "me"):
		f.fromMe = true
	default:
		// A 1:1 chat's messages don't name their sender: the chat does.
		f.from = from
		if strings.Contains(from, "@") {
			f.from = b.person(from)
		}
		for _, c := range chats {
			if !strings.HasSuffix(c.JID, "@g.us") && (c.JID == f.from || (!strings.Contains(from, "@") && strings.Contains(strings.ToLower(c.Name), strings.ToLower(from)))) {
				f.fromChats = append(f.fromChats, c.JID)
			}
		}
	}
	found, err := b.store.Search(b.ctx, f, clamp(a.Limit, 20, 100), func(chat string) bool { _, ok := byJID[chat]; return ok })
	if err != nil {
		return nil, err
	}
	out := []chatMsg{}
	for _, m := range found {
		c := byJID[m.chat]
		out = append(out, chatMsg{b.toAgentMsg(c, m.Msg), c.JID, c.Name})
	}
	return out, nil
}

// describe renders a message's content as text, naming what isn't text.
func describe(kind, text, caption string) string {
	join := func(tag, s string) string { return strings.TrimSpace(tag + " " + s) }
	switch kind {
	case "":
		return text
	case core.KindImage:
		return join("[photo]", text)
	case core.KindVideo:
		return join("[video]", text)
	case core.KindSticker:
		return "[sticker]"
	case core.KindRevoked:
		return "[deleted]"
	case core.KindDocument:
		return join("[document: "+text+"]", caption)
	case core.KindCall:
		return join("[call]", text)
	case core.KindAudio:
		return text
	default:
		return join("["+kind+"]", text)
	}
}

func stamp(ts int64) string {
	if ts <= 0 {
		return ""
	}
	return time.Unix(ts, 0).Format(time.RFC3339)
}

func clamp(v, def, max int) int {
	if v <= 0 {
		return def
	}
	return min(v, max)
}

type found struct {
	Msg
	chat string
}

// searchKinds are the kinds a search can ask for; text is a message without media.
var searchKinds = []string{"text", "link", core.KindImage, core.KindVideo, core.KindDocument, core.KindAudio, core.KindSticker, core.KindCall}

// searchFilter says which messages Search returns. Empty fields don't filter.
type searchFilter struct {
	query, chat, kind string
	after, before     int64 // Unix seconds, both exclusive
	fromMe            bool
	// Someone else: a JID, or part of a name; fromChats are their 1:1 chats.
	from      string
	fromChats []string
}

// Search finds messages, newest first, in the chats `visible` lets through.
func (s *Store) Search(ctx context.Context, f searchFilter, limit int, visible func(chat string) bool) ([]found, error) {
	like := func(q string) string {
		return "%" + strings.NewReplacer(`\`, `\\`, `%`, `\%`, `_`, `\_`).Replace(q) + "%"
	}
	query := `SELECT chat, ` + msgCols + ` FROM messages WHERE kind != ?`
	args := []any{core.KindRevoked}
	and := func(cond string, v ...any) {
		query += ` AND ` + cond
		args = append(args, v...)
	}
	if f.query != "" {
		and(`(text LIKE ? ESCAPE '\' OR caption LIKE ? ESCAPE '\')`, like(f.query), like(f.query))
	}
	if f.chat != "" {
		and(`chat = ?`, f.chat)
	}
	if f.kind == "text" {
		and(`kind = ''`)
	} else if f.kind == "link" {
		and(`kind = '' AND (text LIKE '%http://%' OR text LIKE '%https://%')`)
	} else if f.kind != "" {
		and(`kind = ?`, f.kind)
	}
	if f.after != 0 {
		and(`ts > ?`, f.after)
	}
	if f.before != 0 {
		and(`ts < ?`, f.before)
	}
	if f.fromMe {
		and(`from_me = 1`)
	}
	if f.from != "" {
		chats, _ := json.Marshal(append([]string{}, f.fromChats...))
		who, v := `sender = ?`, f.from
		if !strings.Contains(f.from, "@") {
			who, v = `sender_name LIKE ? ESCAPE '\'`, like(f.from)
		}
		and(`from_me = 0 AND (`+who+` OR (sender = '' AND chat IN (SELECT value FROM json_each(?))))`, v, string(chats))
	}
	rows, err := s.db.QueryContext(ctx, query+` ORDER BY ts DESC, rowid DESC`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []found
	for len(out) < limit && rows.Next() {
		var f found
		var err error
		f.Msg, err = scanMsg(rowScan(func(dest ...any) error { return rows.Scan(append([]any{&f.chat}, dest...)...) }))
		if err != nil {
			return nil, err
		}
		if visible(f.chat) {
			out = append(out, f)
		}
	}
	return out, rows.Err()
}
