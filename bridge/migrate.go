package main

import (
	"bufio"
	"context"
	"crypto/sha256"
	"database/sql"
	"errors"
	"flag"
	"fmt"
	"io"
	"io/fs"
	"net"
	"os"
	"path/filepath"
	"time"

	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/store/sqlstore"

	"keely/bridge/core"
)

// `keely-bridge migrate-wacli` moves a wacli archive into Keely for good: a last import of its
// messages, then a copy of every media file those messages use into Keely's media folder. After
// it, nothing in Keely's archive points at wacli's store.
//
// It only reads wacli's store. Each message's own `file` column is the record of progress: a path
// outside the media folder is still to do, so a run that was interrupted is simply run again.

// adoptJob is one message whose media file lives outside the media folder.
type adoptJob struct {
	chat, id string
	file     string // the message's stored path: the source itself, or "" when the source was found later
	src      string
}

type adoptCount struct{ copied, reused, missing, conflicts int }

func runMigrate(args []string, out io.Writer) error {
	fl := flag.NewFlagSet("migrate-wacli", flag.ContinueOnError)
	home, _ := os.UserHomeDir()
	dataFlag := fl.String("data", defaultDataDir(), "Keely's data folder")
	srcFlag := fl.String("wacli", filepath.Join(home, ".wacli"), "wacli's store folder")
	if err := fl.Parse(args); err != nil {
		return err
	}
	data, err := filepath.Abs(*dataFlag)
	if err != nil {
		return err
	}
	src, err := filepath.Abs(*srcFlag)
	if err != nil {
		return err
	}
	wacliDB := filepath.Join(src, "wacli.db")
	if _, err := os.Stat(wacliDB); err != nil {
		return fmt.Errorf("no wacli archive at %s", wacliDB)
	}
	if _, err := os.Stat(filepath.Join(data, "chats.db")); err != nil {
		return fmt.Errorf("no Keely archive in %s", data)
	}
	// The app writes the same rows while it runs.
	for _, sock := range []string{agentSock, agentROSock} {
		if c, err := net.DialTimeout("unix", filepath.Join(data, sock), time.Second); err == nil {
			c.Close()
			return errors.New("Keely is running: quit it first")
		}
	}

	ctx := context.Background()
	log := stderrLog{module: "migrate"}
	sessionDB, err := openDB(filepath.Join(data, "session.db"))
	if err != nil {
		return err
	}
	defer sessionDB.Close()
	container := sqlstore.NewWithDB(sessionDB, "sqlite3", log.Sub("store"))
	if err := container.Upgrade(ctx); err != nil {
		return fmt.Errorf("session db: %w", err)
	}
	chatDB, err := openDB(filepath.Join(data, "chats.db"))
	if err != nil {
		return err
	}
	defer chatDB.Close()
	st, err := openStore(ctx, chatDB)
	if err != nil {
		return fmt.Errorf("chat db: %w", err)
	}

	backup := filepath.Join(data, "backup", "before-wacli-"+time.Now().Format("20060102-150405.000000"))
	if err := os.MkdirAll(backup, 0o700); err != nil {
		return err
	}
	for name, db := range map[string]*sql.DB{"chats.db": chatDB, "session.db": sessionDB} {
		if _, err := db.ExecContext(ctx, `VACUUM INTO ?`, filepath.Join(backup, name)); err != nil {
			return fmt.Errorf("backup %s: %w", name, err)
		}
	}
	fmt.Fprintf(out, "backup: %s\n", backup)

	mediaDir := filepath.Join(data, "media")
	if err := os.MkdirAll(mediaDir, 0o700); err != nil {
		return err
	}
	b := &Bridge{ctx: ctx, log: log, container: container, store: st, out: bufio.NewWriter(io.Discard),
		dirty: make(chan struct{}, 1), mediaDir: mediaDir, contactsStale: true}
	// The session store knows LIDs and contact names, which imported tags need.
	if dev, err := container.GetFirstDevice(ctx); err == nil {
		b.cli = whatsmeow.NewClient(dev, log.Sub("client"))
	}

	wacli, err := sql.Open("sqlite", readOnlyURI(ctx, wacliDB)+"&_pragma=busy_timeout(5000)")
	if err != nil {
		return err
	}
	defer wacli.Close()
	wacli.SetMaxOpenConns(1) // the attached session store belongs to one connection
	imported, err := b.importWacliFrom(wacli, filepath.Join(src, "session.db"))
	if err != nil {
		return fmt.Errorf("import: %w", err)
	}
	fmt.Fprintf(out, "messages imported: %d\n", imported)

	jobs, err := b.adoptJobs(wacli)
	if err != nil {
		return err
	}
	var n adoptCount
	for _, j := range jobs {
		if err := b.adopt(j, &n); err != nil {
			return fmt.Errorf("media of message %s: %w", j.id, err)
		}
	}
	fmt.Fprintf(out, "media files: %d copied, %d already copied, %d missing at the source, %d left because another file has their name\n",
		n.copied, n.reused, n.missing, n.conflicts)

	left, total, err := b.outsideFiles()
	if err != nil {
		return err
	}
	fmt.Fprintf(out, "messages with a file: %d, of which outside Keely's media folder: %d\n", total, left)
	if left > 0 {
		return errors.New("some media is still outside Keely's media folder: keep wacli's store")
	}
	return st.SetMeta(ctx, "wacli_migrated", time.Now().UTC().Format(time.RFC3339))
}

