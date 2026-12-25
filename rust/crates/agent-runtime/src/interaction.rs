//! Bounded user collaboration for live sessions. Core owns queue order,
//! stopping and question validation; plugins translate only the CLI protocol.
//! An ordered worker delivers notifications without holding runtime locks,
//! because the engine may call back while holding its own backend lock.

use crate::live::{self, LiveSession};
use crate::{refusal, require_user, Runtime};
use lithe_plugin_rpc::{codes, AGENTS_DID_ANSWER_QUESTION, AGENTS_DID_CANCEL, AGENTS_DID_PROMPT};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{mpsc, Arc, Weak};

/// Maximum retained queued content, including an in-flight dispatch.
pub(crate) const MAX_QUEUE_BYTES: usize = 4 * 1024 * 1024;

/// Maximum queue length, including a dispatch awaiting backend delivery.
pub(crate) const MAX_QUEUED_INPUTS: usize = 8;
/// Maximum outstanding question batches and questions within one batch.
const MAX_QUESTIONS: usize = 8;
/// Maximum options in one question.
const MAX_QUESTION_OPTIONS: usize = 16;
/// Maximum UTF-8 bytes in a question ID, title or option label.
const MAX_LABEL_BYTES: usize = 1024;
/// Maximum UTF-8 bytes in a question or answer body.
const MAX_QUESTION_TEXT_BYTES: usize = 16 * 1024;
/// Maximum UTF-8 bytes in an option description.
const MAX_DESCRIPTION_BYTES: usize = 4 * 1024;

/// Optional live interactions. Omission preserves the original plugin behavior.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Capabilities {
    #[serde(default)]
    pub steering: bool,
    #[serde(default)]
    pub questions: bool,
}

/// One option of a structured question. IDs are opaque and unique per question.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuestionOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// One question: zero options means free text is required.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Question {
    pub id: String,
    pub title: String,
    pub text: String,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default)]
    pub allow_text: bool,
}

/// A request belongs to one turn and is removed on answer, withdrawal or turn end.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuestionRequest {
    pub turn: u64,
    pub request: String,
    pub questions: Vec<Question>,
}

impl QuestionRequest {
    pub fn check_bounds(&self) -> Result<(), String> {
        let label = |s: &str| !s.is_empty() && s.len() <= MAX_LABEL_BYTES;
        let mut ids = BTreeSet::new();
        if !label(&self.request)
            || self.questions.is_empty()
            || self.questions.len() > MAX_QUESTIONS
        {
            return Err("needs a request ID and one to eight questions".into());
        }
        for q in &self.questions {
            if !label(&q.id)
                || !label(&q.title)
                || q.text.len() > MAX_QUESTION_TEXT_BYTES
                || !ids.insert(&q.id)
                || q.options.len() > MAX_QUESTION_OPTIONS
                || (q.options.is_empty() && !q.allow_text)
            {
                return Err("has an invalid or repeated question".into());
            }
            let mut options = BTreeSet::new();
            for option in &q.options {
                if !label(&option.id)
                    || !label(&option.label)
                    || option.description.len() > MAX_DESCRIPTION_BYTES
                    || !options.insert(&option.id)
                {
                    return Err("has an invalid or repeated question option".into());
                }
            }
        }
        Ok(())
    }
}

/// A backend withdrew a question, for example when its tool call was cancelled.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuestionClosed {
    pub turn: u64,
    pub request: String,
}

/// The plugin delivered or failed to deliver a reserved question answer.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuestionAnswered {
    pub turn: u64,
    pub request: String,
    pub accepted: bool,
}

/// The CLI acknowledged or refused a running-turn input; never inferred by Core.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InputResolved {
    pub turn: u64,
    pub input: String,
    pub accepted: bool,
    /// Optional SDK failure category; constrained by the report contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// User content is retained in memory, bounded by eight inputs / four MiB.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Input {
    pub id: String,
    pub text: String,
    pub attachments: Vec<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<crate::composer::Reference>,
    #[serde(skip)]
    pub turn: u64,
}

impl Input {
    pub fn bytes(&self) -> usize {
        crate::composer::reference_bytes(&self.references)
            + self.text.len()
            + self
                .attachments
                .iter()
                .map(|a| a.to_string().len())
                .sum::<usize>()
    }
}

