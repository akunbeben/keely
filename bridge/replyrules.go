package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"

	"keely/bridge/core"
)

// replyRulesFile, in the data folder, sets the words behind the "needs reply" mark. Without it
// the English defaults apply. The app reads it at start.
const replyRulesFile = "reply-rules.json"

// loadReplyRules reads the rules from the data folder, or gives the defaults when there is no
// file. A broken file is an error: the defaults would silently mark the wrong chats.
func loadReplyRules(data string) (*core.ReplyRules, error) {
	r := core.DefaultReplyRules
	raw, err := os.ReadFile(filepath.Join(data, replyRulesFile))
	if errors.Is(err, fs.ErrNotExist) {
		return &r, nil
	}
	if err != nil {
		return &r, err
	}
	var file core.ReplyRules
	if err := json.Unmarshal(raw, &file); err != nil {
		return &r, fmt.Errorf("%s: %w", replyRulesFile, err)
	}
	merged, err := r.Merge(file)
	if err != nil {
		return &r, fmt.Errorf("%s: %w", replyRulesFile, err)
	}
	return &merged, nil
}
