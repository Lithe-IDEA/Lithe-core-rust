package lithe

// Native agent sessions and the agents host service (plan API-45).
//
// Core starts an agent's CLI and relays it through the plugin backend: the
// CLI's standard output arrives as lithe/host/agents/didOutput, the user's
// prompts, cancellations, permission decisions and setting changes as
// didPrompt, didCancel, didDecidePermission and didSetConfigOption, and the
// backend answers with lithe/host/agents/write
// (the CLI's standard input) and lithe/host/agents/report (session events). A
// translation is only right when it sees the CLI's lines in order, so the SDK
// gives every session one goroutine that runs its handler's methods one at a
// time, in the order Core sent the notifications.

import (
	"encoding/json"
	"errors"
	"slices"
	"strings"
	"sync"
)

const (
	methodAgentsWrite     = "lithe/host/agents/write"
	methodAgentsReport    = "lithe/host/agents/report"
	methodAgentsUsage     = "lithe/host/agents/usage"
	methodAgentsDidStart  = "lithe/host/agents/didStart"
	methodAgentsDidOutput = "lithe/host/agents/didOutput"
	methodAgentsDidPrompt = "lithe/host/agents/didPrompt"
	methodAgentsDidAnswer = "lithe/host/agents/didAnswerQuestion"
	methodAgentsDidCancel = "lithe/host/agents/didCancel"
	methodAgentsDidDecide = "lithe/host/agents/didDecidePermission"
	methodAgentsDidConfig = "lithe/host/agents/didSetConfigOption"
	methodAgentsDidExit   = "lithe/host/agents/didExit"
)

func isAgentNotification(method string) bool {
	switch method {
	case methodAgentsDidStart, methodAgentsDidOutput, methodAgentsDidPrompt,
		methodAgentsDidAnswer, methodAgentsDidCancel, methodAgentsDidDecide, methodAgentsDidConfig, methodAgentsDidExit:
		return true
	}
	return false
}

// AgentSessionStart is what lithe/host/agents/didStart says about a session
// Core started.
type AgentSessionStart struct {
	// Session is Core's ID of the session, such as agent-1.
	Session string
	// AgentID is the agents[].id from the manifest.
	AgentID string
	// Cwd is the working directory the CLI runs in.
	Cwd string
	// Resume is the CLI's own session ID to resume, when the user resumes one.
	Resume *string
	// ToolCommands says whether Core takes a command on execute tool calls. A
	// backend sends ToolCall command (and a title saying what the command is
	// for) only when this is true; older hosts reject the field.
	ToolCommands bool
	// ComposerItems says Core accepts candidates and forwards prompt references.
	ComposerItems bool
}

// AgentReference is a selected composer token. IDs are opaque and never logged.
type AgentReference struct {
	Kind string `json:"kind"`
	ID   string `json:"id"`
	Name string `json:"name"`
}

// AgentComposerItem is a command, skill or mcp candidate; limits are UTF-8 bytes.
// Source is an opaque display label, not a trust assertion.
type AgentComposerItem struct {
	ID           string `json:"id"`
	Kind         string `json:"kind"`
	Name         string `json:"name"`
	Description  string `json:"description,omitempty"`
	ArgumentHint string `json:"argumentHint,omitempty"`
	Source       string `json:"source,omitempty"`
}

// AgentReferencePrompter optionally receives prompt selections with attachments.
type AgentReferencePrompter interface {
	PromptReferences(turn uint64, text string, attachments []AgentAttachment, references []AgentReference) error
}

// AgentReferenceSteerer optionally receives selections with a running-turn input.
type AgentReferenceSteerer interface {
	SteerReferences(turn uint64, input, text string, attachments []AgentAttachment, references []AgentReference) error
}

// AgentSession is the plugin's translation of one native session. Every
// method runs on the session's own goroutine, one at a time and in the order
// Core sent the notifications, so a method may block on host requests.
//
// A failing Prompt ends its turn: the SDK reports turnEnded with reason
// failed. Other failures are only logged. Embed [AgentSessionBase] for the
// methods a translation does not need.
type AgentSession interface {
	// Output gets lines the CLI wrote to standard output, without line breaks.
	Output(lines []string) error
	// Prompt gets the user's prompt for turn; write what the CLI expects.
	Prompt(turn uint64, text string) error
	// Cancel says the user cancelled turn.
	Cancel(turn uint64) error
	// DecidePermission says the user answered permission request permission
	// with option.
	DecidePermission(turn uint64, permission, option string) error
	// SetConfigOption says the user picked value for the session setting
	// option, one the backend reported in a configOptions event. Apply it when
	// the CLI can take it and report the settings again.
	SetConfigOption(option, value string) error
	// Exited says the CLI ended; the session gets no further calls.
	Exited(exitCode *int64)
}

