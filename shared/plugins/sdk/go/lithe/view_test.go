package lithe

import (
	"encoding/json"
	"errors"
	"testing"
)

func TestWorkspaceRelayRequiresExplicitOptIn(t *testing.T) {
	if _, err := ParseViewEvent(viewEvent(t, `{"surface":{"toolWindowID":"panel"},"agentWorkspaceRelays":true}`)); err == nil {
		t.Fatal("accepted workspace relay without relays")
	}
	e, err := ParseViewEvent(viewEvent(t, `{"surface":{"toolWindowID":"panel"},"agentRelays":true,"agentWorkspaceRelays":true}`))
	if err != nil || !e.AgentWorkspaceRelays || WorkspaceRelay("r", 1, "Review")["scope"] != "workspace" {
		t.Fatal("missing workspace proposal")
	}
}

func TestRelayRequiresScopedToolWindowAndCompletedText(t *testing.T) {
	for _, kind := range []ViewEventKind{ViewAgentRelayStart, ViewAgentRelayReply, ViewAgentRelayStop} {
		var e map[string]any
		if err := json.Unmarshal(viewEvent(t, `{"surface":{"toolWindowID":"panel"},"agentRelays":true,"node":"n1"}`), &e); err != nil {
			t.Fatal(err)
		}
		e["event"] = string(kind)
		if kind == ViewAgentRelayReply {
			e["value"] = "reply"
		}
		parsed, err := ParseViewEvent(raw(e))
		if err != nil || !parsed.AgentRelays || parsed.Kind != kind {
			t.Fatalf("bad relay %q: %v", kind, err)
		}
		for name, v := range map[string]any{"value": true, "agentRelays": false, "node": "", "surface": map[string]any{"settingRegionID": "r"}} {
			old := e[name]
			e[name] = v
			if _, err := ParseViewEvent(raw(e)); err == nil {
				t.Fatalf("%q accepted bad %s", kind, name)
			}
			e[name] = old
		}
	}
}

func TestOfferReleaseOnClose(t *testing.T) {
	data, err := json.Marshal(ReleaseBackend())
	if err != nil || string(data) != `{"releaseBackend":true}` {
		t.Fatalf("close result: %s, %v", data, err)
	}
}

func TestAgentPickerRequiresToolWindowDrafts(t *testing.T) {
	event, err := ParseViewEvent(viewEvent(t, `{"agentPicker":true,"agentDrafts":true,"surface":{"toolWindowID":"panel"},"value":"second.abcdef012345678900000000"}`))
	if err != nil || !event.AgentPicker {
		t.Fatalf("picker: %+v, %v", event, err)
	}
	data, err := json.Marshal(AgentDraft{Thread: "t", Text: "check", Recipient: event.Value.(string)})
	if err != nil || !json.Valid(data) {
		t.Fatalf("recipient: %s, %v", data, err)
	}
	var draft map[string]string
	if err := json.Unmarshal(data, &draft); err != nil || draft["recipient"] != event.Value {
		t.Fatalf("recipient: %v, %v", draft, err)
	}
	for _, bad := range []string{`{"agentPicker":"true"}`, `{"agentPicker":true,"surface":{"toolWindowID":"panel"}}`} {
		if _, err := ParseViewEvent(viewEvent(t, bad)); err == nil {
			t.Fatalf("accepted %s", bad)
		}
	}
}

