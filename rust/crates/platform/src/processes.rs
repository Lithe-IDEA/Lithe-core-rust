//! The processes running on this machine, read through each system's own
//! interfaces, and ending processes such a table names.
//!
//! - macOS: libproc (`proc_listallpids`, `proc_pidinfo`, `proc_pidpath`) and
//!   the `KERN_PROCARGS2` sysctl for a process's arguments.
//! - Linux: the `/proc` file system.
//! - Windows: a Tool Help snapshot, `GetProcessTimes`, the image name and
//!   the command line `NtQueryInformationProcess` gives, and
//!   `TerminateProcess`.
//!
//! No other program, such as `ps`, `kill` or `taskkill`, ever runs. A process
//! is named by its ID together with its start ([`ProcessStart`]): a process
//! that ended, and whose ID the system gave to another one, is never taken for
//! the new one, neither when the table links parents to children nor when a
//! process is ended. Other systems have no table here, and every call answers
//! `ErrorKind::Unsupported`.

use std::collections::HashSet;
use std::io;
use std::time::{Duration, Instant};

/// How often [`end`] looks whether the processes it asked to end are gone.
const END_POLL: Duration = Duration::from_millis(20);

/// Most parents [`ancestors`] follows, so a table whose parent links loop,
/// which a racing snapshot can produce, still ends.
pub const MAX_ANCESTORS: usize = 64;

/// When a process started, as its system keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProcessStart {
    /// The start in the system's own unit, exactly as the system reports it
    /// each time: microseconds since 1970 on macOS, clock ticks since boot on
    /// Linux, and 100-nanosecond intervals since 1601 on Windows. Two reads
    /// of one process always give the same key, and only the key is compared.
    pub key: u64,
    /// The start in milliseconds since 1970, for showing; absent when the
    /// system's clock could not be read. On Linux it can differ by a second
    /// between two reads, so it never names a process.
    pub unix_ms: Option<i64>,
}

/// One process of [`snapshot`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessRecord {
    /// The system's process ID.
    pub process_id: u32,
    /// The ID of the process that started it, when the system keeps one.
    /// The parent may have ended since, and its ID may name another process
    /// now; [`ancestors`] and [`descendants`] compare starts to tell.
    pub parent_process_id: Option<u32>,
    /// When it started; with the ID it names this process alone.
    pub start: ProcessStart,
    /// The full path of its executable, when the system shows it.
    pub executable: Option<String>,
    /// Its arguments as the system keeps them: the argument vector, program
    /// first, on macOS and Linux; on Windows, which keeps no vector, the
    /// command line as one entry. Empty when they cannot be read, such as
    /// for another account's process.
    pub arguments: Vec<String>,
}

/// Why [`end`] did not end every process it was given.
#[derive(Debug)]
pub enum EndFailure {
    /// The system refused to signal or terminate a process, such as one of
    /// another account; the others were still asked to end.
    Refused(io::Error),
    /// A process was still running when the time ran out.
    TimedOut,
}

/// Every process of this machine that the system shows this account, in
/// no particular order. A process that ends while the table is read is left
/// out. Processes whose start cannot be read are left out too: without it a
/// process cannot be told apart from a later one with its ID.
pub fn snapshot() -> io::Result<Vec<ProcessRecord>> {
    system::snapshot()
}

/// Whether the process `process_id` that started at `start_key` still runs.
/// A process that exited but that its parent has not collected yet (a
/// zombie) no longer runs.
pub fn is_running(process_id: u32, start_key: u64) -> io::Result<bool> {
    system::is_running(process_id, start_key)
}

/// Whether the record `parent` started `child`: the child names the
/// parent's ID, and the parent started no later than the child. A parent
/// that started later only reuses the ID of the child's real parent. The
/// keys of one system share a unit, so they order the starts exactly.
fn started(parent: &ProcessRecord, child: &ProcessRecord) -> bool {
    child.parent_process_id == Some(parent.process_id)
        && child.process_id != parent.process_id
        && parent.start.key <= child.start.key
}

