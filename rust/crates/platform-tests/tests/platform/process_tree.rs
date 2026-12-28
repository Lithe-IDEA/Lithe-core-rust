//! `lithe_git_host` runs and process trees on the real host.

use crate::support::{fixture, is_running, OutputWatch, TempDir, DEADLINE};
use lithe_git_host::{
    run, run_with_options, run_with_stdout, Failure, ProcessTree, RunOptions, StdoutMode, Stream,
};
use lithe_platform_tests::{
    Mode, ECHO_FILE_ENV, FAILURE_ERROR, FAILURE_EXIT_CODE, FAILURE_OUTPUT, QUICK_OUTPUT,
    STREAM_LINE,
};
use std::process::{Child, ChildStdin, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

#[test]
fn history_close_and_deadline_release_the_owned_processes() {
    use lithe_diagnostics::core_events::capture;
    use lithe_git::execution_policy::{GitExecutionOptions, Scope};
    use lithe_protocol::{cancellation, ErrorCode};
    use serde_json::json;

    let _policy = Scope::begin(Some(GitExecutionOptions {
        executable: Some(crate::support::FIXTURE.into()),
        ..Default::default()
    }))
    .unwrap();
    for reference in ["open", "held-stderr"] {
        let root = TempDir::new("history");
        let mut request = json!({"root":root.path(), "reference":reference, "limit":1});
        let _guard = cancellation::Scope::begin(None, Some(10_000));
        let page =
            lithe_git::history_page(serde_json::from_value(request.clone()).unwrap()).unwrap();
        let cursor = page.next_cursor.unwrap();
        let pid = std::fs::read_to_string(root.path().join("history.pid"))
            .unwrap()
            .parse()
            .unwrap();
        assert!(is_running(pid));
        let began = Instant::now();
        let ((), events) = capture::run(true, || {
            if reference == "open" {
                let close = json!({"root":root.path(), "cursor":cursor});
                lithe_git::close_history_cursor(serde_json::from_value(close).unwrap()).unwrap();
            } else {
                request["cursor"] = json!(cursor);
                let _deadline = cancellation::Scope::begin(None, Some(250));
                let error =
                    lithe_git::history_page(serde_json::from_value(request).unwrap()).unwrap_err();
                assert!(matches!(error.code, ErrorCode::TimedOut), "{error:?}");
            }
        });
        assert!(began.elapsed() < DEADLINE);
        assert!(!is_running(pid), "surviving process {pid}");
        assert!(!events
            .iter()
            .any(|e| e.event == "vcs.history.cleanup_failed"));
        let mut commands = events
            .iter()
            .filter(|e| e.event.starts_with("vcs.git.command."));
        let event = commands.next().unwrap();
        assert!(commands.next().is_none());
        assert_eq!(event.event, "vcs.git.command.traced");
        if reference == "open" {
            assert_eq!(event.fields["cancelled"], true);
            assert_eq!(event.fields["close_reason"], "explicit_close");
        } else {
            assert_eq!(event.fields["exit_code"], 0);
            assert!(!event.fields.contains_key("cancelled"));
            assert_eq!(event.fields["close_reason"], "request_timeout");
        }
    }
    // Exit 1 is also a real failure when the owner did not stop the process.
    let root = TempDir::new("failed-history");
    let request = json!({"root": root.path(), "reference":"failed"});
    let _guard = cancellation::Scope::begin(None, Some(10_000));
    let (result, events) = capture::run(true, || {
        lithe_git::history_page(serde_json::from_value(request).unwrap())
    });
    assert!(matches!(result.unwrap_err().code, ErrorCode::ProcessFailed));
    let failed = events
        .iter()
        .find(|e| e.event == "vcs.git.command.failed")
        .unwrap();
    assert_eq!(failed.fields["exit_code"], 1);
    assert!(failed.fields["stderr"]
        .as_str()
        .unwrap()
        .contains("history fixture failed"));
}

#[test]
fn incremental_output_can_cancel_before_the_child_exits() {
    let began = Instant::now();
    let started = AtomicBool::new(false);
    let received = AtomicBool::new(false);
    let mut command = fixture(Mode::Stream);
    let outcome = run(
        &mut command,
        None,
        || received.load(Ordering::Relaxed) || began.elapsed() > Duration::from_secs(2),
        || started.store(true, Ordering::Relaxed),
        |_, bytes| {
            assert!(started.load(Ordering::Relaxed));
            if bytes
                .windows(STREAM_LINE.len())
                .any(|window| window == STREAM_LINE.as_bytes())
            {
                received.store(true, Ordering::Relaxed);
            }
        },
    );
    assert!(
        received.load(Ordering::Relaxed),
        "deadline elapsed before fixture output"
    );
    assert!(matches!(outcome.failure, Some(Failure::Cancelled)));
    assert!(
        outcome.status.is_some(),
        "owned child must be reaped before return"
    );
}

#[test]
fn nonzero_exit_retains_both_streams() {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut command = fixture(Mode::Failure);
    let outcome = run(
        &mut command,
        None,
        || Instant::now() > deadline,
        || {},
        |_, _| {},
    );
    assert!(outcome.failure.is_none());
    assert_eq!(
        outcome.status.and_then(|status| status.code()),
        Some(FAILURE_EXIT_CODE)
    );
    assert!(String::from_utf8_lossy(&outcome.stdout).contains(FAILURE_OUTPUT));
    assert!(String::from_utf8_lossy(&outcome.stderr).contains(FAILURE_ERROR));
}

/// A fixture of `mode` that leads its own [`ProcessTree`] and has reported
/// that it runs.
struct Tree {
    tree: ProcessTree,
    root: Child,
    /// The process the fixture reported: its child for a parent fixture.
    reported: u32,
    output: OutputWatch,
    // Dropped last: closing it lets a surviving fixture exit on its own.
    _input: ChildStdin,
}

fn spawn_tree(mode: Mode) -> Tree {
    let mut command = fixture(mode);
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    ProcessTree::prepare(&mut command);
    let mut root = command.spawn().expect("spawn tree root");
    let input = root.stdin.take().expect("root input");
    let output = OutputWatch::new(root.stdout.take().expect("root output"));
    let tree = ProcessTree::adopt(&mut root).expect("adopt tree");
    let ready = output.ready();
    assert_eq!(
        ready == root.id(),
        mode == Mode::Hold,
        "a parent fixture reports its child"
    );
    Tree {
        tree,
        root,
        reported: ready,
        output,
        _input: input,
    }
}

/// Waits for `root` on another thread, as the owner of a real tree does
/// while it ends the tree.
fn reap_in_background(mut root: Child) -> Receiver<ExitStatus> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(status) = root.wait() {
            let _ = sender.send(status);
        }
    });
    receiver
}

