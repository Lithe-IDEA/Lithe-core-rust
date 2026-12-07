//! Native agent sessions and the `agents` host service (plan API-45).
//!
//! Core starts an agent's CLI and relays it through the plugin backend: the
//! CLI's standard output arrives as `lithe/host/agents/didOutput`, the user's
//! prompts, cancellations, permission decisions and setting changes as
//! `didPrompt`, `didCancel`, `didDecidePermission` and `didSetConfigOption`,
//! and the backend answers with
//! `lithe/host/agents/write` (the CLI's standard input) and
//! `lithe/host/agents/report` (session events). A translation is only right
//! when it sees the CLI's lines in order, so the SDK gives every session one
//! worker thread that runs its handler's methods one at a time, in the order
//! Core sent the notifications.

use crate::backend::{failure_kind, Shared};
use crate::error::FunctionError;
use crate::host::Host;
use crate::panic_boundary::catch as catch_unwind;
use crate::protocol::methods;
use crate::SdkError;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

/// What `lithe/host/agents/didStart` says about a session Core started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSessionStart {
    /// Core's ID of the session, such as `agent-1`.
    pub session: String,
    /// The `agents[].id` from the manifest.
    pub agent_id: String,
    /// The working directory the CLI runs in.
    pub cwd: String,
    /// The CLI's own session ID to resume, when the user resumes one.
    pub resume: Option<String>,
    /// Whether Core takes a `command` on `execute` tool calls. A backend sends
    /// `command` (and a `title` saying what the command is for) only when this
    /// is true; older hosts reject the field.
    pub tool_commands: bool,
    /// Whether Core accepts composerItems reports and forwards prompt references.
    pub composer_items: bool,
}

/// Kind of a composer item or prompt reference (API-45, agents 0).
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentComposerKind {
    Command,
    Skill,
    Mcp,
}

/// A selected composer token. The ID stays opaque; never include it in logs.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct AgentReference {
    pub kind: AgentComposerKind,
    pub id: String,
    pub name: String,
}

/// A CLI-reported candidate. All length limits are UTF-8 bytes.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentComposerItem {
    pub id: String,
    pub kind: AgentComposerKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
    /// Opaque display label, not a trust assertion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// One attachment of a prompt, the way an ACP client sends prompt content:
/// an image of a type the agent declared in `native.imageTypes`, or a link to
/// any other file or a directory, like ACP's `resource_link`. Core sets no
/// size limit and hands paths, not bytes; the file may change or be gone by
/// the time the backend or the CLI reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentAttachment {
    /// The image type Core read from the file's first bytes (`image/png`,
    /// `image/jpeg`, `image/gif` or `image/webp`) when the attachment is an
    /// image; `None` for a file link.
    pub mime_type: Option<String>,
    /// The absolute path of the file or directory.
    pub path: String,
    /// The file or directory name.
    pub name: String,
    /// The `file:` URI of the path; a directory's ends in `/`.
    pub uri: String,
}

impl AgentAttachment {
    /// Whether Core sent the attachment as an image.
    pub fn is_image(&self) -> bool {
        self.mime_type.is_some()
    }

    /// The attachment as a link in prompt text, `[@name](uri)`, the way ACP
    /// agents name a linked file so the CLI reads it with its own tools.
    pub fn link(&self) -> String {
        format!("[@{}]({})", self.name, self.uri)
    }
}

/// `text` followed by the [link](AgentAttachment::link) of every attachment,
/// each on its own line, after a blank line when `text` is not blank. This
/// is how a prompt whose attachments are all file links reaches
/// [`AgentSession::prompt`] unless the session handles attachments itself.
pub fn text_with_links(text: &str, attachments: &[AgentAttachment]) -> String {
    let links: Vec<String> = attachments.iter().map(AgentAttachment::link).collect();
    let links = links.join("\n");
    if text.trim().is_empty() {
        links
    } else if links.is_empty() {
        text.to_string()
    } else {
        format!("{text}\n\n{links}")
    }
}

