package lithe_test

import (
	"encoding/json"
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

func TestViewsNotifySendsOptionalPayloadAndContext(t *testing.T) {
	backend := lithe.NewBackend("test-backend")
	views := backend.Handle().Host().Views()
	s := startSession(t, backend, []any{0})

	context := testContext()
	for _, tc := range []struct {
		topic   string
		payload any
		context *lithe.WorkspaceContext
		params  string
		answer  int
	}{
		{"account.changed", map[string]any{"revision": 2}, nil, `{"topic": "account.changed", "payload": {"revision": 2}}`, 2},
		{"preferences", nil, &context, `{"topic": "preferences", "context": {"contextID": "w1", "generation": 2}}`, 1},
	} {
		notifying := background(func() (any, error) { return views.Notify(tc.topic, tc.payload, tc.context) })
		request := s.take("lithe/host/views/notify")
		eq(t, request["params"], tc.params)
		s.reply(request, map[string]any{"notified": tc.answer})
		res := done(t, notifying)
		must(t, res.err)
		var got map[string]any
		must(t, json.Unmarshal(res.value.(json.RawMessage), &got))
		if int(got["notified"].(float64)) != tc.answer {
			t.Fatalf("got notified=%v, want %d", got["notified"], tc.answer)
		}
	}
}
