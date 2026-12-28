//! Child processes a provider starts for one request. Lithe's host offers a
//! backend no process service, so a provider runs its tools itself; this
//! runner makes sure that the request ending, being cancelled, or the backend
//! shutting down also ends the whole process tree it started. When the
//! backend itself is killed no Rust code runs; the host then ends what is
//! left through its own process lifecycle, which owns that boundary.
//!
//! The runner follows the Node SDK's `runProcess`: no shell, stdin closed,
//! each stream captured up to a limit, and on POSIX a process group of its
//! own so a stop reaches grandchildren too.

use crate::backend::{lock, Cancellation};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Captured bytes per stream unless [`RunOptions::max_output_bytes`] says otherwise.
const DEFAULT_MAX_OUTPUT_BYTES: usize = 1 << 20;
/// Delay between the polite and the forced stop of a cancelled tree.
const DEFAULT_KILL_GRACE: Duration = Duration::from_secs(2);
/// How long the runner still reads a stream after the process exited. A
/// grandchild that inherited the pipe can keep it open; the runner then
/// keeps what arrived and marks the output truncated instead of waiting.
const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(5);

/// How [`VcsContext::run`](crate::VcsContext::run) starts one command.
///
/// The child inherits the backend's environment, which carries the host's
/// process markers, with the changes made here applied on top.
#[derive(Clone, Debug)]
pub struct RunOptions {
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) env: Vec<(OsString, Option<OsString>)>,
    pub(crate) max_output_bytes: usize,
    pub(crate) kill_grace: Duration,
    pub(crate) report: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            cwd: None,
            env: Vec::new(),
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            kill_grace: DEFAULT_KILL_GRACE,
            report: true,
        }
    }
}

impl RunOptions {
    pub fn new() -> Self {
        Self::default()
    }

    /// The working directory; the backend's own when not set.
    pub fn cwd(mut self, directory: impl Into<PathBuf>) -> Self {
        self.cwd = Some(directory.into());
        self
    }

    /// Sets one environment variable for the child.
    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env.push((
            key.as_ref().to_os_string(),
            Some(value.as_ref().to_os_string()),
        ));
        self
    }

    /// Removes one inherited environment variable from the child.
    pub fn env_remove(mut self, key: impl AsRef<OsStr>) -> Self {
        self.env.push((key.as_ref().to_os_string(), None));
        self
    }

    /// Captured bytes per stream; the rest is read and dropped, and
    /// [`ProcessOutput::truncated`] is set. Default 1 MiB.
    pub fn max_output_bytes(mut self, limit: usize) -> Self {
        self.max_output_bytes = limit;
        self
    }

    /// Delay between the polite and the forced stop when the request is
    /// cancelled. Default 2 seconds.
    pub fn kill_grace(mut self, grace: Duration) -> Self {
        self.kill_grace = grace;
        self
    }

    /// Whether the finished command is reported as `lithe/vcs/execution`.
    /// Default `true`. Turn it off for a probe the user should not see in
    /// the project console.
    pub fn report(mut self, report: bool) -> Self {
        self.report = report;
        self
    }
}

/// What a finished command left behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessOutput {
    /// The exit code; `None` when a signal ended the process.
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// A stream reached its limit, or was still open after the process
    /// exited, so some output is missing.
    pub truncated: bool,
}

impl ProcessOutput {
    /// Whether the process exited with code 0.
    pub fn success(&self) -> bool {
        self.exit_code == Some(0)
    }

    /// `stdout` as text; invalid UTF-8 becomes U+FFFD.
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// `stderr` as text; invalid UTF-8 becomes U+FFFD.
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

/// Why a command did not finish. A non-zero exit is not an error: the
/// provider decides what it means for its tool.
#[derive(Debug)]
pub enum RunError {
    /// The request was cancelled; the process tree was stopped.
    Cancelled,
    /// The process could not start, for example because the executable is
    /// missing (`io::ErrorKind::NotFound`) or not executable.
    Start(io::Error),
}

impl fmt::Display for RunError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => formatter.write_str("The call was cancelled."),
            Self::Start(error) => write!(formatter, "The process could not start: {error}"),
        }
    }
}

impl std::error::Error for RunError {}

impl From<RunError> for crate::FunctionError {
    fn from(error: RunError) -> Self {
        match error {
            RunError::Cancelled => Self::Cancelled,
            RunError::Start(error) => Self::internal(error),
        }
    }
}