/// A validated answer to one question; option IDs stay opaque to the SDK.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct AgentQuestionAnswer {
    /// Opaque ID of the question being answered.
    pub question: String,
    /// Opaque IDs of the selected options, in user-selected order.
    #[serde(default)]
    pub options: Vec<String>,
    /// User-authored text when the question permits it.
    #[serde(default)]
    pub text: String,
}

/// The plugin's translation of one native session. Every method runs on
/// the session's own thread, one at a time and in the order Core sent the
/// notifications, so a method may block on host requests.
///
/// A failing [`prompt`](Self::prompt) ends its turn: the SDK reports
/// `turnEnded` with reason `failed`. A failing [`steer`](Self::steer) restores
/// the input through `inputResolved`; [`answer_question`](Self::answer_question)
/// reports delivery so Core can retain a failed answer for retry. Other
/// failures are logged without ending the turn.
pub trait AgentSession: Send {
    /// Receives selections with a prompt, including queued prompts. The default
    /// preserves existing attachment and text handling.
    fn prompt_references(
        &mut self,
        turn: u64,
        text: String,
        attachments: Vec<AgentAttachment>,
        _references: Vec<AgentReference>,
    ) -> Result<(), FunctionError> {
        if attachments.is_empty() {
            self.prompt(turn, text)
        } else {
            self.prompt_attachments(turn, text, attachments)
        }
    }
    /// Receives selections with a running-turn input. The default delegates to steer.
    fn steer_references(
        &mut self,
        turn: u64,
        input: String,
        text: String,
        attachments: Vec<AgentAttachment>,
        _references: Vec<AgentReference>,
    ) -> Result<(), FunctionError> {
        self.steer(turn, input, text, attachments)
    }
    /// Lines the CLI wrote to standard output, without line breaks.
    fn output(&mut self, lines: Vec<String>) -> Result<(), FunctionError>;
    /// The user's prompt for `turn`; write what the CLI expects.
    fn prompt(&mut self, turn: u64, text: String) -> Result<(), FunctionError>;
    /// The user's prompt for `turn` with the files and images the user
    /// attached, in the user's order; `text` may be empty. Hand each image to
    /// the CLI in its own form and name each file link in the text. Unless
    /// overridden, a prompt whose attachments are all file links reaches
    /// [`prompt`](Self::prompt) as [`text_with_links`], and a prompt with an
    /// image fails the turn.
    fn prompt_attachments(
        &mut self,
        turn: u64,
        text: String,
        attachments: Vec<AgentAttachment>,
    ) -> Result<(), FunctionError> {
        if attachments.iter().any(AgentAttachment::is_image) {
            return Err(FunctionError::internal("agent_images_unsupported"));
        }
        let text = text_with_links(&text, &attachments);
        self.prompt(turn, text)
    }
    /// Supplements the active turn. Report `inputResolved` only after the CLI
    /// accepts or refuses it; this must never start another turn.
    fn steer(
        &mut self,
        _turn: u64,
        _input: String,
        _text: String,
        _attachments: Vec<AgentAttachment>,
    ) -> Result<(), FunctionError> {
        Err(FunctionError::internal("agent_steering_unsupported"))
    }
    /// Answers or cancels a structured question previously reported by this session.
    fn answer_question(
        &mut self,
        _turn: u64,
        _request: String,
        _answers: Vec<AgentQuestionAnswer>,
        _cancelled: bool,
    ) -> Result<(), FunctionError> {
        Err(FunctionError::internal("agent_questions_unsupported"))
    }
    /// The user cancelled `turn`.
    fn cancel(&mut self, _turn: u64) -> Result<(), FunctionError> {
        Ok(())
    }
    /// The user answered permission request `permission` with `option`.
    fn decide_permission(
        &mut self,
        turn: u64,
        permission: String,
        option: String,
    ) -> Result<(), FunctionError>;
    /// The user picked `value` for the session setting `option`, one the
    /// backend reported in a `configOptions` event. Apply it when the CLI can
    /// take it and report the settings again. Does nothing unless overridden.
    fn set_config_option(&mut self, _option: String, _value: String) -> Result<(), FunctionError> {
        Ok(())
    }
    /// The CLI ended; the session gets no further calls.
    fn exited(&mut self, _exit_code: Option<i64>) {}
}

