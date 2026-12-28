package lithe

import (
	"encoding/json"
	"testing"
)

func TestApplicationReplies(t *testing.T) {
	for expected, result := range map[string]any{
		`{"targets":[]}`:   ApplicationTargets(),
		`{"arguments":[]}`: ApplicationLaunch(nil),
		`{"arguments":["two words"],"temporaryFiles":[{"name":"args"}]}`: ApplicationLaunch([]string{"two words"}, map[string]any{"name": "args"}),
	} {
		value, err := json.Marshal(result)
		if err != nil || string(value) != expected {
			t.Fatalf("want %s got %s %v", expected, value, err)
		}
	}
}
