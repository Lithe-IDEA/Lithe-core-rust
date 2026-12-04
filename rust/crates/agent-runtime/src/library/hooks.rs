//! Library hooks and how each agent runs one.
//!
//! A library hook names a portable event of the contract
//! ([`HOOK_EVENTS`]), optionally narrowed by one of the matchers that event
//! takes, or an event as the CLIs name it with the CLI's own matcher. Core
//! knows no CLI: an agent's plugin declares in `configuration.hooks` what
//! its CLI calls each portable event it runs and each matcher of it. Core
//! writes a portable hook into an agent under those names, reads the
//! agent's hooks back into the library's terms by the same declaration, and
//! says with a stable code why a hook cannot go into an agent. A hook named
//! by a CLI's event goes as it is into every agent that runs that event.
//!
//! A hook's name and description stay in `library.json`; no agent and no
//! plugin is given them.

use super::{
    check_description, check_hook_body, check_optional_name, refusal, AgentHook, Check, Hook,
    LibraryHook, Snapshot,
};
use lithe_plugin_agents::{hook_event_matchers, is_cli_hook_event, HooksDeclaration, HOOK_EVENTS};
use lithe_protocol::{CoreError, ErrorCode};
use serde_json::{json, Value};

/// Why a library hook cannot be written into an agent, as a declaration
/// tells before the agent's files are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blocked {
    /// The hook names a portable event and the agent's plugin declares no
    /// `configuration.hooks`.
    Undeclared,
    /// The agent's CLI runs no hooks for the event: its plugin does not
    /// declare the portable event, or its `read` lists events without the
    /// CLI's name for it.
    Event,
    /// The hook is narrowed by a matcher the agent's CLI cannot narrow the
    /// event to; written without one it would run where the user said not
    /// to.
    Matcher,
}

impl Blocked {
    /// The stable code `stateDetails` gives and the refusal of a `put`
    /// carries.
    pub(super) fn code(self) -> &'static str {
        match self {
            Blocked::Undeclared => "agentLibrary.hooksNotDeclared",
            Blocked::Event => "agentLibrary.unsupportedEvent",
            Blocked::Matcher => "agentLibrary.unsupportedMatcher",
        }
    }

    pub(super) fn refusal(self) -> CoreError {
        let message = match self {
            Blocked::Undeclared => "The agent plugin declares no portable hook events.",
            Blocked::Event => "The agent does not run hooks for this event.",
            Blocked::Matcher => "The agent cannot narrow this event to these tools or starts.",
        };
        refusal(ErrorCode::NotSupported, self.code(), message)
    }
}

/// Checks a library hook at `field`: its name and description, a portable
/// event narrowed only by a matcher that event takes, or a CLI's event with
/// any matcher, and its command and timeout.
pub(super) fn check(hook: &LibraryHook, field: &str) -> Check {
    check_optional_name(hook.name.as_deref(), &format!("{field}.name"))?;
    check_description(hook.description.as_deref(), &format!("{field}.description"))?;
    match hook_event_matchers(&hook.event) {
        Some(matchers) => {
            if hook
                .matcher
                .as_deref()
                .is_some_and(|matcher| !matcher.is_empty() && !matchers.contains(&matcher))
            {
                return Err(format!("{field}.matcher"));
            }
        }
        None if !is_cli_hook_event(&hook.event) => return Err(format!("{field}.event")),
        None => {}
    }
    check_hook_body(
        hook.matcher.as_deref(),
        &hook.command,
        hook.timeout_seconds,
        field,
    )
}

/// The hook an agent's files hold once `hook` is put into an agent whose
/// plugin declares `declared`, or why it cannot be. A hook named by a CLI's
/// event is written as it is; whether the CLI runs that event is for its
/// `read` to say ([`Snapshot::supports_event`]).
pub(super) fn written(
    hook: &LibraryHook,
    declared: Option<&HooksDeclaration>,
) -> Result<Hook, Blocked> {
    let matcher = hook
        .matcher
        .as_deref()
        .filter(|matcher| !matcher.is_empty());
    if hook_event_matchers(&hook.event).is_none() {
        return Ok(Hook {
            event: hook.event.clone(),
            matcher: matcher.map(str::to_string),
            command: hook.command.clone(),
            timeout_seconds: hook.timeout_seconds,
        });
    }
    let event = declared
        .ok_or(Blocked::Undeclared)?
        .event(&hook.event)
        .ok_or(Blocked::Event)?;
    let matcher = match matcher {
        Some(portable) => Some(
            event
                .matchers
                .get(portable)
                .ok_or(Blocked::Matcher)?
                .clone(),
        ),
        None => None,
    };
    Ok(Hook {
        event: event.event.clone(),
        matcher,
        command: hook.command.clone(),
        timeout_seconds: hook.timeout_seconds,
    })
}