/// The host methods of one session: [`write`](Self::write) to the CLI's
/// standard input and [`report`](Self::report) session events.
#[derive(Clone)]
pub struct AgentSessionHandle {
    id: String,
    host: Host,
}

impl AgentSessionHandle {
    /// Core's ID of the session.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Host services outside the session, such as other plugins' functions.
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// `lithe/host/agents/write`: 1-256 lines for the CLI's standard input,
    /// without line breaks; Core adds the newline.
    pub fn write<S: AsRef<str>>(&self, lines: &[S]) -> Result<(), SdkError> {
        self.host.agents().write(&self.id, lines)
    }

    /// `lithe/host/agents/report`: 1-256 session events, applied together.
    pub fn report(&self, events: &[Value]) -> Result<(), SdkError> {
        self.host.agents().report(&self.id, events)
    }

    /// Replaces the session's candidates; an empty list clears them. Call only
    /// when AgentSessionStart.composer_items is true. Core validates atomically
    /// and returns plugin.host.invalidParams or plugin.host.limitExceeded.
    pub fn report_composer_items(&self, items: &[AgentComposerItem]) -> Result<(), SdkError> {
        self.report(&[json!({"kind":"composerItems", "items":items})])
    }
}

/// The host's `agents` service. Core answers it; each method needs its own
/// grant: `write` and `report` `agents.native`, `usage` `agents.usage.read`.
pub struct Agents {
    pub(crate) host: Host,
}

impl Agents {
    /// Hourly usage grouping; each summary key carries its startMs.
    pub const USAGE_BY_HOUR: &str = "hour";

    /// Writes `lines` to the standard input of `session`'s CLI.
    pub fn write<S: AsRef<str>>(&self, session: &str, lines: &[S]) -> Result<(), SdkError> {
        let lines: Vec<&str> = lines.iter().map(AsRef::as_ref).collect();
        self.host
            .request(
                methods::AGENTS_WRITE,
                json!({ "session": session, "lines": lines }),
            )
            .map(drop)
    }

    /// Reports `events` of `session`; one refused event refuses them all.
    pub fn report(&self, session: &str, events: &[Value]) -> Result<(), SdkError> {
        self.host
            .request(
                methods::AGENTS_REPORT,
                json!({ "session": session, "events": events }),
            )
            .map(drop)
    }

    /// The usage totals `{ sinceMs, untilMs, summaries, speeds, rateLimits }` for
    /// `{ groupBy, sinceMs?, untilMs?, utcOffsetSeconds?, hourAnchorMs? }`.
    pub fn usage(&self, params: Value) -> Result<Value, SdkError> {
        match self.host.request(methods::AGENTS_USAGE, params)? {
            result @ Value::Object(_) => Ok(result),
            _ => Err(SdkError::new(
                "sdk.host.invalidResult",
                "lithe/host/agents/usage answered with something other than an object.",
            )),
        }
    }
}

pub(crate) type AgentFactory = Arc<
    dyn Fn(AgentSessionStart, AgentSessionHandle) -> Result<Box<dyn AgentSession>, FunctionError>
        + Send
        + Sync,
>;

/// One notification for a session's worker.
enum Notice {
    Output(Vec<String>),
    Prompt(u64, String, Vec<AgentAttachment>, Vec<AgentReference>),
    Steer(
        u64,
        String,
        String,
        Vec<AgentAttachment>,
        Vec<AgentReference>,
    ),
    Answer(u64, String, Vec<AgentQuestionAnswer>, bool),
    Cancel(u64),
    Decide(u64, String, String),
    Configure(String, String),
    Exit(Option<i64>),
}

/// The workers of the live sessions, by session ID. When the backend stops
/// serving, the queues are dropped and each worker ends after its current
/// call.
#[derive(Default)]
pub(crate) struct AgentWorkers {
    sessions: Mutex<HashMap<String, mpsc::Sender<Notice>>>,
}