/// The processes `root` started, and those they started, nearest first.
/// Each is in the table once, whatever loops its parent links hold.
pub fn descendants<'a>(table: &'a [ProcessRecord], root: &ProcessRecord) -> Vec<&'a ProcessRecord> {
    let mut found: Vec<&ProcessRecord> = Vec::new();
    let mut seen = std::collections::BTreeSet::from([root.process_id]);
    let mut next = 0;
    let mut parents = vec![root];
    loop {
        for parent in std::mem::take(&mut parents) {
            for child in table.iter().filter(|child| started(parent, child)) {
                if seen.insert(child.process_id) {
                    found.push(child);
                }
            }
        }
        if next == found.len() {
            return found;
        }
        parents.extend(&found[next..]);
        next = found.len();
    }
}

/// The processes that started `record`, its parent first, at most
/// [`MAX_ANCESTORS`] of them; the chain stops at a parent the table does not
/// show.
pub fn ancestors<'a>(table: &'a [ProcessRecord], record: &ProcessRecord) -> Vec<&'a ProcessRecord> {
    let mut chain: Vec<&ProcessRecord> = Vec::new();
    let mut current = record;
    while chain.len() < MAX_ANCESTORS {
        let Some(parent) = table.iter().find(|parent| started(parent, current)) else {
            break;
        };
        if parent.process_id == record.process_id
            || chain
                .iter()
                .any(|known| known.process_id == parent.process_id)
        {
            break;
        }
        chain.push(parent);
        current = parent;
    }
    chain
}

/// Ends `processes`, each only while it is still the process the record
/// names, and waits until none runs. Unix processes are asked first
/// (`SIGTERM`) and those still running after `grace` are killed
/// (`SIGKILL`); Windows has no request to end, so each is terminated at
/// once. Answers how many were running when [`end`] began.
pub fn end(
    processes: &[&ProcessRecord],
    grace: Duration,
    timeout: Duration,
) -> Result<usize, EndFailure> {
    let deadline = Instant::now() + timeout;
    let mut running: Vec<&ProcessRecord> = Vec::new();
    for process in processes {
        if is_running(process.process_id, process.start.key).map_err(EndFailure::Refused)? {
            running.push(process);
        }
    }
    let count = running.len();
    let mut refused = None;
    for force in [false, true] {
        for process in &running {
            if let Err(error) = system::signal(process.process_id, process.start.key, force) {
                refused.get_or_insert(error);
            }
        }
        let until = if force {
            deadline
        } else {
            deadline.min(Instant::now() + grace)
        };
        running = wait_gone(running, until);
        if running.is_empty() {
            return Ok(count);
        }
    }
    Err(refused.map_or(EndFailure::TimedOut, EndFailure::Refused))
}

/// The processes of `running` still running at `until`, or none as soon as
/// all are gone. A process whose state cannot be read counts as running.
fn wait_gone(mut running: Vec<&ProcessRecord>, until: Instant) -> Vec<&ProcessRecord> {
    loop {
        running.retain(|process| is_running(process.process_id, process.start.key).unwrap_or(true));
        if running.is_empty() || Instant::now() >= until {
            return running;
        }
        std::thread::sleep(END_POLL.min(until.saturating_duration_since(Instant::now())));
    }
}

/// The processes of the Unix session `session`: what its leader started and
/// did not put into a session of its own, in whatever process group it runs.
/// Empty on systems without sessions or without a table here.
pub fn session_members(session: u32) -> Vec<u32> {
    system::sessions()
        .into_iter()
        .filter(|(_, member_session)| *member_session == session)
        .map(|(process_id, _)| process_id)
        .collect()
}

/// The sessions among `sessions` that have a member, from one look at the
/// process table.
pub fn sessions_with_members(sessions: &HashSet<u32>) -> HashSet<u32> {
    system::sessions()
        .into_iter()
        .map(|(_, session)| session)
        .filter(|session| sessions.contains(session))
        .collect()
}

// ---------------------------------------------------------------------------
// What each system's interfaces answer, read without the system. These run
// on every build machine, so the parsing of each system is tested on all of
// them; outside its own system each is only used by the tests.

/// The parent ID, state and start of a Linux `/proc/<pid>/stat` line: the
/// fields after the command name, which ends at the last `)` because the
/// name itself may hold one. Answers `(parent, state, start ticks)`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_linux_stat(line: &str) -> Option<(u32, char, u64)> {
    let after = &line[line.rfind(')')? + 1..];
    let fields: Vec<&str> = after.split_whitespace().collect();
    let state = fields.first()?.chars().next()?;
    let parent = fields.get(1)?.parse().ok()?;
    // `starttime` is field 22 of the line, the 20th after the name.
    let start = fields.get(19)?.parse().ok()?;
    Some((parent, state, start))
}

