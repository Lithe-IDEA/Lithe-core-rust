//! Executes the existing Git engine's invocations on its request-scoped host.

use super::{
    command_trace, execution_events, execution_policy, finish_repository_setup, CaptureOptions,
    GitProcessOutput,
};
use lithe_protocol::{CoreError, ErrorCode};
use lithe_remote::protocol::methods::{self, EnvironmentSource, OutputStream, SpawnParams};
use lithe_workspace::{self as workspace, host as workspace_host};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

const MAX_CAPTURE_BYTES: usize = 32 * 1024 * 1024;

/// Returns `None` only for a local workspace; remote failures never run local Git.
pub(super) fn capture(
    root: &str,
    arguments: &[String],
    input: Option<&str>,
    options: &mut CaptureOptions<'_>,
    trace: &mut command_trace::Trace,
) -> Option<Result<GitProcessOutput, CoreError>> {
    workspace::current().map(|host| {
        let visible = options.visible;
        let session = &host.connection.session;
        let (mut params, executable) =
            parameters(&host, root, arguments, input.is_some(), options)?;
        if options.index_stdout.is_some() {
            // A successful host exit can follow a bounded pipe drain. Require
            // an empty field on Git's stdout so a truncated list cannot prove
            // uniqueness. Pass every Git argument separately from the script.
            params.argv.splice(
                ..0,
                [
                    "/bin/sh".into(),
                    "-c".into(),
                    r#""$@" && printf '\000'"#.into(),
                    "lithe-index-query".into(),
                ],
            );
        }
        let mut invocation = if options.suppress_invocation {
            None
        } else {
            execution_events::Invocation::reported(visible)
        };
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let result = workspace_host::process_observing(
            session,
            params,
            input.map(str::as_bytes),
            &mut |event| {
                match event.event.as_str() {
                    "process.started" => {
                        if let Some(invocation) = &invocation {
                            invocation.started_on_host(root, arguments, Some(executable.clone()));
                        }
                    }
                    methods::EVENT_PROCESS_OUTPUT => {
                        let event: methods::ProcessOutputEvent =
                            event.decode().map_err(|error| {
                                CoreError::new(ErrorCode::ParseFailed, "Invalid remote Git output")
                                    .with_details(error.to_string())
                            })?;
                        let bytes = methods::decode_bytes(&event.data).map_err(|error| {
                            CoreError::new(
                                ErrorCode::ParseFailed,
                                "Invalid remote Git output bytes",
                            )
                            .with_details(error.to_string())
                        })?;
                        let (stream, target) = match event.stream {
                            OutputStream::Stdout => {
                                if let Some(observe) = &mut options.index_stdout {
                                    observe(&bytes);
                                    return Ok(());
                                }
                                (lithe_git_host::Stream::Stdout, &mut stdout)
                            }
                            OutputStream::Stderr => (lithe_git_host::Stream::Stderr, &mut stderr),
                        };
                        if target.len() + bytes.len() > MAX_CAPTURE_BYTES {
                            return Err(CoreError::new(
                                ErrorCode::ProcessFailed,
                                "Git output exceeded the capture limit",
                            ));
                        }
                        target.extend_from_slice(&bytes);
                        if options.repository_scope.is_none()
                            || matches!(stream, lithe_git_host::Stream::Stdout)
                        {
                            if let Some(invocation) = &mut invocation {
                                invocation.output(stream, &bytes);
                            }
                        }
                    }
                    _ => {}
                }
                Ok(())
            },
        );
        let exit = result
            .as_ref()
            .ok()
            .and_then(|value| value["exitCode"].as_i64())
            .and_then(|code| i32::try_from(code).ok());
        let stderr = finish_repository_setup(
            stderr,
            options.repository_scope.as_deref_mut(),
            invocation.as_mut(),
        );
        trace.observe(exit, &stderr);
        if let Some(invocation) = invocation {
            let expected =
                result.is_ok() && execution_events::Invocation::answered(visible, arguments, exit);
            invocation.finished_with_expected_exit(exit, result.as_ref().err(), expected);
        }
        result?;
        Ok(GitProcessOutput {
            stdout,
            stderr,
            exit_code: exit.unwrap_or(1),
        })
    })
}

/// The version and history readers need neither stdin nor environment overrides.
pub(super) fn read_only_parameters(
    host: &workspace::Host,
    root: &str,
    arguments: &[String],
) -> Result<SpawnParams, CoreError> {
    parameters(
        host,
        root,
        arguments,
        false,
        &CaptureOptions {
            disable_optional_locks: true,
            ..CaptureOptions::default()
        },
    )
    .map(|(params, _)| params)
}

