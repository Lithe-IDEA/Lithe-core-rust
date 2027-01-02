//! Native Git process ownership, incremental pipe reads, and bounded cleanup.
//!
//! This adapter does not construct Git arguments or interpret Git output.
//! The compatibility Core caller supplies policy and cancellation; every host
//! shares this native adapter while the existing Git command ABI is retained.
//! [`ProcessTree`] exposes the same process-tree ownership to long-lived
//! processes whose output a host streams itself.

pub mod failure_log;

pub mod authentication;
pub mod configuration;
#[cfg(windows)]
mod job_members;
mod output;
pub use output::OutputShutdown;
pub mod private_directory;

use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(10);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
const PIPE_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_CAPTURE_BYTES: usize = 32 * 1024 * 1024;
const TERMINATION_GRACE: Duration = Duration::from_millis(500);
static INPUT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Identifies an independently decoded process output stream.
#[derive(Clone, Copy)]
pub enum Stream {
    /// The child's standard output.
    Stdout,
    /// The child's standard error.
    Stderr,
}

/// Controls stdout retention while the callback observes both streams.
#[derive(Clone, Copy)]
pub enum StdoutMode {
    /// Retain the output under the usual capture limit.
    Capture,
    /// Deliver stdout only to the callback. Stderr is still captured.
    Observe,
}

/// Controls child environment inheritance and stdout buffering for [`run_with_options`].
#[derive(Clone, Copy)]
pub struct RunOptions {
    /// Whether stdout is retained in [`Outcome::stdout`] or delivered only to the callback.
    pub stdout_mode: StdoutMode,
    /// Whether the child inherits the host's environment before `Command` overrides apply.
    pub inherit_environment: bool,
}

/// Raw captured output remains intact for Core parsers; capture overflow is an error.
pub struct Outcome {
    /// Captured stdout, or empty when stdout was only observed.
    pub stdout: Vec<u8>,
    /// Every byte the child wrote to standard error, up to the capture limit.
    pub stderr: Vec<u8>,
    /// The exit status, or `None` when the child was not observed to exit.
    pub status: Option<ExitStatus>,
    /// Why the run did not complete normally, if it did not.
    pub failure: Option<Failure>,
}

/// Native failures are translated to stable application errors by the caller.
#[derive(Debug)]
pub enum Failure {
    /// Preparing the input file or spawning the child failed.
    Start(io::Error),
    /// Reading the output pipes or polling the child failed.
    Io(io::Error),
    /// The caller cancelled the run; the child was terminated.
    Cancelled,
    /// The child wrote more than the capture limit to one stream.
    OutputLimit,
    /// The child or a helper holding its pipes could not be terminated in time.
    Cleanup,
}

/// Runs off the UI thread. Callbacks execute serially on the calling thread.
/// Input is backed by an owned file so a child that stops reading stdin cannot
/// prevent cancellation or block draining stdout/stderr.
pub fn run(
    command: &mut Command,
    input: Option<&[u8]>,
    cancelled: impl FnMut() -> bool,
    started: impl FnMut(),
    output: impl FnMut(Stream, &[u8]),
) -> Outcome {
    run_with_stdout(
        command,
        input,
        StdoutMode::Capture,
        cancelled,
        started,
        output,
    )
}

/// Runs an owned child with the same cancellation and cleanup as [`run`].
/// The caller may consume stdout incrementally without retaining it here.
pub fn run_with_stdout(
    command: &mut Command,
    input: Option<&[u8]>,
    stdout_mode: StdoutMode,
    cancelled: impl FnMut() -> bool,
    started: impl FnMut(),
    output: impl FnMut(Stream, &[u8]),
) -> Outcome {
    run_with_options(
        command,
        input,
        RunOptions {
            stdout_mode,
            inherit_environment: true,
        },
        cancelled,
        started,
        output,
    )
}

/// Runs an owned child with explicit [`RunOptions`].
///
/// Use `inherit_environment: false` when the caller cleared the `Command`'s
/// environment (for example via `Command::env_clear`) so Windows' direct
/// `CreateProcessW` path preserves that isolation.
pub fn run_with_options(
    command: &mut Command,
    input: Option<&[u8]>,
    options: RunOptions,
    mut cancelled: impl FnMut() -> bool,
    mut started: impl FnMut(),
    mut output: impl FnMut(Stream, &[u8]),
) -> Outcome {
    let mut result = Outcome {
        stdout: Vec::new(),
        stderr: Vec::new(),
        status: None,
        failure: None,
    };
    let prepared = (|| -> io::Result<_> {
        let input_file = input.map(InputFile::new).transpose()?;
        let spawned = platform::spawn(
            command,
            input_file.as_ref().map(|file| &file.file),
            options.inherit_environment,
        )?;
        Ok((spawned, input_file))
    })();
    let (mut spawned, _input_file) = match prepared {
        Ok(value) => value,
        Err(error) => {
            result.failure = Some(Failure::Start(error));
            return result;
        }
    };
    started();
    let mut exited_at = None;
    // Cleared once the tree query fails; the drain deadline then decides alone.
    let mut check_tree = true;
    let capture_stdout = matches!(options.stdout_mode, StdoutMode::Capture);
    loop {
        if cancelled() {
            result.failure = Some(Failure::Cancelled);
            break;
        }
        let reads = spawned.pump_pipes(
            capture_stdout.then_some(&mut result.stdout),
            &mut result.stderr,
            &mut output,
        );
        let made_progress = match reads {
            Ok(made_progress) => made_progress,
            Err(error) => {
                result.failure = Some(error);
                break;
            }
        };
        if result.status.is_none() {
            match spawned.child.try_wait() {
                Ok(Some(status)) => {
                    result.status = Some(status);
                    exited_at = Some(Instant::now());
                }
                Ok(None) => (),
                Err(error) => {
                    result.failure = Some(Failure::Io(error));
                    break;
                }
            }
        }
        if result.status.is_some() && spawned.pipes_eof() {
            break;
        }
        // A pipe without EOF after the child exited is held by a writer that may still write,
        // or, on Windows, by an unrelated process that inherited it (platform::Spawned::tree_ended).
        // Once the owned tree is gone nothing can write any more: drain what the pipes hold and
        // finish, instead of failing a complete answer at the drain deadline (#3067). One poll
        // interval first lets an ordinary exit reach EOF without the extra query.
        let settled = exited_at.filter(|time| time.elapsed() >= POLL_INTERVAL);
        if let (Some(time), false, true) = (settled, made_progress, check_tree) {
            match spawned.tree_ended() {
                Ok(false) => {}
                Ok(true) => {
                    // Bounded by what the pipes already hold: nothing writes any more.
                    let drained = loop {
                        match spawned.pump_pipes(
                            capture_stdout.then_some(&mut result.stdout),
                            &mut result.stderr,
                            &mut output,
                        ) {
                            Ok(true) => {}
                            Ok(false) => break Ok(()),
                            Err(error) => break Err(error),
                        }
                    };
                    if let Err(error) = drained {
                        result.failure = Some(error);
                        break;
                    }
                    if let Some(streams) = spawned.release_held_pipes() {
                        crate::failure_log::emit(
                            "vcs.host.held_pipe_skipped",
                            &[
                                ("streams", serde_json::json!(streams)),
                                (
                                    "wait_ms",
                                    serde_json::json!(time.elapsed().as_millis() as u64),
                                ),
                            ],
                        );
                    }
                    break;
                }
                Err(error) => {
                    check_tree = false;
                    crate::failure_log::io::<()>(
                        "vcs.host.cleanup_failed",
                        "tree_query",
                        Err(error),
                    );
                }
            }
        }
        if let Some(time) = exited_at {
            if time.elapsed() >= PIPE_DRAIN_TIMEOUT {
                result.failure = Some(Failure::Cleanup);
                break;
            }
        }
        if !made_progress && spawned.needs_wait() {
            let drain_remaining =
                exited_at.map(|time| PIPE_DRAIN_TIMEOUT.saturating_sub(time.elapsed()));
            if let Err(error) = spawned.wait_for_events(result.status.is_none(), drain_remaining) {
                result.failure = Some(Failure::Io(error));
                break;
            }
        }
    }
    // Cancel any in-flight overlapped reads before tearing down the process tree.
    spawned.finish_pipes();
    // This also cleans up helpers that inherited pipes after their parent exited.
    if !spawned.child.cleanup() {
        result.failure = Some(Failure::Cleanup);
    }
    if result.status.is_none() {
        result.status = spawned.child.try_wait().ok().flatten();
    }
    result
}