// AgentQuestionAnswer is one validated question answer. IDs remain opaque.
type AgentQuestionAnswer struct {
	Question string   `json:"question"`
	Options  []string `json:"options"`
	Text     string   `json:"text"`
}

// AgentSteerer optionally supplements the active turn, without starting another.
// Report inputResolved only after the CLI accepts or refuses the input.
type AgentSteerer interface {
	Steer(turn uint64, input, text string, attachments []AgentAttachment) error
}

// AgentQuestionAnswerer optionally answers or cancels a structured question.
type AgentQuestionAnswerer interface {
	AnswerQuestion(turn uint64, request string, answers []AgentQuestionAnswer, cancelled bool) error
}

// AgentAttachment is one attachment of a prompt, the way an ACP client sends
// prompt content: an image of a type the agent declared in
// native.imageTypes, or a link to any other file or a directory, like ACP's
// resource_link. Core sets no size limit and hands paths, not bytes; the
// file may change or be gone by the time the backend or the CLI reads it.
type AgentAttachment struct {
	// MimeType is the image type Core read from the file's first bytes
	// (image/png, image/jpeg, image/gif or image/webp) when the attachment is
	// an image, and empty for a file link.
	MimeType string
	// Path is the absolute path of the file or directory.
	Path string
	// Name is the file or directory name.
	Name string
	// URI is the file: URI of the path; a directory's ends in /.
	URI string
}

// IsImage reports whether Core sent the attachment as an image.
func (a AgentAttachment) IsImage() bool { return a.MimeType != "" }

// Link is the attachment as a link in prompt text, [@name](uri), the way ACP
// agents name a linked file so the CLI reads it with its own tools.
func (a AgentAttachment) Link() string { return "[@" + a.Name + "](" + a.URI + ")" }

// TextWithLinks is text followed by the [AgentAttachment.Link] of every
// attachment, each on its own line, after a blank line when text is not
// blank. This is how a prompt whose attachments are all file links reaches
// Prompt of a session that does not implement [AgentAttachmentPrompter].
func TextWithLinks(text string, attachments []AgentAttachment) string {
	links := make([]string, len(attachments))
	for at, attachment := range attachments {
		links[at] = attachment.Link()
	}
	joined := strings.Join(links, "\n")
	switch {
	case strings.TrimSpace(text) == "":
		return joined
	case joined == "":
		return text
	default:
		return text + "\n\n" + joined
	}
}

// AgentAttachmentPrompter is the optional method of an [AgentSession] that
// hands attachments to the CLI itself. A prompt with attachments reaches
// PromptAttachments, in the user's order, and text may be empty: hand each
// image to the CLI in its own form and name each file link in the text.
// Without it, a prompt whose attachments are all file links reaches Prompt as
// [TextWithLinks], and a prompt with an image fails its turn. A prompt
// without attachments always reaches Prompt.
type AgentAttachmentPrompter interface {
	PromptAttachments(turn uint64, text string, attachments []AgentAttachment) error
}

var errNoImages = errors.New("agent session takes no images")

// AgentSessionBase answers Cancel, SetConfigOption and Exited without doing
// anything.
type AgentSessionBase struct{}

// Cancel does nothing.
func (AgentSessionBase) Cancel(uint64) error { return nil }

// SetConfigOption does nothing.
func (AgentSessionBase) SetConfigOption(string, string) error { return nil }

// Exited does nothing.
func (AgentSessionBase) Exited(*int64) {}

// AgentSessionStarter makes the translation of a session Core started. An
// error leaves the session without a handler: its turns end as failed.
type AgentSessionStarter func(start AgentSessionStart, session *AgentSessionHandle) (AgentSession, error)

// AgentSessionHandle is the host methods of one session.
type AgentSessionHandle struct {
	id   string
	host *Host
}

// ID is Core's ID of the session.
func (s *AgentSessionHandle) ID() string { return s.id }

// Host is the host services outside the session, such as other plugins'
// functions.
func (s *AgentSessionHandle) Host() *Host { return s.host }