/// Queue and question state, cloned atomically with a report. Large input
/// bodies use Arc so token reports do not copy the user's queued content.
#[derive(Debug, Clone, Default)]
pub(crate) struct Interaction {
    pub capabilities: Capabilities,
    pub queue: VecDeque<Arc<Input>>,
    pub paused: bool,
    pub stopping: bool,
    pub steering: Option<Arc<Input>>,
    pub questions: BTreeMap<String, Arc<QuestionRequest>>,
    pub answering: BTreeSet<String>,
    pub dispatching: Option<Arc<Input>>,
    pub closed: bool,
    pub next_input: u64,
}

impl Interaction {
    pub fn queued_bytes(&self) -> usize {
        self.queue
            .iter()
            .chain(self.dispatching.iter())
            .map(|input| input.bytes())
            .sum()
    }

    pub fn queued_count(&self) -> usize {
        self.queue.len() + usize::from(self.dispatching.is_some())
    }

    pub fn ask(&mut self, request: &QuestionRequest) -> Result<(), &'static str> {
        if !self.capabilities.questions {
            return Err(codes::HOST_PRECONDITION_FAILED);
        }
        if self.questions.contains_key(&request.request) {
            return Err(codes::HOST_INVALID_PARAMS);
        }
        if self.questions.len() >= MAX_QUESTIONS {
            return Err(codes::HOST_LIMIT_EXCEEDED);
        }
        self.questions
            .insert(request.request.clone(), Arc::new(request.clone()));
        Ok(())
    }

    /// Only interaction changes emit this projection, never text deltas.
    /// The event queue retains only the latest snapshot for each live session.
    pub fn projection(&self, active: Option<u64>) -> Value {
        json!({
            "kind": "interactionState", "activeTurn": active.unwrap_or(0),
            "canPrompt": !self.closed && active.is_none() && self.queue.is_empty(),
            "canSteer": !self.closed && active.is_some() && self.capabilities.steering && !self.stopping && self.steering.is_none(),
            "canQueue": !self.closed && self.queued_count() < MAX_QUEUED_INPUTS && self.queued_bytes() < MAX_QUEUE_BYTES,
            "canStop": !self.closed && active.is_some() && !self.stopping,
            "stopping": self.stopping, "paused": self.paused,
            "queue": self.queue.iter().map(|v| &**v).collect::<Vec<_>>(),
            "questions": self.questions.values().map(|v| &**v).collect::<Vec<_>>(),
            "steering": self.steering.as_deref(), "answering": self.answering,
        })
    }
}

/// Ordered notifications awaiting delivery. Shutdown releases the worker.
pub(crate) enum Delivery {
    Notify {
        method: &'static str,
        params: Value,
        input: Option<Arc<Input>>,
        question: Option<Arc<QuestionRequest>>,
        ack: Option<mpsc::SyncSender<bool>>,
    },
    Shutdown,
}

pub(crate) fn send(session: &LiveSession, delivery: Delivery) -> Result<(), CoreError> {
    session.interaction_sender.try_send(delivery).map_err(|_| {
        refusal(
            ErrorCode::InvalidRequest,
            "agents.interactionBusy",
            "The agent input queue is busy; try again.",
        )
    })
}

pub(crate) fn publish(runtime: &Runtime, session: &LiveSession, state: &crate::events::TurnState) {
    if state.interaction.closed {
        return; // An exiting worker must not recreate the disposed snapshot.
    }
    runtime
        .live
        .queue
        .push(&session.id, state.interaction.projection(state.active_turn));
}

/// Reserves the next queued turn while locked, preserving FIFO against a
/// simultaneous user action. Delivery itself runs without the state lock.
pub(crate) fn advance(
    runtime: &Runtime,
    session: &LiveSession,
    state: &mut crate::events::TurnState,
) {
    if state.interaction.closed
        || state.interaction.dispatching.is_some()
        || state.active_turn.is_some()
        || state.interaction.paused
        || state.interaction.queue.is_empty()
    {
        return;
    }
    let mut input = (**state.interaction.queue.front().expect("nonempty queue")).clone();
    input.turn = state.last_turn + 1;
    let input = Arc::new(input);
    if send_prompt(session, &input, "queued", None).is_err() {
        state.interaction.paused = true;
        failed(session, AGENTS_DID_PROMPT, "agents.interactionBusy");
        return;
    }
    state.start_turn();
    state.interaction.queue.pop_front();
    state.interaction.dispatching = Some(input.clone());
    runtime.live.queue.push(
        &session.id,
        json!({"kind":"promptDispatched", "turn":input.turn, "input":input.id, "content":&*input}),
    );
    runtime.live.queue.push(
        &session.id,
        json!({"kind":"turnStarted", "turn":input.turn}),
    );
}

