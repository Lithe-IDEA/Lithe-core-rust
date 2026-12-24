package lithe

// Where the host finds a tool this plugin requires (plan API-23), for a
// backend that starts the tool itself.
//
// Contract: contract/v1/README.md, "Resolving a tool".

const methodToolsResolve = "lithe/host/tools/resolve"

// Tools is the tools the manifest lists in requiresTools (plan API-23).
func (h *Host) Tools() *Tools { return &Tools{host: h} }

// Tools resolves required tools.
type Tools struct{ host *Host }

// ResolvedTool is the installation of a tool the host would run.
type ResolvedTool struct {
	// Executable is the absolute path of the program to start.
	Executable string
	// Home is the installation's root directory, "" when it has none.
	Home string
	// Version is "" when the host does not know it.
	Version string
	// Environment is what the tool needs on top of this backend's own
	// environment. It may replace PATH.
	Environment map[string]string
}

// Resolve answers the installation of a required tool: the one the user chose
// for the workspace of context, or for this machine when context is nil. It
// fails with plugin.host.toolUnresolved when the tool is not installed. The
// answer holds for one start; resolve again before the next.
func (t *Tools) Resolve(tool string, context *WorkspaceContext) (*ResolvedTool, error) {
	params := map[string]any{"tool": tool}
	if context != nil {
		params["context"] = context.toValue()
	}
	result, err := t.host.request(methodToolsResolve, params)
	if err != nil {
		return nil, err
	}
	executable, _ := field(result, "executable").(string)
	if executable == "" {
		return nil, newSdkError("sdk.host.invalidResult", methodToolsResolve+" answered without an executable.")
	}
	resolved := &ResolvedTool{Executable: executable, Environment: map[string]string{}}
	resolved.Home, _ = field(result, "home").(string)
	resolved.Version, _ = field(result, "version").(string)
	environment, _ := field(result, "environment").(map[string]any)
	for name, value := range environment {
		if text, ok := value.(string); ok {
			resolved.Environment[name] = text
		}
	}
	return resolved, nil
}