/// The session ID of a Linux `/proc/<pid>/stat` line, the fourth field after
/// the command name.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_linux_session(line: &str) -> Option<u32> {
    let (_, after_name) = line.rsplit_once(')')?;
    after_name.split_whitespace().nth(3)?.parse().ok()
}

/// The arguments of a `KERN_PROCARGS2` buffer: the argument count, the
/// executable path and its padding, then the arguments, each ending in NUL,
/// followed by the environment, which is never read.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_procargs2(buffer: &[u8]) -> Option<Vec<String>> {
    let count = usize::try_from(i32::from_ne_bytes(buffer.get(..4)?.try_into().ok()?)).ok()?;
    let mut rest = &buffer[4..];
    let path_end = rest.iter().position(|byte| *byte == 0)?;
    rest = &rest[path_end..];
    let first = rest.iter().position(|byte| *byte != 0)?;
    rest = &rest[first..];
    let mut arguments = Vec::with_capacity(count.min(256));
    for _ in 0..count {
        let end = rest
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(rest.len());
        arguments.push(String::from_utf8_lossy(&rest[..end]).into_owned());
        if end >= rest.len() {
            break;
        }
        rest = &rest[end + 1..];
    }
    Some(arguments)
}

/// A Windows `FILETIME` value, 100-nanosecond intervals since 1601, in
/// milliseconds since 1970.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_time_unix_ms(intervals: u64) -> Option<i64> {
    const INTERVALS_PER_MS: u64 = 10_000;
    const UNIX_EPOCH_MS: i64 = 11_644_473_600_000;
    i64::try_from(intervals / INTERVALS_PER_MS)
        .ok()
        .map(|ms| ms - UNIX_EPOCH_MS)
        .filter(|ms| *ms > 0)
}

#[cfg(target_os = "macos")]
mod system {
    use super::{parse_procargs2, ProcessRecord, ProcessStart};
    use std::ffi::c_void;
    use std::io;

    /// The `pbi_status` of a process that exited and was not collected yet.
    const ZOMBIE: u32 = libc::SZOMB;

