//! Ending a session nobody uses, to give back the memory its CLI and the
//! servers it started hold. The host asks after a while without activity, and
//! Core ends the session only when the user loses nothing by it: the agent
//! can go on with the session later, nothing is in progress or waiting, and
//! no command the agent started still runs, because ending the CLI ends its
//! process tree with it.
//!
//! Which processes are such commands is told by time alone, so no agent,
//! server or program is known by name: what the CLI started before its first
//! tool call belongs to the CLI, such as the MCP servers it starts for a
//! session; what started from then on may be the agent's work, such as a
//! development server left running. A server the CLI starts late counts as
//! work too, which only keeps the session running.

use crate::events::TurnState;
use crate::live::LiveSession;
use crate::Runtime;
use lithe_platform::processes::{descendants, ProcessRecord};
use serde_json::{json, Value};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How much earlier than the first tool call's report a process may have
/// started and still count as its work: the CLI starts the command while its
/// report is on the way, and Linux gives starts only to about a second.
const START_SLACK_MS: i64 = 2_000;

/// What a session did last and when its agent first used a tool.
pub(crate) struct Activity {
    /// The last time the CLI wrote output or was written to.
    last: Mutex<Instant>,
    /// When the first tool call was reported, in milliseconds since 1970.
    first_tool: Mutex<Option<i64>>,
}

impl Activity {
    pub fn new() -> Self {
        Self {
            last: Mutex::new(Instant::now()),
            first_tool: Mutex::new(None),
        }
    }

    pub fn touch(&self) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    pub fn used_tool(&self, now_ms: i64) {
        self.first_tool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert(now_ms);
    }

    fn quiet_for(&self) -> Duration {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed()
    }

    fn first_tool(&self) -> Option<i64> {
        *self
            .first_tool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Why an idle session keeps running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kept {
    /// A turn is in progress, or an input is queued or on its way.
    Working,
    /// A permission request or a question waits for the user.
    WaitingForUser,
    /// The agent has nothing recorded that it could go on with.
    NotResumable,
    /// The CLI was active less than the asked time ago; the rest of it.
    RecentlyActive(Duration),
    /// A command the agent started still runs.
    CommandsRunning,
    /// The machine's processes could not be read, so a command may run.
    ProcessesUnknown,
}

impl Kept {
    /// The answer of `agents.close` that says the session goes on.
    pub fn answer(self) -> Value {
        let reason = match self {
            Kept::Working => "working",
            Kept::WaitingForUser => "waitingForUser",
            Kept::NotResumable => "notResumable",
            Kept::RecentlyActive(_) => "recentlyActive",
            Kept::CommandsRunning => "commandsRunning",
            Kept::ProcessesUnknown => "processesUnknown",
        };
        let mut answer = json!({ "closed": false, "reason": reason });
        if let Kept::RecentlyActive(remaining) = self {
            // Rounded up, so a host that waits this long is not early.
            let wait = u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX);
            answer["retryAfterMilliseconds"] = json!(wait.saturating_add(1));
        }
        answer
    }
}

/// Reserves the end of a session that has been idle for `idle`: afterwards it
/// takes no input, and the caller ends it. Answers why it goes on instead.
pub(crate) fn reserve(
    runtime: &Runtime,
    session: &LiveSession,
    idle: Duration,
) -> Result<(), Kept> {
    check(session, &session.lock_turns(), idle)?;
    // The process table is read without the turn lock, which a report or a
    // prompt may want meanwhile; what they changed is seen by the check after.
    check_commands(runtime, session)?;
    let mut state = session.lock_turns();
    check(session, &state, idle)?;
    state.interaction.closed = true;
    Ok(())
}

fn check(session: &LiveSession, state: &TurnState, idle: Duration) -> Result<(), Kept> {
    let interaction = &state.interaction;
    if !state.pending.is_empty() || !interaction.questions.is_empty() {
        return Err(Kept::WaitingForUser);
    }
    if state.active_turn.is_some()
        || interaction.closed
        || interaction.queued_count() > 0
        || interaction.steering.is_some()
    {
        return Err(Kept::Working);
    }
    // A CLI names its session before it records anything, so the ID alone
    // does not say that the session can be resumed.
    if state.agent_session_id.is_none() || !(session.resumed || state.last_turn > 0) {
        return Err(Kept::NotResumable);
    }
    match idle.checked_sub(session.activity.quiet_for()) {
        Some(remaining) if !remaining.is_zero() => Err(Kept::RecentlyActive(remaining)),
        _ => Ok(()),
    }
}

fn check_commands(runtime: &Runtime, session: &LiveSession) -> Result<(), Kept> {
    // Without a tool call the agent has started nothing.
    let Some(first_tool) = session.activity.first_tool() else {
        return Ok(());
    };
    let cli = session.cli_process_id().ok_or(Kept::ProcessesUnknown)?;
    let table = runtime
        .link
        .processes()
        .snapshot()
        .map_err(|_| Kept::ProcessesUnknown)?;
    let Some(root) = table.iter().find(|record| record.process_id == cli) else {
        // The CLI has just exited by itself; its end is already on the way.
        return Ok(());
    };
    let started_by_agent = |record: &ProcessRecord| {
        record
            .start
            .unix_ms
            .is_none_or(|start| start.saturating_add(START_SLACK_MS) >= first_tool)
    };
    // A command whose shell has ended is no longer linked to the CLI by its
    // parents, but it still ends with the CLI's process tree.
    let orphaned = |record: &&ProcessRecord| {
        record.process_id != cli && session.owns_process(record.process_id)
    };
    if descendants(&table, root).into_iter().any(started_by_agent)
        || table.iter().filter(orphaned).any(started_by_agent)
    {
        return Err(Kept::CommandsRunning);
    }
    Ok(())
}
