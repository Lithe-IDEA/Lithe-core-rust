package lithe_test

import (
	"reflect"
	"testing"

	"github.com/Lithe-IDEA/Lithe-core-rust/shared/plugins/sdk/go/lithe"
)

func TestARequiredToolResolvesForAWorkspaceOrTheMachine(t *testing.T) {
	backend := lithe.NewBackend("test-backend")
	tools := backend.Handle().Host().Tools()
	s := startSession(t, backend, []any{0})

	context := testContext()
	asking := background(func() (*lithe.ResolvedTool, error) { return tools.Resolve("interpreter", &context) })
	request := s.take("lithe/host/tools/resolve")
	eq(t, request["params"], `{"tool": "interpreter", "context": {"contextID": "w1", "generation": 2}}`)
	s.reply(request, map[string]any{
		"executable": "/opt/interpreter/bin/interpreter", "home": "/opt/interpreter", "version": "3.2.1",
		"environment": map[string]any{"PATH": "/opt/interpreter/bin:/usr/bin"},
	})
	answer := done(t, asking)
	must(t, answer.err)
	want := &lithe.ResolvedTool{
		Executable: "/opt/interpreter/bin/interpreter", Home: "/opt/interpreter", Version: "3.2.1",
		Environment: map[string]string{"PATH": "/opt/interpreter/bin:/usr/bin"},
	}
	if !reflect.DeepEqual(answer.value, want) {
		t.Fatalf("resolved %+v, want %+v", answer.value, want)
	}

	// Without a workspace the machine's choice counts, and an installation may
	// have neither a home nor a version.
	asking = background(func() (*lithe.ResolvedTool, error) { return tools.Resolve("interpreter", nil) })
	request = s.take("lithe/host/tools/resolve")
	eq(t, request["params"], `{"tool": "interpreter"}`)
	s.reply(request, map[string]any{"executable": "/usr/bin/interpreter", "environment": map[string]any{}})
	answer = done(t, asking)
	must(t, answer.err)
	if answer.value.Executable != "/usr/bin/interpreter" || answer.value.Home != "" || answer.value.Version != "" || len(answer.value.Environment) != 0 {
		t.Fatalf("resolved %+v", answer.value)
	}

	asking = background(func() (*lithe.ResolvedTool, error) { return tools.Resolve("interpreter", nil) })
	s.reply(s.take("lithe/host/tools/resolve"), map[string]any{})
	if answer = done(t, asking); code(answer.err) != "sdk.host.invalidResult" {
		t.Fatalf("an answer without an executable: %v", answer.err)
	}
}
