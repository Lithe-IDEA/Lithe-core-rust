//! VCS providers: the `lithe/vcs/*` requests a plugin answers for a version
//! control system other than Git, negotiated as `litheVcs` in `initialize`.
//! The SDK negotiates the version and the capabilities the declared handlers
//! imply, routes each request, runs the tool with [`VcsContext::run`], and
//! reports every finished command as `lithe/vcs/execution` for the project
//! console. The plugin supplies the VCS semantics; Core checks every result.
//!
//! Contract: `rust/contracts/vcs-provider-v1.md` and `contract/v1/README.md`
//! ("VCS providers").

use crate::backend::{BackendHandle, Cancellation, Context};
use crate::diagnostics::Diagnostics;
use crate::error::{Cancelled, FunctionError, SdkError};
use crate::host::Host;
use crate::process::{self, ProcessOutput, RunError, RunOptions};
use crate::protocol::{
    bounded_text, methods, MAX_EXECUTION_ERROR_OUTPUT_BYTES, MAX_VCS_ID_BYTES, VCS_VERSION,
};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The provider error codes Core passes on to the host. Fail a request with
/// a [`PluginError`](crate::PluginError) carrying one of them; Core reports
/// any other code as `vcs.provider.failed`.
pub mod vcs_codes {
    /// The repository refused the credentials, or asked for some the
    /// non-interactive client could not give.
    pub const AUTHENTICATION_FAILED: &str = "vcs.authentication.failed";
    /// The operation left or met conflicts the user must resolve.
    pub const CONFLICT: &str = "vcs.conflict";
    /// The working copy is behind the repository; update first.
    pub const OUT_OF_DATE: &str = "vcs.outOfDate";
    /// The VCS client is missing or cannot run.
    pub const TOOL_UNAVAILABLE: &str = "vcs.tool.unavailable";
    /// Another client holds the working copy's lock; clean up first.
    pub const WORKING_COPY_LOCKED: &str = "vcs.workingCopy.locked";
    /// The working copy's format or layout is one the client cannot use.
    pub const WORKING_COPY_UNSUPPORTED: &str = "vcs.workingCopy.unsupported";
}

/// One request a VCS provider can answer. Declaring a handler for it
/// declares its capability to Core.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VcsOperation {
    /// `lithe/vcs/status`; required.
    Status,
    /// `lithe/vcs/baseContent`; required.
    BaseContent,
    /// `lithe/vcs/history`.
    History,
    /// `lithe/vcs/fileHistory`.
    FileHistory,
    /// `lithe/vcs/annotate`.
    Annotate,
    /// `lithe/vcs/checkin`; required.
    Checkin,
    /// `lithe/vcs/rollback`; required.
    Rollback,
    /// `lithe/vcs/update`.
    Update,
    /// `lithe/vcs/fileOperation`, capability `fileOperations`.
    FileOperation,
    /// `lithe/vcs/resolve`, capability `conflicts`.
    Resolve,
    /// `lithe/vcs/cleanup`.
    Cleanup,
}

impl VcsOperation {
    pub const ALL: [Self; 11] = [
        Self::Status,
        Self::BaseContent,
        Self::History,
        Self::FileHistory,
        Self::Annotate,
        Self::Checkin,
        Self::Rollback,
        Self::Update,
        Self::FileOperation,
        Self::Resolve,
        Self::Cleanup,
    ];

