//! Git subprocesses: local and remote invocation, captured streams, the per-operation
//! invocation trace and the generic `git.command` entry points.

use super::*;
use lithe_platform::paths::slash_separated_path;
use lithe_platform::Platform;

/// Raw Git process streams kept separate for machine-readable consumers.
#[derive(Debug)]
pub(crate) struct GitProcessOutput {
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) exit_code: i32,
}

/// Whether Git proved that this query's names are repository-relative.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GitRepositoryScope {
    #[default]
    Unverified,
    RepositoryRoot,
}

/// What Git's setup records say about the repository of one invocation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GitRepositorySetup {
    pub(crate) scope: GitRepositoryScope,
    /// The top level of the working tree, if the records name it literally.
    pub(crate) worktree: Option<String>,
}

type IndexStdout<'a> = &'a mut dyn FnMut(&[u8]);

#[derive(Default)]
pub(super) struct CaptureOptions<'a> {
    pub(super) disable_optional_locks: bool,
    /// Use an explicit config source or mirror a Git command that ignores GIT_CONFIG.
    pub(super) ignore_config_file: bool,
    pub(super) environment: &'a [(String, String)],
    pub(super) visible: bool,
    pub(super) suppress_invocation: bool,
    pub(super) repository_setup: Option<&'a mut GitRepositorySetup>,
    /// An index consumer expects an empty NUL field after successful output.
    pub(super) index_stdout: Option<IndexStdout<'a>>,
}

fn into_utf8_lossy(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
    }
}

fn combine_streams(stdout: &str, stderr: &str) -> String {
    if stderr.is_empty() {
        return stdout.to_string();
    }
    if stdout.is_empty() {
        return stderr.to_string();
    }
    let mut output = String::with_capacity(stdout.len() + stderr.len());
    output.push_str(stdout);
    output.push_str(stderr);
    output
}

impl GitProcessOutput {
    pub(crate) fn into_command_response(self, arguments: &[String]) -> GitCommandResponse {
        let stdout = into_utf8_lossy(self.stdout);
        let stderr = into_utf8_lossy(self.stderr);
        let invocation = GitCommandInvocation {
            arguments: arguments.to_vec(),
            stdout: stdout.clone(),
            stderr: stderr.clone(),
            exit_code: self.exit_code,
        };
        let output = combine_streams(&stdout, &stderr);
        GitCommandResponse {
            arguments: arguments.to_vec(),
            output,
            stdout,
            stderr,
            exit_code: self.exit_code,
            invocations: vec![invocation],
            operation_error: None,
            stash_restore: None,
            push_rejection: None,
            branch_protection: None,
            push_update: None,
            tag_deletion: None,
            branch_deletion: None,
            history_rewrite: None,
            outcome_authoritative: false,
            warnings: Vec::new(),
        }
    }
}

thread_local! {
    static GIT_INVOCATION_TRACE: RefCell<Option<Vec<GitCommandInvocation>>> = const {
        RefCell::new(None)
    };
}

