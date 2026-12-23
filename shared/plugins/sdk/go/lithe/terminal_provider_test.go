package lithe

import (
	"encoding/json"
	"os"
	"reflect"
	"testing"
)

func TestTerminalProviderManifest(t *testing.T) {
	data, err := os.ReadFile("../../../contract/v1/fixtures/ui/native-terminal.plugin.json")
	if err != nil {
		t.Fatal(err)
	}
	var file struct {
		UI               struct{ TerminalProviders []TerminalProvider }
		Permissions      []string
		ActivationEvents []string
	}
	if err := json.Unmarshal(data, &file); err != nil {
		t.Fatal(err)
	}
	provider := file.UI.TerminalProviders[0]
	if provider.ActivationEvent() != file.ActivationEvents[0] || TerminalProviderPermission != file.Permissions[1] {
		t.Fatal("wrong activation or permission")
	}
	encoded, err := json.Marshal(provider)
	if err != nil {
		t.Fatal(err)
	}
	var expected struct {
		UI struct{ TerminalProviders []any }
	}
	var actual any
	if err := json.Unmarshal(data, &expected); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(encoded, &actual); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(actual, expected.UI.TerminalProviders[0]) {
		t.Fatalf("unexpected provider: %s", encoded)
	}
	icon, err := json.Marshal(TerminalIcon{Path: "icons/terminal.svg", Mode: "original"})
	if err != nil || string(icon) != `{"path":"icons/terminal.svg","mode":"original"}` {
		t.Fatalf("icon = %s, %v", icon, err)
	}
}