/// Records transport failures and unaccepted inputs. SDKs delegate steering
/// failures here; question handler failures remain owned by the SDK.
pub(crate) fn failed(session: &LiveSession, method: &str, code: &str) {
    crate::log(
        "agent.interaction.failed",
        [
            ("plugin", json!(session.plugin_id)),
            ("session", json!(session.id)),
            ("method", json!(method)),
            ("code", json!(code)),
        ],
    );
}

pub(crate) fn send_prompt(
    session: &LiveSession,
    input: &Arc<Input>,
    mode: &str,
    ack: Option<mpsc::SyncSender<bool>>,
) -> Result<(), CoreError> {
    let mut params = json!({"session":session.id, "turn":input.turn, "text":input.text});
    if !input.attachments.is_empty() {
        params["attachments"] = json!(input.attachments);
    }
    if !input.references.is_empty() {
        params["references"] = json!(input.references);
    }
    if mode == "steer" {
        params["mode"] = json!("steer");
        params["input"] = json!(input.id);
    }
    send(
        session,
        Delivery::Notify {
            method: AGENTS_DID_PROMPT,
            params,
            input: Some(input.clone()),
            question: None,
            ack,
        },
    )
}

pub(crate) fn worker(
    runtime: Weak<Runtime>,
    session: Weak<LiveSession>,
    receiver: mpsc::Receiver<Delivery>,
) {
    while let Ok(delivery) = receiver.recv() {
        let (Some(runtime), Some(session)) = (runtime.upgrade(), session.upgrade()) else {
            return;
        };
        // Check on every delivery, even if a full queue prevented the
        // backend from enqueuing its shutdown signal.
        if session.reap_if_worker_refused() {
            return;
        }
        let Delivery::Notify {
            method,
            params,
            input,
            question,
            ack,
        } = delivery
        else {
            return;
        };
        // Publish the caller's reservation before the backend can answer it.
        // Never keep the runtime lock across an engine call.
        let state = session.lock_turns();
        let valid = !state.interaction.closed && state.active_turn == params["turn"].as_u64();
        drop(state);
        let delivered = valid
            && runtime
                .link
                .notify(&session.backend, method, params.clone())
                .is_ok();
        if delivered {
            if method == AGENTS_DID_PROMPT && params["mode"] != "steer" {
                let mut state = session.lock_turns();
                if state
                    .interaction
                    .dispatching
                    .as_ref()
                    .is_some_and(|input| Some(input.turn) == params["turn"].as_u64())
                {
                    state.interaction.dispatching = None;
                }
                advance(&runtime, &session, &mut state);
                publish(&runtime, &session, &state);
            }
            if let Some(ack) = ack {
                // log-exempt: expected absence: The caller may have stopped waiting for delivery.
                let _ = ack.try_send(true);
            }
            continue;
        }
        let mut state = session.lock_turns();
        if valid {
            failed(&session, method, "agents.backendUnavailable");
        }
        if method == AGENTS_DID_PROMPT {
            if params["mode"] == "steer" {
                if state
                    .interaction
                    .steering
                    .as_ref()
                    .is_some_and(|v| Some(&v.id) == input.as_ref().map(|i| &i.id))
                {
                    state.interaction.steering = None;
                    runtime.live.queue.push(&session.id, json!({"kind":"inputResolved", "turn":params["turn"], "input":params["input"], "accepted":false, "content":input}));
                }
            } else if state.active_turn == params["turn"].as_u64() {
                if input.as_ref().is_some_and(|i| i.id.is_empty()) {
                    runtime.live.queue.project_input(
                        &session.id,
                        || json!({"kind":"promptRetracted","input":"","turn":params["turn"]}),
                    );
                }
                let event = json!({"kind":"turnEnded", "turn":params["turn"], "reason":"failed"});
                state.active_turn = None;
                state.interaction.stopping = false;
                state.interaction.paused = true;
                state.interaction.dispatching = None;
                if let Some(input) = input.filter(|i| !i.id.is_empty()) {
                    runtime.live.queue.push(
                        &session.id,
                        json!({"kind":"promptRetracted","input":input.id}),
                    );
                    state.interaction.queue.push_front(input);
                }
                runtime.live.queue.push(&session.id, event);
            }
        } else if method == AGENTS_DID_CANCEL {
            if params["turn"]
                .as_u64()
                .filter(|turn| *turn > 0)
                .is_some_and(|turn| state.active_turn == Some(turn))
            {
                state.interaction.stopping = false;
            }
        } else if method == AGENTS_DID_ANSWER_QUESTION {
            if let Some(question) = question {
                if state.interaction.answering.remove(&question.request) {
                    runtime.live.queue.push(&session.id, json!({"kind":"questionAnswered", "turn":question.turn, "request":question.request, "accepted":false}));
                }
            }
        }
        publish(&runtime, &session, &state);
        if let Some(ack) = ack {
            if ack.try_send(false).is_err() && valid {
                runtime.live.queue.push(&session.id, json!({"kind":"interactionFailed", "turn":params["turn"], "method":method, "code":"agents.backendUnavailable"}));
            }
        }
    }
}