pub(crate) fn with_git_invocation_trace(
    operation: impl FnOnce() -> Result<GitCommandResponse, CoreError>,
) -> Result<GitCommandResponse, CoreError> {
    let previous = GIT_INVOCATION_TRACE.with(|trace| trace.replace(Some(Vec::new())));
    let result = operation();
    let invocations = GIT_INVOCATION_TRACE
        .with(|trace| trace.replace(previous))
        .unwrap_or_default();

    match result {
        Ok(mut response) => {
            response.invocations = invocations;
            synchronize_final_invocation(&mut response);
            authentication_failure::classify(&mut response);
            Ok(response)
        }
        Err(error) if !invocations.is_empty() => {
            // A composite Git operation may complete subprocesses before a
            // follow-up probe fails. Preserve those diagnostics as command data
            // instead of replacing them with an empty error result.
            let mut response = failed_git_result(error);
            response.invocations = invocations;
            synchronize_final_invocation(&mut response);
            authentication_failure::classify(&mut response);
            Ok(response)
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn synchronize_final_invocation(response: &mut GitCommandResponse) {
    // Recovery creation and post-mutation cleanup are traced subprocesses, but
    // must not replace the authoritative history mutation's success or failure.
    if response.history_rewrite.is_some() || response.outcome_authoritative {
        return;
    }
    if response.exit_code == 0 && !response.warnings.is_empty() {
        // The mutation already succeeded and a later reconciliation step only
        // produced a warning. Keep the authoritative success summary while the
        // failed follow-up remains available in `invocations` and `warnings`.
        return;
    }
    let Some(final_invocation) = response.invocations.last() else {
        return;
    };
    if response.arguments == final_invocation.arguments
        && response.stdout == final_invocation.stdout
        && response.stderr == final_invocation.stderr
        && response.exit_code == final_invocation.exit_code
    {
        return;
    }
    response.arguments = final_invocation.arguments.clone();
    response.stdout = final_invocation.stdout.clone();
    response.stderr = final_invocation.stderr.clone();
    response.output = combine_streams(&response.stdout, &response.stderr);
    response.exit_code = final_invocation.exit_code;
}

pub(crate) fn record_git_invocation(response: &GitCommandResponse) {
    let Some(invocation) = response.invocations.first().cloned() else {
        return;
    };
    GIT_INVOCATION_TRACE.with(|trace| {
        if let Some(invocations) = trace.borrow_mut().as_mut() {
            invocations.push(invocation);
        }
    });
}

/// Executes an argument-based Git command after validating the workspace root.
pub fn command(request: GitCommandRequest) -> Result<GitCommandResponse, CoreError> {
    with_git_invocation_trace(|| {
        let root = validate_root(&request.root)?;
        // Raw compatibility commands can change anything, so they claim the
        // whole repository and wait for, or hold off, every other writer.
        let _lease = operation_lease::OperationLease::acquire(
            &root,
            "command",
            &[operation_lease::Claim::Repository],
        )?;
        execute_git(&root, &request.arguments, request.input)
    })
}

/// Executes an argument-based Git command when the caller already holds the
/// required operation lease, preserving invocation tracing and response semantics.
pub(crate) fn command_under_lease(
    request: GitCommandRequest,
) -> Result<GitCommandResponse, CoreError> {
    with_git_invocation_trace(|| {
        let root = validate_root(&request.root)?;
        execute_git(&root, &request.arguments, request.input)
    })
}

pub(crate) fn readonly_command(
    request: GitCommandRequest,
) -> Result<GitCommandResponse, CoreError> {
    let root = validate_root(&request.root)?;
    execute_git_readonly(&root, &request.arguments, request.input)
}

/// Resolves the containing repository root without participating in write coordination.
pub fn discover_repository_root(
    request: GitRepositoryRootRequest,
) -> Result<Option<String>, CoreError> {
    let root = validate_root(&request.root)?;
    Ok(discover_containing_repository(Path::new(&root))?
        .map(|path| slash_separated_path(&path, Platform::HOST)))
}

/// Runs one Git invocation the user sees in the console, under the request's
/// execution policy and cancellation scope.
pub fn execute_git(
    root: &str,
    arguments: &[String],
    input: Option<String>,
) -> Result<GitCommandResponse, CoreError> {
    execute_git_with_options(root, arguments, input, false)
}

/// Runs one internal read-only Git query with optional locks disabled. It never
/// prompts, and reaches the console only when the request records its query category.
pub fn execute_git_readonly(
    root: &str,
    arguments: &[String],
    input: Option<String>,
) -> Result<GitCommandResponse, CoreError> {
    execute_git_readonly_with_environment(root, arguments, input, &[])
}

pub(crate) fn execute_git_readonly_with_environment(
    root: &str,
    arguments: &[String],
    input: Option<String>,
    environment: &[(String, String)],
) -> Result<GitCommandResponse, CoreError> {
    // Internal queries follow IDEA's silent handler policy. Keep their result for
    // the owning workflow without filling the user's console with plumbing output.
    let arguments = execution_policy::arguments(arguments);
    let response = capture_git_with_environment(root, &arguments, input, true, environment)?
        .into_command_response(&arguments);
    record_git_invocation(&response);
    Ok(response)
}

fn execute_git_with_options(
    root: &str,
    arguments: &[String],
    input: Option<String>,
    disable_optional_locks: bool,
) -> Result<GitCommandResponse, CoreError> {
    execute_git_with_environment(root, arguments, input, disable_optional_locks, &[])
}

pub(crate) fn execute_git_with_environment(
    root: &str,
    arguments: &[String],
    input: Option<String>,
    disable_optional_locks: bool,
    environment: &[(String, String)],
) -> Result<GitCommandResponse, CoreError> {
    let arguments = execution_policy::arguments(arguments);
    let mut retry_scope = None;
    for round in 0..3 {
        let attempt = capture_git_attempt(
            root,
            &arguments,
            input.clone(),
            disable_optional_locks,
            environment,
            true,
        )?;
        let response = attempt.output.into_command_response(&arguments);
        record_git_invocation(&response);
        let authentication_failed =
            authentication_failure::is_authentication_failure(&response.stderr);
        let transfer = execution_policy::command_index(&arguments).is_some_and(|index| {
            matches!(
                arguments[index].as_str(),
                "fetch" | "pull" | "push" | "clone"
            )
        });
        // A user who cancelled or let a prompt expire has already declined;
        // asking whether to retry would only repeat the question.
        if response.exit_code == 0
            || !authentication_failed
            || !transfer
            || !execution_policy::current().interactive
            || lithe_workspace::is_remote()
            || attempt.prompt_unanswered
            || round == 2
        {
            return Ok(response);
        }
        let confirmation =
            lithe_git_host::authentication::Confirmation::new().map_err(|error| {
                CoreError::new(
                    ErrorCode::ProcessFailed,
                    "Could not request Git authentication retry",
                )
                .with_details(error.to_string())
            })?;
        execution_events::emit(
            serde_json::json!({ "type": "authentication", "requestId": confirmation.request_id,
            "prompt": "Git authentication failed. Retry with credentials entered in Lithe, bypassing the credential helper for this retry?",
            "secret": false, "retry": true, "attempt": round + 2, "workingDirectory": root }),
        );
        let retry = confirmation
            .wait(|| lithe_protocol::cancellation::check().is_err())
            .map_err(|_| CoreError::new(ErrorCode::TimedOut, "Git authentication retry expired"))?;
        lithe_protocol::cancellation::check()?;
        if !retry {
            return Ok(response);
        }
        drop(retry_scope.take());
        let mut options = execution_policy::current();
        options.use_credential_helper = false;
        retry_scope = Some(execution_policy::Scope::begin(Some(options))?);
    }
    unreachable!("bounded Git attempts always return a response")
}

pub(crate) fn capture_git_with_options(
    root: &str,
    arguments: &[String],
    input: Option<String>,
    disable_optional_locks: bool,
) -> Result<GitProcessOutput, CoreError> {
    capture_git_with_environment(root, arguments, input, disable_optional_locks, &[])
}

/// Git on macOS can compose Unicode in argv. Match the original spelling
/// of names from Git metadata, including config values reused as pathspecs.
/// Leave filesystem queries and all writes in their native mode.
pub(super) fn preserve_metadata_spelling(arguments: &mut Vec<String>) {
    if arguments.iter().any(|arg| !arg.is_ascii()) {
        arguments.splice(0..0, ["-c".into(), "core.precomposeunicode=false".into()]);
    }
}

/// GIT_CONFIG selects a file for git config only. It conflicts with
/// --blob and can mask the settings used by git submodule update. Keep
/// ordinary queries unchanged on both local and remote hosts.
pub(super) fn capture_explicit_config(
    root: &str,
    arguments: &[String],
) -> Result<GitProcessOutput, CoreError> {
    capture_git_attempt_at(
        Path::new(root),
        arguments,
        None,
        CaptureOptions {
            disable_optional_locks: true,
            ignore_config_file: true,
            ..CaptureOptions::default()
        },
    )
    .map(|attempt| attempt.output)
}

/// Query a setting in the same scope as a Git command other than
/// `config`. Preserve NUL separators between multiple values.
pub(super) fn command_config_value(
    root: &str,
    query: &[&str],
) -> Result<Option<String>, CoreError> {
    let mut args = vec!["config".into(), "-z".into()];
    args.extend(query.iter().map(|arg| arg.to_string()));
    preserve_metadata_spelling(&mut args);
    let mut result = capture_explicit_config(root, &args)?;
    let failed = || CoreError::new(ErrorCode::ProcessFailed, "Could not read Git configuration");
    match result.exit_code {
        0 if result.stdout.pop() == Some(0) => String::from_utf8(result.stdout)
            .map(Some)
            .map_err(|_| failed()),
        1 => Ok(None),
        _ => Err(failed().with_details(into_utf8_lossy(result.stderr))),
    }
}

/// Distinguish an unset key from an explicit false for configuration fallbacks.
pub(super) fn command_config_bool(root: &str, key: &str) -> Result<Option<bool>, CoreError> {
    match command_config_value(root, &["--type=bool", "--get", key])?.as_deref() {
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        None => Ok(None),
        _ => Err(CoreError::new(
            ErrorCode::ParseFailed,
            "Invalid Git boolean",
        )),
    }
}

/// Captures a read-only query and Git's setup for that same invocation.
pub(crate) fn capture_git_with_repository_setup(
    directory: &Path,
    arguments: &[String],
) -> Result<(GitProcessOutput, GitRepositorySetup), CoreError> {
    let mut setup = GitRepositorySetup::default();
    let attempt = capture_git_attempt_at(
        directory,
        arguments,
        None,
        CaptureOptions {
            disable_optional_locks: true,
            environment: &[("GIT_TRACE_SETUP".into(), "1".into())],
            repository_setup: Some(&mut setup),
            ..CaptureOptions::default()
        },
    )?;
    Ok((attempt.output, setup))
}

/// Feeds raw NUL-delimited Git stdout and an empty field confirming completion.
pub(crate) fn observe_git_nul_stdout(
    root: &str,
    arguments: &[String],
    failure_message: &str,
    observe: IndexStdout<'_>,
) -> Result<(), CoreError> {
    let attempt = capture_git_attempt_at(
        Path::new(root),
        arguments,
        None,
        CaptureOptions {
            disable_optional_locks: true,
            index_stdout: Some(observe),
            ..CaptureOptions::default()
        },
    )?;
    lithe_protocol::cancellation::check()?;
    if attempt.output.exit_code != 0 {
        return Err(CoreError::new(ErrorCode::ProcessFailed, failure_message)
            .with_details(into_utf8_lossy(attempt.output.stderr)));
    }
    Ok(())
}

/// Feeds raw NUL-delimited index paths and an empty field confirming completion.
pub(crate) fn observe_git_index_paths(
    root: &str,
    arguments: &[String],
    observe: IndexStdout<'_>,
) -> Result<(), CoreError> {
    observe_git_nul_stdout(root, arguments, "Could not read the Git index", observe)
}

pub(crate) fn capture_git_with_environment(
    root: &str,
    arguments: &[String],
    input: Option<String>,
    disable_optional_locks: bool,
    environment: &[(String, String)],
) -> Result<GitProcessOutput, CoreError> {
    capture_git_process(
        root,
        arguments,
        input,
        disable_optional_locks,
        environment,
        false,
    )
}

pub(crate) fn capture_git_process(
    root: &str,
    arguments: &[String],
    input: Option<String>,
    disable_optional_locks: bool,
    environment: &[(String, String)],
    visible: bool,
) -> Result<GitProcessOutput, CoreError> {
    capture_git_attempt(
        root,
        arguments,
        input,
        disable_optional_locks,
        environment,
        visible,
    )
    .map(|attempt| attempt.output)
}

/// One Git process and what became of the credential prompts it asked.
struct GitAttempt {
    output: GitProcessOutput,
    /// A prompt ended without an answer from the user: they cancelled it, or
    /// it expired. The authentication failure that follows is their decision,
    /// so it is not offered for retry.
    prompt_unanswered: bool,
}

fn capture_git_attempt(
    root: &str,
    arguments: &[String],
    input: Option<String>,
    disable_optional_locks: bool,
    environment: &[(String, String)],
    visible: bool,
) -> Result<GitAttempt, CoreError> {
    capture_git_attempt_at(
        Path::new(root),
        arguments,
        input,
        CaptureOptions {
            disable_optional_locks,
            environment,
            visible,
            // The Settings reader and the visible Save command must use the same
            // file. Git rejects a second file selector from the login environment.
            ignore_config_file: matches!(arguments, [cmd, scope, ..]
                if cmd == "config" && matches!(scope.as_str(), "--local" | "--global")),
            ..CaptureOptions::default()
        },
    )
}

fn capture_git_attempt_at(
    directory: &Path,
    arguments: &[String],
    input: Option<String>,
    mut options: CaptureOptions<'_>,
) -> Result<GitAttempt, CoreError> {
    validate_windows_git_path(directory).map_err(git_path_error)?;
    lithe_protocol::cancellation::check()?;
    // Refuse before the trace: in safe mode no Git starts, so there is nothing to record.
    // The process builders refuse too, for paths that do not pass through here.
    execution_policy::require_project_code()?;
    let display_root = directory.to_string_lossy();
    let mut trace = command_trace::Trace::begin(&display_root, arguments, options.visible);
    let result = match remote_process::capture(
        &display_root,
        arguments,
        input.as_deref(),
        &mut options,
        &mut trace,
    ) {
        // Remote Git never asks through this host's AskPass channel.
        Some(result) => result.map(|output| GitAttempt {
            output,
            prompt_unanswered: false,
        }),
        None => capture_local_git_process(
            directory,
            &display_root,
            arguments,
            input,
            &mut options,
            &mut trace,
        ),
    };
    trace.finish(result.as_ref().err());
    result
}

fn capture_local_git_process(
    directory: &Path,
    root: &str,
    arguments: &[String],
    input: Option<String>,
    options: &mut CaptureOptions<'_>,
    trace: &mut command_trace::Trace,
) -> Result<GitAttempt, CoreError> {
    let visible = options.visible;
    let environment = options.environment;
    let mut process = git_process()?;
    let version = lithe_git_host::configuration::version(process.get_program(), || {
        lithe_protocol::cancellation::check().is_err()
    });
    lithe_protocol::cancellation::check()?;
    execution_policy::validate_version(&version.map_err(|error| {
        CoreError::new(
            ErrorCode::ProcessStartFailed,
            "Could not inspect Git executable",
        )
        .with_details(error.to_string())
    })?)?;
    if visible && execution_policy::current().interactive && !execution_events::has_sink() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Interactive Git requires an execution event receiver",
        ));
    }
    process
        .args(arguments)
        .current_dir(directory)
        .envs(environment.iter().map(|(key, value)| (key, value)));
    if options.disable_optional_locks {
        process.env("GIT_OPTIONAL_LOCKS", "0");
    }
    if options.ignore_config_file {
        process.env_remove("GIT_CONFIG");
    }
    let temporary_config = if execution_policy::command_index(arguments)
        .is_some_and(|index| arguments[index] != "config")
    {
        execution_policy::temporary_config()
    } else {
        Vec::new()
    };
    lithe_git_host::configuration::configure(&mut process, &temporary_config).map_err(|error| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "Could not apply temporary Git configuration",
        )
        .with_details(error.to_string())
    })?;
    let invocation = RefCell::new(if options.suppress_invocation {
        None
    } else {
        execution_events::Invocation::reported(visible)
    });
    let mut authentication = if visible && execution_policy::current().interactive {
        let session = lithe_git_host::authentication::Session::new().map_err(|error| {
            CoreError::new(
                ErrorCode::ProcessStartFailed,
                "Could not prepare Git authentication",
            )
            .with_details(error.to_string())
        })?;
        session.configure(&mut process).map_err(|error| {
            CoreError::new(
                ErrorCode::ProcessStartFailed,
                "Could not configure Git authentication",
            )
            .with_details(error.to_string())
        })?;
        Some(session)
    } else {
        // Non-interactive Git commands must fail fast instead of invoking an
        // inherited SSH AskPass helper or popping a GUI prompt. Preserve any
        // caller-supplied overrides in `environment`.
        let has_env = |name: &str| environment.iter().any(|(key, _)| key == name);
        if !has_env("SSH_ASKPASS_REQUIRE") {
            process.env("SSH_ASKPASS_REQUIRE", "never");
        }
        if !has_env("SSH_ASKPASS") {
            process.env_remove("SSH_ASKPASS");
        }
        if !has_env("DISPLAY") {
            process.env_remove("DISPLAY");
        }
        None
    };
    let fallback_deadline = (!lithe_protocol::cancellation::has_deadline())
        .then(|| std::time::Instant::now() + default_git_timeout(arguments));
    let mut cancellation_error = None;
    let stdout_mode = if options.index_stdout.is_some() {
        lithe_git_host::StdoutMode::Observe
    } else {
        lithe_git_host::StdoutMode::Capture
    };
    let output = lithe_git_host::run_with_stdout(
        &mut process,
        input.as_deref().map(str::as_bytes),
        stdout_mode,
        || {
            cancellation_error = lithe_protocol::cancellation::check().err();
            if cancellation_error.is_none()
                && fallback_deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline)
            {
                cancellation_error = Some(CoreError::new(
                    ErrorCode::TimedOut,
                    "Git operation timed out",
                ));
            }
            if cancellation_error.is_none() {
                if let Some(session) = &mut authentication {
                    match session.poll() {
                        Ok(challenges) => {
                            for challenge in challenges {
                                execution_events::emit(
                                    serde_json::json!({ "type": "authentication", "requestId": challenge.request_id,
                                "prompt": execution_events::redact(&challenge.prompt), "secret": challenge.secret,
                                "attempt": challenge.attempt, "workingDirectory": root }),
                                );
                            }
                        }
                        Err(error) => {
                            cancellation_error = Some(
                                CoreError::new(
                                    ErrorCode::ProcessFailed,
                                    "Git authentication transport failed",
                                )
                                .with_details(error.to_string()),
                            )
                        }
                    }
                }
            }
            cancellation_error.is_some()
        },
        || {
            if let Some(invocation) = invocation.borrow().as_ref() {
                invocation.started(root, arguments);
            }
        },
        |stream, bytes| {
            if matches!(stream, lithe_git_host::Stream::Stdout) {
                if let Some(observe) = &mut options.index_stdout {
                    observe(bytes);
                    return;
                }
            }
            if options.repository_setup.is_none()
                || matches!(stream, lithe_git_host::Stream::Stdout)
            {
                if let Some(invocation) = invocation.borrow_mut().as_mut() {
                    invocation.output(stream, bytes);
                }
            }
        },
    );
    let error = output.failure.map(|failure| match failure {
        lithe_git_host::Failure::Start(error) => {
            CoreError::new(ErrorCode::ProcessStartFailed, "Could not start Git")
                .with_details(error.to_string())
        }
        lithe_git_host::Failure::Io(error) => {
            CoreError::new(ErrorCode::ProcessFailed, "Could not read Git output")
                .with_details(error.to_string())
        }
        lithe_git_host::Failure::Cancelled => cancellation_error
            .unwrap_or_else(|| CoreError::new(ErrorCode::Cancelled, "Operation was cancelled")),
        lithe_git_host::Failure::OutputLimit => CoreError::new(
            ErrorCode::ProcessFailed,
            "Git output exceeded the capture limit",
        ),
        lithe_git_host::Failure::Cleanup => CoreError::new(
            ErrorCode::ProcessFailed,
            "Git process cleanup did not complete within its deadline",
        ),
    });
    let exit_code = output
        .status
        .as_ref()
        .and_then(std::process::ExitStatus::code);
    let mut invocation = invocation.into_inner();
    let stderr = finish_repository_setup(
        output.stderr,
        options.repository_setup.as_deref_mut(),
        invocation.as_mut(),
    );
    trace.observe(exit_code, &stderr);
    if let Some(invocation) = invocation {
        // A query that answers with a nonzero exit, such as a missing config key, keeps
        // its actual code without presenting a normal result as failure.
        let expected_exit = error.is_none()
            && execution_events::Invocation::answered(visible, arguments, exit_code);
        invocation.finished_with_expected_exit(exit_code, error.as_ref(), expected_exit);
    }
    if let Some(error) = error {
        return Err(error);
    }
    if let Some(observe) = &mut options.index_stdout {
        lithe_protocol::cancellation::check()?;
        if exit_code == Some(0) {
            // The native runner observed both pipe EOFs before reporting success.
            observe(b"\0");
        }
    }
    Ok(GitAttempt {
        output: GitProcessOutput {
            stdout: output.stdout,
            stderr,
            exit_code: exit_code.unwrap_or(1),
        },
        prompt_unanswered: authentication
            .as_ref()
            .is_some_and(lithe_git_host::authentication::Session::unanswered),
    })
}

