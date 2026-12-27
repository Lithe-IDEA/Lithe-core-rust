package lithe_test

// Native agent sessions and the agents host service (plan API-45), driven by
// the scripted host and fixtures/agents/native-session.json.

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"sort"
	"sync"
	"testing"
	"time"

	"github.com/Lithe-IDEA/Lithe-core-rust/shared/plugins/sdk/go/lithe"
)

func TestPagedSessionConversion(t *testing.T) {
	data, err := os.ReadFile("../../../contract/v1/fixtures/agents/record-convert.json")
	must(t, err)
	var fixture struct {
		FunctionID string
		Pages      []struct{ Params, Result any }
	}
	must(t, json.Unmarshal(data, &fixture))
	backend := lithe.NewBackend("agents-test")
	must(t, backend.Function(fixture.FunctionID, func(params json.RawMessage, _ *lithe.Context) (any, error) {
		var input any
		if err := json.Unmarshal(params, &input); err != nil {
			return nil, err
		}
		for _, page := range fixture.Pages {
			if reflect.DeepEqual(input, page.Params) {
				return page.Result, nil
			}
		}
		return nil, errors.New("unexpected conversion request")
	}))
	host := startHost(t, backend)
	defer host.close()
	host.initialize([]any{0})
	for i, page := range fixture.Pages {
		host.invoke(i+1, fixture.FunctionID, page.Params)
		answer, _ := host.answer(i + 1)
		if !reflect.DeepEqual(answer["result"], page.Result) {
			t.Fatalf("unexpected page %d: %v", i+1, answer)
		}
	}
}

func agentsFixture(t *testing.T) map[string]any {
	t.Helper()
	path := filepath.Join("..", "..", "..", "contract", "v1", "fixtures", "agents", "native-session.json")
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	var fixture map[string]any
	must(t, json.Unmarshal(data, &fixture))
	return fixture
}

// gate opens once agent-2 exited. agent-1's first output waits for it, so
// sessions sharing one worker never get past it.
type gate struct {
	once   sync.Once
	opened chan struct{}
}

func (g *gate) open() { g.once.Do(func() { close(g.opened) }) }

// recorder records every call as [session, call, args...], as the fixture
// lists them; it fails prompts that say fail.
type recorder struct {
	session     string
	calls       chan<- []any
	otherExited *gate
}

func (r *recorder) record(call ...any) {
	r.calls <- append([]any{r.session}, call...)
}

func (r *recorder) Output(lines []string) error {
	if r.session == "agent-1" && slices.Contains(lines, "one") {
		select {
		case <-r.otherExited.opened:
		case <-time.After(wait):
			return errors.New("agent-2 did not exit in time")
		}
	}
	r.record("output", lines)
	return nil
}

func (r *recorder) Prompt(turn uint64, text string) error {
	r.record("prompt", turn, text)
	if text == "fail" {
		return errors.New("prompt_failed")
	}
	return nil
}

func (r *recorder) PromptReferences(turn uint64, text string, attachments []lithe.AgentAttachment, references []lithe.AgentReference) error {
	if len(references) != 0 {
		r.record("promptReferences", turn, text, []any{}, references)
		return nil
	}
	if len(attachments) == 0 {
		return r.Prompt(turn, text)
	}
	return r.PromptAttachments(turn, text, attachments)
}

func (r *recorder) SteerReferences(turn uint64, input, text string, attachments []lithe.AgentAttachment, references []lithe.AgentReference) error {
	if len(references) != 0 {
		r.record("steerReferences", turn, input, text, []any{}, references)
		return nil
	}
	return r.Steer(turn, input, text, attachments)
}

func (r *recorder) PromptAttachments(turn uint64, text string, attachments []lithe.AgentAttachment) error {
	shown := make([]map[string]any, len(attachments))
	for at, attachment := range attachments {
		shown[at] = map[string]any{"type": "file", "path": attachment.Path, "name": attachment.Name, "uri": attachment.URI}
		if attachment.IsImage() {
			shown[at]["type"] = "image"
			shown[at]["mimeType"] = attachment.MimeType
		}
	}
	r.record("prompt", turn, text, shown)
	return nil
}