/// Waits briefly for transport errors. A timeout means the reservation is
/// still accepted, not a safe-to-retry failure: the worker owns its outcome.
/// The engine bounds the underlying write and ends an unresponsive backend.
pub(crate) fn delivered(receiver: mpsc::Receiver<bool>) -> Result<(), CoreError> {
    match receiver.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(true) | Err(mpsc::RecvTimeoutError::Timeout) => Ok(()),
        _ => Err(refusal(
            ErrorCode::ProcessFailed,
            "agents.backendUnavailable",
            "The agent backend did not acknowledge the input.",
        )),
    }
}

/// Validated answer IDs and optional text, never logged or persisted by Core.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Answer {
    pub question: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub text: String,
}

pub(crate) fn respond_question(runtime: &Arc<Runtime>, payload: Value) -> Result<Value, CoreError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        session: String,
        request: String,
        #[serde(default)]
        answers: Vec<Answer>,
        #[serde(default)]
        cancelled: bool,
    }
    let request: Request = crate::decode(payload)?;
    require_user(|| live::user_action_required("answer a question of"))?;
    let session = runtime.live.session(&request.session)?;
    let mut state = session.lock_turns();
    let pending = state
        .interaction
        .questions
        .get(&request.request)
        .ok_or_else(|| {
            refusal(
                ErrorCode::InvalidRequest,
                "agents.questionNotPending",
                "This question is no longer waiting for an answer.",
            )
        })?;
    if state.interaction.closed
        || state.interaction.answering.contains(&request.request)
        || state.interaction.stopping
        || state.active_turn != Some(pending.turn)
    {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.questionNotPending",
            "The question's turn is stopping or ended.",
        ));
    }
    let valid = if request.cancelled {
        request.answers.is_empty()
    } else {
        request.answers.len() == pending.questions.len()
            && pending.questions.iter().all(|q| {
                let matches: Vec<_> = request
                    .answers
                    .iter()
                    .filter(|a| a.question == q.id)
                    .collect();
                matches.len() == 1 && {
                    let a = matches[0];
                    let unique: BTreeSet<_> = a.options.iter().collect();
                    unique.len() == a.options.len()
                        && (q.multiple || a.options.len() <= 1)
                        && a.options
                            .iter()
                            .all(|id| q.options.iter().any(|o| &o.id == id))
                        && a.text.len() <= MAX_QUESTION_TEXT_BYTES
                        && (a.text.is_empty() || q.allow_text)
                        && (!a.options.is_empty() || !a.text.trim().is_empty())
                }
            })
    };
    if !valid {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.invalidQuestionAnswer",
            "Answer each question using its options or allowed text.",
        ));
    }
    let turn = pending.turn;
    let pending = pending.clone();
    send(
        &session,
        Delivery::Notify {
            method: AGENTS_DID_ANSWER_QUESTION,
            params: json!({"session":session.id, "turn":turn, "request":request.request, "answers":request.answers, "cancelled":request.cancelled}),
            input: None,
            question: Some(pending),
            ack: None,
        },
    )?;
    state.interaction.answering.insert(request.request.clone());
    publish(runtime, &session, &state);
    Ok(json!({"turn":turn}))
}