    /// The wire method Core sends.
    pub fn method(self) -> &'static str {
        match self {
            Self::Status => "lithe/vcs/status",
            Self::BaseContent => "lithe/vcs/baseContent",
            Self::History => "lithe/vcs/history",
            Self::FileHistory => "lithe/vcs/fileHistory",
            Self::Annotate => "lithe/vcs/annotate",
            Self::Checkin => "lithe/vcs/checkin",
            Self::Rollback => "lithe/vcs/rollback",
            Self::Update => "lithe/vcs/update",
            Self::FileOperation => "lithe/vcs/fileOperation",
            Self::Resolve => "lithe/vcs/resolve",
            Self::Cleanup => "lithe/vcs/cleanup",
        }
    }

    /// The capability a handler for it declares.
    pub fn capability(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::BaseContent => "baseContent",
            Self::History => "history",
            Self::FileHistory => "fileHistory",
            Self::Annotate => "annotate",
            Self::Checkin => "checkin",
            Self::Rollback => "rollback",
            Self::Update => "update",
            Self::FileOperation => "fileOperations",
            Self::Resolve => "conflicts",
            Self::Cleanup => "cleanup",
        }
    }

    /// Whether Core refuses a provider without it.
    pub fn required(self) -> bool {
        matches!(
            self,
            Self::Status | Self::BaseContent | Self::Checkin | Self::Rollback
        )
    }
}

pub(crate) type VcsHandler =
    Arc<dyn Fn(Value, &VcsContext) -> Result<Value, FunctionError> + Send + Sync>;

/// The one VCS a backend provides, declared with [`Backend::vcs`](crate::Backend::vcs).
///
/// ```no_run
/// use lithe_plugin_sdk::{Backend, VcsOperation, VcsProvider};
/// use serde_json::json;
///
/// let mut backend = Backend::new("example-vcs");
/// backend
///     .vcs(
///         VcsProvider::new("example")
///             .on(VcsOperation::Status, |_, _| Ok(json!({ "changes": [] })))
///             .on(VcsOperation::BaseContent, |_, _| Ok(json!({ "content": null, "binary": false })))
///             .on(VcsOperation::Checkin, |_, _| Ok(json!({ "revision": "1" })))
///             .on(VcsOperation::Rollback, |_, _| Ok(json!({}))),
///     )
///     .expect("a valid provider");
/// ```
pub struct VcsProvider {
    id: String,
    handlers: BTreeMap<VcsOperation, VcsHandler>,
    push: bool,
    staging: bool,
}

impl VcsProvider {
    /// A provider for the manifest's VCS `id`: lowercase letters, digits,
    /// and `-`, starting with a letter, at most 32 bytes; not `git`.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            handlers: BTreeMap::new(),
            push: false,
            staging: false,
        }
    }

    /// Answers `operation`; a later handler for the same one replaces the
    /// earlier. The handler gets the request params, including Core's
    /// `root: { path }` and `tool: { executable } | null`. Returning
    /// `Value::Null` answers `{}`; any other non-object result fails the
    /// request.
    pub fn on<F>(mut self, operation: VcsOperation, handler: F) -> Self
    where
        F: Fn(Value, &VcsContext) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        self.handlers.insert(operation, Arc::new(handler));
        self
    }

    /// Check-in is local and publishing is a separate step.
    pub fn push(mut self, enabled: bool) -> Self {
        self.push = enabled;
        self
    }

    /// Changes carry a staged/unstaged dimension.
    pub fn staging(mut self, enabled: bool) -> Self {
        self.staging = enabled;
        self
    }
}

/// A checked provider, as the session keeps it.
pub(crate) struct VcsRegistration {
    pub(crate) id: String,
    pub(crate) handlers: BTreeMap<&'static str, VcsHandler>,
    /// Sorted capability names, each at [`VCS_VERSION`].
    pub(crate) capabilities: Map<String, Value>,
}

/// Whether `id` is a VCS ID a manifest may declare.
pub fn is_vcs_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_VCS_ID_BYTES
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