// plain is a recorder without its own attachment handling, which agent plain
// gets: the SDK's default turns file links into prompt text.
type plain struct{ lithe.AgentSession }

func (r *recorder) Steer(turn uint64, input, text string, attachments []lithe.AgentAttachment) error {
	r.record("steer", turn, input, text, []any{})
	if text == "fail" {
		return errors.New("steer_failed")
	}
	return nil
}

func (r *recorder) AnswerQuestion(turn uint64, request string, answers []lithe.AgentQuestionAnswer, cancelled bool) error {
	r.record("answerQuestion", turn, request, answers, cancelled)
	return nil
}

func (r *recorder) Cancel(turn uint64) error {
	r.record("cancel", turn)
	return nil
}

func (r *recorder) DecidePermission(turn uint64, permission, option string) error {
	r.record("decidePermission", turn, permission, option)
	return nil
}

func (r *recorder) SetConfigOption(option, value string) error {
	r.record("setConfigOption", option, value)
	return nil
}

func (r *recorder) Exited(exitCode *int64) {
	r.record("exited", exitCode)
	if r.session == "agent-2" {
		r.otherExited.open()
	}
}

// recordingBackend fails to start sessions in /work/broken.
func recordingBackend(t *testing.T, calls chan<- []any) *lithe.Backend {
	backend := lithe.NewBackend("agents-test")
	otherExited := &gate{opened: make(chan struct{})}
	backend.OnAgentSessions(func(start lithe.AgentSessionStart, session *lithe.AgentSessionHandle) (lithe.AgentSession, error) {
		if session.ID() != start.Session {
			t.Errorf("handle %s for session %s", session.ID(), start.Session)
		}
		if start.Cwd == "/work/broken" {
			return nil, errors.New("start_failed")
		}
		r := &recorder{session: start.Session, calls: calls, otherExited: otherExited}
		r.record("start", map[string]any{
			"session": start.Session, "agentID": start.AgentID, "cwd": start.Cwd, "resume": start.Resume,
			"toolCommands":  start.ToolCommands,
			"composerItems": start.ComposerItems,
		})
		if start.AgentID == "composer" {
			raw := at(agentsFixture(t), "composer", "reports").([]any)[0]
			var events []struct {
				Items []lithe.AgentComposerItem `json:"items"`
			}
			must(t, json.Unmarshal([]byte(encode(t, at(raw, "events"))), &events))
			if err := session.ReportComposerItems(events[0].Items); err != nil {
				return nil, err
			}
			if err := session.ReportComposerItems(nil); err != nil {
				return nil, err
			}
		}
		if start.AgentID == "plain" {
			return plain{r}, nil
		}
		return r, nil
	})
	return backend
}

func sendAll(host *testHost, notifications any) {
	host.t.Helper()
	for _, notification := range notifications.([]any) {
		host.notify(at(notification, "method").(string), at(notification, "params"))
	}
}

// callsBySession is the calls of every session, in the order each session
// received them. Every session's last call is its exit, so nothing follows
// the count.
func callsBySession(t *testing.T, calls <-chan []any, count int) map[string][]any {
	t.Helper()
	sessions := map[string][]any{}
	for range count {
		call := within(t, calls)
		session := call[0].(string)
		sessions[session] = append(sessions[session], call[1:])
	}
	return sessions
}

func callCount(calls any) int {
	count := 0
	for _, session := range calls.(map[string]any) {
		count += len(session.([]any))
	}
	return count
}

// failureCodes is every operationFailed code among the frames not read yet,
// once the session closed and the backend closed its output.
func failureCodes(t *testing.T, host *testHost) []string {
	t.Helper()
	var codes []string
	for {
		select {
		case frame, ok := <-host.frames:
			if !ok {
				return codes
			}
			if frame["method"] == "lithe/log" && at(frame, "params", "kind") == "operationFailed" {
				codes = append(codes, at(frame, "params", "code").(string))
			}
		case <-time.After(wait):
			t.Fatalf("the backend did not close its output in time")
			return nil
		}
	}
}

