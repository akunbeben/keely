// keely-bridge connects one WhatsApp account as a linked device and speaks JSON lines with the
// desktop UI: commands arrive on stdin, events leave on stdout, logs go to stderr.
// It exits when stdin closes, so it never outlives the UI.
package main

import (
	"bufio"
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"runtime/debug"
	"strings"
	"sync"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/store"
	"go.mau.fi/whatsmeow/store/sqlstore"
	"go.mau.fi/whatsmeow/types"
	waLog "go.mau.fi/whatsmeow/util/log"
	_ "modernc.org/sqlite"

	"keely/bridge/core"
)

type Bridge struct {
	ctx       context.Context
	log       waLog.Logger
	container *sqlstore.Container
	store     *Store

	outMu sync.Mutex
	out   *bufio.Writer

	mu      sync.Mutex
	cli     *whatsmeow.Client
	running bool   // a login or connect attempt owns cli
	open    string // chat the UI shows
	peeking bool   // it shows without being read: nothing in it is marked read
	focused bool   // whether the UI window has focus
	dirty   chan struct{}

	schedWake chan struct{} // runs the scheduler now, after a schedule changes

	mediaDir string
	schedDir string          // copies of scheduled messages' files, one folder per message
	fetching map[string]bool // media downloads running, by chat/id
	failed   map[string]bool // media that could not be downloaded this run
	sem      chan struct{}   // bounds parallel downloads

	avatarQ      chan string
	avatarQueued map[string]bool

	// All contacts, read once and again only after a contact or name change.
	contacts      map[types.JID]types.ContactInfo
	contactsStale bool
	tagsFixed     bool // tag fixes ran this run
	// From an imported archive: LID user to phone number, and phone number to name.
	importedLIDs  map[string]string
	importedNames map[string]string
	lastChats     [32]byte // hash of the last chat list sent, to skip unchanged ones

	offline bool // opened read-only by `keely-bridge mcp` while the app is closed

	replyRules *core.ReplyRules // the words behind the "needs reply" mark

	draftMu   sync.Mutex
	draftSeq  int
	draftWait map[string]chan draftAnswer // draft events the UI hasn't answered, by id
	// The data folder, where the app keeps local.json.
	dataDir string
	// Requests to change local.json that the UI hasn't answered, by id.
	localWait map[string]chan string

	links map[string]*linkPreview // link previews fetched this run, by address (under mu)

	testMembers []member // tests only: every group's members, in place of asking WhatsApp
}

func openDB(path string) (*sql.DB, error) {
	// A 1 MiB page cache, half SQLite's default: the queries go through indexes, and two
	// databases stay open for as long as the app runs.
	db, err := sql.Open("sqlite", "file:"+path+"?_pragma=foreign_keys(1)&_pragma=busy_timeout(10000)&_pragma=journal_mode(WAL)&_pragma=cache_size(-1024)")
	if err == nil {
		db.SetMaxOpenConns(1)
	}
	return db, err
}

func main() {
	if len(os.Args) > 1 && os.Args[1] == "mcp" {
		if err := runMCP(os.Args[2:]); err != nil {
			fmt.Fprintln(os.Stderr, "keely-bridge mcp:", err)
			os.Exit(1)
		}
		return
	}
	if len(os.Args) > 1 && os.Args[1] == "migrate-wacli" {
		if err := runMigrate(os.Args[2:], os.Stdout); err != nil {
			fmt.Fprintln(os.Stderr, "keely-bridge migrate-wacli:", err)
			os.Exit(1)
		}
		return
	}
	data := flag.String("data", "", "folder for the session and chat history")
	flag.Parse()
	if *data == "" {
		fmt.Fprintln(os.Stderr, "keely-bridge: -data is required")
		os.Exit(2)
	}
	if err := run(*data); err != nil {
		fmt.Fprintln(os.Stderr, "keely-bridge:", err)
		os.Exit(1)
	}
}