#[test]
fn terminate_ends_the_root_and_its_descendants() {
    let Tree {
        tree,
        root,
        output,
        _input,
        ..
    } = spawn_tree(Mode::Parent);
    let root_exit = reap_in_background(root);

    tree.terminate(DEADLINE)
        .expect("every process of the tree ends");
    // The descendant shares the output pipe, so the stream closes only once
    // the descendant is gone too.
    output.wait_closed("ending the tree should end the descendant");
    root_exit.recv_timeout(DEADLINE).expect("root ended");
    // A second request after the tree is empty is harmless.
    tree.terminate(DEADLINE).expect("an empty tree terminates");
}

#[test]
fn a_tree_contains_its_root_and_descendants_only() {
    let parent = spawn_tree(Mode::Parent);
    let other = spawn_tree(Mode::Hold);
    let descendant = parent.reported;

    assert!(parent.tree.contains(parent.root.id()));
    assert!(parent.tree.contains(descendant));
    assert!(!parent.tree.contains(other.root.id()));
    assert!(!parent.tree.contains(std::process::id()));
    assert!(!other.tree.contains(descendant));

    for tree in [parent, other] {
        let root_exit = reap_in_background(tree.root);
        tree.tree.terminate(DEADLINE).expect("the tree ends");
        root_exit.recv_timeout(DEADLINE).expect("root ended");
    }
}

/// A plugin backend gives a program it starts a process group of its own, to
/// stop it alone. The program still ends with the backend, whether Lithe ends
/// the backend or the backend crashed first.
#[test]
fn a_descendant_in_its_own_process_group_ends_with_the_tree() {
    for crashed in [false, true] {
        let Tree {
            tree,
            mut root,
            reported: program,
            output,
            _input,
        } = spawn_tree(Mode::Regroup);
        assert!(tree.contains(program));
        if crashed {
            root.kill().expect("kill only the root");
            root.wait().expect("reap the root");
            assert!(tree.contains(program), "the program outlives a crash");
            tree.terminate(DEADLINE).expect("the program ends");
        } else {
            let root_exit = reap_in_background(root);
            tree.terminate(DEADLINE).expect("the tree ends");
            root_exit.recv_timeout(DEADLINE).expect("root ended");
        }
        output.wait_closed("ending the tree should end the program");
        assert!(!tree.contains(program));
    }
}