// Write sends lithe/host/agents/write: 1-256 lines for the CLI's standard
// input, without line breaks; Core adds the newline.
func (s *AgentSessionHandle) Write(lines []string) error {
	return s.host.Agents().Write(s.id, lines)
}

// Report sends lithe/host/agents/report: 1-256 session events, applied
// together.
func (s *AgentSessionHandle) Report(events []any) error {
	return s.host.Agents().Report(s.id, events)
}

// ReportComposerItems replaces the candidates, including an empty clear. Call
// only when ComposerItems is true. Core returns plugin.host.invalidParams or
// plugin.host.limitExceeded before applying an invalid report.
func (s *AgentSessionHandle) ReportComposerItems(items []AgentComposerItem) error {
	if items == nil {
		items = []AgentComposerItem{}
	}
	return s.Report([]any{map[string]any{"kind": "composerItems", "items": items}})
}

// Agents is the host's agents service. Core answers it; each method needs
// its own grant: Write and Report agents.native, Usage agents.usage.read.
type Agents struct{ host *Host }

// Agents returns the agents service of native agent sessions and usage
// totals (plan API-45).
func (h *Host) Agents() *Agents { return &Agents{host: h} }

// Write writes lines to the standard input of session's CLI.
func (a *Agents) Write(session string, lines []string) error {
	_, err := a.host.Request(methodAgentsWrite, map[string]any{"session": session, "lines": lines})
	return err
}

// Report reports events of session; one refused event refuses them all.
// events is a JSON array of session events.
func (a *Agents) Report(session string, events any) error {
	_, err := a.host.Request(methodAgentsReport, map[string]any{"session": session, "events": events})
	return err
}

// AgentUsageByHour groups usage in hourly buckets identified by key.startMs.
const AgentUsageByHour = "hour"

// Usage answers { sinceMs, untilMs, summaries, speeds, rateLimits } for
// { groupBy, sinceMs?, untilMs?, utcOffsetSeconds?, hourAnchorMs? }.
func (a *Agents) Usage(params any) (json.RawMessage, error) {
	value, err := toValue(params)
	if err != nil {
		return nil, invalidHostParams()
	}
	return a.host.requestObject(methodAgentsUsage, value)
}

// OnAgentSessions translates the native sessions of the plugin's agents
// (plan API-45). For each lithe/host/agents/didStart, start makes the
// session's [AgentSession] on a goroutine of the session's own, which then
// gets the session's didOutput, didPrompt, didCancel, didDecidePermission and
// didExit one at a time, in the order Core sent them. When start fails, or a
// prompt fails, the SDK reports turnEnded with reason failed for the turn. A
// later registration replaces the earlier one.
func (b *Backend) OnAgentSessions(start AgentSessionStarter) {
	b.agentSessions = start
}

// agentNotice is one notification for a session's worker.
type agentNotice struct {
	mode, input, request string
	answers              []AgentQuestionAnswer
	cancelled            bool
	method               string
	lines                []string
	turn                 uint64
	text                 string
	attachments          []AgentAttachment
	references           []AgentReference
	permission           string
	option               string
	value                string
	exitCode             *int64
}

// agentQueue is an unbounded queue of one session's notifications, so the
// reading goroutine never waits for a handler.
type agentQueue struct {
	mu     sync.Mutex
	ready  *sync.Cond
	items  []agentNotice
	closed bool
}

func newAgentQueue() *agentQueue {
	q := &agentQueue{}
	q.ready = sync.NewCond(&q.mu)
	return q
}

func (q *agentQueue) push(notice agentNotice) {
	q.mu.Lock()
	defer q.mu.Unlock()
	if !q.closed {
		q.items = append(q.items, notice)
		q.ready.Signal()
	}
}

func (q *agentQueue) close() {
	q.mu.Lock()
	defer q.mu.Unlock()
	q.closed = true
	q.ready.Signal()
}

// pop waits for the next notification; false once the queue is closed and
// empty.
func (q *agentQueue) pop() (agentNotice, bool) {
	q.mu.Lock()
	defer q.mu.Unlock()
	for len(q.items) == 0 && !q.closed {
		q.ready.Wait()
	}
	if len(q.items) == 0 {
		return agentNotice{}, false
	}
	notice := q.items[0]
	q.items = q.items[1:]
	return notice, true
}

// agentWorkers is the queues of the live sessions, by session ID.
type agentWorkers struct {
	mu       sync.Mutex
	sessions map[string]*agentQueue
}

