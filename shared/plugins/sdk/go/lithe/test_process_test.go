package lithe

import "testing"

func TestChildProcessUsesOnlyTheCurrentTestRun(t *testing.T) {
	start := map[string]any{"label": "example", "testRunID": "previous"}
	got := TestProcess("current", start)
	if got["label"] != "example" || got["testRunID"] != "current" || start["testRunID"] != "previous" {
		t.Fatalf("process = %v, original = %v", got, start)
	}
}