func run(data string) error {
	// Stored media paths are absolute, so agents in another folder can open them.
	data, err := filepath.Abs(data)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(data, 0o700); err != nil {
		return err
	}
	// A chat bridge holds little: collect garbage sooner and keep the heap near 64 MiB.
	debug.SetGCPercent(50)
	debug.SetMemoryLimit(64 << 20)
	ctx := context.Background()
	log := stderrLog{module: "wa"}
	store.DeviceProps.Os = new("Keely")

	sessionDB, err := openDB(filepath.Join(data, "session.db"))
	if err != nil {
		return err
	}
	container := sqlstore.NewWithDB(sessionDB, "sqlite3", log.Sub("store"))
	if err := container.Upgrade(ctx); err != nil {
		return fmt.Errorf("session db: %w", err)
	}
	chatDB, err := openDB(filepath.Join(data, "chats.db"))
	if err != nil {
		return err
	}
	st, err := openStore(ctx, chatDB)
	if err != nil {
		return fmt.Errorf("chat db: %w", err)
	}

	mediaDir := filepath.Join(data, "media")
	if err := os.MkdirAll(mediaDir, 0o700); err != nil {
		return err
	}
	b := &Bridge{ctx: ctx, log: log, container: container, store: st,
		out: bufio.NewWriter(os.Stdout), dirty: make(chan struct{}, 1), schedWake: make(chan struct{}, 1),
		dataDir: data, mediaDir: mediaDir, schedDir: filepath.Join(data, "scheduled"), fetching: map[string]bool{}, failed: map[string]bool{}, sem: make(chan struct{}, 3),
		avatarQ: make(chan string, 4096), avatarQueued: map[string]bool{}, contactsStale: true}
	b.importedLIDs, b.importedNames = st.Imported(ctx)
	rules, rulesErr := loadReplyRules(data)
	b.replyRules = rules
	go b.avatarLoop()
	go b.chatsLoop()
	go b.scheduleLoop()
	b.markDirty()
	if rulesErr != nil {
		b.log.Errorf("%v", rulesErr)
		b.fail("Reply rules not loaded, using the defaults. " + rulesErr.Error())
	}
	go b.start()
	if ln, err := b.serveAgents(data); err != nil {
		b.log.Warnf("agents: %v", err)
	} else {
		defer ln.Close()
	}

	in := bufio.NewScanner(os.Stdin)
	in.Buffer(make([]byte, 64*1024), 4*1024*1024)
	for in.Scan() {
		var c command
		if err := json.Unmarshal(in.Bytes(), &c); err != nil {
			b.log.Warnf("bad command: %v", err)
			continue
		}
		b.handle(c)
	}
	if cli := b.client(); cli != nil {
		cli.Disconnect()
	}
	return nil
}

// emit writes one event line. Writes from event handlers and commands interleave, so it locks.
func (b *Bridge) emit(v map[string]any) {
	b.outMu.Lock()
	defer b.outMu.Unlock()
	if err := json.NewEncoder(b.out).Encode(v); err != nil {
		b.log.Errorf("emit: %v", err)
		return
	}
	b.out.Flush()
}

func (b *Bridge) state(state string, extra map[string]any) {
	ev := map[string]any{"t": "state", "state": state}
	for k, v := range extra {
		ev[k] = v
	}
	b.emit(ev)
}

func (b *Bridge) fail(text string) { b.emit(map[string]any{"t": "error", "text": text}) }

func (b *Bridge) client() *whatsmeow.Client {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.cli
}

// markDirty asks chatsLoop to resend the chat list. Bursts (a history sync) coalesce into one send.
func (b *Bridge) markDirty() {
	select {
	case b.dirty <- struct{}{}:
	default:
	}
}

func (b *Bridge) chatsLoop() {
	for range b.dirty {
		chats, err := b.store.Chats(b.ctx)
		if err != nil {
			b.log.Errorf("chats: %v", err)
			continue
		}
		b.nameChats(chats)
		b.markNeedsReply(chats)
		b.queueAvatars(chats)
		body, err := json.Marshal(chats)
		if err != nil {
			continue
		}
		// Receipts, avatar checks and history replays often change nothing the list shows.
		if sum := sha256.Sum256(body); sum != b.lastChats {
			b.lastChats = sum
			b.emit(map[string]any{"t": "chats", "chats": json.RawMessage(body)})
		}
		time.Sleep(150 * time.Millisecond)
	}
}

