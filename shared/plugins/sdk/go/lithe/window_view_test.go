package lithe_test

import (
	"testing"

	"github.com/Lithe-IDEA/Lithe-core-rust/shared/plugins/sdk/go/lithe"
)

func TestShowViewNamesAContextOnlyForAToolWindow(t *testing.T) {
	backend := lithe.NewBackend("test-backend")
	window := backend.Handle().Host().Window()
	s := startSession(t, backend, []any{0})

	context := testContext()
	for _, show := range []struct {
		viewID  string
		context *lithe.WorkspaceContext
		params  string
	}{
		{"dev.example.notes.panel", &context, `{"viewID": "dev.example.notes.panel", "context": {"contextID": "w1", "generation": 2}}`},
		{"dev.example.notes.manager", nil, `{"viewID": "dev.example.notes.manager"}`},
	} {
		showing := background(func() (any, error) { return nil, window.ShowView(show.viewID, show.context) })
		request := s.take("lithe/host/window/showView")
		eq(t, request["params"], show.params)
		s.reply(request, map[string]any{"shown": true})
		must(t, done(t, showing).err)
	}
}