    /// The BSD record of `pid`, or `None` when it no longer exists. Another
    /// account's process the system does not show is `PermissionDenied`.
    fn bsd_info(pid: libc::pid_t) -> io::Result<Option<libc::proc_bsdinfo>> {
        // SAFETY: an all-zero proc_bsdinfo is a valid value of the plain C struct.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        // SAFETY: the buffer is a live local of exactly `size` bytes.
        let filled = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast::<c_void>(),
                size,
            )
        };
        if filled == size {
            return Ok(Some(info));
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ESRCH) => Ok(None),
            _ => Err(error),
        }
    }

    fn start_of(info: &libc::proc_bsdinfo) -> ProcessStart {
        let key = info
            .pbi_start_tvsec
            .saturating_mul(1_000_000)
            .saturating_add(info.pbi_start_tvusec);
        ProcessStart {
            key,
            unix_ms: i64::try_from(key / 1000).ok(),
        }
    }

    fn all_pids() -> io::Result<Vec<libc::pid_t>> {
        // SAFETY: a null buffer asks for the number of pids.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        if count <= 0 {
            return Err(io::Error::last_os_error());
        }
        // Room for processes started between the two calls.
        let mut pids = vec![0 as libc::pid_t; count as usize + 64];
        let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
        // SAFETY: the buffer is writable for `bytes` bytes.
        let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        if filled <= 0 {
            return Err(io::Error::last_os_error());
        }
        pids.truncate(filled as usize);
        Ok(pids)
    }

    /// `(process ID, session ID)` of every process.
    pub(super) fn sessions() -> Vec<(u32, u32)> {
        all_pids()
            .unwrap_or_default()
            .into_iter()
            .filter(|pid| *pid > 0)
            .filter_map(|pid| {
                // SAFETY: getsid has no memory-safety preconditions.
                let session = unsafe { libc::getsid(pid) };
                (session > 0).then_some((pid as u32, session as u32))
            })
            .collect()
    }

    fn arguments(pid: libc::pid_t) -> Vec<String> {
        let mut argmax_mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
        let mut argmax: libc::c_int = 0;
        let mut argmax_size = std::mem::size_of::<libc::c_int>();
        // SAFETY: the MIB and the output point to live locals of their sizes.
        let read = unsafe {
            libc::sysctl(
                argmax_mib.as_mut_ptr(),
                2,
                (&mut argmax as *mut libc::c_int).cast(),
                &mut argmax_size,
                std::ptr::null_mut(),
                0,
            )
        };
        if read != 0 || argmax <= 0 {
            return Vec::new();
        }
        let mut buffer = vec![0u8; argmax as usize];
        let mut size: libc::size_t = buffer.len();
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        // SAFETY: the buffer is writable for `size` bytes, which the call
        // lowers to the bytes it wrote.
        let read = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if read != 0 {
            return Vec::new();
        }
        buffer.truncate(size);
        parse_procargs2(&buffer).unwrap_or_default()
    }

    fn executable(pid: libc::pid_t) -> Option<String> {
        let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer is writable for its whole length.
        let length =
            unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        (length > 0).then(|| String::from_utf8_lossy(&buffer[..length as usize]).into_owned())
    }

    pub(super) fn snapshot() -> io::Result<Vec<ProcessRecord>> {
        let mut table = Vec::new();
        for pid in all_pids()?.into_iter().filter(|pid| *pid > 0) {
            // A process that ended meanwhile, or that the system does not
            // show this account, is left out.
            let Ok(Some(info)) = bsd_info(pid) else {
                continue;
            };
            if info.pbi_status == ZOMBIE {
                continue;
            }
            table.push(ProcessRecord {
                process_id: pid as u32,
                parent_process_id: (info.pbi_ppid > 0).then_some(info.pbi_ppid),
                start: start_of(&info),
                executable: executable(pid),
                arguments: arguments(pid),
            });
        }
        Ok(table)
    }

    pub(super) fn is_running(process_id: u32, start_key: u64) -> io::Result<bool> {
        let Ok(pid) = libc::pid_t::try_from(process_id) else {
            return Ok(false);
        };
        Ok(bsd_info(pid)?
            .is_some_and(|info| info.pbi_status != ZOMBIE && start_of(&info).key == start_key))
    }

    pub(super) fn signal(process_id: u32, start_key: u64, force: bool) -> io::Result<()> {
        super::unix_signal(process_id, start_key, force, is_running)
    }
}

#[cfg(target_os = "linux")]
mod system {
    use super::{parse_linux_session, parse_linux_stat, ProcessRecord, ProcessStart};
    use std::fs;
    use std::io;