func TestAgentReplyEvent(t *testing.T) {
	event, err := ParseViewEvent(viewEvent(t, `{"event":"agentReply","agentDrafts":true,"surface":{"toolWindowID":"test"},"node":"ask.1","value":"reply"}`))
	if err != nil || event.Kind != ViewAgentReply || event.Value != "reply" || !event.AgentDrafts {
		t.Fatalf("shared reply: %+v, %v", event, err)
	}
	for _, bad := range []string{
		`{"agentDrafts":true}`, `{"agentDrafts":"true"}`,
		`{"event":"agentReply","surface":{"toolWindowID":"test"},"node":"ask","value":"text"}`,
		`{"event":"agentReply","agentDrafts":true,"surface":{"toolWindowID":"test"},"node":"ask","value":true}`,
	} {
		if _, err := ParseViewEvent(viewEvent(t, bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
}

// viewEvent is a change event with extra fields merged over it.
func viewEvent(t *testing.T, extra string) json.RawMessage {
	t.Helper()
	params := mustValue(t, `{
		"event": "change",
		"instance": "i1",
		"surface": {"settingRegionID": "otp"},
		"language": "zh-Hans",
		"settings": {"effective": {"otpRelease": "26"}, "draft": {"otpRelease": "27"}}
	}`).(map[string]any)
	for key, value := range mustValue(t, extra).(map[string]any) {
		params[key] = value
	}
	return raw(params)
}

func TestParseViewEventReadsEveryFieldTheHostSends(t *testing.T) {
	parsed, err := ParseViewEvent(viewEvent(t, `{
		"node": "otp", "setting": "otpRelease", "value": "27",
		"viewport": {"x": 0, "y": 10.5, "width": 1200, "height": 640},
		"width": 612
	}`))
	if err != nil {
		t.Fatal(err)
	}
	if parsed.Kind != ViewChange || parsed.Instance != "i1" || parsed.Language != "zh-Hans" {
		t.Errorf("kind, instance, language = %s, %s, %s", parsed.Kind, parsed.Instance, parsed.Language)
	}
	if parsed.Surface != (ViewSurface{SurfaceSettingRegion, "otp"}) {
		t.Errorf("surface = %+v", parsed.Surface)
	}
	if parsed.Draft["otpRelease"] != "27" || parsed.Effective["otpRelease"] != "26" {
		t.Errorf("settings = %v, %v", parsed.Effective, parsed.Draft)
	}
	if parsed.Node != "otp" || parsed.Setting != "otpRelease" || parsed.Value != "27" || parsed.Item != "" {
		t.Errorf("node, setting, value, item = %q, %q, %v, %q", parsed.Node, parsed.Setting, parsed.Value, parsed.Item)
	}
	if parsed.Viewport == nil || *parsed.Viewport != (Viewport{0, 10.5, 1200, 640}) {
		t.Errorf("viewport = %+v", parsed.Viewport)
	}
	if parsed.Width == nil || *parsed.Width != 612 {
		t.Errorf("width = %v", parsed.Width)
	}

	// An optional field sent as null counts as absent.
	absent, err := ParseViewEvent(viewEvent(t, `{"node": null, "value": null, "viewport": null, "width": null}`))
	if err != nil {
		t.Fatal(err)
	}
	if absent.Node != "" || absent.Value != nil || absent.Viewport != nil || absent.Width != nil {
		t.Errorf("absent = %+v", absent)
	}

	resize, err := ParseViewEvent(viewEvent(t, `{"event": "resize", "width": 340}`))
	if err != nil {
		t.Fatal(err)
	}
	if resize.Kind != ViewResize || resize.Width == nil || *resize.Width != 340 {
		t.Errorf("resize = %s, %v", resize.Kind, resize.Width)
	}

	toggle, err := ParseViewEvent(viewEvent(t, `{"surface": {"toolWindowID": "deps"}, "value": true}`))
	if err != nil {
		t.Fatal(err)
	}
	if toggle.Surface != (ViewSurface{SurfaceToolWindow, "deps"}) || toggle.Value != true {
		t.Errorf("toggle = %+v, %v", toggle.Surface, toggle.Value)
	}
}

func TestParseViewEventRefusesEventsWithoutTheirRequiredShape(t *testing.T) {
	invalid := []json.RawMessage{
		json.RawMessage(`null`),
		json.RawMessage(`not json`),
		viewEvent(t, `{"event": "hover"}`),
		viewEvent(t, `{"surface": {"toolWindowID": "a", "settingRegionID": "b"}}`),
		viewEvent(t, `{"surface": {"toolWindowID": "a", "settingRegionID": 3}}`),
		viewEvent(t, `{"surface": {}}`),
		viewEvent(t, `{"settings": {"effective": {}}}`),
		viewEvent(t, `{"node": 3}`),
		viewEvent(t, `{"value": ["a"]}`),
		viewEvent(t, `{"viewport": {"x": 0}}`),
		viewEvent(t, `{"width": "wide"}`),
	}
	for _, params := range invalid {
		_, err := ParseViewEvent(params)
		var sdk *SdkError
		if !errors.As(err, &sdk) || sdk.Code() != codeInvalidViewEvent {
			t.Errorf("%s: %v", params, err)
		}
	}
}

func TestViewResultsAndPatchesSerializeAsTheSchemaNamesThem(t *testing.T) {
	assertJSON(t, Unchanged(), `{}`)
	assertJSON(t, ViewResult{}, `{}`)
	assertJSON(t, View(map[string]any{"type": "label", "text": "a"}), `{"view": [{"type": "label", "text": "a"}]}`)
	assertJSON(t, View(), `{"view": []}`)
	assertJSON(t, Patches(), `{"patches": []}`)
	patches := Patches(
		PatchSet("filter", map[string]any{"enabled": false}),
		PatchRemove("guava").InCanvas("graph"),
		PatchInsert(map[string]any{"id": "web", "label": "web"}).InTree("modules").Under("app").At(0),
		PatchReplace("refresh", map[string]any{"type": "button", "id": "refresh", "text": "Stop"}),
	)
	assertJSON(t, patches, `{"patches": [
		{"op": "set", "id": "filter", "fields": {"enabled": false}},
		{"op": "remove", "id": "guava", "canvas": "graph"},
		{"op": "insert", "node": {"id": "web", "label": "web"}, "tree": "modules", "parent": "app", "index": 0},
		{"op": "replace", "id": "refresh", "node": {"type": "button", "id": "refresh", "text": "Stop"}}
	]}`)
	// Each method returns a new patch.
	base := PatchRemove("a")
	_ = base.InCanvas("graph")
	assertJSON(t, base, `{"op": "remove", "id": "a"}`)
}
