package main

import (
	"os"
	"path/filepath"
	"testing"

	"keely/bridge/core"
)

func TestReplyRulesFile(t *testing.T) {
	dir := t.TempDir()
	if r, err := loadReplyRules(dir); err != nil || len(r.Acks) == 0 {
		t.Fatalf("no file: %v %v", r, err)
	}
	write := func(s string) { os.WriteFile(filepath.Join(dir, replyRulesFile), []byte(s), 0o600) }
	write(`{"names": ["boss man"]}`)
	r, err := loadReplyRules(dir)
	if err != nil || len(r.Acks) != len(core.DefaultReplyRules.Acks) || len(r.Names) != 1 {
		t.Fatalf("a list given replaces only that list: %v %v", r, err)
	}
	write(`{"acks": ["(ok"]}`)
	if _, err := loadReplyRules(dir); err == nil {
		t.Fatal("a broken expression is an error")
	}
	write(`{acks}`)
	if _, err := loadReplyRules(dir); err == nil {
		t.Fatal("broken JSON is an error")
	}
}
