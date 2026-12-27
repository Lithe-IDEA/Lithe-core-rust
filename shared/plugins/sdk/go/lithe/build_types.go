package lithe

import "encoding/json"

// BuildRequest contains the effective build instance. Root is workspace-relative.
// ModelInputs preserves the optional versioned shared model without losing fields.
type BuildRequest struct {
	BuildSystemID   string                     `json:"buildSystemID"`
	Root            string                     `json:"root"`
	Options         map[string]json.RawMessage `json:"options"`
	OptionArguments []string                   `json:"optionArguments"`
	Environment     map[string]string          `json:"environment"`
	Project         *BuildSelection            `json:"project"`
	Target          *BuildSelection            `json:"target"`
	Refresh         bool                       `json:"refresh"`
	Tool            *struct {
		Executable string `json:"executable"`
	} `json:"tool"`
	ModelInputs json.RawMessage `json:"modelInputs"`
}

type BuildSelection struct {
	Name       string         `json:"name"`
	Path       string         `json:"path"`
	Tags       []string       `json:"tags,omitempty"`
	Properties map[string]any `json:"properties,omitempty"`
}

type BuildOperation struct {
	BuildRequest
	OperationID   string   `json:"operationID"`
	UserArguments []string `json:"userArguments"`
}
type BuildExecuteRequest struct {
	BuildOperation
	Task      string          `json:"task"`
	ModelTask *BuildSelection `json:"modelTask"`
}
type BuildTestRequest struct {
	BuildOperation
	Suite    string          `json:"suite"`
	Case     string          `json:"case"`
	Selector json.RawMessage `json:"selector"`
}
type BuildRunRequest struct {
	BuildOperation
	Run           string              `json:"run"`
	LaunchOptions *BuildLaunchOptions `json:"launchOptions"`
}

// BuildLaunchOptions holds the resolved launch fields. Environment includes
// variables with dedicated controls in run[].editor.environmentFields.
// Forward values without printing them.
type BuildLaunchOptions struct {
	Execution        string            `json:"execution"`
	RuntimeArguments []string          `json:"runtimeArguments"`
	Arguments        []string          `json:"arguments"`
	Environment      map[string]string `json:"environment"`
	Entrypoint       string            `json:"entrypoint,omitempty"`
	WorkingDirectory string            `json:"workingDirectory,omitempty"`
}
type BuildFileRequest struct {
	BuildRequest
	File string `json:"file"`
}

// BuildModel contains the provider's canonical model fields, excluding format and version.
// Core validates project IDs, references and any optional model-backed choices.
type BuildModel struct {
	Projects              []BuildProject      `json:"projects,omitempty"`
	Targets               []BuildTarget       `json:"targets,omitempty"`
	Tasks                 []BuildTask         `json:"tasks,omitempty"`
	ContentRoots          []BuildContentRoot  `json:"contentRoots,omitempty"`
	OptionValues          map[string][]string `json:"optionValues,omitempty"`
	OptionDefaults        map[string][]string `json:"optionDefaults,omitempty"`
	OptionExcludePrefixes map[string]string   `json:"optionExcludePrefixes,omitempty"`
	OptionActiveChoices   map[string][]string `json:"optionActiveChoices,omitempty"`
}
type BuildProject struct {
	Name        string         `json:"name"`
	Path        string         `json:"path,omitempty"`
	DisplayName string         `json:"displayName,omitempty"`
	Parent      string         `json:"parent,omitempty"`
	Properties  map[string]any `json:"properties,omitempty"`
}
type BuildTarget struct {
	Name       string         `json:"name"`
	Project    string         `json:"project,omitempty"`
	Path       string         `json:"path,omitempty"`
	Tags       []string       `json:"tags,omitempty"`
	Properties map[string]any `json:"properties,omitempty"`
}
type BuildTask struct {
	Name        string         `json:"name"`
	Project     string         `json:"project,omitempty"`
	Path        string         `json:"path,omitempty"`
	Template    string         `json:"template"`
	DisplayName string         `json:"displayName,omitempty"`
	Description string         `json:"description,omitempty"`
	Category    []string       `json:"category,omitempty"`
	Execution   string         `json:"execution,omitempty"`
	Properties  map[string]any `json:"properties,omitempty"`
}
type BuildContentRoot struct {
	Project string `json:"project,omitempty"`
	Path    string `json:"path"`
	Kind    string `json:"kind"`
}
type BuildDependency struct {
	Name       string            `json:"name"`
	Group      string            `json:"group,omitempty"`
	Version    string            `json:"version,omitempty"`
	Scope      string            `json:"scope,omitempty"`
	Properties map[string]string `json:"properties,omitempty"`
	Children   []BuildDependency `json:"children,omitempty"`
}
type BuildDependencies struct {
	Dependencies []BuildDependency `json:"dependencies"`
}
type BuildTest struct {
	Suite    string          `json:"suite"`
	Case     string          `json:"case"`
	Project  *BuildSelection `json:"project,omitempty"`
	Target   *BuildSelection `json:"target,omitempty"`
	Selector json.RawMessage `json:"selector,omitempty"`
}
type BuildDiscovery struct {
	Tests []BuildTest `json:"tests"`
}
type BuildEntrypoint struct {
	Run        string         `json:"run"`
	Name       string         `json:"name"`
	Entrypoint string         `json:"entrypoint"`
	Project    BuildSelection `json:"project"`
}
type BuildEntrypoints struct {
	Entrypoints []BuildEntrypoint `json:"entrypoints"`
}
type BuildResult struct {
	ExitCode int32  `json:"exitCode"`
	Output   string `json:"output"`
}
type BuildExecutable struct {
	Kind  string `json:"kind"`
	Value string `json:"value"`
}
type BuildRunPlan struct {
	OutputEncoding   string            `json:"outputEncoding,omitempty"`
	Executable       BuildExecutable   `json:"executable"`
	Arguments        []string          `json:"arguments"`
	WorkingDirectory string            `json:"workingDirectory"`
	Environment      map[string]string `json:"environment"`
}
type BuildDebugPlan struct {
	Program          string            `json:"program"`
	Arguments        []string          `json:"arguments"`
	WorkingDirectory string            `json:"workingDirectory"`
	Environment      map[string]string `json:"environment"`
}

// BuildProvider registers only non-nil handlers. RunEntrypoints requires litheBuild 1.
type BuildProvider struct {
	Model          func(BuildRequest, *Context) (BuildModel, error)
	Dependencies   func(BuildRequest, *Context) (BuildDependencies, error)
	DiscoverTests  func(BuildRequest, *Context) (BuildDiscovery, error)
	RunEntrypoints func(BuildFileRequest, *Context) (BuildEntrypoints, error)
	Execute        func(BuildExecuteRequest, *BuildContext) (BuildResult, error)
	Test           func(BuildTestRequest, *BuildContext) (BuildResult, error)
	PrepareRun     func(BuildRunRequest, *BuildContext) (BuildRunPlan, error)
	PrepareDebug   func(BuildRunRequest, *BuildContext) (BuildDebugPlan, error)
}