    /// The parent, state and start of `pid`, or `None` once it is gone.
    fn stat(pid: u32) -> io::Result<Option<(u32, char, u64)>> {
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(line) => Ok(parse_linux_stat(&line)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            // A process that ends while it is read answers ESRCH.
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// `(process ID, session ID)` of every process.
    pub(super) fn sessions() -> Vec<(u32, u32)> {
        fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
            .filter_map(|pid| {
                let line = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
                Some((pid, parse_linux_session(&line)?))
            })
            .collect()
    }

    /// Whether a `/proc` state is a process that no longer runs: a zombie
    /// or one being collected.
    fn ended(state: char) -> bool {
        matches!(state, 'Z' | 'X' | 'x')
    }

    /// Seconds since 1970 at boot, from `/proc/stat`.
    fn boot_seconds() -> Option<i64> {
        fs::read_to_string("/proc/stat")
            .ok()?
            .lines()
            .find_map(|line| line.strip_prefix("btime "))
            .and_then(|value| value.trim().parse().ok())
    }

    fn clock_ticks() -> Option<i64> {
        // SAFETY: sysconf has no preconditions.
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        (ticks > 0).then_some(ticks as i64)
    }

    fn arguments(pid: u32) -> Vec<String> {
        let Ok(bytes) = fs::read(format!("/proc/{pid}/cmdline")) else {
            return Vec::new();
        };
        let bytes = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
        if bytes.is_empty() {
            return Vec::new();
        }
        bytes
            .split(|byte| *byte == 0)
            .map(|argument| String::from_utf8_lossy(argument).into_owned())
            .collect()
    }

    pub(super) fn snapshot() -> io::Result<Vec<ProcessRecord>> {
        let boot = boot_seconds();
        let ticks = clock_ticks();
        let mut table = Vec::new();
        for entry in fs::read_dir("/proc")? {
            let Some(pid) = entry?
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(Some((parent, state, start))) = stat(pid) else {
                continue;
            };
            if ended(state) {
                continue;
            }
            let unix_ms = boot.zip(ticks).and_then(|(boot, ticks)| {
                let start = i64::try_from(start).ok()?;
                Some(boot * 1000 + start * 1000 / ticks)
            });
            table.push(ProcessRecord {
                process_id: pid,
                parent_process_id: (parent > 0).then_some(parent),
                start: ProcessStart {
                    key: start,
                    unix_ms,
                },
                executable: fs::read_link(format!("/proc/{pid}/exe"))
                    .ok()
                    .map(|path| path.to_string_lossy().into_owned()),
                arguments: arguments(pid),
            });
        }
        Ok(table)
    }

    pub(super) fn is_running(process_id: u32, start_key: u64) -> io::Result<bool> {
        Ok(stat(process_id)?.is_some_and(|(_, state, start)| !ended(state) && start == start_key))
    }

    pub(super) fn signal(process_id: u32, start_key: u64, force: bool) -> io::Result<()> {
        super::unix_signal(process_id, start_key, force, is_running)
    }
}

/// Signals `process_id` while it is still the process that started at
/// `start_key`: `SIGTERM`, or `SIGKILL` when `force`. A process already gone
/// is no failure. The check and the signal are two calls, so a process that
/// ends between them and whose ID is given to a new process in that instant
/// could be signalled; the system offers no call that does both.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn unix_signal(
    process_id: u32,
    start_key: u64,
    force: bool,
    is_running: fn(u32, u64) -> io::Result<bool>,
) -> io::Result<()> {
    if !is_running(process_id, start_key)? {
        return Ok(());
    }
    let Ok(pid) = libc::pid_t::try_from(process_id) else {
        return Ok(());
    };
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: kill has no memory-safety preconditions; a positive pid names
    // one process.
    if unsafe { libc::kill(pid, signal) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ESRCH) => Ok(()),
        _ => Err(error),
    }
}

#[cfg(windows)]
mod system {
    use super::{windows_time_unix_ms, ProcessRecord, ProcessStart};
    use std::io;
    use windows_sys::Wdk::System::Threading::{
        NtQueryInformationProcess, ProcessCommandLineInformation,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
        STATUS_BUFFER_OVERFLOW, STATUS_BUFFER_TOO_SMALL, STATUS_INFO_LENGTH_MISMATCH,
        UNICODE_STRING, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
        WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };

    /// Longest command line read, in bytes: Windows allows 32767 UTF-16
    /// units.
    const MAX_COMMAND_LINE_BYTES: u32 = 64 * 1024 + 64;

    /// An open process handle, closed when dropped.
    struct Process(HANDLE);

    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by `open` and is closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    /// Opens `process_id` with `access`, or `None` when no such process
    /// exists.
    fn open(process_id: u32, access: u32) -> io::Result<Option<Process>> {
        // SAFETY: OpenProcess has no memory-safety preconditions.
        let handle = unsafe { OpenProcess(access, 0, process_id) };
        if !handle.is_null() {
            return Ok(Some(Process(handle)));
        }
        // SAFETY: GetLastError reads this thread's last error.
        let code = unsafe { GetLastError() };
        if code == ERROR_INVALID_PARAMETER {
            return Ok(None);
        }
        Err(io::Error::from_raw_os_error(code as i32))
    }

    fn creation(process: &Process) -> io::Result<u64> {
        let mut times = [FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        }; 4];
        let [creation, exit, kernel, user] = &mut times;
        // SAFETY: the handle is open and each out-pointer is a live FILETIME.
        if unsafe { GetProcessTimes(process.0, creation, exit, kernel, user) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((u64::from(times[0].dwHighDateTime) << 32) | u64::from(times[0].dwLowDateTime))
    }

    /// Whether the process behind the handle has exited.
    fn exited(process: &Process) -> bool {
        // SAFETY: the handle is open with SYNCHRONIZE access.
        unsafe { WaitForSingleObject(process.0, 0) == WAIT_OBJECT_0 }
    }

