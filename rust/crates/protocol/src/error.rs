//! Stable error categories and safe cross-boundary error serialization.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
/// Stable failure categories understood by all Core consumers.
///
/// Keep these categories independent of Rust libraries and host operating
/// systems; implementation-specific context belongs in [`CoreError::details`].
pub enum ErrorCode {
    /// The request envelope, payload, path, or operation name is invalid.
    InvalidRequest,
    /// The requested workspace or repository root does not exist.
    WorkspaceNotFound,
    /// The operation would escape an allowed root or lacks filesystem access.
    PermissionDenied,
    /// The requested behavior is valid but unavailable in this Core build.
    NotSupported,
    /// A required host-discovered executable or runtime is unavailable.
    RuntimeMissing,
    /// A required child process could not be created.
    ProcessStartFailed,
    /// A child process started but failed while serving the operation.
    ProcessFailed,
    /// A reviewed pull-request checkout would overwrite or conflict with a local ref.
    GitBranchExists,
    /// Ordinary branch deletion found commits not merged into the upstream or HEAD.
    /// Details carries the exact target to review before an explicit forced retry.
    GitBranchNotMerged,
    /// The branch no longer points at the commit reviewed for deletion.
    GitBranchChanged,
    /// The reviewed checkout or its GitHub origin no longer matches the current repository.
    GitCheckoutChanged,
    /// The target Git identity config entry changed externally after Settings loaded it.
    /// Nothing was overwritten; reload before saving again.
    GitIdentityChanged,
    /// The Git remote refused the credentials, or none were available. Only
    /// `git.write` reports it, as `operationError.code` of a failed response.
    GitAuthenticationFailed,
    /// The remote refused to update a ref a push sent, for example because it
    /// has commits the local branch lacks. Only `git.write` reports it, as
    /// `operationError.code` of a failed response, together with a structured
    /// `pushRejection` that says why.
    GitPushRejected,
    /// A branch protection rule blocked a `git.write` operation (`push`,
    /// `pushUpdate`, `publishBranch`, `deleteBranch`, or `deleteRemoteBranch`).
    /// Reported as `operationError.code` of a failed response, together with a
    /// structured `branchProtection` violation describing the matched rules.
    GitBranchProtected,
    /// A `git.write` worktree mutation (`removeWorktree`, `lockWorktree`,
    /// `unlockWorktree`) names a path that is not a registered worktree of the
    /// repository, so the caller's worktree list is out of date.
    GitWorktreeNotRegistered,
    /// A `git.write` worktree mutation names the repository's primary
    /// worktree, which Git can neither remove, lock nor unlock.
    GitWorktreePrimary,
    /// `git.write` `removeWorktree` names the worktree the request was made
    /// from; another worktree of the repository can remove it.
    GitWorktreeCurrent,
    /// `git.write` `removeWorktree` names a locked worktree; unlocking it
    /// first allows the removal.
    GitWorktreeLocked,
    /// Git refused `git.write` `removeWorktree` without `force` because the
    /// checkout has modified or untracked files, which a forced removal
    /// deletes. Reported as `operationError.code` of the failed response.
    GitWorktreeHasChanges,
    /// Another Lithe Git writer still changes the same repository state (the
    /// same branch, working tree, remote, configuration, ...) and the request's
    /// deadline or Core's wait limit ended before it finished. Nothing was
    /// changed; `details` names the running operation and the shared state.
    GitOperationConflict,
    /// A commit's `author` is not `Name <email>`: a name, a space and an email address
    /// between angle brackets, without line breaks. Git would otherwise treat the value
    /// as a pattern that picks an earlier author.
    GitCommitAuthorInvalid,
    /// The request's workspace is not trusted (`gitExecution.projectCodeAllowed: false`),
    /// so Git was not started: the repository's configuration can name programs Git
    /// runs. Trusting the workspace and repeating the request runs it.
    GitUntrustedWorkspace,
    /// Input or tool output could not be decoded into the stable contract.
    ParseFailed,
    /// `file.write` text contains characters the requested encoding cannot
    /// represent; nothing is written and no character is substituted.
    EncodingUnmappable,
    /// A `workspace.createEntry`, `renameEntry`, `copyEntry` or
    /// `resolveEntry` path does not exist below its root, or the directory
    /// that would hold its target does not. Nothing changed.
    EntryNotFound,
    /// A `workspace.createEntry`, `renameEntry` or `copyEntry` target already
    /// exists. Nothing was replaced.
    EntryExists,
    /// The project or its tags changed after a recent-project tag editor opened.
    /// The guarded update was not applied.
    RecentProjectTagsChanged,
    /// The caller cooperatively cancelled the operation.
    Cancelled,
    /// The operation exceeded its declared deadline.
    TimedOut,
    /// A long-lived connection the request names is closed or was lost; the
    /// caller can reconnect and retry.
    ConnectionClosed,
    /// `remote.startForward` names a target outside the remote host's
    /// loopback interface without `allowNonLoopbackTarget`. Nothing started;
    /// the caller asks the user to confirm that target and repeats the
    /// request with the flag.
    ForwardTargetNotConfirmed,
    /// `remote.startForward` found the connection at its forward limit
    /// (`details.maximum`); stopping a forward makes room.
    ForwardLimitReached,
    /// `remote.startHostForward` or `remote.startReverseForward` asked for a
    /// host port another program on the host already listens on. Nothing
    /// started; another port, or none to let the host choose, can.
    ForwardHostPortInUse,
    /// The remote host refused to listen on the requested host port, as
    /// Linux does for ports below 1024 to unprivileged users. Nothing started.
    ForwardHostPortDenied,
    /// The remote server the connection runs cannot listen on host ports, so
    /// only forwards that listen on this machine are available.
    ForwardHostUnsupported,
    /// `remote.startReverseForward` was refused because the remote
    /// preferences do not allow reverse forwards (`allowReverseForwarding`).
    /// Nothing started; the user can allow them in the settings.
    ReverseForwardDisabled,
    /// `remote.connect` reached a host whose server build the request names,
    /// but the local file could not be read or its SHA-256 is not the one the
    /// request gives for it. Nothing was installed on the host; the
    /// application's copy of the build is damaged or was replaced.
    RemoteServerInvalid,
    /// `remote.devcontainerUp` names a folder the user does not trust
    /// (`projectCodeAllowed: false`), so the Dev Container CLI was not
    /// started: building runs the folder's code on this machine. Trusting the
    /// folder and repeating the request builds it.
    DevcontainerUntrustedFolder,
    /// `remote.attachProcess` names a process the host session no longer
    /// runs and whose events are gone, or the connection did not resume the
    /// session that started it. Nothing was attached; its output ends here.
    RemoteProcessGone,
    /// `remote.attachProcess` names a process whose events another request
    /// already receives: the `remote.runProcess` that started it on this
    /// connection, or an earlier `remote.attachProcess`. Nothing changed.
    RemoteProcessAttached,
    /// A failure does not fit a more stable cross-platform category.
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Cross-boundary failure containing a stable category and actionable message.
pub struct CoreError {
    /// Machine-readable category used by application error handling.
    pub code: ErrorCode,
    /// User-facing summary that is safe to display.
    pub message: String,
    /// Optional diagnostic context that must not contain secrets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

impl CoreError {
    /// Creates an error without implementation-specific details.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    /// Adds safe diagnostic context while preserving the stable error category.
    pub fn with_details(mut self, details: impl Into<String>) -> Self {
        self.details = Some(details.into());
        self
    }
}

impl From<std::io::Error> for CoreError {
    fn from(error: std::io::Error) -> Self {
        let code = match error.kind() {
            std::io::ErrorKind::NotFound => ErrorCode::WorkspaceNotFound,
            std::io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
            _ => ErrorCode::Unknown,
        };
        Self::new(code, error.to_string())
    }
}