fn append_captured(
    stream: Stream,
    bytes: &[u8],
    captured: Option<&mut Vec<u8>>,
    output: &mut impl FnMut(Stream, &[u8]),
) -> Result<(), Failure> {
    output(stream, bytes);
    if let Some(captured) = captured {
        if captured.len() + bytes.len() > MAX_CAPTURE_BYTES {
            return Err(Failure::OutputLimit);
        }
        captured.extend_from_slice(bytes);
    }
    Ok(())
}

/// A prepared child the host could not take ownership of is still suspended
/// on Windows; it is killed and reaped instead of being left behind.
fn discard_unowned_child(child: &mut Child) -> io::Result<()> {
    crate::failure_log::kill("vcs.host.cleanup_failed", "process_kill", child.kill());
    let deadline = Instant::now() + CLEANUP_TIMEOUT;
    while Instant::now() < deadline {
        if child.try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
    Ok(())
}

/// A child process together with every descendant it starts.
///
/// Long-lived processes whose output a host streams itself, such as Run
/// sessions, debug adapters and language servers, use this instead of [`run`].
///
/// On Windows the suspended child joins a Job Object with
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` before its first instruction runs, so
/// no descendant can start outside the tree, and ending the tree does not
/// depend on walking parent process IDs that break when an intermediate
/// process exits. The kernel also ends the tree when this value is dropped,
/// including when the host process itself crashes or is killed. A descendant
/// that explicitly asks to leave (`CREATE_BREAKAWAY_FROM_JOB`) is allowed to,
/// matching a Unix process that starts its own session.
///
/// On Unix the child leads a new session. The tree is that whole session, so
/// a descendant that was given a process group of its own, as job control and
/// the plugin SDKs do to stop one program alone, still belongs to it. Only
/// [`ProcessTree::kill`] and [`ProcessTree::terminate`] end it; crash cleanup
/// belongs to the host.
pub struct ProcessTree {
    group: platform::Group,
}

impl ProcessTree {
    /// Configures `command` so [`ProcessTree::adopt`] can claim the child
    /// before it runs. Call it after any other creation flags are set: on
    /// Windows it replaces them with `CREATE_NO_WINDOW | CREATE_SUSPENDED`.
    pub fn prepare(command: &mut Command) {
        platform::prepare(command);
    }

    /// Takes ownership of the tree of a child spawned from a prepared command
    /// and lets the child start. On failure the child is killed and reaped, so
    /// a suspended process is never left behind.
    pub fn adopt(child: &mut Child) -> io::Result<Self> {
        match platform::Group::adopt(child, true) {
            Ok(group) => Ok(Self { group }),
            Err(error) => {
                discard_unowned_child(child)?;
                Err(error)
            }
        }
    }

    /// Asks every process of the tree to end now, without waiting.
    pub fn kill(&self) -> io::Result<()> {
        self.group.kill()
    }

    /// Whether ending the tree would end the running process `process_id`,
    /// whether or not the process that started it still runs. A process that
    /// left the tree, or that this account cannot look at, is not in it.
    pub fn contains(&self, process_id: u32) -> bool {
        self.group.contains(process_id)
    }

    /// Ends every process of the tree and waits until none is left.
    ///
    /// Returns `ErrorKind::TimedOut` when processes are still alive after
    /// `timeout`, or the observation error if exit could not be verified.
    /// On Unix a root that its owner has not reaped yet still
    /// counts, so the owner must keep waiting on its `Child` concurrently.
    pub fn terminate(&self, timeout: Duration) -> io::Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            // Asked again each time: a Unix member can start a process while
            // the session is being read.
            self.group.kill()?;
            let observation_error = match self.group.has_live_processes() {
                Ok(false) => return Ok(()),
                Ok(true) => None,
                // Windows can deny reopening a helper even after the job
                // was terminated. The next pass rechecks its pinned PID.
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Some(error),
                Err(error) => return Err(error),
            };
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(observation_error.unwrap_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::TimedOut,
                        "Processes of the tree are still running after they were told to end",
                    )
                }));
            }
            std::thread::sleep(POLL_INTERVAL.min(remaining));
        }
    }
}

struct InputFile {
    file: File,
    path: PathBuf,
}
impl InputFile {
    fn new(input: &[u8]) -> io::Result<Self> {
        for _ in 0..32 {
            let path = std::env::temp_dir().join(format!(
                "lithe-git-input-{}-{}",
                std::process::id(),
                INPUT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            let mut options = OpenOptions::new();
            options.read(true).write(true).create_new(true);
            match lithe_platform::fs::owner_only_file(&mut options).open(&path) {
                Ok(file) => {
                    let mut owned = Self { file, path };
                    owned.file.write_all(input)?;
                    owned.file.seek(SeekFrom::Start(0))?;
                    return Ok(owned);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Could not allocate Git input",
        ))
    }
}
impl Drop for InputFile {
    fn drop(&mut self) {
        crate::failure_log::cleanup(
            "vcs.host.cleanup_failed",
            "input_cleanup",
            std::fs::remove_file(&self.path),
        );
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    use std::process::{ChildStderr, ChildStdout, Stdio};

    const FIRST_EXIT_WAIT: Duration = Duration::from_micros(50);

    pub struct OwnedChild {
        child: Child,
        group: Group,
        cleaned: bool,
    }

    impl OwnedChild {
        fn new(mut child: Child) -> io::Result<Self> {
            match Group::adopt(&child, false) {
                Ok(group) => Ok(Self {
                    child,
                    group,
                    cleaned: false,
                }),
                Err(error) => {
                    discard_unowned_child(&mut child)?;
                    Err(error)
                }
            }
        }

        pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            self.child.try_wait()
        }

        pub fn cleanup(&mut self) -> bool {
            if self.cleaned {
                return true;
            }
            self.group.terminate(false);
            let began = Instant::now();
            let deadline = began + CLEANUP_TIMEOUT;
            let mut forced = false;
            while Instant::now() < deadline {
                match self.child.try_wait() {
                    Ok(Some(_)) => {
                        self.group.terminate(true);
                        self.cleaned = true;
                        return true;
                    }
                    Err(_) => break,
                    Ok(None) => {
                        if !forced && began.elapsed() >= TERMINATION_GRACE {
                            self.group.terminate(true);
                            crate::failure_log::kill(
                                "vcs.host.cleanup_failed",
                                "process_kill",
                                self.child.kill(),
                            );
                            forced = true;
                        }
                        std::thread::sleep(POLL_INTERVAL);
                    }
                }
            }
            false
        }
    }

    impl Drop for OwnedChild {
        fn drop(&mut self) {
            if !self.cleaned {
                self.cleanup();
            }
        }
    }

    pub struct Spawned {
        pub child: OwnedChild,
        stdout: ChildStdout,
        stderr: ChildStderr,
        stdout_eof: bool,
        stderr_eof: bool,
        /// Next wait for a child that closed its pipes but is not reaped yet.
        exit_wait: Duration,
    }

    pub fn spawn(
        command: &mut Command,
        input: Option<&File>,
        _inherit_environment: bool,
    ) -> io::Result<Spawned> {
        command
            .stdin(match input {
                Some(file) => Stdio::from(file.try_clone()?),
                None => Stdio::null(),
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        prepare(command);
        let child = command.spawn()?;
        let mut owned = OwnedChild::new(child)?;
        let stdout = owned.child.stdout.take().expect("piped stdout");
        let stderr = owned.child.stderr.take().expect("piped stderr");
        nonblocking(&stdout)?;
        nonblocking(&stderr)?;
        Ok(Spawned {
            child: owned,
            stdout,
            stderr,
            stdout_eof: false,
            stderr_eof: false,
            exit_wait: FIRST_EXIT_WAIT,
        })
    }

    impl Spawned {
        pub fn pump_pipes(
            &mut self,
            stdout_capture: Option<&mut Vec<u8>>,
            stderr_capture: &mut Vec<u8>,
            output: &mut impl FnMut(Stream, &[u8]),
        ) -> Result<bool, Failure> {
            let stdout_read = drain(
                &mut self.stdout,
                &mut self.stdout_eof,
                stdout_capture,
                Stream::Stdout,
                output,
            )?;
            let stderr_read = drain(
                &mut self.stderr,
                &mut self.stderr_eof,
                Some(stderr_capture),
                Stream::Stderr,
                output,
            )?;
            Ok(stdout_read || stderr_read)
        }

        pub fn pipes_eof(&self) -> bool {
            self.stdout_eof && self.stderr_eof
        }

        pub fn needs_wait(&self) -> bool {
            true
        }

        pub fn wait_for_events(
            &mut self,
            _watch_process: bool,
            drain_remaining: Option<Duration>,
        ) -> io::Result<()> {
            if self.pipes_eof() {
                // An exiting child closes its pipes just before it can be reaped, and
                // no descriptor is left to wake the poll below. Waiting a whole poll
                // interval here would add it to nearly every command, so start short
                // and back off for a child that keeps running without its pipes.
                std::thread::sleep(self.exit_wait);
                self.exit_wait = (self.exit_wait * 2).min(POLL_INTERVAL);
                return Ok(());
            }
            fn descriptor(pipe: Option<&impl AsRawFd>) -> libc::pollfd {
                libc::pollfd {
                    fd: pipe.map_or(-1, AsRawFd::as_raw_fd),
                    events: libc::POLLIN,
                    revents: 0,
                }
            }
            let mut pipes = [
                descriptor((!self.stdout_eof).then_some(&self.stdout)),
                descriptor((!self.stderr_eof).then_some(&self.stderr)),
            ];
            let timeout = drain_remaining
                .map_or(POLL_INTERVAL, |remaining| POLL_INTERVAL.min(remaining))
                .as_millis()
                .max(1) as libc::c_int;
            // A pipe can fill between reads. Wake as soon as it has data, keeping
            // the usual polling interval as an upper bound on cancellation delay.
            // SAFETY: the two descriptors and the poll array stay valid for the call.
            let ready =
                unsafe { libc::poll(pipes.as_mut_ptr(), pipes.len() as libc::nfds_t, timeout) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
            Ok(())
        }

        pub fn finish_pipes(&mut self) {}

        /// Never reports an ended tree: a process group is not closed the way a
        /// Windows job is, since a helper can leave it with `setsid` and still
        /// hold the pipes. The pipes are close-on-exec, so other processes this
        /// host starts do not inherit them, and the drain deadline alone decides.
        pub fn tree_ended(&self) -> io::Result<bool> {
            Ok(false)
        }

        /// Not reached, as [`Spawned::tree_ended`] never reports an ended tree.
        pub fn release_held_pipes(&mut self) -> Option<&'static str> {
            None
        }
    }

    fn drain<R: Read>(
        reader: &mut R,
        eof: &mut bool,
        mut captured: Option<&mut Vec<u8>>,
        stream: Stream,
        output: &mut impl FnMut(Stream, &[u8]),
    ) -> Result<bool, Failure> {
        if *eof {
            return Ok(false);
        }
        let mut buffer = [0u8; 8192];
        let mut made_progress = false;
        // A noisy stream cannot starve the other stream or cancellation checks.
        for _ in 0..8 {
            let count = match reader.read(&mut buffer) {
                Ok(0) => {
                    *eof = true;
                    return Ok(made_progress);
                }
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    return Ok(made_progress)
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(Failure::Io(error)),
            };
            append_captured(stream, &buffer[..count], captured.as_deref_mut(), output)?;
            made_progress = true;
        }
        Ok(made_progress)
    }

    pub fn prepare(command: &mut Command) {
        // Detach from any controlling `/dev/tty` while making the child leader
        // of its own process group (`pgid == pid`), so non-interactive SSH
        // cannot block on `/dev/tty` and `kill(-pid, ...)` still tears down
        // the whole process group.
        // SAFETY: `setsid` is async-signal-safe and requires no Rust allocations.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    fn nonblocking(pipe: &impl AsRawFd) -> io::Result<()> {
        // SAFETY: the borrowed descriptor is valid and remains owned by its pipe.
        unsafe {
            let flags = libc::fcntl(pipe.as_raw_fd(), libc::F_GETFL);
            if flags < 0
                || libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) < 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
    pub struct Group(i32);
    impl Group {
        /// A process that starts its own session leaves the group on its own,
        /// so Unix has nothing to configure for breakaway.
        pub fn adopt(child: &Child, _allow_breakaway: bool) -> io::Result<Self> {
            Ok(Self(child.id() as i32))
        }
        pub fn terminate(&self, force: bool) {
            // SAFETY: a negative PID addresses only the process group we created.
            unsafe {
                libc::kill(-self.0, if force { libc::SIGKILL } else { libc::SIGTERM });
            }
        }
        /// Members of the session the child leads, in any process group.
        fn session(&self) -> Vec<i32> {
            let members = lithe_platform::processes::session_members(self.0 as u32);
            members.into_iter().map(|id| id as i32).collect()
        }
        pub fn kill(&self) -> io::Result<()> {
            let group = self.kill_group();
            for member in self.session() {
                // A member that ended meanwhile, or that belongs to another
                // user, is left to `has_live_processes`.
                // SAFETY: a positive PID names one process of our session.
                unsafe { libc::kill(member, libc::SIGKILL) };
            }
            group
        }
        fn kill_group(&self) -> io::Result<()> {
            // SAFETY: a negative PID addresses only the process group we created.
            if unsafe { libc::kill(-self.0, libc::SIGKILL) } == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::ESRCH) => Ok(()),
                // No member accepted the signal: on macOS every member is a
                // zombie its parent has not reaped yet, or a member belongs
                // to another user. Nothing more can be sent either way, and
                // `ProcessTree::terminate` waits until the members are gone.
                Some(libc::EPERM) => Ok(()),
                _ => Err(error),
            }
        }
        pub fn contains(&self, process_id: u32) -> bool {
            // SAFETY: `getsid` only reads the session of the process.
            i32::try_from(process_id)
                .is_ok_and(|id| id > 0 && unsafe { libc::getsid(id) } == self.0)
        }
        pub fn has_live_processes(&self) -> io::Result<bool> {
            // SAFETY: signal 0 only checks whether the group still has members.
            if unsafe { libc::kill(-self.0, 0) } == 0 {
                return Ok(true);
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                // The group is empty; other groups of the session may not be.
                Some(libc::ESRCH) => Ok(!self.session().is_empty()),
                // A member exists that refuses signals: an unreaped zombie on
                // macOS or another user's process. It counts until it is gone.
                Some(libc::EPERM) => Ok(true),
                _ => Err(error),
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::authentication::windows::Descriptor;
    use std::ffi::OsStr;
    use std::os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{CommandExt, ExitStatusExt},
    };
    use std::path::Path;
    use std::sync::{Mutex, OnceLock};
    use windows_sys::Win32::{
        Foundation::*,
        Security::SECURITY_ATTRIBUTES,
        Storage::FileSystem::{
            CreateFileW, ReadFile, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_FIRST_PIPE_INSTANCE,
            FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
            PIPE_ACCESS_INBOUND,
        },
        System::{
            Diagnostics::ToolHelp::*,
            JobObjects::*,
            Pipes::{
                CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
                PIPE_WAIT,
            },
            Threading::*,
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        },
    };

    const PIPE_BUFFER_BYTES: u32 = 64 * 1024;
    const PIPE_CREATE_ATTEMPTS: usize = 4;
    static PIPE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn owner_only_descriptor() -> io::Result<&'static Descriptor> {
        static DESCRIPTOR: OnceLock<Descriptor> = OnceLock::new();
        if let Some(descriptor) = DESCRIPTOR.get() {
            return Ok(descriptor);
        }
        let created = Descriptor::current_user_owner_only()?;
        Ok(DESCRIPTOR.get_or_init(|| created))
    }

    pub fn prepare(command: &mut Command) {
        // Assign the job before the first thread can spawn credential/SSH helpers.
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    }

    struct OverlappedPipeReader {
        pipe: OwnedHandle,
        event: OwnedHandle,
        overlapped: Box<OVERLAPPED>,
        buffer: Box<[u8; PIPE_BUFFER_BYTES as usize]>,
        pending: bool,
        eof: bool,
    }

    pub(super) fn manual_event() -> io::Result<OwnedHandle> {
        // SAFETY: Manual-reset unsignaled event owned for the lifetime of this reader.
        let event_raw = unsafe { CreateEventW(std::ptr::null(), TRUE, FALSE, std::ptr::null()) };
        if event_raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `CreateEventW` returned an owned, non-null handle.
        Ok(unsafe { OwnedHandle::from_raw_handle(event_raw) })
    }

    /// The Git launcher inherits the writer directly. A standard Command
    /// duplicates a non-inheritable writer only while spawning the child.
    pub(super) fn output_pair(
        stream_tag: &str,
        inherit: bool,
    ) -> io::Result<(OwnedHandle, OwnedHandle)> {
        let descriptor = owner_only_descriptor()?;
        let pipe_sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.as_ptr(),
            bInheritHandle: FALSE,
        };
        let mut last_error = io::Error::from(io::ErrorKind::AlreadyExists);
        let mut server = None;
        let mut wide_name = Vec::new();
        for _ in 0..PIPE_CREATE_ATTEMPTS {
            let seq = PIPE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let name = format!(
                r"\\.\pipe\lithe-git-host-{}-{seq}-{stream_tag}",
                std::process::id()
            );
            wide_name = name.encode_utf16().chain([0]).collect();
            // SAFETY: `wide_name` is NUL-terminated and `pipe_sa` outlives the call.
            let raw = unsafe {
                CreateNamedPipeW(
                    wide_name.as_ptr(),
                    PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    1,
                    0,
                    PIPE_BUFFER_BYTES,
                    0,
                    &pipe_sa,
                )
            };
            if raw != INVALID_HANDLE_VALUE {
                // SAFETY: `CreateNamedPipeW` returned a new owned server handle.
                server = Some(unsafe { OwnedHandle::from_raw_handle(raw) });
                break;
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                last_error = error;
                continue;
            }
            return Err(error);
        }
        let pipe = server.ok_or(last_error)?;

        let write_sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: if inherit { TRUE } else { FALSE },
        };
        // Immediately bind the single allowed instance as synchronous write-only for the child.
        // SAFETY: `wide_name` and `write_sa` stay valid for the call.
        let write_raw = unsafe {
            CreateFileW(
                wide_name.as_ptr(),
                GENERIC_WRITE,
                0,
                &write_sa,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if write_raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `CreateFileW` returned an owned handle.
        let write_end = unsafe { OwnedHandle::from_raw_handle(write_raw) };

        Ok((pipe, write_end))
    }

    impl OverlappedPipeReader {
        fn new_pair(stream_tag: &str) -> io::Result<(Self, OwnedHandle)> {
            let event = manual_event()?;
            let (pipe, write_end) = output_pair(stream_tag, true)?;
            // SAFETY: zero-initialized `OVERLAPPED` with the owned event handle.
            let mut overlapped: Box<OVERLAPPED> = Box::new(unsafe { std::mem::zeroed() });
            overlapped.hEvent = event.as_raw_handle();
            Ok((
                Self {
                    pipe,
                    event,
                    overlapped,
                    buffer: Box::new([0u8; PIPE_BUFFER_BYTES as usize]),
                    pending: false,
                    eof: false,
                },
                write_end,
            ))
        }

        fn pump(
            &mut self,
            mut captured: Option<&mut Vec<u8>>,
            stream: Stream,
            output: &mut impl FnMut(Stream, &[u8]),
        ) -> Result<bool, Failure> {
            if self.eof {
                return Ok(false);
            }
            let mut made_progress = false;
            // Cap synchronous chunks per pass so a noisy stream cannot starve the other
            // stream or cancellation checks.
            for _ in 0..8 {
                if self.pending {
                    let mut bytes_read = 0u32;
                    // SAFETY: `self.pipe` and `self.overlapped` remain pinned while pending.
                    let ok = unsafe {
                        GetOverlappedResult(
                            self.pipe.as_raw_handle(),
                            &*self.overlapped,
                            &mut bytes_read,
                            FALSE,
                        )
                    };
                    if ok == 0 {
                        let error = io::Error::last_os_error();
                        match error.raw_os_error().map(|code| code as u32) {
                            Some(ERROR_IO_INCOMPLETE) => return Ok(made_progress),
                            Some(
                                ERROR_BROKEN_PIPE
                                | ERROR_PIPE_NOT_CONNECTED
                                | ERROR_HANDLE_EOF
                                | ERROR_OPERATION_ABORTED,
                            ) => {
                                self.pending = false;
                                self.eof = true;
                                return Ok(made_progress);
                            }
                            _ => {
                                self.pending = false;
                                return Err(Failure::Io(error));
                            }
                        }
                    }
                    self.pending = false;
                    if bytes_read == 0 {
                        self.eof = true;
                        return Ok(made_progress);
                    }
                    append_captured(
                        stream,
                        &self.buffer[..bytes_read as usize],
                        captured.as_deref_mut(),
                        output,
                    )?;
                    made_progress = true;
                    continue;
                }

                // SAFETY: Not currently pending; reinitialize `OVERLAPPED` and issue `ReadFile`.
                unsafe {
                    *self.overlapped = std::mem::zeroed();
                    self.overlapped.hEvent = self.event.as_raw_handle();
                }
                let mut bytes_read = 0u32;
                // SAFETY: `self.buffer` and `self.overlapped` are heap-allocated and live
                // until `GetOverlappedResult` completes or `Drop` cancels and waits.
                let ok = unsafe {
                    ReadFile(
                        self.pipe.as_raw_handle(),
                        self.buffer.as_mut_ptr().cast(),
                        self.buffer.len() as u32,
                        &mut bytes_read,
                        &mut *self.overlapped,
                    )
                };
                if ok != 0 {
                    if bytes_read == 0 {
                        self.eof = true;
                        return Ok(made_progress);
                    }
                    append_captured(
                        stream,
                        &self.buffer[..bytes_read as usize],
                        captured.as_deref_mut(),
                        output,
                    )?;
                    made_progress = true;
                } else {
                    let error = io::Error::last_os_error();
                    match error.raw_os_error().map(|code| code as u32) {
                        Some(ERROR_IO_PENDING) => {
                            self.pending = true;
                            return Ok(made_progress);
                        }
                        Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_HANDLE_EOF) => {
                            self.eof = true;
                            return Ok(made_progress);
                        }
                        _ => return Err(Failure::Io(error)),
                    }
                }
            }
            Ok(made_progress)
        }

        fn has_more_ready(&self) -> bool {
            !self.eof && !self.pending
        }

        fn cancel_if_pending(&mut self) {
            if self.pending {
                // SAFETY: Cancel any in-flight `ReadFile` and wait until the kernel stops
                // referencing `self.overlapped` and `self.buffer`.
                unsafe {
                    CancelIoEx(self.pipe.as_raw_handle(), &*self.overlapped);
                    let mut bytes_read = 0u32;
                    GetOverlappedResult(
                        self.pipe.as_raw_handle(),
                        &*self.overlapped,
                        &mut bytes_read,
                        TRUE,
                    );
                }
                self.pending = false;
            }
        }
    }

    impl Drop for OverlappedPipeReader {
        fn drop(&mut self) {
            self.cancel_if_pending();
        }
    }

    struct ProcThreadAttributeList {
        storage: Vec<usize>,
        initialized: bool,
    }

    impl ProcThreadAttributeList {
        fn with_handle_list(handles: &[HANDLE]) -> io::Result<Self> {
            let mut size = 0usize;
            // SAFETY: querying required byte size for 1 attribute entry.
            unsafe {
                InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
            }
            if size == 0 {
                return Err(io::Error::last_os_error());
            }
            let word = std::mem::size_of::<usize>();
            let mut list = Self {
                storage: vec![0usize; size.div_ceil(word)],
                initialized: false,
            };
            // SAFETY: `storage` is pointer-aligned and holds at least `size` bytes.
            if unsafe { InitializeProcThreadAttributeList(list.as_mut_ptr(), 1, 0, &mut size) } == 0
            {
                return Err(io::Error::last_os_error());
            }
            list.initialized = true;
            // SAFETY: `handles` stays alive across `CreateProcessW` via the caller, and
            // `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` copies or references it until `CreateProcessW`.
            if unsafe {
                UpdateProcThreadAttribute(
                    list.as_mut_ptr(),
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    handles.as_ptr().cast(),
                    std::mem::size_of_val(handles),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(list)
        }

        fn as_mut_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
            self.storage.as_mut_ptr().cast()
        }
    }

    impl Drop for ProcThreadAttributeList {
        fn drop(&mut self) {
            if self.initialized {
                // SAFETY: `storage` holds an initialized attribute list.
                unsafe { DeleteProcThreadAttributeList(self.as_mut_ptr()) };
            }
        }
    }

    pub struct OwnedChild {
        process: OwnedHandle,
        group: Group,
        cleaned: bool,
    }

    impl OwnedChild {
        pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            self.wait_timeout(Duration::ZERO)
        }

        fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<ExitStatus>> {
            let millis = if timeout.is_zero() {
                0
            } else {
                u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX)
            };
            // SAFETY: `self.process` is an owned process handle with `SYNCHRONIZE`.
            match unsafe { WaitForSingleObject(self.process.as_raw_handle(), millis) } {
                WAIT_OBJECT_0 => {
                    let mut code = 0u32;
                    // SAFETY: the process has signaled termination; `code` is a valid out-pointer.
                    if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } == 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(Some(ExitStatus::from_raw(code)))
                }
                WAIT_TIMEOUT => Ok(None),
                _ => Err(io::Error::last_os_error()),
            }
        }

        fn kill_process(&self) -> io::Result<()> {
            // SAFETY: `self.process` is an owned process handle.
            if unsafe { TerminateProcess(self.process.as_raw_handle(), 1) } != 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            // On Windows, terminating an already exited process can report ERROR_ACCESS_DENIED.
            if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                // SAFETY: check whether the process has already exited.
                if unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } == WAIT_OBJECT_0
                {
                    return Err(io::Error::from(io::ErrorKind::InvalidInput));
                }
            }
            Err(error)
        }

        pub fn cleanup(&mut self) -> bool {
            if self.cleaned {
                return true;
            }
            self.group.terminate(false);
            if matches!(self.wait_timeout(TERMINATION_GRACE), Ok(Some(_))) {
                self.cleaned = true;
                return true;
            }
            self.group.terminate(true);
            crate::failure_log::kill(
                "vcs.host.cleanup_failed",
                "process_kill",
                self.kill_process(),
            );
            let remaining = CLEANUP_TIMEOUT.saturating_sub(TERMINATION_GRACE);
            if matches!(self.wait_timeout(remaining), Ok(Some(_))) {
                self.cleaned = true;
                return true;
            }
            false
        }
    }

    impl Drop for OwnedChild {
        fn drop(&mut self) {
            if !self.cleaned {
                self.cleanup();
            }
        }
    }

    pub struct Spawned {
        stdout: OverlappedPipeReader,
        stderr: OverlappedPipeReader,
        pub child: OwnedChild,
    }

    fn inheritable_stdin(input: Option<&File>) -> io::Result<OwnedHandle> {
        if let Some(file) = input {
            let mut duplicated: HANDLE = std::ptr::null_mut();
            // SAFETY: `file` is live; duplicate as inheritable for `hStdInput`.
            let ok = unsafe {
                DuplicateHandle(
                    GetCurrentProcess(),
                    file.as_raw_handle(),
                    GetCurrentProcess(),
                    &mut duplicated,
                    0,
                    TRUE,
                    DUPLICATE_SAME_ACCESS,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `DuplicateHandle` produced a new owned handle.
            return Ok(unsafe { OwnedHandle::from_raw_handle(duplicated) });
        }
        let nul: Vec<u16> = "NUL".encode_utf16().chain([0]).collect();
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: TRUE,
        };
        // SAFETY: `nul` is NUL-terminated and `sa` is valid for the call.
        let handle = unsafe {
            CreateFileW(
                nul.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                &sa,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `CreateFileW` returned an owned handle.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    fn wide_units(value: &OsStr) -> Vec<u16> {
        value.encode_wide().collect()
    }

    fn effective_child_path(
        command: &Command,
        inherit_environment: bool,
    ) -> Option<std::ffi::OsString> {
        let mut overridden = None;
        for (key, value) in command.get_envs() {
            if key
                .to_str()
                .is_some_and(|text| text.eq_ignore_ascii_case("PATH"))
            {
                overridden = Some(value.map(OsStr::to_os_string));
            }
        }
        match overridden {
            Some(path) => path,
            None if inherit_environment => std::env::var_os("PATH"),
            None => None,
        }
    }

    fn resolve_program_for_child(
        program: &OsStr,
        command: &Command,
        inherit_environment: bool,
    ) -> std::ffi::OsString {
        let text = program.to_string_lossy();
        if text.contains('/') || text.contains('\\') || text.contains(':') {
            return program.to_os_string();
        }
        let Some(path_var) = effective_child_path(command, inherit_environment) else {
            return program.to_os_string();
        };
        let has_extension = Path::new(program).extension().is_some();
        for directory in std::env::split_paths(&path_var) {
            let direct = directory.join(program);
            if direct.is_file() {
                return direct.into_os_string();
            }
            if !has_extension {
                let mut exe = direct.into_os_string();
                exe.push(".exe");
                if Path::new(&exe).is_file() {
                    return exe;
                }
            }
        }
        program.to_os_string()
    }

    pub fn spawn(
        command: &mut Command,
        input: Option<&File>,
        inherit_environment: bool,
    ) -> io::Result<Spawned> {
        let resolved_program =
            resolve_program_for_child(command.get_program(), command, inherit_environment);
        let args: Vec<Vec<u16>> = command.get_args().map(wide_units).collect();
        let mut command_line =
            windows_command::build_command_line_utf16(&wide_units(&resolved_program), &args)?;

        let base_env: Vec<(Vec<u16>, Vec<u16>)> = if inherit_environment {
            std::env::vars_os()
                .map(|(k, v)| (wide_units(&k), wide_units(&v)))
                .collect()
        } else {
            Vec::new()
        };
        let overrides: Vec<(Vec<u16>, Option<Vec<u16>>)> = command
            .get_envs()
            .map(|(k, v)| (wide_units(k), v.map(wide_units)))
            .collect();
        let env_block = windows_command::build_env_block_utf16(base_env, overrides)?;

        let current_dir = match command.get_current_dir() {
            Some(dir) => {
                let units = wide_units(dir.as_os_str());
                if units.contains(&0) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Current directory contains NUL",
                    ));
                }
                let mut wide = units;
                wide.push(0);
                Some(wide)
            }
            None => None,
        };

        let stdin_child = inheritable_stdin(input)?;
        let (stdout_reader, stdout_write) = OverlappedPipeReader::new_pair("stdout")?;
        let (stderr_reader, stderr_write) = OverlappedPipeReader::new_pair("stderr")?;

        let inherited_handles = [
            stdin_child.as_raw_handle(),
            stdout_write.as_raw_handle(),
            stderr_write.as_raw_handle(),
        ];
        let mut attribute_list = ProcThreadAttributeList::with_handle_list(&inherited_handles)?;

        // SAFETY: `STARTUPINFOEXW` zero-initialized with `cb` set to its exact struct size.
        let mut startup_info: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
        startup_info.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        startup_info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup_info.StartupInfo.hStdInput = stdin_child.as_raw_handle();
        startup_info.StartupInfo.hStdOutput = stdout_write.as_raw_handle();
        startup_info.StartupInfo.hStdError = stderr_write.as_raw_handle();
        startup_info.lpAttributeList = attribute_list.as_mut_ptr();

        // SAFETY: zero-initialized out-parameter for `CreateProcessW`.
        let mut process_info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let cwd_ptr = current_dir
            .as_ref()
            .map_or(std::ptr::null(), |wide| wide.as_ptr());

        // SAFETY: `command_line`, `env_block`, `cwd_ptr`, and `startup_info` remain valid
        // for the synchronous `CreateProcessW` call. Inherited child handles are bounded by
        // `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`.
        let created = unsafe {
            CreateProcessW(
                std::ptr::null(),
                command_line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                TRUE,
                CREATE_NO_WINDOW
                    | CREATE_SUSPENDED
                    | CREATE_UNICODE_ENVIRONMENT
                    | EXTENDED_STARTUPINFO_PRESENT,
                env_block.as_ptr().cast(),
                cwd_ptr,
                &startup_info.StartupInfo,
                &mut process_info,
            )
        };
        // Drop parent copies of the child's inheritable handles immediately so EOF is
        // never delayed even if spawning failed or the child exits quickly.
        drop(attribute_list);
        drop(stdin_child);
        drop(stdout_write);
        drop(stderr_write);

        if created == 0 {
            return Err(io::Error::last_os_error());
        }

        // SAFETY: `CreateProcessW` returned owned `hProcess` and `hThread` handles.
        let process_handle = unsafe { OwnedHandle::from_raw_handle(process_info.hProcess) };
        let thread_handle = unsafe { OwnedHandle::from_raw_handle(process_info.hThread) };

        let group =
            match Group::new_for_handles(process_handle.as_raw_handle(), &thread_handle, false) {
                Ok(group) => group,
                Err(error) => {
                    // SAFETY: the child is still suspended; terminate and wait before closing `hProcess`.
                    unsafe {
                        TerminateProcess(process_handle.as_raw_handle(), 1);
                        WaitForSingleObject(
                            process_handle.as_raw_handle(),
                            CLEANUP_TIMEOUT.as_millis() as u32,
                        );
                    }
                    drop(thread_handle);
                    return Err(error);
                }
            };
        drop(thread_handle);

        Ok(Spawned {
            stdout: stdout_reader,
            stderr: stderr_reader,
            child: OwnedChild {
                process: process_handle,
                group,
                cleaned: false,
            },
        })
    }

    impl Spawned {
        pub fn pump_pipes(
            &mut self,
            stdout_capture: Option<&mut Vec<u8>>,
            stderr_capture: &mut Vec<u8>,
            output: &mut impl FnMut(Stream, &[u8]),
        ) -> Result<bool, Failure> {
            let stdout_read = self.stdout.pump(stdout_capture, Stream::Stdout, output)?;
            let stderr_read = self
                .stderr
                .pump(Some(stderr_capture), Stream::Stderr, output)?;
            Ok(stdout_read || stderr_read)
        }

        pub fn pipes_eof(&self) -> bool {
            self.stdout.eof && self.stderr.eof
        }

        pub fn needs_wait(&self) -> bool {
            !self.stdout.has_more_ready() && !self.stderr.has_more_ready()
        }

        pub fn wait_for_events(
            &self,
            watch_process: bool,
            drain_remaining: Option<Duration>,
        ) -> io::Result<()> {
            let mut handles = [std::ptr::null_mut(); 3];
            let mut count = 0usize;
            if self.stdout.pending && !self.stdout.eof {
                handles[count] = self.stdout.event.as_raw_handle();
                count += 1;
            }
            if self.stderr.pending && !self.stderr.eof {
                handles[count] = self.stderr.event.as_raw_handle();
                count += 1;
            }
            if watch_process {
                handles[count] = self.child.process.as_raw_handle();
                count += 1;
            }
            if count == 0 {
                return Ok(());
            }
            let timeout = drain_remaining
                .map_or(POLL_INTERVAL, |remaining| POLL_INTERVAL.min(remaining))
                .as_millis()
                .max(1) as u32;
            // SAFETY: all handles in `handles[..count]` are live owned kernel handles.
            let waited =
                unsafe { WaitForMultipleObjects(count as u32, handles.as_ptr(), FALSE, timeout) };
            if waited == WAIT_FAILED {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        pub fn finish_pipes(&mut self) {
            self.stdout.cancel_if_pending();
            self.stderr.cancel_if_pending();
        }

        /// Whether no process of the job is left. The job admits no breakaway,
        /// so then nothing that can write to the pipes runs any more, and every
        /// byte it wrote is already in them: writes to a pipe are synchronous.
        ///
        /// A pipe can still lack EOF then. Its write end is inheritable from
        /// creation until `spawn` closes it, and in that window another thread
        /// of this process can start a program that inherits every inheritable
        /// handle, as `std::process::Command` does. That program keeps the
        /// write end open for as long as it runs, without ever writing to it.
        pub fn tree_ended(&self) -> io::Result<bool> {
            Ok(!self.child.group.has_live_processes()?)
        }

        /// Ends the streams still open after [`Spawned::tree_ended`], whose write
        /// ends only processes outside the tree hold, and names them for the log.
        pub fn release_held_pipes(&mut self) -> Option<&'static str> {
            let streams = match (self.stdout.eof, self.stderr.eof) {
                (true, true) => return None,
                (false, true) => "stdout",
                (true, false) => "stderr",
                (false, false) => "both",
            };
            for reader in [&mut self.stdout, &mut self.stderr] {
                reader.cancel_if_pending();
                reader.eof = true;
            }
            Some(streams)
        }
    }

    pub struct Group {
        job: OwnedHandle,
        limits: JOB_OBJECT_LIMIT,
        stopping: Mutex<job_members::Members>,
    }
    impl Group {
        fn new_for_handles(
            process: HANDLE,
            thread: &OwnedHandle,
            allow_breakaway: bool,
        ) -> io::Result<Self> {
            let group = Self::assign_process(process, allow_breakaway)?;
            // Resume the primary thread directly using the handle returned by `CreateProcessW`,
            // avoiding any system-wide `CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)` scan.
            // SAFETY: `thread` is the live primary thread handle from `CreateProcessW`.
            if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            Ok(group)
        }

        pub fn adopt(child: &Child, allow_breakaway: bool) -> io::Result<Self> {
            let group = Self::assign_process(child.as_raw_handle(), allow_breakaway)?;
            resume_adopted_child(child.id())?;
            Ok(group)
        }

        fn assign_process(process: HANDLE, allow_breakaway: bool) -> io::Result<Self> {
            // SAFETY: `CreateJobObjectW` returns an owned handle on success, and `process`
            // is a live process handle owned by the caller.
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let group = Self {
                    job: OwnedHandle::from_raw_handle(handle),
                    limits: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                        | if allow_breakaway {
                            JOB_OBJECT_LIMIT_BREAKAWAY_OK
                        } else {
                            0
                        },
                    stopping: Default::default(),
                };
                group.set_limits(group.limits)?;
                if AssignProcessToJobObject(handle, process) == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(group)
            }
        }
        fn set_limits(&self, flags: JOB_OBJECT_LIMIT) -> io::Result<()> {
            // SAFETY: the job is owned; the initialized structure matches the information class.
            unsafe {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = flags;
                if SetInformationJobObject(
                    self.job.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of_val(&info) as u32,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        }
        pub fn terminate(&self, _force: bool) {
            // SAFETY: `self.job` is an owned job object handle.
            unsafe {
                TerminateJobObject(self.job.as_raw_handle(), 1);
            }
        }
        pub fn kill(&self) -> io::Result<()> {
            let job = self.job.as_raw_handle();
            let mut stopping = self.stopping.lock().unwrap_or_else(|e| e.into_inner());
            // A successful bulk kill can clear the job's accounting before its members'
            // process handles signal. Keep their identities across kill and dispose.
            stopping.observe_before_kill(job, || {
                // Reject new job members during shutdown. ActiveProcessLimit is zero.
                self.set_limits(self.limits | JOB_OBJECT_LIMIT_ACTIVE_PROCESS)
            });
            // SAFETY: the job handle is owned by this group. Always signal it, even if
            // observation of a member failed.
            if unsafe { TerminateJobObject(job, 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
        pub fn contains(&self, process_id: u32) -> bool {
            // SAFETY: the opened process handle is owned here, and the job handle is
            // open for the whole call.
            unsafe {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, process_id);
                if process.is_null() {
                    return false;
                }
                let process = OwnedHandle::from_raw_handle(process);
                let mut inside = FALSE;
                IsProcessInJob(
                    process.as_raw_handle(),
                    self.job.as_raw_handle(),
                    &mut inside,
                ) != 0
                    && inside != FALSE
            }
        }
        pub fn has_live_processes(&self) -> io::Result<bool> {
            let mut stopping = self.stopping.lock().unwrap_or_else(|e| e.into_inner());
            if stopping.any_running()? {
                return Ok(true);
            }
            // SAFETY: the job handle is open and the buffer matches the class.
            unsafe {
                let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
                if QueryInformationJobObject(
                    self.job.as_raw_handle(),
                    JobObjectBasicAccountingInformation,
                    &mut info as *mut _ as *mut _,
                    std::mem::size_of_val(&info) as u32,
                    std::ptr::null_mut(),
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(info.ActiveProcesses > 0)
            }
        }
    }

    /// Fallback used only by [`ProcessTree::adopt`], where `std::process::Command::spawn`
    /// already closed `PROCESS_INFORMATION.hThread` before returning `Child`.
    fn resume_adopted_child(process_id: u32) -> io::Result<()> {
        // SAFETY: each OS handle is checked, borrowed only while valid, and
        // closed on every return. The suspended process owns exactly one thread.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let _snapshot_guard = OwnedHandle::from_raw_handle(snapshot);
            let mut entry: THREADENTRY32 = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            let mut available = Thread32First(snapshot, &mut entry);
            while available != 0 {
                if entry.th32OwnerProcessID == process_id {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                    if thread.is_null() {
                        return Err(io::Error::last_os_error());
                    }
                    let thread = OwnedHandle::from_raw_handle(thread);
                    if ResumeThread(thread.as_raw_handle()) == u32::MAX {
                        return Err(io::Error::last_os_error());
                    }
                    return Ok(());
                }
                available = Thread32Next(snapshot, &mut entry);
            }
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Could not resume the owned child process",
            ))
        }
    }
}

/// Platform-independent Windows command-line and environment block construction
/// so quoting and case-insensitive environment rules are tested on every host.
#[cfg_attr(not(windows), allow(dead_code))]
mod windows_command {
    use std::collections::BTreeMap;
    use std::io;

    pub(super) fn append_arg_utf16(
        command_line: &mut Vec<u16>,
        units: &[u16],
        always_quote: bool,
    ) -> io::Result<()> {
        if units.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Command argument contains NUL",
            ));
        }
        let quote = always_quote
            || units.is_empty()
            || units
                .iter()
                .any(|&u| u == b' ' as u16 || u == b'\t' as u16 || u == b'"' as u16);
        if !quote {
            command_line.extend_from_slice(units);
            return Ok(());
        }
        command_line.push(b'"' as u16);
        let mut backslashes = 0usize;
        for &unit in units {
            if unit == b'\\' as u16 {
                backslashes += 1;
            } else if unit == b'"' as u16 {
                command_line.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2 + 1));
                command_line.push(b'"' as u16);
                backslashes = 0;
            } else {
                command_line.extend(std::iter::repeat_n(b'\\' as u16, backslashes));
                command_line.push(unit);
                backslashes = 0;
            }
        }
        command_line.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2));
        command_line.push(b'"' as u16);
        Ok(())
    }

    pub(super) fn build_command_line_utf16(
        program: &[u16],
        args: &[Vec<u16>],
    ) -> io::Result<Vec<u16>> {
        let mut command_line = Vec::with_capacity(program.len() + 8);
        append_arg_utf16(&mut command_line, program, true)?;
        for arg in args {
            command_line.push(b' ' as u16);
            append_arg_utf16(&mut command_line, arg, false)?;
        }
        command_line.push(0);
        Ok(command_line)
    }

    fn fold_env_key(units: &[u16]) -> Vec<u16> {
        let mut folded = Vec::with_capacity(units.len());
        for decoded in char::decode_utf16(units.iter().copied()) {
            match decoded {
                Ok(ch) => {
                    for upper in ch.to_uppercase() {
                        let mut buf = [0u16; 2];
                        folded.extend_from_slice(upper.encode_utf16(&mut buf));
                    }
                }
                Err(unpaired) => folded.push(unpaired.unpaired_surrogate()),
            }
        }
        folded
    }

    fn validate_env_key(key: &[u16]) -> io::Result<()> {
        if key.is_empty() || key.contains(&0) || key.iter().skip(1).any(|&u| u == b'=' as u16) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid environment variable name",
            ));
        }
        Ok(())
    }

    pub(super) fn build_env_block_utf16(
        base: Vec<(Vec<u16>, Vec<u16>)>,
        overrides: Vec<(Vec<u16>, Option<Vec<u16>>)>,
    ) -> io::Result<Vec<u16>> {
        let mut entries: BTreeMap<Vec<u16>, (Vec<u16>, Vec<u16>)> = BTreeMap::new();
        for (key, value) in base {
            if validate_env_key(&key).is_err() || value.contains(&0) {
                continue;
            }
            entries.insert(fold_env_key(&key), (key, value));
        }
        for (key, value) in overrides {
            validate_env_key(&key)?;
            let folded = fold_env_key(&key);
            match value {
                Some(val) => {
                    if val.contains(&0) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "Environment variable value contains NUL",
                        ));
                    }
                    entries.insert(folded, (key, val));
                }
                None => {
                    entries.remove(&folded);
                }
            }
        }
        let mut block = Vec::new();
        for (_, (key, value)) in entries {
            block.extend_from_slice(&key);
            block.push(b'=' as u16);
            block.extend_from_slice(&value);
            block.push(0);
        }
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        Ok(block)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn u16s(text: &str) -> Vec<u16> {
            text.encode_utf16().collect()
        }

        fn from_u16s(units: &[u16]) -> String {
            String::from_utf16(units).unwrap()
        }

        #[test]
        fn command_line_quotes_spaces_quotes_backslashes_and_empty_args() {
            let line = build_command_line_utf16(
                &u16s("C:/Program Files/Git/mingw64/bin/git.exe"),
                &[
                    u16s(""),
                    u16s("plain"),
                    u16s("two words"),
                    u16s(r#"a"b"#),
                    u16s(r"trailing\"),
                    u16s(r#"mix\"end\"#),
                ],
            )
            .unwrap();
            assert_eq!(line.last().copied(), Some(0));
            let text = from_u16s(&line[..line.len() - 1]);
            assert_eq!(
                text,
                r#""C:/Program Files/Git/mingw64/bin/git.exe" "" plain "two words" "a\"b" trailing\ "mix\\\"end\\""#
            );
        }

        #[test]
        fn command_line_rejects_embedded_nul() {
            let err =
                build_command_line_utf16(&u16s("git.exe"), &[vec![b'a' as u16, 0]]).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }

        #[test]
        fn env_block_applies_case_insensitive_overrides_and_removals() {
            let block = build_env_block_utf16(
                vec![
                    (u16s("Path"), u16s("C:\\Windows")),
                    (u16s("SECRET"), u16s("drop-me")),
                    (u16s("Keep"), u16s("1")),
                ],
                vec![
                    (u16s("PATH"), Some(u16s("C:\\Git"))),
                    (u16s("secret"), None),
                    (u16s("ALPHA"), Some(u16s("first"))),
                ],
            )
            .unwrap();
            assert!(block.ends_with(&[0, 0]));
            let decoded = from_u16s(&block[..block.len() - 2]);
            let parts: Vec<&str> = decoded.split('\0').collect();
            assert_eq!(parts, vec!["ALPHA=first", "Keep=1", "PATH=C:\\Git"]);
        }

        #[test]
        fn empty_env_block_is_double_nul_terminated() {
            let block = build_env_block_utf16(Vec::new(), Vec::new()).unwrap();
            assert_eq!(block, vec![0, 0]);
        }
    }
}