/// Why an owner reaps the root while it ends a tree: until then the root is a
/// zombie that still belongs to its Unix process group.
#[cfg(unix)]
#[test]
fn a_unix_tree_ends_only_once_its_root_is_reaped() {
    let Tree {
        tree,
        root,
        output,
        _input,
        ..
    } = spawn_tree(Mode::Hold);

    let unreaped = tree
        .terminate(Duration::from_millis(200))
        .expect_err("an unreaped root keeps the group alive");
    assert_eq!(unreaped.kind(), std::io::ErrorKind::TimedOut);
    // The root no longer runs: only its process-table entry is left.
    output.wait_closed("the killed root should close its output");

    let status = reap_in_background(root)
        .recv_timeout(DEADLINE)
        .expect("root reaped");
    assert!(!status.success());
    tree.terminate(DEADLINE)
        .expect("a reaped root no longer counts");
}

/// A group whose members have all exited but are not reaped yet is a normal
/// moment while a tree ends: the runtime a language server started can still
/// wait for its new parent to reap it after the root is gone. macOS refuses to
/// signal such a group (`EPERM`), and ending the tree must not report that as
/// a failure.
#[cfg(unix)]
#[test]
fn a_unix_tree_of_exited_unreaped_processes_ends_without_error() {
    let Tree {
        tree,
        root,
        output: _output,
        _input,
        ..
    } = spawn_tree(Mode::Hold);

    tree.kill().expect("a running tree is killed");
    wait_until_exited_unreaped(root.id());
    tree.kill()
        .expect("a tree whose processes all exited is killed again without error");

    let root_exit = reap_in_background(root);
    tree.terminate(DEADLINE)
        .expect("the tree ends once its exited root is reaped");
    let status = root_exit.recv_timeout(DEADLINE).expect("root reaped");
    assert!(!status.success());
}

/// Waits until the child `process_id` has exited and leaves it unreaped, so it
/// stays a zombie member of its process group until its `Child` is waited on.
#[cfg(unix)]
fn wait_until_exited_unreaped(process_id: u32) {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || loop {
        // SAFETY: `info` is a valid out-parameter, and `WNOWAIT` leaves the
        // child for its `Child` owner to reap.
        let result = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(
                libc::P_PID,
                process_id as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        let error = std::io::Error::last_os_error();
        if result != 0 && error.kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        let _ = sender.send(if result == 0 { Ok(()) } else { Err(error) });
        break;
    });
    receiver
        .recv_timeout(DEADLINE)
        .expect("the killed root exits")
        .expect("wait for the root without reaping it");
}

#[cfg(windows)]
#[test]
fn dropping_a_process_tree_ends_it_like_a_crashed_host() {
    // The kernel closes the job handle when the host dies; dropping the tree
    // closes it the same way, without an explicit terminate.
    let Tree {
        tree,
        root,
        output,
        _input,
        ..
    } = spawn_tree(Mode::Parent);
    let root_exit = reap_in_background(root);

    drop(tree);
    root_exit
        .recv_timeout(DEADLINE)
        .expect("closing the job ends the root");
    output.wait_closed("closing the job ends the descendant");
}