/// Builds host-native argv and environment without exporting client executable paths.
/// Every remote Git process starts from these parameters, so they are refused with
/// `git_untrusted_workspace` when the request's workspace is untrusted.
fn parameters(
    host: &workspace::Host,
    root: &str,
    arguments: &[String],
    pipe_stdin: bool,
    options: &CaptureOptions<'_>,
) -> Result<(SpawnParams, String), CoreError> {
    execution_policy::require_project_code()?;
    let result = workspace_host::request_cancellable(
        &host.connection.session,
        methods::ENVIRONMENT_RESOLVE,
        serde_json::json!({}),
        Duration::from_secs(60),
    );
    lithe_protocol::cancellation::check()?;
    let resolved: methods::EnvironmentResolveResult =
        serde_json::from_value(result.map_err(|error| {
            CoreError::new(
                ErrorCode::ProcessStartFailed,
                "Could not resolve the remote login environment",
            )
            .with_details(error.to_string())
        })?)
        .map_err(|error| {
            CoreError::new(ErrorCode::ParseFailed, "Invalid remote login environment")
                .with_details(error.to_string())
        })?;
    let mut env = BTreeMap::new();
    if options.disable_optional_locks {
        env.insert("GIT_OPTIONAL_LOCKS".into(), "0".into());
    }
    for (key, value) in options.environment {
        // These paths are generated by the Git engine in workspace URL identity.
        let value = if matches!(
            key.as_str(),
            "GIT_DIR"
                | "GIT_COMMON_DIR"
                | "GIT_WORK_TREE"
                | "GIT_INDEX_FILE"
                | "LITHE_REBASE_DIR"
                | "LITHE_REBASE_TODO"
                | "LITHE_REBASE_MESSAGES"
        ) {
            host.remote_path(Path::new(value))
                .to_string_lossy()
                .into_owned()
        } else {
            value.clone()
        };
        env.insert(key.clone(), value);
    }
    if execution_policy::command_index(arguments).is_some_and(|index| arguments[index] != "config")
    {
        let inherited = resolved
            .environment
            .get("GIT_CONFIG_COUNT")
            .map(String::as_str)
            .unwrap_or("0")
            .parse::<usize>()
            .ok()
            .filter(|count| *count <= 4096)
            .ok_or_else(|| {
                CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Invalid remote Git configuration count",
                )
            })?;
        let values = execution_policy::temporary_config();
        for (offset, (key, value)) in values.iter().enumerate() {
            env.insert(
                format!("GIT_CONFIG_KEY_{}", inherited + offset),
                key.clone(),
            );
            env.insert(
                format!("GIT_CONFIG_VALUE_{}", inherited + offset),
                value.clone(),
            );
        }
        env.insert(
            "GIT_CONFIG_COUNT".into(),
            (inherited + values.len()).to_string(),
        );
    }
    env.insert("GIT_PAGER".into(), "cat".into());
    env.insert("LC_ALL".into(), "C".into());
    env.insert("GIT_TERMINAL_PROMPT".into(), "0".into());
    env.insert("SSH_ASKPASS_REQUIRE".into(), "never".into());
    // The remote credential helper/SSH agent owns authentication until the
    // host AskPass relay is installed; never export the local helper path.
    let executable = remote_git_executable(host, &resolved)?;
    let mut argv = vec![executable.clone()];
    argv.extend_from_slice(arguments);
    configure_login(&mut argv, &resolved.environment, options.ignore_config_file);
    let params = SpawnParams {
        process_id: 0,
        argv,
        command_candidates: Vec::new(),
        cwd: Some(
            host.remote_path(Path::new(root))
                .to_string_lossy()
                .into_owned(),
        ),
        scoped_cwd: None,
        environment: EnvironmentSource::Login,
        env,
        path_prepend: Vec::new(),
        pipe_stdin,
        label: None,
    };
    Ok((params, executable))
}

/// Login overrides can set variables but cannot remove them. Unset
/// GIT_CONFIG only in the explicit query's child. No Git argument,
/// path or login value becomes part of the shell program.
fn configure_login(
    argv: &mut Vec<String>,
    login: &BTreeMap<String, String>,
    ignore_config_file: bool,
) {
    if ignore_config_file && login.contains_key("GIT_CONFIG") {
        argv.splice(
            ..0,
            [
                "/bin/sh".into(),
                "-c".into(),
                r#"unset GIT_CONFIG && exec "$@""#.into(),
                "lithe-config-query".into(),
            ],
        );
    }
}

