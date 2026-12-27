package lithe

import (
	"encoding/json"
	"os"
	"reflect"
	"testing"
)

func TestThemeContributionsMatchManifest(t *testing.T) {
	data, err := os.ReadFile("../../../contract/v1/fixtures/manifest/themes.plugin.json")
	if err != nil {
		t.Fatal(err)
	}
	var file struct {
		Contributes ThemeContributions `json:"contributes"`
	}
	if err = json.Unmarshal(data, &file); err != nil {
		t.Fatal(err)
	}
	theme := NewThemeDefinition("dusk", "Dusk", "dark")
	theme.Colors = map[string]string{"ui.primary": "#AADDEE", "plugin.dev.lithe.test.themes.badge": "#FC0"}
	theme.Syntax = map[string]string{"keyword": "#ABC"}
	theme.Extends = "default-dark"
	theme.Palette = map[string]string{"warm": "#FFB955"}
	italic, bold := "italic", "bold"
	theme.TextMateRules = []ThemeScopeRule{{Scope: "entity.name.function", Settings: ThemeTokenStyle{Foreground: "@warm", FontStyle: &italic}}}
	theme.SemanticTokenColors = map[string]ThemeTokenStyle{"method.declaration": {Foreground: "#ACF", FontStyle: &bold}}
	got := ThemeContributions{Themes: []ThemeDefinition{theme}, Colors: []ThemeColor{{"badge", "Status badge background", "#234", "#ABC"}}}
	encoded, err := json.Marshal(got)
	if err != nil {
		t.Fatal(err)
	}
	var expected map[string]any
	var emitted any
	if err = json.Unmarshal(data, &expected); err != nil {
		t.Fatal(err)
	}
	if err = json.Unmarshal(encoded, &emitted); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(emitted, expected["contributes"]) {
		t.Fatalf("unexpected wire keys: %s", encoded)
	}
	if !reflect.DeepEqual(file.Contributes, got) {
		t.Fatalf("unexpected manifest: %+v", file.Contributes)
	}
}