/// Only a scope-aware query buffers stderr until Git's private setup trace can
/// be removed. Keep the remaining bytes for the console, trace and error details.
pub(super) fn finish_repository_setup(
    stderr: Vec<u8>,
    setup: Option<&mut GitRepositorySetup>,
    invocation: Option<&mut execution_events::Invocation>,
) -> Vec<u8> {
    let Some(setup) = setup else {
        return stderr;
    };
    let (observed, diagnostics) = separate_repository_setup(&stderr);
    *setup = observed;
    if let Some(invocation) = invocation {
        for line in diagnostics.split_inclusive(|&byte| byte == b'\n') {
            invocation.output(lithe_git_host::Stream::Stderr, line);
        }
    }
    diagnostics
}

fn separate_repository_setup(stderr: &[u8]) -> (GitRepositorySetup, Vec<u8>) {
    match repository_setup_block(stderr) {
        Some((setup, diagnostics)) if repository_setup_block(diagnostics).is_none() => {
            (setup, diagnostics.to_vec())
        }
        // Missing or repeated startup records do not establish which setup owns the output.
        _ => (GitRepositorySetup::default(), stderr.to_vec()),
    }
}

fn repository_setup_block(stderr: &[u8]) -> Option<(GitRepositorySetup, &[u8])> {
    // Git writes these five records at startup from consecutive lines of trace.c.
    // Once they end, Git diagnostics may contain arbitrary text, including trace-like lines.
    const FIELDS: &[&[u8]] = &[
        b"git_dir: ",
        b"git_common_dir: ",
        b"worktree: ",
        b"cwd: ",
        b"prefix: ",
    ];
    let mut records = stderr.split_inclusive(|&byte| byte == b'\n');
    let mut previous: Option<(&[u8], u32)> = None;
    let mut consumed = 0;
    let mut setup = GitRepositorySetup::default();
    for &field in FIELDS {
        let record = records.next()?;
        let (source, number, value) = setup_trace_field(record, field)?;
        if previous
            .is_some_and(|(file, line)| file != source || line.checked_add(1) != Some(number))
        {
            return None;
        }
        if field == b"prefix: " && value == b"(null)" {
            setup.scope = GitRepositoryScope::RepositoryRoot;
        }
        // Git escapes line breaks and backslashes in this record; only a path without
        // either is known to be spelled as it is.
        if field == b"worktree: " && value != b"(null)" && !value.contains(&b'\\') {
            setup.worktree = std::str::from_utf8(value).ok().map(str::to_string);
        }
        previous = Some((source, number));
        consumed += record.len();
    }
    Some((setup, &stderr[consumed..]))
}