fn remote_git_executable(
    host: &workspace::Host,
    environment: &methods::EnvironmentResolveResult,
) -> Result<String, CoreError> {
    if let Some((executable, _)) = host
        .connection
        .git_tool
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
    {
        return Ok(executable.clone());
    }
    let path = environment
        .environment
        .get("PATH")
        .map(String::as_str)
        .unwrap_or("");
    for directory in path
        .split(':')
        .filter(|directory| directory.starts_with('/'))
    {
        let candidate = format!("{}/git", directory.trim_end_matches('/'));
        let result = workspace_host::request_cancellable(
            &host.connection.session,
            methods::FS_STAT,
            serde_json::json!({"path": candidate}),
            Duration::from_secs(30),
        );
        lithe_protocol::cancellation::check()?;
        let metadata = match result {
            Ok(value) => {
                serde_json::from_value::<methods::FileMetadata>(value).map_err(|error| {
                    CoreError::new(ErrorCode::ParseFailed, "Invalid remote Git metadata")
                        .with_details(error.to_string())
                })?
            }
            Err(lithe_remote::client::session::ClientError::Remote(error))
                if error.code == lithe_remote::protocol::ErrorCode::NotFound =>
            {
                continue
            }
            Err(error) => {
                return Err(CoreError::new(
                    ErrorCode::ProcessStartFailed,
                    "Could not resolve remote Git",
                )
                .with_details(error.to_string()))
            }
        };
        let regular = metadata.kind == methods::FileKind::File
            || metadata.symlink_target_kind == Some(methods::FileKind::File);
        if regular && (metadata.kind == methods::FileKind::Symlink || metadata.mode & 0o111 != 0) {
            let mut version = Vec::new();
            let result = workspace_host::process_observing(
                &host.connection.session,
                SpawnParams {
                    process_id: 0,
                    argv: vec![candidate.clone(), "--version".into()],
                    command_candidates: Vec::new(),
                    cwd: None,
                    scoped_cwd: None,
                    environment: EnvironmentSource::Login,
                    env: BTreeMap::new(),
                    path_prepend: Vec::new(),
                    pipe_stdin: false,
                    label: None,
                },
                None,
                &mut |event| {
                    if event.event == methods::EVENT_PROCESS_OUTPUT {
                        let output: methods::ProcessOutputEvent =
                            event.decode().map_err(|error| {
                                CoreError::new(ErrorCode::ParseFailed, "Invalid remote Git version")
                                    .with_details(error.to_string())
                            })?;
                        let bytes = methods::decode_bytes(&output.data).map_err(|error| {
                            CoreError::new(
                                ErrorCode::ParseFailed,
                                "Invalid remote Git version bytes",
                            )
                            .with_details(error.to_string())
                        })?;
                        if version.len() + bytes.len() > 4096 {
                            return Err(CoreError::new(
                                ErrorCode::ProcessFailed,
                                "Remote Git version output exceeded its limit",
                            ));
                        }
                        if output.stream == OutputStream::Stdout {
                            version.extend(bytes);
                        }
                    }
                    Ok(())
                },
            )?;
            if result["exitCode"] != 0 {
                return Err(CoreError::new(
                    ErrorCode::ProcessStartFailed,
                    "Could not inspect remote Git version",
                ));
            }
            let version = String::from_utf8_lossy(&version).trim().to_owned();
            execution_policy::validate_version(&version)?;
            *host
                .connection
                .git_tool
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = Some((candidate.clone(), version));
            return Ok(candidate);
        }
    }
    Err(CoreError::new(
        ErrorCode::ProcessStartFailed,
        "Git is not available on the remote login PATH",
    ))
}

/// Execute the exact POSIX argv used by the SSH host, without changing
/// this test process's environment or relying on an external SSH service.
#[cfg(all(test, unix))]
#[test]
fn remote_login_config_is_scoped_to_each_git_query() {
    use std::time::Instant;
    let context = crate::TemporaryGitCommitContext::prepare_snapshot(None).unwrap();
    let root = &context.directory;
    let init = crate::run_git(root, &["init", "--template=", "-q"]).unwrap();
    assert_eq!(init.exit_code, 0);
    let config = root.join(".git/config");
    let alternate = root.join("selected config");
    let section = r#"[remote "example$(false)"]"#;
    std::fs::write(&config, format!("{section}\nurl = repository\n")).unwrap();
    std::fs::write(&alternate, format!("{section}\nurl = selected\n")).unwrap();
    let query = |file: &Path, explicit: bool, args: &[&str], code, value| {
        let login = BTreeMap::from([("GIT_CONFIG".to_owned(), file.display().to_string())]);
        let mut argv = vec!["git".to_owned(), "config".to_owned()];
        argv.extend(args.iter().map(|arg| arg.to_string()));
        configure_login(&mut argv, &login, explicit);
        let mut command = std::process::Command::new(&argv[0]);
        command.args(&argv[1..]).envs(login).current_dir(root);
        let deadline = Instant::now() + Duration::from_secs(30);
        let result = lithe_git_host::run(
            &mut command,
            None,
            || Instant::now() >= deadline,
            || {},
            |_, _| {},
        );
        assert_eq!(
            result.status.and_then(|status| status.code()),
            Some(code),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(String::from_utf8(result.stdout).unwrap().trim_end(), value);
    };
    let key = "remote.example$(false).url";
    query(&config, true, &["--get", key], 0, "repository");
    query(&alternate, true, &["--get", key], 0, "repository");
    query(
        &alternate,
        true,
        &["--local", "--get", key],
        0,
        "repository",
    );
    query(&alternate, true, &["--get", "remote.missing.url"], 1, "");
    query(&alternate, false, &["--get", key], 0, "selected");
}
