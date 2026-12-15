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
	"crypto/rand"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/store/sqlstore"
	"go.mau.fi/whatsmeow/types"
	"google.golang.org/protobuf/proto"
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
	b := &Bridge{ctx: ctx, log: log, store: &Store{chatDB}, offline: true, contactsStale: true}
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
	case "draft_reply":
		res, err = b.agentDraft(req)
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
	NeedsReply  bool   `json:"needs_reply,omitempty"`
	Pinned      bool   `json:"pinned,omitempty"`
	Archived    bool   `json:"archived,omitempty"`
}

func (b *Bridge) agentListChats(req agentReq) (any, error) {
	var a struct {
		Filter   string `json:"filter"`
		Archived bool   `json:"include_archived"`
		Limit    int    `json:"limit"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	switch a.Filter {
	case "", "all", "unread", "needs_reply":
	default:
		return nil, fmt.Errorf("filter must be all, unread or needs_reply")
	}
	chats, err := b.visibleChats(req.Hide)
	if err != nil {
		return nil, err
	}
	limit := clamp(a.Limit, 50, 500)
	out := []agentChat{}
	for _, c := range chats {
		if (c.Archived && !a.Archived) || (a.Filter == "unread" && c.Unread == 0 && !c.MarkedUnread) || (a.Filter == "needs_reply" && !c.NeedsReply) {
			continue
		}
		if len(out) == limit {
			break
		}
		out = append(out, agentChat{JID: c.JID, Name: c.Name, Group: strings.HasSuffix(c.JID, "@g.us"),
			LastMessage: describe(c.LastKind, c.LastText, ""), LastFromMe: c.LastFromMe, LastSender: c.LastSender,
			LastAt: stamp(c.LastTS), Unread: c.Unread, NeedsReply: c.NeedsReply, Pinned: c.Pinned, Archived: c.Archived})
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
}

func (b *Bridge) toAgentMsg(c Chat, m Msg) agentMsg {
	a := agentMsg{ID: m.ID, At: stamp(m.TS), FromMe: m.FromMe, Text: describe(m.Kind, m.Text, m.Caption), Kind: m.Kind,
		QuoteID: m.QuoteID, QuoteText: m.QuoteText, Mentions: m.Mentions, MentionJIDs: m.MentionJIDs, Edited: m.Edited, Forwarded: m.Forwarded}
	if cli := b.client(); cli != nil && cli.Store.ID != nil {
		for _, j := range m.MentionJIDs {
			user, _, _ := strings.Cut(j, "@")
			if user == cli.Store.ID.User || (!cli.Store.LID.IsEmpty() && user == cli.Store.LID.User) {
				a.MentionsMe = true
			}
		}
	}
	switch {
	case m.FromMe:
		a.From = "me"
		if cli := b.client(); cli != nil && cli.Store.ID != nil {
			a.SenderJID, a.SenderName = cli.Store.ID.ToNonAD().String(), cli.Store.PushName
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
	case kindImage, kindVideo:
		a.Caption = m.Text
	case kindDocument:
		a.Filename, a.Caption = m.Text, m.Caption
	}
	if m.Kind == kindImage || m.Kind == kindVideo || m.Kind == kindDocument || m.Kind == kindSticker || m.Kind == kindAudio {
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
	case kindImage:
		m = &waE2E.ImageMessage{}
	case kindVideo:
		m = &waE2E.VideoMessage{}
	case kindDocument:
		m = &waE2E.DocumentMessage{}
	case kindSticker:
		m = &waE2E.StickerMessage{}
	case kindAudio:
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
	cli := b.client()
	if cli == nil || cli.Store.ID == nil {
		return nil, errors.New("no WhatsApp account is linked: open Keely and link the phone first")
	}
	out := map[string]string{"jid": cli.Store.ID.ToNonAD().String(), "name": cli.Store.PushName}
	if !cli.Store.LID.IsEmpty() {
		out["lid"] = cli.Store.LID.ToNonAD().String()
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
		Query string `json:"query"`
		JID   string `json:"jid"`
		Limit int    `json:"limit"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	if strings.TrimSpace(a.Query) == "" {
		return nil, errors.New("query is empty")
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
	limit := clamp(a.Limit, 20, 100)
	out := []chatMsg{}
	// Hidden chats are skipped here rather than in SQL, so fetch more and stop at the limit.
	found, err := b.store.Search(b.ctx, strings.TrimSpace(a.Query), a.JID, limit+200)
	if err != nil {
		return nil, err
	}
	for _, f := range found {
		c, ok := byJID[f.chat]
		if !ok {
			continue
		}
		out = append(out, chatMsg{b.toAgentMsg(c, f.Msg), c.JID, c.Name})
		if len(out) == limit {
			break
		}
	}
	return out, nil
}

// replyTarget checks a chat the agent writes to: visible, and a person or a group.
func (b *Bridge) replyTarget(jid, text string, hide []string) (Chat, string, error) {
	if b.offline {
		return Chat{}, "", errAppClosed
	}
	text = strings.TrimSpace(text)
	if text == "" {
		return Chat{}, "", errors.New("text is empty")
	}
	c, err := b.findChat(jid, hide)
	if err != nil {
		return Chat{}, "", err
	}
	if !replyable(c.JID) {
		return Chat{}, "", errors.New("this chat takes no messages")
	}
	return c, text, nil
}

// agentDraft puts text in the chat's composer. The user reads it there and sends it, or not.
func (b *Bridge) agentDraft(req agentReq) (any, error) {
	var a struct {
		JID  string `json:"jid"`
		Text string `json:"text"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	c, text, err := b.replyTarget(a.JID, a.Text, req.Hide)
	if err != nil {
		return nil, err
	}
	b.emit(map[string]any{"t": "draft", "jid": c.JID, "text": text})
	return map[string]any{"status": "Draft placed in the Keely composer for " + c.Name + ". Nothing was sent: the user reviews and sends it."}, nil
}

// agentSchedule queues a message the app sends at its time. It shows in the scheduled list,
// where the user can edit or cancel it.
func (b *Bridge) agentSchedule(req agentReq) (any, error) {
	var a struct {
		JID  string `json:"jid"`
		Text string `json:"text"`
		At   string `json:"at"`
	}
	if err := parseArgs(req, &a); err != nil {
		return nil, err
	}
	c, text, err := b.replyTarget(a.JID, a.Text, req.Hide)
	if err != nil {
		return nil, err
	}
	at, err := time.Parse(time.RFC3339, a.At)
	if err != nil {
		return nil, errors.New("at must be an RFC 3339 time with an offset, such as 2026-12-16T08:00:00+07:00")
	}
	if !at.After(time.Now()) {
		return nil, errors.New("at must be in the future")
	}
	var tags []member
	tagNote := ""
	if jid, err := types.ParseJID(c.JID); err == nil && jid.Server == types.GroupServer && tagStartRe.MatchString(text) {
		ctx, cancel := context.WithTimeout(b.ctx, 20*time.Second) // well inside the socket's minute
		members, err := b.groupMembers(ctx, jid)
		cancel()
		if err != nil {
			return nil, fmt.Errorf("nothing was scheduled: the group's members, needed for the @ tags, could not be loaded: %w", err)
		}
		text, tags = findTags(text, members)
		names := make([]string, len(tags))
		for i, t := range tags {
			names[i] = t.Name
		}
		tagNote = " No @ in the text matches a member's name, so nobody is tagged."
		if len(names) > 0 {
			tagNote = " Tagged: " + strings.Join(names, ", ") + "."
		}
	}
	raw := make([]byte, 8)
	_, _ = rand.Read(raw)
	m := Scheduled{ID: hex.EncodeToString(raw), JID: c.JID, Text: text, Mentions: tags, At: at.Unix()}
	if err := b.store.AddScheduled(b.ctx, m); err != nil {
		return nil, err
	}
	b.emitScheduled()
	b.wakeSchedule()
	return map[string]any{"id": m.ID, "status": "Scheduled for " + c.Name + " at " + stamp(m.At) +
		"." + tagNote + " Keely sends it then if it is open and online. The user can edit or cancel it in the app."}, nil
}

// describe renders a message's content as text, naming what isn't text.
func describe(kind, text, caption string) string {
	join := func(tag, s string) string { return strings.TrimSpace(tag + " " + s) }
	switch kind {
	case "":
		return text
	case kindImage:
		return join("[photo]", text)
	case kindVideo:
		return join("[video]", text)
	case kindSticker:
		return "[sticker]"
	case kindRevoked:
		return "[deleted]"
	case kindDocument:
		return join("[document: "+text+"]", caption)
	case kindCall:
		return join("[call]", text)
	case kindAudio:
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

// Search finds messages whose text or caption contains q, newest first, in one chat or all.
func (s *Store) Search(ctx context.Context, q, chat string, limit int) ([]found, error) {
	like := "%" + strings.NewReplacer(`\`, `\\`, `%`, `\%`, `_`, `\_`).Replace(q) + "%"
	query := `SELECT chat, ` + msgCols + ` FROM messages
		WHERE (text LIKE ? ESCAPE '\' OR caption LIKE ? ESCAPE '\') AND kind != ?`
	args := []any{like, like, kindRevoked}
	if chat != "" {
		query += ` AND chat = ?`
		args = append(args, chat)
	}
	query += ` ORDER BY ts DESC LIMIT ?`
	args = append(args, limit)
	rows, err := s.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []found
	for rows.Next() {
		var f found
		var err error
		f.Msg, err = scanMsg(rowScan(func(dest ...any) error { return rows.Scan(append([]any{&f.chat}, dest...)...) }))
		if err != nil {
			return nil, err
		}
		out = append(out, f)
	}
	return out, rows.Err()
}