fn valid_setup_value(field: &[u8], value: &[u8]) -> bool {
    if value.is_empty() || value.iter().any(|&byte| matches!(byte, 0 | b'\r')) {
        return false;
    }
    match field {
        b"cwd: " => absolute_setup_path(value),
        b"worktree: " => value == b"(null)" || absolute_setup_path(value),
        b"prefix: " => {
            value == b"(null)"
                || value.strip_suffix(b"/").is_some_and(|path| {
                    path.split(|&byte| byte == b'/')
                        .all(|part| !matches!(part, b"" | b"." | b".."))
                })
        }
        _ => true,
    }
}

fn absolute_setup_path(value: &[u8]) -> bool {
    value.starts_with(b"/")
        || value.starts_with(br"\\\\")
        || matches!(value, [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

fn setup_trace_field<'a>(record: &'a [u8], field: &[u8]) -> Option<(&'a [u8], u32, &'a [u8])> {
    const MARKER: &[u8] = b"setup: ";
    let line = record.strip_suffix(b"\n")?;
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let (timestamp, rest) = line.split_at_checked(16)?;
    if !timestamp
        .iter()
        .zip(b"00:00:00.000000 ")
        .all(|(byte, marker)| {
            if *marker == b'0' {
                byte.is_ascii_digit()
            } else {
                byte == marker
            }
        })
        || timestamp[..2] > b"23"[..]
        || timestamp[3..5] > b"59"[..]
        || timestamp[6..8] > b"60"[..]
    {
        return None;
    }
    let marker = rest.windows(MARKER.len()).position(|part| part == MARKER)?;
    let (position, message) = rest.split_at(marker);
    let mut parts = position
        .strip_suffix(b" ")?
        .trim_ascii_end()
        .rsplitn(2, |&byte| byte == b':');
    let number = parts.next()?;
    let source = parts.next()?;
    if source.rsplit(|&byte| matches!(byte, b'/' | b'\\')).next()? != b"trace.c"
        || source.iter().any(u8::is_ascii_control)
        || number.is_empty()
        || !number.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let number: u32 = std::str::from_utf8(number).ok()?.parse().ok()?;
    let value = message.strip_prefix(MARKER)?.strip_prefix(field)?;
    (number != 0 && valid_setup_value(field, value)).then_some((source, number, value))
}

/// The local Git process of the running request. It is the only builder of one, so it
/// refuses with `git_untrusted_workspace` when the request's workspace is untrusted.
pub(crate) fn git_process() -> Result<Command, CoreError> {
    execution_policy::require_project_code()?;
    let options = execution_policy::current();
    let executable = lithe_git_host::configuration::executable(options.executable.as_deref())
        .unwrap_or_else(|| options.executable.unwrap_or_else(|| "git".into()).into());
    // Git runs as an IDE background task; attaching a console can briefly open
    // the user's default terminal whenever status or repository data refreshes.
    let mut process = Command::new(executable);
    lithe_platform::process::hide_console_window(&mut process);
    Ok(process)
}

pub(crate) fn successful_git_result() -> GitCommandResponse {
    GitCommandResponse {
        arguments: Vec::new(),
        output: String::new(),
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
        invocations: Vec::new(),
        operation_error: None,
        stash_restore: None,
        push_rejection: None,
        branch_protection: None,
        push_update: None,
        tag_deletion: None,
        branch_deletion: None,
        history_rewrite: None,
        outcome_authoritative: false,
        warnings: Vec::new(),
    }
}

pub(crate) fn failed_git_result(error: CoreError) -> GitCommandResponse {
    GitCommandResponse {
        arguments: Vec::new(),
        output: String::new(),
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 1,
        invocations: Vec::new(),
        operation_error: Some(error),
        stash_restore: None,
        push_rejection: None,
        branch_protection: None,
        push_update: None,
        tag_deletion: None,
        branch_deletion: None,
        history_rewrite: None,
        outcome_authoritative: false,
        warnings: Vec::new(),
    }
}

/// A remote or branch supplied on the command line follows the same
/// argument conversion as the Git command that consumes it.
pub(crate) fn read_git_config_value(root: &str, key: &str) -> Result<Option<String>, CoreError> {
    read_config_query(root, &["config".into(), "--get".into(), key.to_string()])
}

/// A key built from HEAD must use its stored spelling while still honoring
/// the caller's selected configuration file.
pub(super) fn read_head_config_value(root: &str, key: &str) -> Result<Option<String>, CoreError> {
    let mut arguments = vec!["config".into(), "--get".into(), key.to_string()];
    preserve_metadata_spelling(&mut arguments);
    read_config_query(root, &arguments)
}

/// Named Fetch reads the repository configuration, independently of a
/// file selected for git config. Its remote name is a CLI argument.
pub(super) fn fetch_remote_url(root: &str, remote: &str) -> Result<Option<String>, CoreError> {
    let args = [
        "config".into(),
        "--get".into(),
        format!("remote.{remote}.url"),
    ];
    checked_config_value(capture_explicit_config(root, &args)?.into_command_response(&args))
}

fn read_config_query(root: &str, arguments: &[String]) -> Result<Option<String>, CoreError> {
    checked_config_value(
        capture_git_with_options(root, arguments, None, true)?.into_command_response(arguments),
    )
}

fn checked_config_value(configured: GitCommandResponse) -> Result<Option<String>, CoreError> {
    // A missing optional value returns 1 normally and must not appear
    // as a failed console action.
    if configured.exit_code == 1 {
        return Ok(None);
    }
    if configured.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Could not read Git configuration")
                .with_details(configured.output),
        );
    }
    let value = configured.output.trim();
    if value.is_empty() {
        return Ok(None);
    }
    validate_push_component(value)?;
    Ok(Some(value.to_string()))
}