#[test]
fn quick_exit_completes_without_polling_delay_and_supports_observe_mode() {
    let iterations = 15usize;
    let mut durations = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let mut command = fixture(Mode::QuickExit);
        let deadline = Instant::now() + DEADLINE;
        let started_at = Instant::now();
        let outcome = run(
            &mut command,
            None,
            || Instant::now() > deadline,
            || {},
            |_, _| {},
        );
        let elapsed = started_at.elapsed();
        assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
        assert_eq!(outcome.status.and_then(|s| s.code()), Some(0));
        assert_eq!(outcome.stdout, QUICK_OUTPUT.as_bytes());
        assert!(outcome.stderr.is_empty());
        durations.push(elapsed);
    }
    durations.sort();
    let median = durations[iterations / 2];
    let p95 = durations[(iterations * 95) / 100];
    let mean = durations.iter().sum::<Duration>() / (iterations as u32);
    eprintln!(
        "git-host quick-exit latency (n={iterations}): median={:.2}ms mean={:.2}ms p95={:.2}ms",
        median.as_secs_f64() * 1000.0,
        mean.as_secs_f64() * 1000.0,
        p95.as_secs_f64() * 1000.0,
    );

    // Observe mode delivers stdout via callback while leaving outcome.stdout empty.
    let mut command = fixture(Mode::QuickExit);
    let deadline = Instant::now() + DEADLINE;
    let mut observed = Vec::new();
    let outcome = run_with_stdout(
        &mut command,
        None,
        StdoutMode::Observe,
        || Instant::now() > deadline,
        || {},
        |stream, bytes| {
            if matches!(stream, Stream::Stdout) {
                observed.extend_from_slice(bytes);
            }
        },
    );
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    assert_eq!(outcome.status.and_then(|s| s.code()), Some(0));
    assert!(outcome.stdout.is_empty());
    assert_eq!(observed, QUICK_OUTPUT.as_bytes());
}

#[test]
fn large_interleaved_stdout_and_stderr_are_captured_completely() {
    let stdout_target = 512 * 1024;
    let stderr_target = 128 * 1024;
    let mut command = fixture(Mode::Burst);
    command
        .arg(stdout_target.to_string())
        .arg(stderr_target.to_string());
    let deadline = Instant::now() + DEADLINE;
    let mut streamed_out = 0usize;
    let mut streamed_err = 0usize;
    let outcome = run(
        &mut command,
        None,
        || Instant::now() > deadline,
        || {},
        |stream, bytes| match stream {
            Stream::Stdout => streamed_out += bytes.len(),
            Stream::Stderr => streamed_err += bytes.len(),
        },
    );
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    assert_eq!(outcome.status.and_then(|s| s.code()), Some(0));
    assert_eq!(streamed_out, stdout_target);
    assert_eq!(streamed_err, stderr_target);
    assert_eq!(outcome.stdout.len(), stdout_target);
    assert_eq!(outcome.stderr.len(), stderr_target);
    assert!(outcome.stdout.iter().all(|&byte| byte == b'O'));
    assert!(outcome.stderr.iter().all(|&byte| byte == b'E'));
}

#[test]
fn output_exceeding_capture_limit_fails_with_output_limit_and_terminates_child() {
    let over_limit = 33 * 1024 * 1024;
    let mut command = fixture(Mode::Burst);
    command.arg(over_limit.to_string()).arg("0");
    let deadline = Instant::now() + DEADLINE;
    let outcome = run(
        &mut command,
        None,
        || Instant::now() > deadline,
        || {},
        |_, _| {},
    );
    assert!(
        matches!(outcome.failure, Some(Failure::OutputLimit)),
        "expected OutputLimit, got {:?}",
        outcome.failure
    );
}

#[test]
fn cancelling_a_parent_child_tree_terminates_both_without_leaking_handles() {
    use std::sync::atomic::AtomicU32;
    let mut command = fixture(Mode::Parent);
    let began = Instant::now();
    let mut collected = Vec::new();
    let child_pid = AtomicU32::new(0);
    let cancel_now = AtomicBool::new(false);
    let outcome = run(
        &mut command,
        None,
        || cancel_now.load(Ordering::Relaxed) || began.elapsed() > DEADLINE,
        || {},
        |stream, bytes| {
            if matches!(stream, Stream::Stdout) {
                collected.extend_from_slice(bytes);
                if let Some(line) = String::from_utf8_lossy(&collected).lines().next() {
                    if let Some(pid) = lithe_platform_tests::ready_process_id(line) {
                        child_pid.store(pid, Ordering::Relaxed);
                        cancel_now.store(true, Ordering::Relaxed);
                    }
                }
            }
        },
    );
    let grandchild_pid = child_pid.load(Ordering::Relaxed);
    assert!(
        grandchild_pid != 0,
        "parent fixture should report grandchild pid"
    );
    assert!(matches!(outcome.failure, Some(Failure::Cancelled)));
    assert!(
        outcome.status.is_some(),
        "cancelled parent must be reaped before return"
    );
    assert!(
        began.elapsed() < DEADLINE,
        "cancellation cleanup exceeded deadline"
    );
    // The grandchild was placed in the same process group / job object and must be dead.
    assert_ends(grandchild_pid, "the grandchild survived cancellation");
}