pub(crate) fn register(provider: VcsProvider) -> Result<VcsRegistration, SdkError> {
    if !is_vcs_id(&provider.id) {
        return Err(SdkError::new(
            "sdk.vcs.invalidID",
            format!(
                "VCS ID {:?} must be lowercase letters, digits, and \"-\", start with a letter, and be at most {MAX_VCS_ID_BYTES} bytes.",
                provider.id
            ),
        ));
    }
    if provider.id == "git" {
        return Err(SdkError::new(
            "sdk.vcs.reserved",
            "git is provided by Lithe.",
        ));
    }
    let missing: Vec<_> = VcsOperation::ALL
        .into_iter()
        .filter(|operation| operation.required() && !provider.handlers.contains_key(operation))
        .map(VcsOperation::method)
        .map(|method| method.trim_start_matches(methods::VCS_PREFIX))
        .collect();
    if !missing.is_empty() {
        return Err(SdkError::new(
            "sdk.vcs.missingOperation",
            format!("A VCS provider must answer {}.", missing.join(", ")),
        ));
    }
    let mut capabilities = BTreeMap::new();
    let mut handlers = BTreeMap::new();
    for (operation, handler) in provider.handlers {
        capabilities.insert(operation.capability(), VCS_VERSION);
        handlers.insert(operation.method(), handler);
    }
    if provider.push {
        capabilities.insert("push", VCS_VERSION);
    }
    if provider.staging {
        capabilities.insert("staging", VCS_VERSION);
    }
    Ok(VcsRegistration {
        id: provider.id,
        handlers,
        capabilities: capabilities
            .into_iter()
            .map(|(name, version)| (name.to_string(), json!(version)))
            .collect(),
    })
}

/// The result the SDK answers for a handler's `value`: `Null` becomes `{}`,
/// an object passes, anything else is `None`. Core checks the fields.
pub(crate) fn result(value: Value) -> Option<Value> {
    match value {
        Value::Null => Some(json!({})),
        Value::Object(_) => Some(value),
        _ => None,
    }
}

/// One running `lithe/vcs/*` request.
///
/// Every request runs on a thread of its own, so a handler may block on the
/// VCS client; [`run`](Self::run) stops the client's process tree once
/// [`cancellation`](Self::cancellation) fires.
pub struct VcsContext {
    pub(crate) context: Context,
}

impl VcsContext {
    pub(crate) fn new(context: Context) -> Self {
        Self { context }
    }

    /// The wire method, such as `lithe/vcs/status`.
    pub fn method(&self) -> &str {
        self.context.function_id()
    }

    /// Fires when the host cancels the request or shuts the backend down.
    pub fn cancellation(&self) -> &Cancellation {
        self.context.cancellation()
    }

    /// `Err(Cancelled)` once the request is cancelled, for use with `?`.
    pub fn check_cancelled(&self) -> Result<(), Cancelled> {
        self.context.check_cancelled()
    }

    /// Structured diagnostics correlated with the request.
    pub fn diagnostics(&self) -> Diagnostics {
        self.context.diagnostics()
    }

    /// Omits only this request's successful terminal fact, for requests the
    /// host sends often such as `status`; failures remain visible.
    pub fn suppress_success_diagnostics(&self) {
        self.context.suppress_success_diagnostics();
    }

    /// Host services for this request, bound to its cancellation. They need
    /// a host that also negotiated plugin functions with this process.
    pub fn host(&self) -> &Host {
        self.context.host()
    }

    pub fn backend(&self) -> BackendHandle {
        self.context.backend()
    }

    /// Runs `command` without a shell, bound to this request: cancelling the
    /// request stops the command's whole process tree. Unless
    /// `options.report(false)`, the finished command is reported to the
    /// project console with its arguments as given, so arguments must never
    /// carry a credential. A command that could not start is reported with
    /// no exit code and the start error as its error output; a cancelled
    /// one is not reported.
    pub fn run<I, S>(
        &self,
        command: impl AsRef<OsStr>,
        arguments: I,
        options: RunOptions,
    ) -> Result<ProcessOutput, RunError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let command = command.as_ref();
        let arguments: Vec<OsString> = arguments
            .into_iter()
            .map(|argument| argument.as_ref().to_os_string())
            .collect();
        let started = Instant::now();
        let outcome = process::run(command, &arguments, &options, self.cancellation());
        if options.report {
            let shown = || {
                std::iter::once(command)
                    .chain(arguments.iter().map(OsString::as_os_str))
                    .map(|part| part.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
            };
            match &outcome {
                Ok(output) => self.report_execution(
                    &shown(),
                    output.exit_code,
                    started.elapsed(),
                    &output.stderr_text(),
                ),
                Err(RunError::Start(error)) => {
                    self.report_execution(&shown(), None, started.elapsed(), &error.to_string())
                }
                Err(RunError::Cancelled) => {}
            }
        }
        outcome
    }