// start links or reconnects the account. Only one attempt runs at a time.
func (b *Bridge) start() {
	b.mu.Lock()
	if b.running {
		b.mu.Unlock()
		return
	}
	b.running = true
	b.mu.Unlock()
	defer func() {
		b.mu.Lock()
		b.running = false
		b.mu.Unlock()
	}()

	dev, err := b.container.GetFirstDevice(b.ctx)
	if err != nil {
		b.fail("Couldn't open the session: " + err.Error())
		return
	}
	cli := whatsmeow.NewClient(dev, b.log.Sub("client"))
	cli.EmitAppStateEventsOnFullSync = true
	cli.AddEventHandler(b.onEvent)
	b.mu.Lock()
	b.cli = cli
	first := !b.tagsFixed
	b.tagsFixed = true
	b.mu.Unlock()
	if first {
		// The client's store knows LIDs and contact names, which stored tags need.
		go b.fixMentions()
	}

	if cli.Store.ID == nil {
		b.link(cli)
		return
	}
	b.state("connecting", map[string]any{"linked": true})
	for delay := 2 * time.Second; ; delay = min(delay*2, time.Minute) {
		if err := cli.Connect(); err == nil {
			return
		} else {
			b.log.Warnf("connect: %v", err)
		}
		b.state("offline", nil)
		time.Sleep(delay)
		if b.client() != cli {
			return
		}
	}
}

// link shows QR codes until the phone scans one or they run out.
func (b *Bridge) link(cli *whatsmeow.Client) {
	qr, err := cli.GetQRChannel(b.ctx)
	if err != nil {
		b.fail("Couldn't prepare the QR code: " + err.Error())
		return
	}
	if err := cli.Connect(); err != nil {
		b.state("qr_expired", nil)
		b.fail("Can't reach WhatsApp. Check your internet connection.")
		return
	}
	for item := range qr {
		switch item.Event {
		case whatsmeow.QRChannelEventCode:
			b.state("qr", map[string]any{"qr": item.Code})
		case "success":
			b.state("connecting", nil)
		case "timeout":
			cli.Disconnect()
			b.state("qr_expired", nil)
		case whatsmeow.QRChannelEventError:
			cli.Disconnect()
			b.state("qr_expired", nil)
			b.fail("Couldn't link the device. Try again.")
		}
	}
}

// setOpen says which chat the UI shows. peek: the user looks without reading, so the chat is
// never the active one.
func (b *Bridge) setOpen(jid string, peek bool) {
	b.mu.Lock()
	b.open, b.peeking = jid, peek
	b.mu.Unlock()
}

func (b *Bridge) setFocused(on bool) {
	b.mu.Lock()
	b.focused = on
	b.mu.Unlock()
}

func (b *Bridge) isOpen(chat string) bool {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.open == chat
}

// active is the chat the user is looking at now: open, with the window focused.
func (b *Bridge) active() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	if !b.focused || b.peeking {
		return ""
	}
	return b.open
}

type stderrLog struct{ module string }

func (l stderrLog) logf(level, msg string, args ...any) {
	line := fmt.Sprintf(msg, args...)
	// Status updates aren't shown, and WhatsApp often withholds their keys from linked devices.
	if strings.Contains(line, "status@broadcast") {
		return
	}
	fmt.Fprintf(os.Stderr, "%s [%s %s] %s\n", time.Now().Format("15:04:05"), l.module, level, line)
}
func (l stderrLog) Warnf(msg string, args ...any)  { l.logf("WARN", msg, args...) }
func (l stderrLog) Errorf(msg string, args ...any) { l.logf("ERROR", msg, args...) }
func (l stderrLog) Infof(msg string, args ...any)  { l.logf("INFO", msg, args...) }
func (l stderrLog) Debugf(string, ...any)          {}
func (l stderrLog) Sub(module string) waLog.Logger { return stderrLog{module: l.module + "/" + module} }