/// Fallback timeout when a caller does not install an explicit request
/// deadline, bounding hung subprocesses while leaving long transfers room.
fn default_git_timeout(arguments: &[String]) -> std::time::Duration {
    let long_running = execution_policy::command_index(arguments).is_some_and(|index| {
        matches!(
            arguments[index].as_str(),
            "fetch" | "pull" | "push" | "clone" | "ls-remote" | "submodule" | "gc" | "fsck"
        )
    });
    if long_running {
        std::time::Duration::from_secs(10 * 60)
    } else {
        std::time::Duration::from_secs(60)
    }
}

pub(crate) fn run_git(directory: &Path, arguments: &[&str]) -> Result<GitProcessOutput, CoreError> {
    let arguments = arguments
        .iter()
        .map(|value| value.to_string())
        .collect::<Vec<_>>();
    // Status and path discovery are read-only from Lithe's point of view. Git
    // may otherwise refresh its optional index data while answering a query,
    // which emits `.git/index` events into the native watcher and can trigger
    // another status refresh. Routing through `capture_git_attempt_at` keeps
    // raw OS path bytes intact for local symlinks while sharing the host
    // cancellation, output cap, environment, and process-group guarantees.
    capture_git_attempt_at(
        directory,
        &arguments,
        None,
        CaptureOptions {
            disable_optional_locks: true,
            ..CaptureOptions::default()
        },
    )
    .map(|attempt| attempt.output)
}