// closeAll ends every worker after its queued notifications; used when the
// backend stops serving.
func (w *agentWorkers) closeAll() {
	w.mu.Lock()
	sessions := w.sessions
	w.sessions = nil
	w.mu.Unlock()
	for _, queue := range sessions {
		queue.close()
	}
}

// route hands one lithe/host/agents/did* notification to its session. Core
// checked its shape; a notification of a session the SDK did not start is
// dropped.
func (b *Backend) routeAgentNotification(method string, params map[string]any) {
	s := b.shared
	w := &b.agentWorkers
	session, _ := params["session"].(string)
	if method == methodAgentsDidStart {
		if b.agentSessions == nil {
			s.failed("notification", "agent_unhandled")
			return
		}
		start := AgentSessionStart{Session: session}
		start.AgentID, _ = params["agentID"].(string)
		start.Cwd, _ = params["cwd"].(string)
		start.ToolCommands = params["toolCommands"] == true
		start.ComposerItems = params["composerItems"] == true
		if resume, ok := params["resume"].(string); ok {
			start.Resume = &resume
		}
		queue := newAgentQueue()
		w.mu.Lock()
		if w.sessions == nil {
			w.sessions = map[string]*agentQueue{}
		}
		w.sessions[session] = queue
		w.mu.Unlock()
		go runAgentSession(s, b.agentSessions, start, queue)
		return
	}
	notice := agentNotice{method: method}
	notice.turn = unsigned(params["turn"])
	notice.text, _ = params["text"].(string)
	notice.mode, _ = params["mode"].(string)
	notice.input, _ = params["input"].(string)
	notice.request, _ = params["request"].(string)
	notice.cancelled, _ = params["cancelled"].(bool)
	if references, ok := params["references"].([]any); ok {
		for _, raw := range references {
			fields, _ := raw.(map[string]any)
			var reference AgentReference
			reference.Kind, _ = fields["kind"].(string)
			reference.ID, _ = fields["id"].(string)
			reference.Name, _ = fields["name"].(string)
			notice.references = append(notice.references, reference)
		}
	}
	if answers, ok := params["answers"].([]any); ok {
		for _, raw := range answers {
			fields, _ := raw.(map[string]any)
			answer := AgentQuestionAnswer{}
			answer.Question, _ = fields["question"].(string)
			answer.Text, _ = fields["text"].(string)
			if options, ok := fields["options"].([]any); ok {
				for _, raw := range options {
					if option, ok := raw.(string); ok {
						answer.Options = append(answer.Options, option)
					}
				}
			}
			notice.answers = append(notice.answers, answer)
		}
	}
	notice.permission, _ = params["permission"].(string)
	notice.option, _ = params["option"].(string)
	notice.value, _ = params["value"].(string)
	if lines, ok := params["lines"].([]any); ok {
		for _, line := range lines {
			text, _ := line.(string)
			notice.lines = append(notice.lines, text)
		}
	}
	if attachments, ok := params["attachments"].([]any); ok {
		for _, attached := range attachments {
			fields, _ := attached.(map[string]any)
			var attachment AgentAttachment
			attachment.Path, _ = fields["path"].(string)
			attachment.Name, _ = fields["name"].(string)
			attachment.URI, _ = fields["uri"].(string)
			if fields["type"] == "image" {
				attachment.MimeType, _ = fields["mimeType"].(string)
			}
			notice.attachments = append(notice.attachments, attachment)
		}
	}
	if number, ok := params["exitCode"].(json.Number); ok {
		if code, err := number.Int64(); err == nil {
			notice.exitCode = &code
		}
	}
	w.mu.Lock()
	queue := w.sessions[session]
	if method == methodAgentsDidExit {
		delete(w.sessions, session)
	}
	w.mu.Unlock()
	if queue == nil {
		if b.agentSessions != nil {
			s.failed("notification", "agent_session_unknown")
		}
		return
	}
	queue.push(notice)
	if method == methodAgentsDidExit {
		queue.close()
	}
}

func unsigned(value any) uint64 {
	number, _ := value.(json.Number)
	turn, err := number.Int64()
	if err != nil || turn < 0 {
		return 0
	}
	return uint64(turn)
}

// errNoHandler marks a notification of a session whose start failed.
var errNoHandler = errors.New("agent session has no handler")

