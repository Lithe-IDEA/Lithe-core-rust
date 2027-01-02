package lithe

// ThemeContributions is the data-only contributes field of plugin.json.
// Declare requires.ui = 0 and ui.contribute. Core validates these declarations
// before publishing them, without starting the plugin.
type ThemeContributions struct {
	Themes []ThemeDefinition `json:"themes,omitempty"`
	Colors []ThemeColor      `json:"colors,omitempty"`
	// Snippets are offered by editor completion without a running backend.
	Snippets []Snippet `json:"snippets,omitempty"`
}

// Snippet is text in LSP snippet syntax, offered for a prefix in some languages.
type Snippet struct {
	Prefix      string   `json:"prefix"`
	Body        string   `json:"body"`
	Description string   `json:"description,omitempty"`
	Languages   []string `json:"languages"`
}

// ThemeDefinition belongs to its declaring plugin. A theme selector is
// plugin:<plugin ID>:<theme ID>. Colors can refer to local palette names.
type ThemeDefinition struct {
	Version             int                        `json:"version"`
	ID                  string                     `json:"id"`
	Name                string                     `json:"name"`
	Type                string                     `json:"type"`
	Extends             string                     `json:"extends,omitempty"`
	Palette             map[string]string          `json:"palette,omitempty"`
	Colors              map[string]string          `json:"colors,omitempty"`
	Syntax              map[string]string          `json:"syntax,omitempty"`
	TextMateRules       []ThemeScopeRule           `json:"textMateRules,omitempty"`
	SemanticTokenColors map[string]ThemeTokenStyle `json:"semanticTokenColors,omitempty"`
}

// ThemeColor registers a local ID exposed as --lithe-plugin-<id> on the owner's page.
type ThemeColor struct {
	ID          string `json:"id"`
	Description string `json:"description"`
	Light       string `json:"light"`
	Dark        string `json:"dark"`
}

// ThemeScopeRule styles a comma-separated list of scopes.
type ThemeScopeRule struct {
	Scope    string          `json:"scope"`
	Settings ThemeTokenStyle `json:"settings"`
}

// ThemeTokenStyle uses a nil font style to inherit and an empty one to clear.
type ThemeTokenStyle struct {
	Foreground string  `json:"foreground,omitempty"`
	FontStyle  *string `json:"fontStyle,omitempty"`
}

// NewThemeDefinition starts a version-one theme with the given light or dark appearance.
func NewThemeDefinition(id, name, appearance string) ThemeDefinition {
	return ThemeDefinition{Version: 1, ID: id, Name: name, Type: appearance}
}