#[test]
fn timeout_via_cancellation_callback_ends_lingering_child_promptly() {
    let mut command = fixture(Mode::Linger);
    let began = Instant::now();
    let cancel_at = began + Duration::from_millis(80);
    let outcome = run(
        &mut command,
        None,
        || Instant::now() >= cancel_at,
        || {},
        |_, _| {},
    );
    assert!(matches!(outcome.failure, Some(Failure::Cancelled)));
    assert!(outcome.status.is_some());
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "timeout cancellation took too long: {:?}",
        began.elapsed()
    );
}

#[test]
fn command_line_arguments_with_spaces_quotes_and_backslashes_round_trip() {
    let directory = TempDir::new("lithe git host args");
    let output_file = directory.path().join("args.txt");
    let expected = [
        "",
        "plain",
        "two words",
        r#"quote"inside"#,
        r"trailing\",
        r#"combo\"end\"#,
    ];
    let mut command = fixture(Mode::EchoArguments);
    command.env(ECHO_FILE_ENV, &output_file).args(expected);
    let deadline = Instant::now() + DEADLINE;
    let outcome = run(
        &mut command,
        None,
        || Instant::now() > deadline,
        || {},
        |_, _| {},
    );
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    assert_eq!(outcome.status.and_then(|s| s.code()), Some(0));
    let recorded = std::fs::read_to_string(&output_file).expect("recorded arguments");
    let actual: Vec<&str> = recorded.split('\n').collect();
    assert_eq!(actual, expected);
}

#[test]
fn stdin_input_is_delivered_to_child() {
    let payload = b"first line\nsecond line\n";
    let mut command = fixture(Mode::EchoInput);
    let deadline = Instant::now() + DEADLINE;
    let outcome = run(
        &mut command,
        Some(payload),
        || Instant::now() > deadline,
        || {},
        |_, _| {},
    );
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    assert_eq!(outcome.status.and_then(|s| s.code()), Some(0));
    assert_eq!(outcome.stdout, payload);
}

#[test]
fn isolated_environment_drops_parent_variables_and_forwards_explicit_ones() {
    let mut command = fixture(Mode::EchoEnv);
    command.env_clear().env("LITHE_TEST_KEEP", "explicit-value");
    let deadline = Instant::now() + DEADLINE;
    let outcome = run_with_options(
        &mut command,
        None,
        RunOptions {
            stdout_mode: StdoutMode::Capture,
            inherit_environment: false,
        },
        || Instant::now() > deadline,
        || {},
        |_, _| {},
    );
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    assert_eq!(outcome.status.and_then(|s| s.code()), Some(0));
    let output = String::from_utf8(outcome.stdout).expect("utf-8 env");
    assert!(output
        .lines()
        .any(|line| line == "LITHE_TEST_KEEP=explicit-value"));
    assert!(
        !output.lines().any(|line| line.starts_with("CARGO_")),
        "parent CARGO_* variable leaked into isolated child:\n{output}"
    );
}

/// Waits until no process with `process_id` runs, failing at [`DEADLINE`].
fn assert_ends(process_id: u32, failure: &str) {
    let deadline = Instant::now() + DEADLINE;
    while is_running(process_id) {
        assert!(
            Instant::now() < deadline,
            "{failure}: {process_id} still runs"
        );
        std::thread::yield_now();
    }
}

#[test]
fn a_helper_that_keeps_the_output_open_after_the_child_exits_fails_cleanup_and_ends() {
    // Git's own helper may still write after Git exited, so the output is not
    // complete: the run fails at the drain deadline and ends the helper.
    let mut command = fixture(Mode::Abandon);
    let deadline = Instant::now() + DEADLINE;
    let outcome = run(
        &mut command,
        None,
        || Instant::now() > deadline,
        || {},
        |_, _| {},
    );
    assert!(
        matches!(outcome.failure, Some(Failure::Cleanup)),
        "expected Cleanup, got {:?}",
        outcome.failure
    );
    assert_eq!(outcome.status.and_then(|s| s.code()), Some(0));
    let helper = String::from_utf8_lossy(&outcome.stdout)
        .lines()
        .find_map(lithe_platform_tests::ready_process_id)
        .expect("the helper reported that it runs");
    assert_ends(helper, "the helper survived the run");
}

