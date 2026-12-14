package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"strings"
)

// replyRulesFile, in the data folder, sets the words behind the "needs reply" mark. Without it
// the English defaults apply. The app reads it at start.
const replyRulesFile = "reply-rules.json"

// ReplyRules are the words that decide whether a chat waits for your answer. Each entry is a
// regular expression matched as whole words, ignoring case. A list given in the file replaces
// the default one.
type ReplyRules struct {
	// Acks close a conversation when a message holds nothing else: "ok", "thanks".
	Acks []string `json:"acks"`
	// Titles may follow an ack and still close it: "ok bro", "thanks so much".
	Titles []string `json:"titles"`
	// Greetings that open a message from someone you never wrote to and want an answer.
	Greetings []string `json:"greetings"`
	// Names people call you by. The first word of your WhatsApp profile name always counts.
	Names []string `json:"names"`
}

var defaultReplyRules = ReplyRules{
	Acks: []string{`ok`, `okay`, `k+`, `noted`, `yes`, `yep`, `yup`, `yeah`, `sure`, `cool`, `great`, `perfect`,
		`awesome`, `nice`, `good`, `done`, `got it`, `will do`, `sounds good`, `all ?right`, `agreed`, `np`,
		`no problem`, `no worries`, `cheers`, `thanks`, `thank you`, `thx`, `ty`, `you'?re welcome`, `welcome`,
		`lol`, `haha+`, `hehe+`, `lmao`, `amen`},
	Titles:    []string{`bro`, `dude`, `man`, `mate`, `sir`, `ma'?am`, `boss`, `babe`, `so much`, `a lot`, `again`, `too`, `all`},
	Greetings: []string{`hi`, `hey`, `hello`, `yo`, `ping`, `good (morning|afternoon|evening)`, `morning`, `evening`},
}

// loadReplyRules reads the rules from the data folder, or gives the defaults when there is no
// file. A broken file is an error: the defaults would silently mark the wrong chats.
func loadReplyRules(data string) (*ReplyRules, error) {
	r := defaultReplyRules
	raw, err := os.ReadFile(filepath.Join(data, replyRulesFile))
	if errors.Is(err, fs.ErrNotExist) {
		return &r, nil
	}
	if err != nil {
		return &r, err
	}
	var file ReplyRules
	if err := json.Unmarshal(raw, &file); err != nil {
		return &r, fmt.Errorf("%s: %w", replyRulesFile, err)
	}
	for _, f := range []struct {
		to   *[]string
		from []string
	}{
		{&r.Acks, file.Acks}, {&r.Titles, file.Titles}, {&r.Greetings, file.Greetings}, {&r.Names, file.Names},
	} {
		if f.from != nil {
			*f.to = f.from
		}
	}
	if err := r.match("").err; err != nil {
		return &defaultReplyRules, fmt.Errorf("%s: %w", replyRulesFile, err)
	}
	return &r, nil
}

// replyMatch is ReplyRules compiled, with the account's own name.
type replyMatch struct {
	ack, greet, name *regexp.Regexp
	err              error // a rule that is not a valid expression
}

// match compiles the rules, adding the first word of `profile`, the account's profile name.
func (r *ReplyRules) match(profile string) *replyMatch {
	if r == nil {
		r = &defaultReplyRules
	}
	m := &replyMatch{}
	compile := func(re string) *regexp.Regexp {
		c, err := regexp.Compile(re)
		if err != nil && m.err == nil {
			m.err = err
		}
		return c
	}
	if words := append(append([]string{}, r.Acks...), r.Titles...); len(r.Acks) > 0 {
		m.ack = compile(`(?i)^(\s*(` + strings.Join(words, "|") + `)\b[\s,.!~]*)+$`)
	}
	if len(r.Greetings) > 0 {
		m.greet = compile(`(?i)^\s*(` + strings.Join(r.Greetings, "|") + `)\b`)
	}
	names := append([]string{}, r.Names...)
	if first, _, _ := strings.Cut(strings.TrimSpace(profile), " "); len([]rune(first)) >= 3 {
		names = append(names, regexp.QuoteMeta(first))
	}
	if len(names) > 0 {
		m.name = compile(`(?i)\b(` + strings.Join(names, "|") + `)\b`)
	}
	return m
}

// calls reports whether a message greets you or calls you by name.
func (m *replyMatch) calls(text string) bool {
	return m.greet != nil && m.greet.MatchString(text) || m.name != nil && m.name.MatchString(text)
}