    fn image(process: &Process) -> Option<String> {
        let mut buffer = vec![0u16; 32_768];
        let mut size = buffer.len() as u32;
        // SAFETY: the buffer holds `size` UTF-16 units, which the call
        // lowers to the units it wrote.
        let read = unsafe {
            QueryFullProcessImageNameW(
                process.0,
                PROCESS_NAME_WIN32,
                buffer.as_mut_ptr(),
                &mut size,
            )
        };
        (read != 0).then(|| String::from_utf16_lossy(&buffer[..size as usize]))
    }

    fn command_line(process: &Process) -> Option<String> {
        let mut length: u32 = 0;
        // SAFETY: a zero-length request only reports the length needed.
        let status = unsafe {
            NtQueryInformationProcess(
                process.0,
                ProcessCommandLineInformation,
                std::ptr::null_mut(),
                0,
                &mut length,
            )
        };
        if !matches!(
            status,
            STATUS_INFO_LENGTH_MISMATCH | STATUS_BUFFER_TOO_SMALL | STATUS_BUFFER_OVERFLOW
        ) || length == 0
            || length > MAX_COMMAND_LINE_BYTES
        {
            return None;
        }
        // Aligned for the UNICODE_STRING the buffer starts with.
        let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
        // SAFETY: the buffer is writable for at least `length` bytes.
        let status = unsafe {
            NtQueryInformationProcess(
                process.0,
                ProcessCommandLineInformation,
                buffer.as_mut_ptr().cast(),
                length,
                &mut length,
            )
        };
        if status != 0 {
            return None;
        }
        // SAFETY: on success the buffer starts with a UNICODE_STRING whose
        // text lies inside the same buffer, `Length` bytes long.
        unsafe {
            let text = &*(buffer.as_ptr().cast::<UNICODE_STRING>());
            if text.Buffer.is_null() {
                return Some(String::new());
            }
            let units = std::slice::from_raw_parts(text.Buffer, usize::from(text.Length) / 2);
            Some(String::from_utf16_lossy(units))
        }
    }

    /// Windows has no Unix sessions; a job holds what a process started.
    pub(super) fn sessions() -> Vec<(u32, u32)> {
        Vec::new()
    }

    pub(super) fn snapshot() -> io::Result<Vec<ProcessRecord>> {
        // SAFETY: CreateToolhelp32Snapshot has no memory-safety preconditions.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = Process(snapshot);
        // SAFETY: an all-zero PROCESSENTRY32W is a valid value of the C struct.
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut entries = Vec::new();
        // SAFETY: the snapshot handle is open and the entry is a live local
        // with `dwSize` set.
        let mut available = unsafe { Process32FirstW(snapshot.0, &mut entry) };
        while available != 0 {
            entries.push((entry.th32ProcessID, entry.th32ParentProcessID));
            // SAFETY: as for Process32FirstW.
            available = unsafe { Process32NextW(snapshot.0, &mut entry) };
        }
        let mut table = Vec::new();
        for (process_id, parent) in entries {
            if process_id == 0 {
                continue;
            }
            let Ok(Some(process)) = open(
                process_id,
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            ) else {
                continue;
            };
            let Ok(key) = creation(&process) else {
                continue;
            };
            if exited(&process) {
                continue;
            }
            table.push(ProcessRecord {
                process_id,
                parent_process_id: (parent != 0).then_some(parent),
                start: ProcessStart {
                    key,
                    unix_ms: windows_time_unix_ms(key),
                },
                executable: image(&process),
                arguments: command_line(&process).into_iter().collect(),
            });
        }
        Ok(table)
    }

    pub(super) fn is_running(process_id: u32, start_key: u64) -> io::Result<bool> {
        let Some(process) = open(
            process_id,
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
        )?
        else {
            return Ok(false);
        };
        Ok(creation(&process)? == start_key && !exited(&process))
    }

