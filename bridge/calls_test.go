package main

import (
	"testing"

	"go.mau.fi/whatsmeow/proto/waSyncAction"
	"google.golang.org/protobuf/proto"
)

func TestCallLabel(t *testing.T) {
	rec := func(res waSyncAction.CallLogRecord_CallResult, in, video bool, secs int64) *waSyncAction.CallLogRecord {
		return &waSyncAction.CallLogRecord{CallResult: res.Enum(), IsIncoming: proto.Bool(in), IsVideo: proto.Bool(video), Duration: proto.Int64(secs)}
	}
	cases := []struct {
		r             *waSyncAction.CallLogRecord
		text, caption string
		ok            bool
	}{
		{rec(waSyncAction.CallLogRecord_CONNECTED, false, false, 135), "Voice call", "2:15", true},
		{rec(waSyncAction.CallLogRecord_CONNECTED, true, true, 3729), "Video call", "1:02:09", true},
		{rec(waSyncAction.CallLogRecord_MISSED, true, false, 0), "Missed voice call", "", true},
		{rec(waSyncAction.CallLogRecord_MISSED, false, true, 0), "Video call", "No answer", true},
		{rec(waSyncAction.CallLogRecord_REJECTED, true, false, 0), "Declined voice call", "", true},
		{rec(waSyncAction.CallLogRecord_ONGOING, false, false, 0), "", "", false},
	}
	for _, c := range cases {
		text, caption, ok := callLabel(c.r)
		if text != c.text || caption != c.caption || ok != c.ok {
			t.Errorf("%v: got %q %q %v, want %q %q %v", c.r, text, caption, ok, c.text, c.caption, c.ok)
		}
	}
}