/// Refuses a running-turn input unless the backend can take one now for the
/// turn the user saw. Both a typed and a promoted queued input use this check.
pub(crate) fn check_steer(
    state: &crate::events::TurnState,
    expected_turn: Option<u64>,
) -> Result<(), CoreError> {
    if !state.interaction.capabilities.steering
        || state.interaction.stopping
        || state.interaction.steering.is_some()
    {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.steeringUnavailable",
            "The agent cannot take a running-turn input now.",
        ));
    }
    if expected_turn.is_none() || expected_turn != state.active_turn {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.turnChanged",
            "The active turn changed; send this as a new prompt or queue it.",
        ));
    }
    Ok(())
}

/// Reserves the recovery slot before delivery so a rejection always returns
/// the content to the host draft, then records the input as awaiting the CLI.
pub(crate) fn steer(
    runtime: &Runtime,
    session: &LiveSession,
    state: &mut crate::events::TurnState,
    input: Arc<Input>,
) -> Result<(), CoreError> {
    if !runtime.live.queue.reserve_input(&session.id, &input) {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.interactionBusy",
            "Restore pending rejected inputs before sending another running-turn input.",
        ));
    }
    if let Err(error) = send_prompt(session, &input, "steer", None) {
        runtime.live.queue.release_input(&session.id, &input.id);
        return Err(error);
    }
    state.interaction.steering = Some(input);
    Ok(())
}

/// `agents.updateQueue`: one user change to a queued input, then an optional
/// resume. Order changes happen under the turn lock, so a dispatch racing the
/// request either sees the new order or makes the input `inputNotQueued`.
pub(crate) fn update_queue(runtime: &Arc<Runtime>, payload: Value) -> Result<Value, CoreError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Move {
        input: String,
        to: usize,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Request {
        session: String,
        #[serde(default)]
        remove: Option<String>,
        #[serde(default, rename = "move")]
        relocate: Option<Move>,
        #[serde(default)]
        steer: Option<String>,
        #[serde(default)]
        expected_turn: Option<u64>,
        #[serde(default)]
        resume: bool,
    }
    let request: Request = crate::decode(payload)?;
    let changes = usize::from(request.remove.is_some())
        + usize::from(request.relocate.is_some())
        + usize::from(request.steer.is_some());
    if changes > 1
        || (request.steer.is_some() && request.resume)
        || (request.steer.is_none() && request.expected_turn.is_some())
    {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.invalidQueueUpdate",
            "Change one queued input at a time; steer cannot resume and only steer takes expectedTurn.",
        ));
    }
    require_user(|| live::user_action_required("change the queue of"))?;
    let session = runtime.live.session(&request.session)?;
    let mut state = session.lock_turns();
    if state.interaction.closed || (request.resume && state.interaction.stopping) {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.turnStopping",
            "Wait for the current turn to stop.",
        ));
    }
    let queued = |state: &crate::events::TurnState, id: &str| {
        state
            .interaction
            .queue
            .iter()
            .position(|v| v.id == id)
            .ok_or_else(|| {
                refusal(
                    ErrorCode::InvalidRequest,
                    "agents.inputNotQueued",
                    "This input is no longer queued.",
                )
            })
    };
    if let Some(id) = request.remove {
        let at = queued(&state, &id)?;
        state.interaction.queue.remove(at);
    }
    if let Some(relocate) = request.relocate {
        let at = queued(&state, &relocate.input)?;
        let input = state.interaction.queue.remove(at).expect("queued input");
        let to = relocate.to.min(state.interaction.queue.len());
        state.interaction.queue.insert(to, input);
    }
    if let Some(id) = request.steer {
        let at = queued(&state, &id)?;
        check_steer(&state, request.expected_turn)?;
        let mut input = (*state.interaction.queue[at]).clone();
        input.turn = state.active_turn.unwrap_or(0);
        steer(runtime, &session, &mut state, Arc::new(input))?;
        state.interaction.queue.remove(at);
    }
    if request.resume {
        state.interaction.paused = false;
        advance(runtime, &session, &mut state);
    }
    publish(runtime, &session, &state);
    Ok(json!({}))
}
