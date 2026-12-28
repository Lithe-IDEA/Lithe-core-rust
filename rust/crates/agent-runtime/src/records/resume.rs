//! `agentSessions.resume`: how the user continues a recorded session in the
//! agent's own terminal interface. The plugin declares the arguments in
//! `terminal.resumeArguments`; Core fills in the session's ID, checks it, and
//! returns them with the session's directory and a command line to copy.
//!
//! Core starts nothing here. The host runs the arguments through the terminal
//! form it already has, so continuing a session needs `agents.run` like
//! starting one, and reading the session's record needs
//! `agents.sessions.read`.

use super::{find_session, not_configured, readable_key, refusal, Records};
use crate::catalog::CatalogAgent;
use crate::Runtime;
use lithe_platform::{shell, Platform};
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

/// The shell a copied command line is written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Shell {
    /// `sh`, `bash`, `zsh` and other POSIX shells.
    Posix,
    /// PowerShell, the default shell of Windows terminals.
    Powershell,
}

impl Shell {
    fn platform(self) -> Platform {
        match self {
            Self::Posix => Platform::Unix,
            Self::Powershell => Platform::Windows,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Posix => "posix",
            Self::Powershell => "powershell",
        }
    }
}

/// Whether `agent` declares how to continue a session and `session_id` can
/// go on a command line. Says nothing of grants, which [`Records::resume`]
/// checks.
pub(super) fn resumable(agent: &CatalogAgent, session_id: &str) -> bool {
    lithe_plugin_agents::resume_arguments(&agent.agent, session_id).is_some()
}

impl Records {
    /// `agentSessions.resume`: the arguments, directory and command line that
    /// continue a recorded session in the agent's terminal form.
    pub fn resume(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ResumeRequest {
            agent: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            /// The agent's tool as the host resolved it, as for `agents.start`.
            tool_path: String,
            #[serde(default)]
            shell: Option<Shell>,
        }
        let request: ResumeRequest = crate::decode(payload)?;
        let agent = readable_key(runtime, &request.agent)?;
        if !agent.may_run {
            return Err(refusal(
                ErrorCode::PermissionDenied,
                "agentSessions.runNotGranted",
                "The user has not allowed this plugin to run its agents.",
            ));
        }
        let tool = Path::new(&request.tool_path);
        if !tool.is_absolute() || !tool.is_file() {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.toolNotFound",
                "The agent's tool is not an existing absolute file.",
            ));
        }
        let session = {
            let reader = self.lock_reader();
            let store = reader.as_ref().ok_or_else(not_configured)?;
            find_session(store, &request.agent, &request.session_id)?
        };
        let declared = agent
            .agent
            .terminal
            .as_ref()
            .is_some_and(|terminal| terminal.resume_arguments.is_some());
        if !declared {
            return Err(refusal(
                ErrorCode::NotSupported,
                "agentSessions.noResume",
                "The agent declares no way to continue a session in its terminal.",
            ));
        }
        let arguments = lithe_plugin_agents::resume_arguments(&agent.agent, &session.session_id)
            .ok_or_else(|| {
                refusal(
                    ErrorCode::InvalidRequest,
                    "agentSessions.unsafeResume",
                    "The session's ID cannot be put on a command line.",
                )
            })?;
        let shell = request.shell.unwrap_or(if Platform::HOST.is_windows() {
            Shell::Powershell
        } else {
            Shell::Posix
        });
        let command_line = shell::command_line(
            session.cwd.as_deref(),
            &request.tool_path,
            &arguments,
            shell.platform(),
        );
        let mut answer = json!({
            "pluginID": agent.plugin_id,
            "agentID": agent.agent.id,
            "sessionID": session.session_id,
            "executable": request.tool_path,
            "arguments": arguments,
            "shell": shell.name(),
        });
        if let Some(cwd) = &session.cwd {
            answer["cwd"] = json!(cwd);
        }
        // A directory or tool path the shell cannot carry leaves only the
        // arguments, which the terminal form passes without a shell.
        if let Some(command_line) = command_line {
            answer["commandLine"] = json!(command_line);
        }
        Ok(answer)
    }
}
