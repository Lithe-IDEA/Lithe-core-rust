//! The program that `lithe-platform-tests` starts in place of a real tool.
//!
//! The first argument selects a [`Mode`]; that type describes each one. Every
//! mode exits after [`LIFETIME_LIMIT`] at the latest, so a test that fails to
//! end a fixture does not leave it running.

use lithe_platform_tests::{
    process_mark, ready_process_id, McpBehavior, Mode, ECHO_FILE_ENV, FAILURE_ERROR,
    FAILURE_EXIT_CODE, FAILURE_OUTPUT, LIFETIME_EXIT_CODE, LIFETIME_LIMIT, MCP_EXIT_CODE,
    MCP_SECRET_ENV, MCP_TOOL, QUICK_OUTPUT, READY_PREFIX, STREAM_DURATION, STREAM_LINE,
};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::Instant;

fn main() -> ExitCode {
    std::thread::spawn(|| {
        std::thread::sleep(LIFETIME_LIMIT);
        std::process::exit(LIFETIME_EXIT_CODE);
    });
    let mut arguments = std::env::args_os().skip(1);
    let mode = arguments
        .next()
        .and_then(|name| name.into_string().ok())
        .and_then(|name| Mode::from_name(&name));
    let Some(mode) = mode else {
        eprintln!("usage: lithe-platform-fixture <mode> [argument...]");
        return ExitCode::from(2);
    };
    let result = match mode {
        Mode::Hold => hold(),
        Mode::Parent => parent(),
        Mode::Failure => fail(),
        Mode::Stream => {
            stream();
            Ok(())
        }
        Mode::Regroup => regroup(),
        Mode::EchoArguments => echo(arguments),
        Mode::AskPass => askpass(arguments),
        Mode::McpServer => mcp_server(arguments),
        Mode::Linger => linger(),
        Mode::QuickExit => quick_exit(),
        Mode::Burst => burst(arguments),
        Mode::EchoEnv => echo_env(),
        Mode::EchoInput => echo_input(),
        Mode::Abandon => abandon(),
        Mode::HandOff => hand_off(arguments),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("lithe-platform-fixture {}: {error}", mode.name());
            ExitCode::FAILURE
        }
    }
}

fn hold() -> io::Result<()> {
    let mut output = io::stdout().lock();
    writeln!(output, "{READY_PREFIX}{}", std::process::id())?;
    output.flush()?;
    drop(output);
    io::copy(&mut io::stdin().lock(), &mut io::sink())?;
    Ok(())
}

fn parent() -> io::Result<()> {
    // The child inherits every standard stream, as a runtime started by a
    // launcher script does.
    let status = Command::new(std::env::current_exe()?)
        .arg(Mode::Hold.name())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("the child ended with {status}")))
    }
}

fn regroup() -> io::Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg(Mode::Linger.name());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP,
    );
    command.status()?;
    Ok(())
}

fn fail() -> ! {
    println!("{FAILURE_OUTPUT}");
    eprintln!("{FAILURE_ERROR}");
    std::process::exit(FAILURE_EXIT_CODE);
}

fn stream() {
    let deadline = Instant::now() + STREAM_DURATION;
    let mut output = io::stdout().lock();
    while Instant::now() < deadline {
        if writeln!(output, "{STREAM_LINE}").is_err() {
            return;
        }
    }
}

fn echo(arguments: impl Iterator<Item = OsString>) -> io::Result<()> {
    let file = std::env::var_os(ECHO_FILE_ENV)
        .ok_or_else(|| io::Error::other(format!("{ECHO_FILE_ENV} is not set")))?;
    let lines: Vec<_> = arguments
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    std::fs::write(file, lines.join("\n"))
}

fn askpass(mut arguments: impl Iterator<Item = OsString>) -> ! {
    let prompt = arguments
        .next()
        .map(|prompt| prompt.to_string_lossy().into_owned())
        .unwrap_or_default();
    std::process::exit(lithe_git_host::authentication::helper_main(&prompt));
}

fn linger() -> io::Result<()> {
    let mut output = io::stdout().lock();
    writeln!(output, "{READY_PREFIX}{}", std::process::id())?;
    output.flush()?;
    drop(output);
    // Ends at the lifetime limit unless something ends it first.
    std::thread::sleep(LIFETIME_LIMIT);
    Ok(())
}

fn quick_exit() -> io::Result<()> {
    let mut output = io::stdout().lock();
    output.write_all(QUICK_OUTPUT.as_bytes())?;
    output.flush()
}