/// The portable event and matcher an agent's hook is, by its plugin's
/// declaration; `None` when its event is no declared portable event's, or
/// its matcher no declared matcher's. Declarations give each portable event
/// and matcher a distinct CLI name, so this reads back exactly what
/// [`written`] wrote.
pub(super) fn portable(
    hook: &AgentHook,
    declared: Option<&HooksDeclaration>,
) -> Option<(&'static str, Option<&'static str>)> {
    let (event, declaration) = declared?.portable(&hook.event)?;
    let (event, matchers) = HOOK_EVENTS
        .iter()
        .find(|(portable, _)| *portable == event)?;
    let matcher = match hook
        .matcher
        .as_deref()
        .filter(|matcher| !matcher.is_empty())
    {
        None => None,
        Some(native) => {
            let kind = declaration.portable_matcher(native)?;
            Some(*matchers.iter().find(|known| **known == kind)?)
        }
    };
    Some((event, matcher))
}

/// The library's terms for an agent's hook: its portable event and matcher
/// when [`portable`] reads it back, else its own event and matcher. A
/// found hook is grouped, and taken into the library, in these terms.
pub(super) fn terms(
    hook: &AgentHook,
    declared: Option<&HooksDeclaration>,
) -> (String, Option<String>) {
    match portable(hook, declared) {
        Some((event, matcher)) => (event.to_string(), matcher.map(str::to_string)),
        None => (
            hook.event.clone(),
            hook.matcher.clone().filter(|matcher| !matcher.is_empty()),
        ),
    }
}

/// The agent hook row of `agentLibrary.read`: the hook as `read` reported
/// it, `inLibrary`, and `portable` when it reads back as a portable event.
pub(super) fn agent_row(
    hook: &AgentHook,
    library: &[LibraryHook],
    declared: Option<&HooksDeclaration>,
) -> Value {
    let mut row = json!(hook);
    row["inLibrary"] = json!(in_library(hook, library, declared));
    if let Some((event, matcher)) = portable(hook, declared) {
        row["portable"] = json!({ "event": event });
        if let Some(matcher) = matcher {
            row["portable"]["matcher"] = json!(matcher);
        }
    }
    row
}

/// Whether a library hook is `hook` once written into its agent.
pub(super) fn in_library(
    hook: &AgentHook,
    library: &[LibraryHook],
    declared: Option<&HooksDeclaration>,
) -> bool {
    library
        .iter()
        .any(|kept| written(kept, declared).is_ok_and(|written| hook.is(&written)))
}

/// A library hook's state for one agent, and the reason it cannot be put
/// there: `on` when the agent holds the hook as written for it,
/// `unsupported` when its plugin names no file for hooks
/// (`agentLibrary.noTarget`), the declaration blocks it ([`Blocked`]) or the
/// CLI runs no hooks for its event, otherwise `off`.
pub(super) fn state(
    hook: &LibraryHook,
    declared: Option<&HooksDeclaration>,
    snapshot: &Snapshot,
) -> (&'static str, Option<&'static str>) {
    match written(hook, declared) {
        Ok(written) if snapshot.hooks.iter().any(|held| held.is(&written)) => ("on", None),
        _ if snapshot.targets.hooks.is_none() => ("unsupported", Some("agentLibrary.noTarget")),
        Err(blocked) => ("unsupported", Some(blocked.code())),
        Ok(written) if !snapshot.supports_event(&written.event) => {
            ("unsupported", Some(Blocked::Event.code()))
        }
        Ok(_) => ("off", None),
    }
}

/// The portable events with the matchers each takes, in the contract's
/// order, as `agentLibrary.read` answers them for the host's choices.
pub(super) fn portable_events() -> Value {
    json!(HOOK_EVENTS
        .iter()
        .map(|(event, matchers)| json!({ "event": event, "matchers": matchers }))
        .collect::<Vec<_>>())
}
