package lithe

import (
	"encoding/json"
	"io/fs"
	"regexp"
	"strings"
	"sync"
	"time"
)

const (
	// BuildVersion is the newest supported litheBuild protocol version.
	BuildVersion         = 1
	maxBuildResultBytes  = 32 << 20
	maxBuildMessageBytes = 4 << 10
	maxBuildOutputBytes  = 64 << 10
	buildModel           = "lithe/build/model"
	buildDependencies    = "lithe/build/dependencies"
	buildExecute         = "lithe/build/execute"
	buildTest            = "lithe/build/test"
	buildDiscover        = "lithe/build/discoverTests"
	buildRun             = "lithe/build/prepareRun"
	buildDebug           = "lithe/build/prepareDebug"
	buildEntrypoints     = "lithe/build/runEntrypoints"
)

// BuildContext scopes progress to a single task, test or preparation.
type BuildContext struct {
	*Context
	mu     sync.Mutex
	active bool
}

// Report emits bounded output, ignoring reports after cancellation or return.
func (c *BuildContext) Report(message, output string, percent *int) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if !c.active || c.Cancellation().IsCancelled() {
		return
	}
	p := map[string]any{"operationID": c.operationID}
	if message != "" {
		p["message"] = boundedText(message, maxBuildMessageBytes)
	}
	if output != "" {
		p["output"] = boundedText(output, maxBuildOutputBytes)
	}
	if percent != nil {
		p["percentage"] = min(100, max(0, *percent))
	}
	c.shared.write(map[string]any{"jsonrpc": "2.0", "method": "lithe/build/progress", "params": p})
}
func (c *BuildContext) Progress(message string) { c.Report(message, "", nil) }
func (c *BuildContext) ProgressPercent(message string, percentage int) {
	c.Report(message, "", &percentage)
}

type buildHandler func(json.RawMessage) (func(*BuildContext) (any, error), error)

func bindBuild[P, R any, C any](handlers map[string]buildHandler, method string, handler func(P, *C) (R, error), ctx func(*BuildContext) *C) {
	if handler == nil {
		return
	}
	handlers[method] = func(data json.RawMessage) (func(*BuildContext) (any, error), error) {
		var request P
		if err := json.Unmarshal(data, &request); err != nil {
			return nil, err
		}
		return func(call *BuildContext) (any, error) {
			result, err := handler(request, ctx(call))
			if err != nil {
				return nil, err
			}
			return buildReply(result)
		}, nil
	}
}

// Build registers a single provider before serving, independently of litheFunctions.
func (b *Backend) Build(p BuildProvider) error {
	handlers := map[string]buildHandler{}
	read := func(c *BuildContext) *Context { return c.Context }
	operation := func(c *BuildContext) *BuildContext { return c }
	bindBuild(handlers, buildModel, p.Model, read)
	bindBuild(handlers, buildDependencies, p.Dependencies, read)
	bindBuild(handlers, buildDiscover, p.DiscoverTests, read)
	bindBuild(handlers, buildEntrypoints, p.RunEntrypoints, read)
	bindBuild(handlers, buildExecute, p.Execute, operation)
	bindBuild(handlers, buildTest, p.Test, operation)
	bindBuild(handlers, buildRun, p.PrepareRun, operation)
	bindBuild(handlers, buildDebug, p.PrepareDebug, operation)
	s := b.shared
	s.mu.Lock()
	defer s.mu.Unlock()
	if len(handlers) == 0 || s.state.phase != phaseIdle || s.state.buildHandlers != nil {
		return newSdkError("sdk.build.invalidRegistration", "Declare one non-empty build provider before serving.")
	}
	s.state.buildHandlers = handlers
	return nil
}

func buildReply(value any) (any, error) {
	invalid := newSdkError("sdk.build.invalidResult", "Invalid build result.")
	switch r := value.(type) {
	case BuildModel:
		return struct {
			Format  string `json:"format"`
			Version int    `json:"version"`
			BuildModel
		}{"litheBuildModel", 0, r}, nil
	case BuildDependencies:
		return map[string]any{"format": "litheDependencies", "version": 0, "dependencies": nonNil(r.Dependencies)}, nil
	case BuildDiscovery:
		return map[string]any{"format": "litheTestDiscovery", "version": 0, "tests": nonNil(r.Tests)}, nil
	case BuildEntrypoints:
		return map[string]any{"format": "litheRunEntrypoints", "version": 0, "entrypoints": nonNil(r.Entrypoints)}, nil
	case BuildRunPlan:
		if (r.Executable.Kind != "command" && r.Executable.Kind != "toolchain") || r.Executable.Value == "" || r.Arguments == nil || r.Environment == nil || r.WorkingDirectory == "" {
			return nil, invalid
		}
	case BuildDebugPlan:
		if r.Program == "" || r.Arguments == nil || r.Environment == nil || r.WorkingDirectory == "" {
			return nil, invalid
		}
	case BuildResult:
		if len(r.Output) > maxBuildResultBytes {
			return nil, invalid
		}
	default:
		return nil, invalid
	}
	return value, nil
}
func nonNil[T any](s []T) []T {
	if s == nil {
		return []T{}
	}
	return s
}