pub(crate) fn is_agent_notification(method: &str) -> bool {
    [
        methods::AGENTS_DID_START,
        methods::AGENTS_DID_OUTPUT,
        methods::AGENTS_DID_PROMPT,
        methods::AGENTS_DID_CANCEL,
        methods::AGENTS_DID_ANSWER_QUESTION,
        methods::AGENTS_DID_DECIDE_PERMISSION,
        methods::AGENTS_DID_SET_CONFIG_OPTION,
        methods::AGENTS_DID_EXIT,
    ]
    .contains(&method)
}

impl AgentWorkers {
    /// Routes one `lithe/host/agents/did*` notification. Core checked its
    /// shape; a notification of a session the SDK did not start is dropped.
    pub(crate) fn route(
        &self,
        shared: &Arc<Shared>,
        factory: Option<&AgentFactory>,
        method: &str,
        params: &Value,
    ) {
        let session = params["session"].as_str().unwrap_or_default().to_string();
        if method == methods::AGENTS_DID_START {
            let Some(factory) = factory else {
                return shared.failed("notification", "agent_unhandled");
            };
            let start = AgentSessionStart {
                session: session.clone(),
                agent_id: text(&params["agentID"]),
                cwd: text(&params["cwd"]),
                resume: params["resume"].as_str().map(str::to_string),
                tool_commands: params["toolCommands"] == true,
                composer_items: params["composerItems"] == true,
            };
            let (sender, receiver) = mpsc::channel();
            let spawned = {
                let shared = Arc::clone(shared);
                let factory = Arc::clone(factory);
                thread::Builder::new()
                    .name(format!("lithe-agent-{session}"))
                    .spawn(move || run(&shared, &factory, start, &receiver))
            };
            match spawned {
                Ok(_) => {
                    lock(&self.sessions).insert(session, sender);
                }
                Err(_) => shared.failed("notification", "worker_start_failed"),
            }
            return;
        }
        let notice = match method {
            methods::AGENTS_DID_OUTPUT => Notice::Output(
                params["lines"]
                    .as_array()
                    .map(|lines| lines.iter().map(text).collect())
                    .unwrap_or_default(),
            ),
            methods::AGENTS_DID_PROMPT => {
                let references =
                    serde_json::from_value(params["references"].clone()).unwrap_or_default();
                let attachments = params["attachments"]
                    .as_array()
                    .map(|attachments| {
                        attachments
                            .iter()
                            .map(|attachment| AgentAttachment {
                                mime_type: (attachment["type"] == "image")
                                    .then(|| text(&attachment["mimeType"])),
                                path: text(&attachment["path"]),
                                name: text(&attachment["name"]),
                                uri: text(&attachment["uri"]),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if params["mode"] == "steer" {
                    Notice::Steer(
                        turn(&params["turn"]),
                        text(&params["input"]),
                        text(&params["text"]),
                        attachments,
                        references,
                    )
                } else {
                    Notice::Prompt(
                        turn(&params["turn"]),
                        text(&params["text"]),
                        attachments,
                        references,
                    )
                }
            }
            methods::AGENTS_DID_ANSWER_QUESTION => Notice::Answer(
                turn(&params["turn"]),
                text(&params["request"]),
                serde_json::from_value(params["answers"].clone()).unwrap_or_default(),
                params["cancelled"] == true,
            ),
            methods::AGENTS_DID_CANCEL => Notice::Cancel(turn(&params["turn"])),
            methods::AGENTS_DID_DECIDE_PERMISSION => Notice::Decide(
                turn(&params["turn"]),
                text(&params["permission"]),
                text(&params["option"]),
            ),
            methods::AGENTS_DID_SET_CONFIG_OPTION => {
                Notice::Configure(text(&params["option"]), text(&params["value"]))
            }
            _ => Notice::Exit(params["exitCode"].as_i64()),
        };
        let exit = matches!(notice, Notice::Exit(_));
        let mut sessions = lock(&self.sessions);
        let sender = if exit {
            sessions.remove(&session)
        } else {
            sessions.get(&session).cloned()
        };
        drop(sessions);
        match sender {
            Some(sender) => {
                // A worker that already ended has nothing left to run.
                let _ = sender.send(notice);
            }
            None if factory.is_some() => shared.failed("notification", "agent_session_unknown"),
            None => {}
        }
    }
}

/// Runs one session: starts its handler, then its notifications in order.
fn run(
    shared: &Arc<Shared>,
    factory: &AgentFactory,
    start: AgentSessionStart,
    receiver: &mpsc::Receiver<Notice>,
) {
    let handle = AgentSessionHandle {
        id: start.session.clone(),
        host: Host::new(Arc::clone(shared), Vec::new()),
    };
    let mut handler = match catch_unwind(AssertUnwindSafe(|| factory(start, handle.clone()))) {
        Ok(Ok(handler)) => Some(handler),
        Ok(Err(error)) => {
            shared.failed("notification", failure_kind(&error));
            None
        }
        Err(_) => {
            shared.failed("notification", "panic");
            None
        }
    };
    while let Ok(notice) = receiver.recv() {
        let prompt = match &notice {
            Notice::Prompt(turn, ..) => Some(*turn),
            _ => None,
        };
        let answering = match &notice {
            Notice::Answer(turn, request, ..) => Some((*turn, request.clone())),
            _ => None,
        };
        let steering = match &notice {
            Notice::Steer(turn, input, ..) => Some((*turn, input.clone())),
            _ => None,
        };
        let exit = matches!(notice, Notice::Exit(_));
        let outcome = match handler.as_mut() {
            Some(handler) => catch_unwind(AssertUnwindSafe(|| deliver(handler.as_mut(), notice))),
            None => Ok(Err(FunctionError::Cancelled)),
        };
        let mut failure_code = "cancelled";
        let failed = match outcome {
            Ok(Ok(())) => false,
            Ok(Err(FunctionError::Cancelled)) => true,
            Ok(Err(error)) => {
                failure_code = failure_kind(&error);
                if steering.is_none() {
                    shared.failed("notification", failure_code);
                }
                true
            }
            Err(_) => {
                failure_code = "panic";
                if steering.is_none() {
                    shared.failed("notification", failure_code);
                }
                true
            }
        };
        if let (true, Some(turn)) = (failed, prompt) {
            // No handler runs the turn, so it ends here. The handler may
            // have ended it already; Core then refuses the second end.
            let _ =
                handle.report(&[json!({ "kind": "turnEnded", "turn": turn, "reason": "failed" })]);
        }
        if let Some((turn, request)) = answering {
            report_interaction(
                shared,
                &handle,
                json!({"kind":"questionAnswered", "turn":turn, "request":request, "accepted":!failed}),
            );
        }
        if let (true, Some((turn, input))) = (failed, steering) {
            report_interaction(
                shared,
                &handle,
                json!({"kind":"inputResolved","turn":turn,"input":input,"accepted":false,"code":failure_code}),
            );
        }
        if exit {
            break;
        }
    }
}

/// A withdrawn request or ended session may refuse its confirmation; other
/// errors mean the SDK could not report the interaction's delivery result.
fn report_interaction(shared: &Shared, handle: &AgentSessionHandle, event: Value) {
    if let Err(error) = handle.report(&[event]) {
        if !matches!(
            error.code(),
            "plugin.host.notFound" | "plugin.host.preconditionFailed" | "sdk.session.closed"
        ) {
            shared.failed("notification", "agent_interaction_report_failed");
        }
    }
}

fn deliver(handler: &mut dyn AgentSession, notice: Notice) -> Result<(), FunctionError> {
    match notice {
        Notice::Output(lines) => handler.output(lines),
        Notice::Prompt(turn, text, attachments, references) => {
            handler.prompt_references(turn, text, attachments, references)
        }
        Notice::Steer(turn, input, text, attachments, references) => {
            handler.steer_references(turn, input, text, attachments, references)
        }
        Notice::Answer(turn, request, answers, cancelled) => {
            handler.answer_question(turn, request, answers, cancelled)
        }
        Notice::Cancel(turn) => handler.cancel(turn),
        Notice::Decide(turn, permission, option) => {
            handler.decide_permission(turn, permission, option)
        }
        Notice::Configure(option, value) => handler.set_config_option(option, value),
        Notice::Exit(code) => {
            handler.exited(code);
            Ok(())
        }
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn turn(value: &Value) -> u64 {
    value.as_u64().unwrap_or_default()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