// adoptJobs lists the media to copy in: files of messages stored outside the media folder, and
// files wacli downloaded only after their message was imported.
func (b *Bridge) adoptJobs(wacli *sql.DB) ([]adoptJob, error) {
	var jobs []adoptJob
	rows, err := b.store.db.QueryContext(b.ctx, `SELECT chat, id, file FROM messages WHERE file <> ''`)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var j adoptJob
		if err := rows.Scan(&j.chat, &j.id, &j.file); err != nil {
			rows.Close()
			return nil, err
		}
		if core.Outside(j.file, b.mediaDir, string(os.PathSeparator)) {
			j.src = j.file
			jobs = append(jobs, j)
		}
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}

	type late struct{ jid, id, path string }
	var lates []late
	rows, err = wacli.QueryContext(b.ctx, `SELECT chat_jid, msg_id, local_path FROM messages WHERE COALESCE(local_path, '') <> ''`)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var l late
		if err := rows.Scan(&l.jid, &l.id, &l.path); err != nil {
			rows.Close()
			return nil, err
		}
		lates = append(lates, l)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}
	b.mu.Lock()
	chatOf := chatOfFn(b.importedLIDs)
	b.mu.Unlock()
	for _, l := range lates {
		chat, ok := chatOf(l.jid)
		if !ok {
			continue
		}
		var kind, file string
		err := b.store.db.QueryRowContext(b.ctx, `SELECT kind, file FROM messages WHERE chat = ? AND id = ?`, chat, l.id).Scan(&kind, &file)
		if errors.Is(err, sql.ErrNoRows) {
			continue
		}
		if err != nil {
			return nil, err
		}
		if file == "" && (Msg{Kind: kind}).HasMedia() {
			jobs = append(jobs, adoptJob{chat: chat, id: l.id, src: l.path})
		}
	}
	return jobs, nil
}

// adopt gives one file its place in the media folder, then points its message there. The source
// is never changed, and the message keeps its old path until the copy is known to be whole.
func (b *Bridge) adopt(j adoptJob, n *adoptCount) error {
	want, err := fileSum(j.src)
	if errors.Is(err, fs.ErrNotExist) {
		n.missing++
		return nil
	}
	if err != nil {
		return err
	}
	target := b.mediaPath(j.chat, j.id, core.SafeExt(filepath.Ext(j.src)))
	have, err := fileSum(target)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	switch core.Adopt(err == nil, have == want) {
	case core.AdoptConflict:
		n.conflicts++
		return nil
	case core.AdoptCopy:
		if err := copyVerified(j.src, target, want); err != nil {
			return err
		}
		n.copied++
	case core.AdoptReuse:
		n.reused++
	}
	_, err = b.store.db.ExecContext(b.ctx, `UPDATE messages SET file = ? WHERE chat = ? AND id = ? AND file = ?`, target, j.chat, j.id, j.file)
	return err
}

// outsideFiles counts the messages with a file, and those whose file is outside the media folder.
func (b *Bridge) outsideFiles() (outside, total int, err error) {
	rows, err := b.store.db.QueryContext(b.ctx, `SELECT file FROM messages WHERE file <> ''`)
	if err != nil {
		return 0, 0, err
	}
	defer rows.Close()
	for rows.Next() {
		var file string
		if err := rows.Scan(&file); err != nil {
			return 0, 0, err
		}
		total++
		if core.Outside(file, b.mediaDir, string(os.PathSeparator)) {
			outside++
		}
	}
	return outside, total, rows.Err()
}

// readOnlyURI names a SQLite file to read without writing anything beside it. A database in WAL
// mode whose owner has stopped can't be opened read-only the plain way: that needs its "-shm"
// file, which is gone. With no other process writing, reading the file as it is is safe.
func readOnlyURI(ctx context.Context, path string) string {
	uri := "file:" + path + "?mode=ro"
	db, err := sql.Open("sqlite", uri)
	if err == nil {
		var n int
		err = db.QueryRowContext(ctx, `SELECT COUNT(*) FROM sqlite_master`).Scan(&n)
		db.Close()
	}
	if err != nil {
		return "file:" + path + "?immutable=1"
	}
	return uri
}

func fileSum(path string) ([32]byte, error) {
	var sum [32]byte
	f, err := os.Open(path)
	if err != nil {
		return sum, err
	}
	defer f.Close()
	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return sum, err
	}
	copy(sum[:], h.Sum(nil))
	return sum, nil
}

// copyVerified copies src to dst through a ".part" file, and gives dst its name only after the
// bytes on disk hash to `want`. An interrupted copy leaves no dst.
func copyVerified(src, dst string, want [32]byte) (err error) {
	part := dst + ".part"
	defer func() {
		if err != nil {
			_ = os.Remove(part)
		}
	}()
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(part, os.O_WRONLY|os.O_CREATE|os.O_TRUNC, 0o600)
	if err != nil {
		return err
	}
	if _, err = io.Copy(out, in); err == nil {
		err = out.Sync()
	}
	if cerr := out.Close(); err == nil {
		err = cerr
	}
	if err != nil {
		return err
	}
	got, err := fileSum(part)
	if err != nil {
		return err
	}
	if got != want {
		return fmt.Errorf("copy of %s does not match its source", filepath.Base(src))
	}
	return os.Rename(part, dst)
}