/// Runs `command` without a shell until it exits or `cancellation` fires.
pub(crate) fn run(
    command: &OsStr,
    arguments: &[OsString],
    options: &RunOptions,
    cancellation: &Cancellation,
) -> Result<ProcessOutput, RunError> {
    if cancellation.is_cancelled() {
        return Err(RunError::Cancelled);
    }
    let mut builder = Command::new(command);
    builder
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(directory) = &options.cwd {
        builder.current_dir(directory);
    }
    for (key, value) in &options.env {
        match value {
            Some(value) => builder.env(key, value),
            None => builder.env_remove(key),
        };
    }
    platform::configure(&mut builder);
    let mut child = builder.spawn().map_err(RunError::Start)?;
    let stdout = Capture::start(child.stdout.take(), options.max_output_bytes);
    let stderr = Capture::start(child.stderr.take(), options.max_output_bytes);

    let tree = Arc::new(Tree {
        pid: child.id(),
        state: Mutex::new(TreeState::Running),
    });
    let watch = {
        let tree = Arc::clone(&tree);
        let grace = options.kill_grace;
        cancellation.watch(move || tree.stop(grace))
    };
    let status = wait(&mut child, &tree);
    if let Some(watch) = watch {
        cancellation.unwatch(watch);
    }
    let (stdout, stdout_cut) = stdout.finish();
    let (stderr, stderr_cut) = stderr.finish();
    if cancellation.is_cancelled() {
        return Err(RunError::Cancelled);
    }
    let status = status.map_err(RunError::Start)?;
    Ok(ProcessOutput {
        exit_code: status.code(),
        stdout,
        stderr,
        truncated: stdout_cut || stderr_cut,
    })
}