func TestEachAgentSessionGetsItsNotificationsInOrderFromStartToExit(t *testing.T) {
	fixture := agentsFixture(t)
	expected := at(fixture, "sessions", "calls")
	calls := make(chan []any, 64)
	host := startHost(t, recordingBackend(t, calls))
	host.initialize([]any{0})
	sendAll(host, at(fixture, "sessions", "notifications"))
	eq(t, callsBySession(t, calls, callCount(expected)), encode(t, expected))
	if code := host.close(); code != 1 {
		t.Errorf("exit code %d", code)
	}
	// agent-9 never started, so its output reaches no handler.
	eq(t, failureCodes(t, host), `["agent_session_unknown"]`)
}

func TestAFailedAgentStartOrPromptEndsTheTurnAsFailed(t *testing.T) {
	fixture := agentsFixture(t)
	failures := at(fixture, "failures")
	expected := at(failures, "calls")
	calls := make(chan []any, 64)
	host := startHost(t, recordingBackend(t, calls))
	host.initialize([]any{0})
	sendAll(host, at(failures, "notifications"))

	wanted := at(failures, "reports").([]any)
	var reports []string
	for len(reports) < len(wanted) {
		frame := host.next()
		if frame["method"] == "lithe/host/agents/report" {
			reports = append(reports, encode(t, frame["params"]))
			host.reply(frame, map[string]any{})
		}
	}
	var expectedReports []string
	for _, report := range wanted {
		expectedReports = append(expectedReports, encode(t, report))
	}
	sort.Strings(reports)
	sort.Strings(expectedReports)
	eq(t, reports, encode(t, expectedReports))
	eq(t, callsBySession(t, calls, callCount(expected)), encode(t, expected))
	if code := host.close(); code != 1 {
		t.Errorf("exit code %d", code)
	}
}

func TestAgentHostMethodsSendTheFixtureRequests(t *testing.T) {
	fixture := agentsFixture(t)
	backend := lithe.NewBackend("agents-test")
	handle := backend.Handle()
	host := startHost(t, backend)
	host.initialize([]any{0})
	for _, test := range at(fixture, "methods").([]any) {
		agents := handle.Host().Agents()
		session, _ := at(test, "session").(string)
		done := make(chan error, 1)
		result := make(chan json.RawMessage, 1)
		go func() {
			switch at(test, "call") {
			case "write":
				var lines []string
				for _, line := range at(test, "lines").([]any) {
					lines = append(lines, line.(string))
				}
				done <- agents.Write(session, lines)
			case "report":
				done <- agents.Report(session, at(test, "events"))
			default:
				answer, err := agents.Usage(at(test, "params"))
				result <- answer
				done <- err
			}
		}()
		request := host.next()
		eq(t, request["method"], encode(t, at(test, "request", "method")))
		eq(t, request["params"], encode(t, at(test, "request", "params")))
		answer := map[string]any{}
		if at(test, "call") == "usage" {
			answer = at(test, "result").(map[string]any)
		}
		host.reply(request, answer)
		must(t, within(t, done))
		if at(test, "call") == "usage" {
			eq(t, within(t, result), encode(t, answer))
		}
	}
	if code := host.close(); code != 1 {
		t.Errorf("exit code %d", code)
	}
}

