//! The members of Unix sessions: what a session leader started and did not put
//! into a session of its own.
//!
//! macOS answers through libproc (`proc_listallpids`) and `getsid`, Linux
//! through the `/proc` file system. No other program, such as `ps`, ever
//! runs. Windows has no sessions; a job object holds what a process started.

use std::collections::HashSet;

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

/// The session ID of a Linux `/proc/<pid>/stat` line, the fourth field after
/// the command name, which ends at the last `)` because the name itself may
/// hold one. Tested on every build machine.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_linux_session(line: &str) -> Option<u32> {
    let (_, after_name) = line.rsplit_once(')')?;
    after_name.split_whitespace().nth(3)?.parse().ok()
}

#[cfg(target_os = "macos")]
mod system {
    /// `(process ID, session ID)` of every process.
    pub(super) fn sessions() -> Vec<(u32, u32)> {
        // SAFETY: a null buffer asks for the number of pids.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        if count <= 0 {
            return Vec::new();
        }
        // Room for processes started between the two calls.
        let mut pids = vec![0 as libc::pid_t; count as usize + 64];
        let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
        // SAFETY: the buffer is writable for `bytes` bytes.
        let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        pids.truncate(usize::try_from(filled).unwrap_or(0));
        pids.into_iter()
            .filter(|pid| *pid > 0)
            .filter_map(|pid| {
                // SAFETY: getsid has no memory-safety preconditions.
                let session = unsafe { libc::getsid(pid) };
                (session > 0).then_some((pid as u32, session as u32))
            })
            .collect()
    }
}

#[cfg(target_os = "linux")]
mod system {
    use super::parse_linux_session;
    use std::fs;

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
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod system {
    /// Windows has no Unix sessions, and other systems no table here.
    pub(super) fn sessions() -> Vec<(u32, u32)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linux_session_is_read_after_the_parenthesized_name() {
        let line = "4242 (my (odd) name) S 1 4240 4241 34816 4242 4194560 0";
        assert_eq!(parse_linux_session(line), Some(4241));
        assert_eq!(parse_linux_session("4242 (cut"), None);
    }
}
