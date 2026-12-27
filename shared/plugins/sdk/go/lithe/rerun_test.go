package lithe

import (
	"reflect"
	"testing"
)

func TestRerunAllowsEmptyAlternateData(t *testing.T) {
	data := map[string]any{"debug": true}
	want := map[string]any{"function": "app.run", "data": data}
	if got := Rerun("app.run", data, nil); !reflect.DeepEqual(got, want) {
		t.Fatalf("single = %v", got)
	}
	want["alternateData"] = map[string]any{}
	if got := Rerun("app.run", data, map[string]any{}); !reflect.DeepEqual(got, want) {
		t.Fatalf("pair = %v", got)
	}
}