fn burst(mut arguments: impl Iterator<Item = OsString>) -> io::Result<()> {
    let parse_count = |arg: Option<OsString>| -> io::Result<usize> {
        arg.and_then(|value| value.into_string().ok())
            .and_then(|value| value.parse::<usize>().ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected byte count"))
    };
    let stdout_bytes = parse_count(arguments.next())?;
    let stderr_bytes = parse_count(arguments.next())?;
    let write_pattern =
        |writer: &mut dyn Write, mut remaining: usize, byte: u8| -> io::Result<()> {
            let chunk = [byte; 8192];
            while remaining > 0 {
                let len = remaining.min(chunk.len());
                writer.write_all(&chunk[..len])?;
                remaining -= len;
            }
            writer.flush()
        };
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    // Interleave moderately-sized chunks so both streams exercise concurrent pipe draining.
    let mut out_left = stdout_bytes;
    let mut err_left = stderr_bytes;
    while out_left > 0 || err_left > 0 {
        let out_step = out_left.min(32768);
        if out_step > 0 {
            write_pattern(&mut stdout, out_step, b'O')?;
            out_left -= out_step;
        }
        let err_step = err_left.min(16384);
        if err_step > 0 {
            write_pattern(&mut stderr, err_step, b'E')?;
            err_left -= err_step;
        }
    }
    Ok(())
}

fn echo_env() -> io::Result<()> {
    let mut entries: Vec<String> = std::env::vars()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    entries.sort();
    let mut output = io::stdout().lock();
    for entry in entries {
        writeln!(output, "{entry}")?;
    }
    output.flush()
}

fn echo_input() -> io::Result<()> {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    io::copy(&mut stdin, &mut stdout)?;
    stdout.flush()
}

fn abandon() -> io::Result<()> {
    // Never waited for: the child keeps this process's output pipes open.
    Command::new(std::env::current_exe()?)
        .arg(Mode::Linger.name())
        .spawn()?;
    Ok(())
}

#[cfg(windows)]
fn hand_off(mut arguments: impl Iterator<Item = OsString>) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{
        CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, FALSE,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE,
    };

    let mut number = |name: &str| -> io::Result<u64> {
        arguments
            .next()
            .and_then(|value| value.into_string().ok())
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("expected {name}")))
    };
    let holder = u32::try_from(number("a process ID")?).map_err(io::Error::other)?;
    let extra = usize::try_from(number("a byte count")?).map_err(io::Error::other)?;
    let mut output = io::stdout().lock();
    output.write_all(QUICK_OUTPUT.as_bytes())?;
    output.write_all(&vec![b'O'; extra])?;
    output.flush()?;
    drop(output);
    // SAFETY: plain call; the returned handle is checked and closed below.
    let target = unsafe { OpenProcess(PROCESS_DUP_HANDLE, FALSE, holder) };
    if target.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mut result = Ok(());
    for handle in [io::stdout().as_raw_handle(), io::stderr().as_raw_handle()] {
        let mut copy = std::ptr::null_mut();
        // SAFETY: both process handles and `handle` are open for the call. The
        // copy belongs to the holder, which closes it when it exits.
        let copied = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                handle,
                target,
                &mut copy,
                0,
                FALSE,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if copied == 0 {
            result = Err(io::Error::last_os_error());
            break;
        }
    }
    // SAFETY: `target` is the open handle `OpenProcess` returned.
    unsafe { CloseHandle(target) };
    result
}

#[cfg(not(windows))]
fn hand_off(_arguments: impl Iterator<Item = OsString>) -> io::Result<()> {
    Err(io::Error::other("hand-off only runs on Windows"))
}

/// The [`process_mark`] of the running process `process_id`, read from the
/// system's process table.
fn mark(process_id: u32) -> io::Result<String> {
    let table = lithe_platform::processes::snapshot()?;
    let record = table
        .iter()
        .find(|record| record.process_id == process_id)
        .ok_or_else(|| io::Error::other("the process is not in the table"))?;
    Ok(process_mark(process_id, record.start.key))
}

/// Starts a [`Mode::Linger`] child and waits until it runs. Its standard
/// streams are its own, so it outlives this process unless it is ended.
fn start_lingering_child() -> io::Result<Child> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg(Mode::Linger.name())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let output = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no output"))?;
    let mut line = String::new();
    BufReader::new(output).read_line(&mut line)?;
    if ready_process_id(&line) != Some(child.id()) {
        return Err(io::Error::other("the child did not report that it runs"));
    }
    Ok(child)
}

fn mcp_server(mut arguments: impl Iterator<Item = OsString>) -> io::Result<()> {
    let behavior = arguments
        .next()
        .and_then(|name| name.into_string().ok())
        .and_then(|name| McpBehavior::from_name(&name))
        .ok_or_else(|| io::Error::other("unknown MCP behavior"))?;
    let tree = matches!(behavior, McpBehavior::Tree | McpBehavior::TreeSilent);
    let mut server_info = json!({ "name": "fixture", "version": "1" });
    // Kept, never waited for: the child is ended with this process's tree.
    let _child = if tree {
        let child = start_lingering_child()?;
        server_info = json!({
            "name": mark(std::process::id())?,
            "version": mark(child.id())?,
        });
        Some(child)
    } else {
        None
    };
    let answer = |id: &Value, result: Value| -> io::Result<()> {
        let mut output = io::stdout().lock();
        // A log line first, as servers write: a client passes it over.
        writeln!(output, "fixture log line")?;
        writeln!(
            output,
            "{}",
            json!({ "jsonrpc": "2.0", "id": id, "result": result })
        )?;
        output.flush()
    };
    for line in io::stdin().lock().lines() {
        let Ok(message) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        match message["method"].as_str() {
            Some("initialize") => {
                if behavior == McpBehavior::Exit {
                    std::process::exit(MCP_EXIT_CODE);
                }
                let secret = std::env::var(MCP_SECRET_ENV).unwrap_or_default();
                eprintln!("starting with secret {secret}");
                answer(
                    &message["id"],
                    json!({
                        "protocolVersion": "2025-06-18",
                        "capabilities": { "tools": {} },
                        "serverInfo": server_info,
                    }),
                )?;
            }
            Some("tools/list") if behavior != McpBehavior::TreeSilent => answer(
                &message["id"],
                json!({ "tools": [{ "name": MCP_TOOL, "description": "Echoes its input." }] }),
            )?,
            _ => {}
        }
    }
    Ok(())
}