    /// Reports one finished command as `lithe/vcs/execution`, for a command
    /// the provider ran itself. `stderr` is cut to 16 KiB. Dropped once the
    /// request ended or was cancelled.
    pub fn report_execution(
        &self,
        command: &[String],
        exit_code: Option<i32>,
        duration: Duration,
        stderr: &str,
    ) {
        if command.is_empty()
            || !self.context.reporting.load(Ordering::SeqCst)
            || self.cancellation().is_cancelled()
        {
            return;
        }
        let duration = duration
            .as_millis()
            .min(u128::from(crate::diagnostics::MAX_INTEGER)) as u64;
        self.context.shared.write(&json!({
            "jsonrpc": "2.0",
            "method": methods::VCS_EXECUTION,
            "params": {
                "command": command,
                "exitCode": exit_code,
                "durationMilliseconds": duration,
                "stderr": bounded_text(stderr, MAX_EXECUTION_ERROR_OUTPUT_BYTES),
            },
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(id: &str) -> VcsProvider {
        let ok = |_: Value, _: &VcsContext| Ok(json!({}));
        VcsProvider::new(id)
            .on(VcsOperation::Status, ok)
            .on(VcsOperation::BaseContent, ok)
            .on(VcsOperation::Checkin, ok)
            .on(VcsOperation::Rollback, ok)
    }

    #[test]
    fn ids_follow_the_manifest_grammar() {
        assert!(is_vcs_id("svn"));
        assert!(is_vcs_id("p4-2"));
        assert!(!is_vcs_id(""));
        assert!(!is_vcs_id("2svn"));
        assert!(!is_vcs_id("Svn"));
        assert!(!is_vcs_id("s_v_n"));
        assert!(is_vcs_id(&"a".repeat(32)));
        assert!(!is_vcs_id(&"a".repeat(33)));
    }

    #[test]
    fn registration_checks_the_id_and_required_operations() {
        assert_eq!(
            register(VcsProvider::new("Bad")).err().unwrap().code(),
            "sdk.vcs.invalidID"
        );
        assert_eq!(
            register(complete("git")).err().unwrap().code(),
            "sdk.vcs.reserved"
        );
        let error =
            register(VcsProvider::new("svn").on(VcsOperation::Status, |_, _| Ok(Value::Null)))
                .err()
                .unwrap();
        assert_eq!(error.code(), "sdk.vcs.missingOperation");
        assert!(error.message().contains("baseContent, checkin, rollback"));
    }

    #[test]
    fn capabilities_are_sorted_and_named_by_capability() {
        let registration = register(
            complete("svn")
                .on(VcsOperation::Resolve, |_, _| Ok(Value::Null))
                .on(VcsOperation::FileOperation, |_, _| Ok(Value::Null))
                .staging(true),
        )
        .unwrap();
        let names: Vec<_> = registration.capabilities.keys().cloned().collect();
        assert_eq!(
            names,
            [
                "baseContent",
                "checkin",
                "conflicts",
                "fileOperations",
                "rollback",
                "staging",
                "status"
            ]
        );
        assert!(registration.handlers.contains_key("lithe/vcs/resolve"));
    }

    #[test]
    fn results_must_be_objects() {
        assert_eq!(result(Value::Null), Some(json!({})));
        assert_eq!(result(json!({"a": 1})), Some(json!({"a": 1})));
        assert_eq!(result(json!([1])), None);
        assert_eq!(result(json!("x")), None);
    }
}