/// Runs one silent internal Git invocation without `GIT_OPTIONAL_LOCKS=0` or
/// request-channel console events, so index stat maintenance can update `.git/index`
/// without surfacing in the Git console.
pub(crate) fn run_git_silent_with_locks(
    directory: &Path,
    arguments: &[&str],
) -> Result<GitProcessOutput, CoreError> {
    let arguments = arguments
        .iter()
        .map(|value| value.to_string())
        .collect::<Vec<_>>();
    capture_git_attempt_at(
        directory,
        &arguments,
        None,
        CaptureOptions {
            disable_optional_locks: false,
            suppress_invocation: true,
            ..CaptureOptions::default()
        },
    )
    .map(|attempt| attempt.output)
}

#[cfg(test)]
mod repository_setup_tests {
    use super::*;

    const APPLE_SETUP: &str = concat!(
        "21:52:46.719588 trace.c:316             setup: git_dir: .git\n",
        "21:52:46.719589 trace.c:317             setup: git_common_dir: .git\n",
        "21:52:46.719590 trace.c:318             setup: worktree: /repo\n",
        "21:52:46.719591 trace.c:319             setup: cwd: /repo\n",
        "21:52:46.719592 trace.c:320             setup: prefix: (null)\n",
    );
    const MINIMUM_BARE_SETUP: &str = concat!(
        "21:57:39.977178 trace.c:387             setup: git_dir: .\n",
        "21:57:39.977512 trace.c:388             setup: git_common_dir: .\n",
        "21:57:39.977515 trace.c:389             setup: worktree: (null)\n",
        "21:57:39.977517 trace.c:390             setup: cwd: /bare.git\n",
        "21:57:39.977520 trace.c:391             setup: prefix: (null)\n",
    );