// runAgentSession starts the session's handler, then runs its notifications
// in order.
func runAgentSession(s *shared, starter AgentSessionStarter, start AgentSessionStart, queue *agentQueue) {
	handle := &AgentSessionHandle{id: start.Session, host: &Host{shared: s}}
	handler, err := startAgentSession(starter, start, handle)
	if err != nil {
		logAgentFailure(s, err)
	}
	for {
		notice, ok := queue.pop()
		if !ok {
			return
		}
		err := errNoHandler
		steering := notice.method == methodAgentsDidPrompt && notice.mode == "steer"
		if handler != nil {
			err = deliverAgentNotice(handler, notice)
			if err != nil && !steering {
				logAgentFailure(s, err)
			}
		}
		if notice.method == methodAgentsDidAnswer {
			reportAgentInteraction(s, handle, map[string]any{"kind": "questionAnswered", "turn": notice.turn, "request": notice.request, "accepted": err == nil})
		}
		if err != nil && steering {
			reportAgentInteraction(s, handle, map[string]any{"kind": "inputResolved", "turn": notice.turn, "input": notice.input, "accepted": false, "code": failureKind(err)})
		}
		if err != nil && notice.method == methodAgentsDidPrompt && notice.mode != "steer" {
			// No handler runs the turn, so it ends here. The handler may have
			// ended it already; Core then refuses the second end.
			_ = handle.Report([]any{map[string]any{"kind": "turnEnded", "turn": notice.turn, "reason": "failed"}})
		}
	}
}

func reportAgentInteraction(s *shared, handle *AgentSessionHandle, event map[string]any) {
	if err := handle.Report([]any{event}); err != nil {
		var sdk *SdkError
		if errors.As(err, &sdk) {
			switch sdk.Code() {
			case "plugin.host.notFound", "plugin.host.preconditionFailed", "sdk.session.closed":
				return
			}
		}
		s.failed("notification", "agent_interaction_report_failed")
	}
}

func startAgentSession(starter AgentSessionStarter, start AgentSessionStart, handle *AgentSessionHandle) (handler AgentSession, err error) {
	defer func() {
		if recover() != nil {
			handler, err = nil, errPanicked
		}
	}()
	handler, err = starter(start, handle)
	if err == nil && handler == nil {
		err = errNoHandler
	}
	return handler, err
}

var errPanicked = errors.New("panic")

func deliverAgentNotice(handler AgentSession, notice agentNotice) (err error) {
	defer func() {
		if recover() != nil {
			err = errPanicked
		}
	}()
	switch notice.method {
	case methodAgentsDidOutput:
		return handler.Output(notice.lines)
	case methodAgentsDidPrompt:
		if notice.mode == "steer" {
			if handler, ok := handler.(AgentReferenceSteerer); ok {
				return handler.SteerReferences(notice.turn, notice.input, notice.text, notice.attachments, notice.references)
			}
			if handler, ok := handler.(AgentSteerer); ok {
				return handler.Steer(notice.turn, notice.input, notice.text, notice.attachments)
			}
			return errors.New("agent_steering_unsupported")
		}
		if handler, ok := handler.(AgentReferencePrompter); ok {
			return handler.PromptReferences(notice.turn, notice.text, notice.attachments, notice.references)
		}
		if len(notice.attachments) == 0 {
			return handler.Prompt(notice.turn, notice.text)
		}
		if prompter, ok := handler.(AgentAttachmentPrompter); ok {
			return prompter.PromptAttachments(notice.turn, notice.text, notice.attachments)
		}
		if slices.ContainsFunc(notice.attachments, AgentAttachment.IsImage) {
			return errNoImages
		}
		return handler.Prompt(notice.turn, TextWithLinks(notice.text, notice.attachments))
	case methodAgentsDidAnswer:
		if handler, ok := handler.(AgentQuestionAnswerer); ok {
			return handler.AnswerQuestion(notice.turn, notice.request, notice.answers, notice.cancelled)
		}
		return errors.New("agent_questions_unsupported")
	case methodAgentsDidCancel:
		return handler.Cancel(notice.turn)
	case methodAgentsDidDecide:
		return handler.DecidePermission(notice.turn, notice.permission, notice.option)
	case methodAgentsDidConfig:
		return handler.SetConfigOption(notice.option, notice.value)
	default:
		handler.Exited(notice.exitCode)
		return nil
	}
}

func logAgentFailure(s *shared, err error) {
	switch {
	case errors.Is(err, errPanicked):
		s.failed("notification", "panic")
	case errors.Is(err, errNoHandler):
		s.failed("notification", "internal_error")
	default:
		if kind, _ := classify(err); kind != kindCancelled {
			s.failed("notification", failureKind(err))
		}
	}
}
