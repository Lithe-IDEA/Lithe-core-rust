package lithe_test

import (
	"github.com/Lithe-IDEA/Lithe-core-rust/shared/plugins/sdk/go/lithe"
	"strings"
	"testing"
	"time"
)

func buildHost(t *testing.T, provider lithe.BuildProvider, versions string) (*testHost, any) {
	t.Helper()
	b := lithe.NewBackend("build-test")
	must(t, b.Build(provider))
	h := startHost(t, b)
	h.request(0, "initialize", j(t, `{"capabilities":{"experimental":{"litheLogging":{"versions":[0]},"litheBuild":{"versions":`+versions+`}}}}`))
	a, _ := h.answer(0)
	return h, at(a, "result", "capabilities", "experimental", "litheBuild")
}
func TestBuildMethods(t *testing.T) {
	h, v := buildHost(t, lithe.BuildProvider{
		Model: func(r lithe.BuildRequest, _ *lithe.Context) (lithe.BuildModel, error) {
			return lithe.BuildModel{Projects: []lithe.BuildProject{{Name: r.BuildSystemID, Path: r.Root}}}, nil
		},
		Dependencies: func(lithe.BuildRequest, *lithe.Context) (lithe.BuildDependencies, error) {
			return lithe.BuildDependencies{}, nil
		},
		DiscoverTests: func(lithe.BuildRequest, *lithe.Context) (lithe.BuildDiscovery, error) {
			return lithe.BuildDiscovery{}, nil
		},
		RunEntrypoints: func(lithe.BuildFileRequest, *lithe.Context) (lithe.BuildEntrypoints, error) {
			return lithe.BuildEntrypoints{}, nil
		},
		Execute: func(r lithe.BuildExecuteRequest, c *lithe.BuildContext) (lithe.BuildResult, error) {
			pct := 123
			c.Report("step", "log", &pct)
			return lithe.BuildResult{Output: r.Task + ":" + r.ModelTask.Name}, nil
		},
		Test: func(r lithe.BuildTestRequest, c *lithe.BuildContext) (lithe.BuildResult, error) {
			return lithe.BuildResult{ExitCode: 2, Output: r.Suite}, nil
		},
		PrepareRun: func(r lithe.BuildRunRequest, c *lithe.BuildContext) (lithe.BuildRunPlan, error) {
			return lithe.BuildRunPlan{Executable: lithe.BuildExecutable{Kind: "command", Value: "tool"}, Arguments: r.LaunchOptions.Arguments, WorkingDirectory: r.Root, Environment: r.LaunchOptions.Environment}, nil
		},
		PrepareDebug: func(r lithe.BuildRunRequest, c *lithe.BuildContext) (lithe.BuildDebugPlan, error) {
			return lithe.BuildDebugPlan{Program: "bin/app", Arguments: []string{}, WorkingDirectory: r.Root, Environment: map[string]string{}}, nil
		},
	}, `[0,1]`)
	eq(t, v, `{"version":1}`)
	for _, tc := range []struct{ method, extra, want string }{
		{"model", "", `{"format":"litheBuildModel","version":0,"projects":[{"name":"demo","path":"."}]}`},
		{"dependencies", "", `{"format":"litheDependencies","version":0,"dependencies":[]}`},
		{"discoverTests", "", `{"format":"litheTestDiscovery","version":0,"tests":[]}`},
		{"runEntrypoints", `,"file":"demo.txt"`, `{"format":"litheRunEntrypoints","version":0,"entrypoints":[]}`},
		{"execute", `,"operationID":"42","task":"build","modelTask":{"name":"sample","path":"."}`, `{"exitCode":0,"output":"build:sample"}`},
		{"test", `,"operationID":"42","suite":"unit"`, `{"exitCode":2,"output":"unit"}`},
		{"prepareRun", `,"operationID":"42","launchOptions":{"execution":"task","arguments":["a b",""],"runtimeArguments":[],"environment":{"APP_PROFILES":"dev,test"}}`, `{"executable":{"kind":"command","value":"tool"},"arguments":["a b",""],"workingDirectory":".","environment":{"APP_PROFILES":"dev,test"}}`},
		{"prepareDebug", `,"operationID":"42"`, `{"program":"bin/app","arguments":[],"workingDirectory":".","environment":{}}`},
	} {
		method := "lithe/build/" + tc.method
		h.request(42, method, j(t, `{"buildSystemID":"demo","root":"."`+tc.extra+`}`))
		a, before := h.answer(42)
		eq(t, a["result"], tc.want)
		if tc.method == "execute" {
			if len(before) != 2 || before[0]["method"] != "lithe/build/progress" {
				t.Fatal(before)
			}
			eq(t, before[0]["params"], `{"operationID":"42","percentage":100,"message":"step","output":"log"}`)
			before = before[1:]
		}
		if len(before) != 1 || before[0]["method"] != "lithe/log" || at(before[0], "params", "operation") != method {
			t.Fatal(method, before)
		}
	}
}
func TestBuildVersionAndInvalidOperations(t *testing.T) {
	p := lithe.BuildProvider{RunEntrypoints: func(lithe.BuildFileRequest, *lithe.Context) (lithe.BuildEntrypoints, error) {
		return lithe.BuildEntrypoints{}, nil
	}, Execute: func(lithe.BuildExecuteRequest, *lithe.BuildContext) (lithe.BuildResult, error) {
		return lithe.BuildResult{}, nil
	}}
	h, v := buildHost(t, p, `[0]`)
	eq(t, v, `{"version":0}`)
	h.request(1, "lithe/build/runEntrypoints", map[string]string{})
	a, _ := h.answer(1)
	eq(t, at(a, "error", "code"), `-32601`)
	for _, x := range []string{`null`, `{}`, `{"operationID":"other"}`, `{"operationID":"2","launchOptions":{"execution":"task"}}`} {
		h.request(2, "lithe/build/execute", j(t, x))
		a, _ = h.answer(2)
		eq(t, at(a, "error", "code"), `-32602`)
	}
	h, v = buildHost(t, p, `[2]`)
	if v != nil {
		t.Fatal(v)
	}
	h.request(3, "lithe/build/execute", map[string]string{"operationID": "3"})
	a, _ = h.answer(3)
	eq(t, at(a, "error", "code"), `-32601`)
}
func TestBuildCancellation(t *testing.T) {
	started := make(chan *lithe.BuildContext, 1)
	h, _ := buildHost(t, lithe.BuildProvider{Execute: func(_ lithe.BuildExecuteRequest, c *lithe.BuildContext) (lithe.BuildResult, error) {
		started <- c
		select {
		case <-c.Cancellation().Done():
		case <-time.After(3 * time.Second):
			return lithe.BuildResult{}, lithe.ErrCancelled
		}
		c.Progress("late")
		return lithe.BuildResult{}, nil
	}}, `[0]`)
	h.request(5, "lithe/build/execute", map[string]string{"operationID": "5"})
	ctx := within(t, started)
	h.notify("$/cancelRequest", map[string]int{"id": 5})
	a, frames := h.answer(5)
	eq(t, at(a, "error", "code"), `-32800`)
	if len(frames) != 0 {
		t.Fatal(frames)
	}
	ctx.Progress("after")
	h.request(6, "shutdown", nil)
	_, frames = h.answer(6)
	for _, f := range frames {
		if f["method"] == "lithe/build/progress" {
			t.Fatal(f)
		}
	}
}
func TestBuildResultLimitAndFailure(t *testing.T) {
	h, _ := buildHost(t, lithe.BuildProvider{Execute: func(lithe.BuildExecuteRequest, *lithe.BuildContext) (lithe.BuildResult, error) {
		return lithe.BuildResult{Output: strings.Repeat("x", 1<<20)}, nil
	}, PrepareRun: func(lithe.BuildRunRequest, *lithe.BuildContext) (lithe.BuildRunPlan, error) {
		return lithe.BuildRunPlan{}, nil
	}}, `[0]`)
	h.request(1, "lithe/build/execute", map[string]string{"operationID": "1"})
	a, _ := h.answer(1)
	if len(at(a, "result", "output").(string)) != 1<<20 {
		t.Fatal("truncated")
	}
	h.request(2, "lithe/build/prepareRun", map[string]string{"operationID": "2"})
	a, frames := h.answer(2)
	if a["error"] == nil || len(frames) != 1 || at(frames[0], "params", "kind") != "operationFailed" {
		t.Fatal(a, frames)
	}
}