var buildEnvKey = regexp.MustCompile("^[A-Za-z_][A-Za-z0-9_]{0,127}$")

func validBuildArg(x any) bool {
	text, ok := x.(string)
	return ok && len(text) <= 64<<10 && !strings.ContainsRune(text, 0)
}
func validLaunchOptions(v any) bool {
	obj, ok := v.(map[string]any)
	if !ok {
		return false
	}
	for k := range obj {
		switch k {
		case "execution", "runtimeArguments", "arguments", "environment", "workingDirectory", "entrypoint":
		default:
			return false
		}
	}
	switch obj["execution"] {
	case "application", "service", "task":
	default:
		return false
	}
	for _, k := range []string{"runtimeArguments", "arguments"} {
		xs, ok := obj[k].([]any)
		if !ok || len(xs) > 1024 {
			return false
		}
		for _, x := range xs {
			if !validBuildArg(x) {
				return false
			}
		}
	}
	env, ok := obj["environment"].(map[string]any)
	if !ok {
		return false
	}
	if len(env) > 64 {
		return false
	}
	for k, x := range env {
		if !buildEnvKey.MatchString(k) || !validBuildArg(x) {
			return false
		}
	}
	for _, k := range []string{"workingDirectory", "entrypoint"} {
		if x, present := obj[k]; present {
			t, ok := x.(string)
			if !ok || t == "" || len(t) > 4096 || strings.ContainsRune(t, 0) {
				return false
			}
			if k == "workingDirectory" && (!fs.ValidPath(t) || strings.Contains(t, "\\") || len(t) > 1 && t[1] == ':') {
				return false
			}
		}
	}
	return true
}

func (s *shared) invokeBuild(id any, method string, params any) {
	s.mu.Lock()
	handler := s.state.buildHandlers[method]
	version := s.state.buildVersion
	s.mu.Unlock()
	if handler == nil || version < 0 || method == buildEntrypoints && version < 1 {
		s.respond(id, rpcError(rpcMethodNotFound, "Build method not negotiated."))
		return
	}
	obj, ok := params.(map[string]any)
	op, _ := obj["operationID"].(string)
	progressing := method == buildExecute || method == buildTest || method == buildRun || method == buildDebug
	options, present := obj["launchOptions"]
	if !ok || progressing && (op == "" || op != requestOperationID(nil, id)) || present && !validLaunchOptions(options) {
		s.respond(id, rpcError(rpcInvalidParams, "Invalid build request."))
		return
	}
	invoke, err := handler(raw(params))
	if err != nil {
		s.respond(id, rpcError(rpcInvalidParams, "Invalid build parameters."))
		return
	}
	key := requestKey(id)
	cancel := NewCancellation()
	s.mu.Lock()
	if s.state.incoming[key] != nil {
		s.mu.Unlock()
		s.respond(id, rpcError(rpcInvalidRequest, "Duplicate request ID."))
		return
	}
	s.state.incoming[key] = &running{functionID: method, cancellation: cancel}
	s.mu.Unlock()
	go func() {
		ended := NewCancellation()
		call := &Context{build: true, shared: s, functionID: method, operationID: op, diagnosticOperationID: requestOperationID(nil, id), cancellation: cancel, host: &Host{shared: s, scope: []*Cancellation{cancel, ended}}}
		ctx := &BuildContext{Context: call, active: progressing}
		started := time.Now()
		result := runCall(func() (any, error) { return invoke(ctx) })
		ctx.mu.Lock()
		ctx.active = false
		ctx.mu.Unlock()
		ended.Cancel()
		a := s.functionAnswer(call, method, result, started)
		s.mu.Lock()
		delete(s.state.incoming, key)
		s.mu.Unlock()
		s.respond(id, a)
	}()
}