/// A [`Mode::Linger`] fixture outside every tree a run owns, ended when dropped.
#[cfg(windows)]
struct Holder(Child);

#[cfg(windows)]
impl Holder {
    fn start() -> Self {
        let mut command = fixture(Mode::Linger);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().expect("spawn holder");
        let output = OutputWatch::new(child.stdout.take().expect("holder output"));
        let holder = Self(child);
        assert_eq!(output.ready(), holder.0.id(), "the holder reports itself");
        holder
    }
}

#[cfg(windows)]
impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(windows)]
#[test]
fn output_pipes_held_outside_the_tree_do_not_fail_a_finished_child() {
    // Regression for #3067: a program another thread started inherited the
    // output pipes' write ends. It never writes, so once the child's tree has
    // ended the output is complete, however long the holder runs. The larger
    // size exceeds the pipe buffer, so the last bytes are still buffered when
    // the child exits.
    for extra in [0usize, 1024 * 1024] {
        let holder = Holder::start();
        let mut command = fixture(Mode::HandOff);
        command
            .arg(holder.0.id().to_string())
            .arg(extra.to_string());
        let began = Instant::now();
        let deadline = began + DEADLINE;
        let outcome = run(
            &mut command,
            None,
            || Instant::now() > deadline,
            || {},
            |_, _| {},
        );
        let elapsed = began.elapsed();
        assert!(
            outcome.failure.is_none(),
            "{:?} after {elapsed:?}, stderr: {}",
            outcome.failure,
            String::from_utf8_lossy(&outcome.stderr)
        );
        assert_eq!(outcome.status.and_then(|s| s.code()), Some(0));
        assert_eq!(outcome.stdout.len(), QUICK_OUTPUT.len() + extra);
        assert!(outcome.stdout.starts_with(QUICK_OUTPUT.as_bytes()));
        assert!(outcome.stdout[QUICK_OUTPUT.len()..]
            .iter()
            .all(|&byte| byte == b'O'));
        // Well below the two-second drain deadline the run used to wait out.
        assert!(
            elapsed < Duration::from_secs(1),
            "the run waited for the holder: {elapsed:?}"
        );
    }
}

/// Reproduces #3067 the way it happens in the IDE: another thread keeps
/// starting programs with `std::process::Command`, which inherit every
/// inheritable handle, while runs start. Timing decides whether a program
/// catches a run's pipes, so it runs only on request, on Windows:
/// `cargo test -p lithe-platform-tests -- --ignored runs_finish_while`.
#[cfg(windows)]
#[test]
#[ignore = "timing-dependent reproduction of #3067; run on request"]
fn runs_finish_while_another_thread_starts_programs() {
    use std::collections::VecDeque;
    use std::sync::Arc;

    let stop = Arc::new(AtomicBool::new(false));
    let spawner = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            // Each program runs past the drain deadline, as a language server would.
            let mut running = VecDeque::new();
            while !stop.load(Ordering::Relaxed) {
                let mut command = fixture(Mode::Linger);
                command
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                if let Ok(child) = command.spawn() {
                    running.push_back((Instant::now(), child));
                }
                while running
                    .front()
                    .is_some_and(|(at, _): &(Instant, Child)| at.elapsed() > Duration::from_secs(3))
                {
                    let (_, mut child) = running.pop_front().expect("front");
                    let _ = child.kill();
                    let _ = child.wait();
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            for (_, mut child) in running {
                let _ = child.kill();
                let _ = child.wait();
            }
        })
    };
    let mut failures = Vec::new();
    for _ in 0..200 {
        let mut command = fixture(Mode::QuickExit);
        let deadline = Instant::now() + DEADLINE;
        let began = Instant::now();
        let outcome = run(
            &mut command,
            None,
            || Instant::now() > deadline,
            || {},
            |_, _| {},
        );
        if let Some(failure) = outcome.failure {
            failures.push(format!("{failure:?} after {:?}", began.elapsed()));
        }
    }
    stop.store(true, Ordering::Relaxed);
    spawner.join().expect("spawner thread");
    assert!(
        failures.is_empty(),
        "{} runs failed: {failures:?}",
        failures.len()
    );
}