    fn setup(scope: GitRepositoryScope, worktree: Option<&str>) -> GitRepositorySetup {
        GitRepositorySetup {
            scope,
            worktree: worktree.map(str::to_string),
        }
    }

    #[test]
    fn complete_git_setup_proves_the_repository_root() {
        let windows = APPLE_SETUP
            .replace("trace.c", "C:\\build path\\trace.c")
            .replace("/repo", "C:/code/repo")
            .replace('\n', "\r\n");
        for (trace, worktree) in [
            (APPLE_SETUP, Some("/repo")),
            (MINIMUM_BARE_SETUP, None),
            (windows.as_str(), Some("C:/code/repo")),
        ] {
            assert_eq!(
                separate_repository_setup(trace.as_bytes()),
                (
                    setup(GitRepositoryScope::RepositoryRoot, worktree),
                    Vec::new()
                ),
                "{trace:?}"
            );
        }
        // An escaped line break would name another directory.
        let escaped = APPLE_SETUP.replace("worktree: /repo", r"worktree: /line\nbreak");
        assert_eq!(
            separate_repository_setup(escaped.as_bytes()).0.worktree,
            None
        );
    }

    #[test]
    fn complete_setup_with_a_relative_prefix_is_removed_without_proving_identity() {
        let trace = APPLE_SETUP.replace("(null)", "sub/nested/");
        let warning = "warning: actual diagnostic\n";
        let stderr = format!("{trace}{warning}");
        assert_eq!(
            separate_repository_setup(stderr.as_bytes()),
            (
                setup(GitRepositoryScope::Unverified, Some("/repo")),
                warning.as_bytes().to_vec()
            )
        );
    }