    /// Terminates the process while it is the one that started at
    /// `start_key`. The check and the termination use one handle, which
    /// keeps the process's ID from being reused in between.
    pub(super) fn signal(process_id: u32, start_key: u64, _force: bool) -> io::Result<()> {
        let Some(process) = open(
            process_id,
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
        )?
        else {
            return Ok(());
        };
        if creation(&process)? != start_key || exited(&process) {
            return Ok(());
        }
        // SAFETY: the handle is open with PROCESS_TERMINATE access.
        if unsafe { TerminateProcess(process.0, 1) } == 0 && !exited(&process) {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod system {
    use super::ProcessRecord;
    use std::io;

    fn unsupported() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "This system has no process table Lithe reads",
        )
    }

    pub(super) fn sessions() -> Vec<(u32, u32)> {
        Vec::new()
    }

    pub(super) fn snapshot() -> io::Result<Vec<ProcessRecord>> {
        Err(unsupported())
    }

    pub(super) fn is_running(_: u32, _: u64) -> io::Result<bool> {
        Err(unsupported())
    }

    pub(super) fn signal(_: u32, _: u64, _: bool) -> io::Result<()> {
        Err(unsupported())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(process_id: u32, parent: Option<u32>, start_ms: i64) -> ProcessRecord {
        ProcessRecord {
            process_id,
            parent_process_id: parent,
            start: ProcessStart {
                key: start_ms as u64,
                unix_ms: Some(start_ms),
            },
            executable: None,
            arguments: Vec::new(),
        }
    }

    #[test]
    fn a_linux_session_is_read_after_the_parenthesized_name() {
        let line = "4242 (my (odd) name) S 1 4240 4241 34816 4242 4194560 0";
        assert_eq!(parse_linux_session(line), Some(4241));
        assert_eq!(parse_linux_session("4242 (cut"), None);
    }

    #[test]
    fn descendants_follow_parent_links_nearest_first() {
        let table = vec![
            record(1, None, 0),
            record(10, Some(1), 100),
            record(11, Some(10), 200),
            record(12, Some(11), 300),
            record(13, Some(10), 250),
            record(20, Some(1), 120),
        ];
        let ids: Vec<u32> = descendants(&table, &table[1])
            .iter()
            .map(|record| record.process_id)
            .collect();
        assert_eq!(ids, [11, 13, 12]);
    }

    #[test]
    fn a_reused_parent_id_links_no_child() {
        // Process 30 names 10 as its parent, but the 10 in the table started
        // long after 30: it reuses the ID of 30's real, ended parent.
        let table = vec![record(10, Some(1), 5_000), record(30, Some(10), 1_000)];
        assert!(descendants(&table, &table[0]).is_empty());
        assert!(ancestors(&table, &table[1]).is_empty());
    }

    #[test]
    fn ancestors_end_at_a_missing_parent_and_survive_loops() {
        let table = vec![
            record(10, Some(1), 100),
            record(11, Some(10), 200),
            record(12, Some(11), 300),
        ];
        let ids: Vec<u32> = ancestors(&table, &table[2])
            .iter()
            .map(|record| record.process_id)
            .collect();
        assert_eq!(ids, [11, 10]);
        // A racing snapshot can link two processes to each other.
        let looped = vec![record(40, Some(41), 100), record(41, Some(40), 100)];
        assert_eq!(ancestors(&looped, &looped[0]).len(), 1);
        assert_eq!(descendants(&looped, &looped[0]).len(), 1);
    }

    #[test]
    fn linux_stat_lines_give_parent_state_and_start() {
        let line = "4242 (node (mcp) x) S 4200 4242 4200 0 -1 4194304 1 0 0 0 3 1 0 0 20 0 7 0 987654 1000 100";
        assert_eq!(parse_linux_stat(line), Some((4200, 'S', 987_654)));
        assert_eq!(parse_linux_stat("4242 (cut"), None);
        assert_eq!(parse_linux_stat("4242 (short) S 1 2"), None);
    }

    #[test]
    fn procargs2_buffers_give_the_arguments_without_the_environment() {
        let mut buffer = 3i32.to_ne_bytes().to_vec();
        buffer.extend_from_slice(b"/usr/local/bin/node\0\0\0\0");
        buffer.extend_from_slice(b"node\0/opt/server.js\0--stdio\0");
        buffer.extend_from_slice(b"SECRET=value\0");
        assert_eq!(
            parse_procargs2(&buffer),
            Some(vec![
                "node".to_string(),
                "/opt/server.js".to_string(),
                "--stdio".to_string()
            ])
        );
        assert_eq!(parse_procargs2(&[1, 0]), None);
    }

    #[test]
    fn windows_file_times_convert_to_unix_milliseconds() {
        // 2026-01-01T00:00:00Z.
        let intervals = (1_767_225_600_000u64 + 11_644_473_600_000) * 10_000;
        assert_eq!(windows_time_unix_ms(intervals), Some(1_767_225_600_000));
        assert_eq!(windows_time_unix_ms(0), None);
    }
}
