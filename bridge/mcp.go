package main

// `keely-bridge mcp` is a Model Context Protocol server on stdin/stdout, so AI agents can read
// chats and prepare replies. It forwards each tool call to the running app (agent.go); with the
// app closed it answers read tools from the data folder itself.

import (
	"bufio"
	"encoding/json"
	"flag"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
)

var mcpVersions = []string{"2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"}

const mcpInstructions = `These are the user's private WhatsApp chats in Keely.
Find chats with list_chats (filter needs_reply shows who waits for an answer), then read_messages.
Nothing is sent without the user: draft_reply puts text in the chat's composer for the user to review and send.
schedule_message queues a message that Keely sends at that time; only use it when the user asked for a scheduled message.
Write replies in the language and tone of the chat.`

const mcpReadOnlyInstructions = `These are the user's private WhatsApp chats in Keely.
Find chats with list_chats (filter needs_reply shows who waits for an answer), then read_messages.
This connection is read-only: it cannot draft, schedule or send messages.`

type mcpTool struct {
	Name        string         `json:"name"`
	Description string         `json:"description"`
	InputSchema map[string]any `json:"inputSchema"`
	Annotations map[string]any `json:"annotations"`
}

func obj(required []string, props map[string]any) map[string]any {
	s := map[string]any{"type": "object", "properties": props, "additionalProperties": false}
	if len(required) > 0 {
		s["required"] = required
	}
	return s
}

func prop(typ, desc string) map[string]any { return map[string]any{"type": typ, "description": desc} }

var jidProp = prop("string", "The chat's jid, from list_chats.")

var readOnly = map[string]any{"readOnlyHint": true, "openWorldHint": false}

