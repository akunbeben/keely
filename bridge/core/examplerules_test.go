package core

import (
	"encoding/json"
	"os"
	"reflect"
	"testing"
)

// The English example shows the defaults as they are.
func TestEnglishExampleIsTheDefaults(t *testing.T) {
	raw, err := os.ReadFile("../../examples/reply-rules.en.json")
	if err != nil {
		t.Fatal(err)
	}
	var r ReplyRules
	if err := json.Unmarshal(raw, &r); err != nil {
		t.Fatal(err)
	}
	want := DefaultReplyRules
	want.Names = []string{"sam", "sammy"}
	if !reflect.DeepEqual(r, want) {
		t.Fatalf("examples/reply-rules.en.json differs from DefaultReplyRules:\n%+v\n%+v", r, want)
	}
}