/// Waits for the leader, then ends members it left behind in its group,
/// such as a background worker, as the Node SDK does.
fn wait(child: &mut Child, tree: &Tree) -> io::Result<ExitStatus> {
    let status = child.wait();
    let stopping = {
        let mut state = lock(&tree.state);
        let stopping = *state == TreeState::Stopping;
        *state = TreeState::Exited;
        stopping
    };
    if !stopping {
        platform::kill_group_after_exit(tree.pid);
    }
    status
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TreeState {
    Running,
    Stopping,
    Exited,
}

/// The process tree of one command. Signals are sent only while the leader
/// is not yet reaped, so its ID cannot have been reused.
struct Tree {
    pid: u32,
    state: Mutex<TreeState>,
}

impl Tree {
    /// Asks the tree to stop and forces it after `grace`. Runs on the
    /// cancelling thread, so it must not block.
    fn stop(self: Arc<Self>, grace: Duration) {
        {
            let mut state = lock(&self.state);
            if *state != TreeState::Running {
                return;
            }
            *state = TreeState::Stopping;
            platform::terminate(self.pid);
        }
        let tree = self;
        let _ = thread::Builder::new()
            .name("lithe-process-stop".into())
            .spawn(move || {
                thread::sleep(grace);
                // The group may outlive its leader: a grandchild can ignore
                // the polite stop. While any member lives its group ID cannot
                // be reused, so the forced stop is safe after the leader exited.
                platform::kill(tree.pid);
            });
    }
}

/// One output stream, read on a thread of its own so a full pipe never
/// blocks the child.
struct Capture {
    shared: Arc<(Mutex<CaptureState>, Condvar)>,
}

#[derive(Default)]
struct CaptureState {
    bytes: Vec<u8>,
    truncated: bool,
    done: bool,
}

impl Capture {
    fn start(stream: Option<impl Read + Send + 'static>, limit: usize) -> Self {
        let shared = Arc::new((Mutex::new(CaptureState::default()), Condvar::new()));
        let Some(mut stream) = stream else {
            lock(&shared.0).done = true;
            return Self { shared };
        };
        let reader = Arc::clone(&shared);
        let spawned = thread::Builder::new()
            .name("lithe-process-output".into())
            .spawn(move || {
                let mut buffer = [0_u8; 64 * 1024];
                loop {
                    let read = match stream.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(read) => read,
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    };
                    let mut state = lock(&reader.0);
                    let room = limit.saturating_sub(state.bytes.len());
                    let kept = read.min(room);
                    state.bytes.extend_from_slice(&buffer[..kept]);
                    state.truncated |= kept < read;
                }
                lock(&reader.0).done = true;
                reader.1.notify_all();
            });
        if spawned.is_err() {
            let mut state = lock(&shared.0);
            state.done = true;
            state.truncated = true;
        }
        Self { shared }
    }

    /// The captured bytes once the stream closed, or what arrived within
    /// [`DRAIN_AFTER_EXIT`], then marked truncated.
    fn finish(self) -> (Vec<u8>, bool) {
        let deadline = Instant::now() + DRAIN_AFTER_EXIT;
        let mut state = lock(&self.shared.0);
        while !state.done {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                state.truncated = true;
                break;
            }
            state = self
                .shared
                .1
                .wait_timeout(state, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        (std::mem::take(&mut state.bytes), state.truncated)
    }
}

#[cfg(unix)]
mod platform {
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    const SIGTERM: i32 = 15;
    const SIGKILL: i32 = 9;

    mod sys {
        extern "C" {
            pub(super) fn kill(pid: i32, signal: i32) -> i32;
        }
    }

    /// A process group of its own, so a stop reaches grandchildren too.
    pub(super) fn configure(command: &mut Command) {
        command.process_group(0);
    }

    fn signal_group(pid: u32, signal: i32) {
        let Ok(pid) = i32::try_from(pid) else {
            return;
        };
        // SAFETY: kill(2) takes plain integers; a negative ID names the
        // process group. ESRCH after the group exited is ignored.
        unsafe {
            sys::kill(-pid, signal);
        }
    }

    pub(super) fn terminate(pid: u32) {
        signal_group(pid, SIGTERM);
    }

    pub(super) fn kill(pid: u32) {
        signal_group(pid, SIGKILL);
    }

    pub(super) fn kill_group_after_exit(pid: u32) {
        signal_group(pid, SIGKILL);
    }
}

#[cfg(windows)]
mod platform {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    /// No console window for a child of a windowless backend.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    pub(super) fn configure(command: &mut Command) {
        command.creation_flags(CREATE_NO_WINDOW);
    }

    /// `taskkill /T` is the only stock way to end a Windows process tree.
    fn kill_tree(pid: u32) {
        let _ = Command::new("taskkill")
            .args(["/pid", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .and_then(|mut child| child.wait());
    }

    /// Windows has no polite stop for a console tree that has no window.
    pub(super) fn terminate(pid: u32) {
        kill_tree(pid);
    }

    /// Once the leader exited its ID may be reused, so nothing more is sent.
    pub(super) fn kill(_pid: u32) {}

    pub(super) fn kill_group_after_exit(_pid: u32) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn shell(script: &str) -> (OsString, Vec<OsString>) {
        ("/bin/sh".into(), vec!["-c".into(), script.into()])
    }

    #[cfg(windows)]
    fn shell(script: &str) -> (OsString, Vec<OsString>) {
        (
            "cmd.exe".into(),
            vec!["/d".into(), "/c".into(), script.into()],
        )
    }

    #[test]
    fn captures_both_streams_and_the_exit_code() {
        let (command, arguments) = shell("echo out && echo err 1>&2 && exit 3");
        let output = run(
            &command,
            &arguments,
            &RunOptions::new(),
            &Cancellation::new(),
        )
        .unwrap();
        assert_eq!(output.exit_code, Some(3));
        assert!(!output.success());
        assert_eq!(output.stdout_text().trim(), "out");
        assert_eq!(output.stderr_text().trim(), "err");
        assert!(!output.truncated);
    }

    #[test]
    fn output_beyond_the_limit_is_dropped_and_marked() {
        let (command, arguments) = shell("echo 0123456789");
        let output = run(
            &command,
            &arguments,
            &RunOptions::new().max_output_bytes(4),
            &Cancellation::new(),
        )
        .unwrap();
        assert_eq!(output.stdout, b"0123");
        assert!(output.truncated);
    }

    #[test]
    fn environment_changes_apply_on_top_of_the_inherited_one() {
        #[cfg(unix)]
        let script = "printf '%s|%s' \"$LITHE_SDK_SET\" \"${LITHE_SDK_REMOVED-unset}\"";
        #[cfg(windows)]
        let script = "echo %LITHE_SDK_SET%^|%LITHE_SDK_REMOVED%";
        let (command, arguments) = shell(script);
        let options = RunOptions::new()
            .env("LITHE_SDK_SET", "yes")
            .env("LITHE_SDK_REMOVED", "present")
            .env_remove("LITHE_SDK_REMOVED");
        let output = run(&command, &arguments, &options, &Cancellation::new()).unwrap();
        #[cfg(unix)]
        assert_eq!(output.stdout_text(), "yes|unset");
        #[cfg(windows)]
        assert_eq!(output.stdout_text().trim(), "yes|%LITHE_SDK_REMOVED%");
    }

    #[test]
    fn a_missing_executable_fails_to_start() {
        let error = run(
            OsStr::new("lithe-sdk-no-such-program"),
            &[],
            &RunOptions::new(),
            &Cancellation::new(),
        )
        .unwrap_err();
        assert!(
            matches!(&error, RunError::Start(error) if error.kind() == io::ErrorKind::NotFound),
            "{error:?}"
        );
    }

    #[test]
    fn cancelling_stops_the_tree_promptly() {
        #[cfg(unix)]
        let (command, arguments) = shell("sleep 30 & sleep 30");
        #[cfg(windows)]
        let (command, arguments) = shell("ping -n 30 127.0.0.1 >NUL");
        let cancellation = Cancellation::new();
        let cancel = cancellation.clone();
        let canceller = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            cancel.cancel();
        });
        let started = Instant::now();
        let outcome = run(
            &command,
            &arguments,
            &RunOptions::new().kill_grace(Duration::from_millis(200)),
            &cancellation,
        );
        canceller.join().unwrap();
        assert!(matches!(outcome, Err(RunError::Cancelled)), "{outcome:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn an_already_cancelled_request_starts_nothing() {
        let cancellation = Cancellation::new();
        cancellation.cancel();
        let (command, arguments) = shell("exit 0");
        assert!(matches!(
            run(&command, &arguments, &RunOptions::new(), &cancellation),
            Err(RunError::Cancelled)
        ));
    }
}