var mcpTools = []mcpTool{
	{
		Name:        "list_chats",
		Description: "List WhatsApp chats, newest first, with their last message, unread count and whether someone waits for a reply.",
		InputSchema: obj(nil, map[string]any{
			"filter":           map[string]any{"type": "string", "enum": []string{"all", "unread", "needs_reply"}, "description": "all (default), unread, or needs_reply: chats where someone wrote last and seems to wait for an answer."},
			"include_archived": prop("boolean", "Include archived chats. Default false."),
			"limit":            prop("integer", "Most chats to return. Default 50, at most 500."),
		}),
		Annotations: readOnly,
	},
	{
		Name:        "read_messages",
		Description: "Read a chat's messages, oldest first. Without bounds it returns the newest. has_more says whether more messages remain: pass before as the first message's id for older ones, or after as the last message's id for newer ones. Does not mark them read.",
		InputSchema: obj([]string{"jid"}, map[string]any{
			"jid":    jidProp,
			"limit":  prop("integer", "How many messages. Default 30, at most 200."),
			"before": prop("string", "Only messages older than this message id from the chat, or this RFC 3339 time."),
			"after":  prop("string", "Only messages newer than this message id from the chat, or this RFC 3339 time. With after, the page starts at the oldest match."),
		}),
		Annotations: readOnly,
	},
	{
		Name:        "read_new",
		Description: "Read messages that arrived since a cursor, across all chats, in the order Keely stored them. A message that arrives late, such as one delivered after Keely was offline, still comes after the cursor, whatever its timestamp. Call without after_cursor to get only the current next_cursor. Then pass each next_cursor back; repeat while has_more. Edits and deletions of earlier messages don't appear again. Does not mark messages read.",
		InputSchema: obj(nil, map[string]any{
			"after_cursor":    prop("string", "The next_cursor from the previous read_new. Omit it to start from now."),
			"chats":           map[string]any{"type": "array", "items": map[string]any{"type": "string"}, "description": "Only these chats, by jid from list_chats. Optional."},
			"include_from_me": prop("boolean", "Include the user's own messages. Default false."),
			"limit":           prop("integer", "Most messages. Default 100, at most 500."),
		}),
		Annotations: readOnly,
	},
	{
		Name:        "whoami",
		Description: "The linked WhatsApp account: its jid (phone number), lid and name. Match them against a message's mention_jids or sender_jid.",
		InputSchema: obj(nil, map[string]any{}),
		Annotations: readOnly,
	},
	{
		Name:        "search_messages",
		Description: "Search message text and captions across all chats, or in one chat, newest first.",
		InputSchema: obj([]string{"query"}, map[string]any{
			"query": prop("string", "Text to find, case-insensitive."),
			"jid":   prop("string", "Search only this chat. Optional."),
			"limit": prop("integer", "Most results. Default 20, at most 100."),
		}),
		Annotations: readOnly,
	},
	{
		Name:        "draft_reply",
		Description: "Put a reply in a chat's composer in Keely. Nothing is sent: the user reviews, edits and sends it. If the composer already has text, the draft is added below it. Needs Keely running.",
		InputSchema: obj([]string{"jid", "text"}, map[string]any{
			"jid":  jidProp,
			"text": prop("string", "The message text."),
		}),
		Annotations: map[string]any{"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false},
	},
	{
		Name:        "schedule_message",
		Description: "Schedule a text message that Keely sends at the given time, if it is open and online then. It shows in the app's scheduled list, where the user can edit or cancel it. Use only when the user asked for a scheduled message. Needs Keely running.",
		InputSchema: obj([]string{"jid", "text", "at"}, map[string]any{
			"jid":  jidProp,
			"text": prop("string", "The message text. In a group, @Name tags the member with that exact name; the result lists who is tagged."),
			"at":   prop("string", "When to send, RFC 3339 with an offset, such as 2026-12-16T08:00:00+07:00. Must be in the future."),
		}),
		Annotations: map[string]any{"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true},
	},
}

// readTool reports whether a tool only reads. Unknown tools count as writing.
func readTool(name string) bool {
	for _, t := range mcpTools {
		if t.Name == name {
			return t.Annotations["readOnlyHint"] == true
		}
	}
	return false
}

// toolsFor lists the tools an agent may call.
func toolsFor(readOnly bool) []mcpTool {
	if !readOnly {
		return mcpTools
	}
	var out []mcpTool
	for _, t := range mcpTools {
		if readTool(t.Name) {
			out = append(out, t)
		}
	}
	return out
}

type rpcReq struct {
	ID     json.RawMessage `json:"id,omitempty"`
	Method string          `json:"method"`
	Params json.RawMessage `json:"params,omitempty"`
}

type rpcErr struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

type mcpServer struct {
	hide     []string
	readOnly bool
	call     func(agentReq) (json.RawMessage, error)
}

func runMCP(args []string) error {
	fs := flag.NewFlagSet("mcp", flag.ContinueOnError)
	data := fs.String("data", defaultDataDir(), "Keely's data folder")
	hide := fs.String("hide", "", "comma-separated chats the agent may not see, by jid or exact name")
	readOnly := fs.Bool("read-only", false, "offer only the tools that read; Keely refuses the others")
	if err := fs.Parse(args); err != nil {
		return err
	}
	s := &mcpServer{hide: splitList(*hide), readOnly: *readOnly, call: func(req agentReq) (json.RawMessage, error) {
		if res, ok, err := callAgentSocket(*data, *readOnly, req); ok {
			return res, err
		}
		b, closeAll, err := openOffline(*data)
		if err != nil {
			return nil, err
		}
		defer closeAll()
		return b.agentCall(req, *readOnly)
	}}
	return s.serve(os.Stdin, os.Stdout)
}

func splitList(s string) []string {
	var out []string
	for _, p := range strings.Split(s, ",") {
		if p = strings.TrimSpace(p); p != "" {
			out = append(out, p)
		}
	}
	return out
}

// defaultDataDir is the folder the app uses: KEELY_DATA, else the platform's data folder, as
// rune's AppDirs resolves it.
func defaultDataDir() string {
	if d := os.Getenv("KEELY_DATA"); d != "" {
		return d
	}
	const id = "keely"
	if root := os.Getenv("RUNE_DIRS_ROOT"); root != "" {
		return filepath.Join(root, "data", id)
	}
	home, _ := os.UserHomeDir()
	switch runtime.GOOS {
	case "darwin":
		return filepath.Join(home, "Library", "Application Support", id)
	case "windows":
		if d := os.Getenv("APPDATA"); d != "" {
			return filepath.Join(d, id)
		}
		return filepath.Join(home, "AppData", "Roaming", id)
	}
	if d := os.Getenv("XDG_DATA_HOME"); filepath.IsAbs(d) {
		return filepath.Join(d, id)
	}
	return filepath.Join(home, ".local", "share", id)
}

// serve answers JSON-RPC lines until stdin closes.
func (s *mcpServer) serve(r io.Reader, w io.Writer) error {
	in := bufio.NewScanner(r)
	in.Buffer(make([]byte, 64*1024), 16*1024*1024)
	out := json.NewEncoder(w)
	for in.Scan() {
		line := in.Bytes()
		if len(strings.TrimSpace(string(line))) == 0 {
			continue
		}
		var req rpcReq
		if err := json.Unmarshal(line, &req); err != nil {
			if err := out.Encode(map[string]any{"jsonrpc": "2.0", "id": nil, "error": rpcErr{-32700, "parse error"}}); err != nil {
				return err
			}
			continue
		}
		res, rerr := s.handle(req)
		if len(req.ID) == 0 || string(req.ID) == "null" {
			continue // a notification gets no answer
		}
		resp := map[string]any{"jsonrpc": "2.0", "id": req.ID}
		if rerr != nil {
			resp["error"] = rerr
		} else {
			resp["result"] = res
		}
		if err := out.Encode(resp); err != nil {
			return err
		}
	}
	return in.Err()
}

func (s *mcpServer) handle(req rpcReq) (any, *rpcErr) {
	switch req.Method {
	case "initialize":
		var p struct {
			ProtocolVersion string `json:"protocolVersion"`
		}
		_ = json.Unmarshal(req.Params, &p)
		instructions := mcpInstructions
		if s.readOnly {
			instructions = mcpReadOnlyInstructions
		}
		version := mcpVersions[0]
		if slices.Contains(mcpVersions, p.ProtocolVersion) {
			version = p.ProtocolVersion
		}
		return map[string]any{
			"protocolVersion": version,
			"capabilities":    map[string]any{"tools": map[string]any{}},
			"serverInfo":      map[string]any{"name": "keely", "version": "0.1.0"},
			"instructions":    instructions,
		}, nil
	case "ping":
		return map[string]any{}, nil
	case "tools/list":
		return map[string]any{"tools": toolsFor(s.readOnly)}, nil
	case "tools/call":
		var p struct {
			Name      string          `json:"name"`
			Arguments json.RawMessage `json:"arguments"`
		}
		if err := json.Unmarshal(req.Params, &p); err != nil {
			return nil, &rpcErr{-32602, "invalid params"}
		}
		if !slices.ContainsFunc(toolsFor(s.readOnly), func(t mcpTool) bool { return t.Name == p.Name }) {
			return nil, &rpcErr{-32602, "unknown tool: " + p.Name}
		}
		res, err := s.call(agentReq{Tool: p.Name, Args: p.Arguments, Hide: s.hide})
		if err != nil {
			return toolText(err.Error(), true), nil
		}
		return toolText(string(res), false), nil
	}
	if strings.HasPrefix(req.Method, "notifications/") {
		return nil, nil
	}
	return nil, &rpcErr{-32601, "method not found: " + req.Method}
}

func toolText(text string, isError bool) map[string]any {
	return map[string]any{"content": []map[string]any{{"type": "text", "text": text}}, "isError": isError}
}