    #[test]
    fn unverified_setup_leaves_stderr_unchanged() {
        let bare = APPLE_SETUP
            .split_inclusive('\n')
            .map(|line| line.split_once("setup: ").unwrap().1)
            .map(|field| format!("setup: {field}"))
            .collect::<String>();
        for stderr in [
            String::new(),
            "fatal: no setup\n".to_string(),
            bare,
            APPLE_SETUP.replace("trace.c:316", "other.c:316"),
            APPLE_SETUP.replace("trace.c:317", "different/trace.c:317"),
            APPLE_SETUP.replace("trace.c:317", "trace.c:318"),
            APPLE_SETUP.replace("trace.c:317", "trace.c:"),
            APPLE_SETUP.replace("21:52:46.719589", "21:99:46.719589"),
            APPLE_SETUP.replace("git_common_dir: .git", "git_dir: .git"),
            APPLE_SETUP.replace("cwd: /repo", "cwd: relative"),
            APPLE_SETUP.replace("prefix: (null)", "cwd: /repo"),
            APPLE_SETUP.replace("prefix: (null)", "prefix: "),
            APPLE_SETUP.replace("prefix: (null)", "prefix: /sub/"),
            APPLE_SETUP.replace("prefix: (null)", "prefix: sub/../"),
            APPLE_SETUP.replace("prefix: (null)", "prefix: (nu"),
            APPLE_SETUP.trim_end().to_owned(),
            format!("{APPLE_SETUP}{APPLE_SETUP}"),
            format!("warning: startup evidence is not at the beginning\n{APPLE_SETUP}"),
        ] {
            assert_eq!(
                separate_repository_setup(stderr.as_bytes()),
                (GitRepositorySetup::default(), stderr.as_bytes().to_vec()),
                "{stderr:?}"
            );
        }
    }

    #[test]
    fn setup_filter_keeps_every_diagnostic_byte_after_the_startup_block() {
        let diagnostics = [
            b"fatal: path 'missing\r\nsetup: prefix: (null)\n".as_slice(),
            APPLE_SETUP.as_bytes(),
            b"09:08:07.000001 trace.c:50 setup: cwd: /diagnostic\r\n",
            b"invalid \xff' is missing\nwarning: unterminated \xf5",
        ]
        .concat();
        let stderr = [APPLE_SETUP.as_bytes(), &diagnostics].concat();
        assert_eq!(
            separate_repository_setup(&stderr),
            (
                setup(GitRepositoryScope::RepositoryRoot, Some("/repo")),
                diagnostics
            )
        );
    }
}