func TestAgentNotificationsAreRoutedOnlyThroughAgentSessions(t *testing.T) {
	backend := lithe.NewBackend("agents-test")
	for _, method := range []string{"lithe/host/agents/didStart", "lithe/host/agents/didOutput", "lithe/host/agents/didExit"} {
		err := backend.OnHostNotification(method, func(json.RawMessage) error { return nil })
		if code(err) != "sdk.method.reserved" {
			t.Errorf("%s: %v", method, err)
		}
	}
	// Without a registration a started session is only logged.
	host := startHost(t, backend)
	host.initialize([]any{0})
	host.notify("lithe/host/agents/didStart", map[string]any{"session": "agent-1", "agentID": "example", "cwd": "/work/orders"})
	host.notify("lithe/host/agents/didOutput", map[string]any{"session": "agent-1", "lines": []any{"one"}})
	// The reader logs both before it reads the end of the input.
	if code := host.close(); code != 1 {
		t.Errorf("exit code %d", code)
	}
	eq(t, failureCodes(t, host), `["agent_unhandled"]`)
}

func TestCollaborationRoutesSteeringAndConfirmsQuestionDelivery(t *testing.T) {
	fixture := agentsFixture(t)
	part := at(fixture, "collaboration")
	expected := at(part, "calls")
	calls := make(chan []any, 64)
	host := startHost(t, recordingBackend(t, calls))
	host.initialize([]any{0})
	sendAll(host, at(part, "notifications"))
	for _, expectedReport := range at(part, "reports").([]any) {
		for {
			report := host.next()
			if report["method"] != "lithe/host/agents/report" {
				continue
			}
			eq(t, report["params"], encode(t, expectedReport))
			host.reply(report, map[string]any{})
			break
		}
	}
	eq(t, callsBySession(t, calls, callCount(expected)), encode(t, expected))
	if code := host.close(); code != 1 {
		t.Errorf("exit code %d", code)
	}
	if failures := failureCodes(t, host); len(failures) != 0 {
		t.Fatalf("steering failure must be diagnosed by Core only: %v", failures)
	}
}

func TestComposerCapabilityReferencesAndTypedReports(t *testing.T) {
	part := at(agentsFixture(t), "composer")
	calls := make(chan []any, 64)
	host := startHost(t, recordingBackend(t, calls))
	host.initialize([]any{0})
	sendAll(host, at(part, "notifications"))
	for _, expected := range at(part, "reports").([]any) {
		for {
			report := host.next()
			if report["method"] != "lithe/host/agents/report" {
				continue
			}
			eq(t, report["params"], encode(t, expected))
			host.reply(report, map[string]any{})
			break
		}
	}
	expected := at(part, "calls")
	eq(t, callsBySession(t, calls, callCount(expected)), encode(t, expected))
	host.close()
	if failures := failureCodes(t, host); len(failures) != 0 {
		t.Fatal(failures)
	}
}

func TestComposerReportsPreserveReusedHostErrorCodesAndNumbers(t *testing.T) {
	refusals := at(agentsFixture(t), "composer", "refusals").([]any)
	backend := lithe.NewBackend("agents-test")
	received := make(chan error, len(refusals))
	backend.OnAgentSessions(func(start lithe.AgentSessionStart, session *lithe.AgentSessionHandle) (lithe.AgentSession, error) {
		for range refusals {
			received <- session.ReportComposerItems(nil)
		}
		return &recorder{session: start.Session, calls: make(chan []any, 1)}, nil
	})
	host := startHost(t, backend)
	host.initialize([]any{0})
	host.notify("lithe/host/agents/didStart", at(agentsFixture(t), "composer", "notifications").([]any)[0].(map[string]any)["params"])
	for _, wire := range refusals {
		var report map[string]any
		for {
			report = host.next()
			if report["method"] == "lithe/host/agents/report" {
				break
			}
		}
		eq(t, at(report, "params", "events"), `[{"kind":"composerItems","items":[]}]`)
		host.refuse(report, wire)
		err := within(t, received)
		var sdkErr *lithe.SdkError
		if !errors.As(err, &sdkErr) {
			t.Fatalf("expected SDK error, got %v", err)
		}
		eq(t, sdkErr.Code(), encode(t, at(wire, "data", "code")))
		eq(t, rpcCode(t, sdkErr), encode(t, at(wire, "code")))
	}
	host.close()
}
