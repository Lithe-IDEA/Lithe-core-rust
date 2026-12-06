//! Exit observation for members of a Windows job being terminated.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::mem::{offset_of, size_of, size_of_val};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Foundation::{
        ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, ERROR_NO_MORE_FILES, HANDLE,
        INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
        JobObjects::{
            IsProcessInJob, JobObjectBasicProcessIdList, QueryInformationJobObject,
            JOBOBJECT_BASIC_PROCESS_ID_LIST,
        },
        Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE,
        },
    },
};

/// Keep acquired handles and retry only the members whose observation failed.
#[derive(Default)]
pub(super) struct Members {
    handles: Vec<OwnedHandle>,
    /// None until the job was sealed and listed. Each remaining PID may have a
    /// handle that pins its identity but grants no right to wait for its exit.
    pending: Option<BTreeMap<u32, Option<OwnedHandle>>>,
    last_error: Option<io::Error>,
}

impl Members {
    /// Killing the job must still proceed if observation fails. The next disposal
    /// reports its own observation result, including the original OS error if it fails.
    pub(super) fn observe_before_kill(
        &mut self,
        job: HANDLE,
        seal: impl FnOnce() -> io::Result<()>,
    ) {
        self.last_error = self.capture(job, seal).err();
    }

    fn capture(&mut self, job: HANDLE, seal: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        let retry = self.pending.is_some();
        let pending = match &mut self.pending {
            Some(ids) => ids,
            None => {
                seal()?;
                self.pending.insert(
                    process_ids(job)?
                        .into_iter()
                        .map(|pid| (pid, None))
                        .collect(),
                )
            }
        };
        let mut failure = None;
        pending.retain(|&pid, pin| match open_member(job, pid) {
            Ok(Some(handle)) => {
                self.handles.push(handle);
                false
            }
            Ok(None) => false,
            Err(error) => {
                if !retry {
                    // A zero-access handle pins the PID without asking for the denied
                    // observation rights. A later snapshot can then identify this process.
                    // SAFETY: a successful OpenProcess transfers ownership to us.
                    unsafe {
                        let raw = OpenProcess(0, 0, pid);
                        if !raw.is_null() {
                            *pin = Some(OwnedHandle::from_raw_handle(raw));
                        }
                    }
                }
                failure.get_or_insert(error);
                true
            }
        });
        if let Some(error) = failure {
            if retry {
                // A monitor can hold an exited process object open under its original ACL.
                // Recheck the live OS process list even if reopening the PID is still denied.
                retain_live_pids(pending)?;
            } else {
                // Check the sealed job again with the identity pins held. A process that
                // reused a departing member's PID before it was pinned is outside this job.
                let current: BTreeSet<_> = process_ids(job)?.into_iter().collect();
                pending.retain(|pid, _| current.contains(pid));
            }
            if !pending.is_empty() {
                return Err(error);
            }
        }
        Ok(())
    }

    pub(super) fn any_running(&mut self) -> io::Result<bool> {
        if let Some(error) = &self.last_error {
            // Concurrent disposal checks must all see an incomplete observation.
            // observe_before_kill replaces it when the next attempt rechecks the job.
            return Err(match error.raw_os_error() {
                Some(code) => io::Error::from_raw_os_error(code),
                None => io::Error::new(error.kind(), error.to_string()),
            });
        }
        for handle in &self.handles {
            // SAFETY: the owned process handle has SYNCHRONIZE access. The caller
            // supplies the disposal deadline and polls this nonblocking check.
            match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
                WAIT_OBJECT_0 => (),
                WAIT_TIMEOUT => return Ok(true),
                _ => return Err(io::Error::last_os_error()),
            }
        }
        self.handles.clear();
        Ok(false)
    }
}

fn open_member(job: HANDLE, pid: u32) -> io::Result<Option<OwnedHandle>> {
    // SAFETY: open a non-inheritable handle for identity and exit checks only.
    let raw = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    if raw.is_null() {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            return Ok(None); // The member exited between listing and opening it.
        }
        return Err(error);
    }
    // SAFETY: OpenProcess returned an owned, non-null handle.
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut member = 0;
    // SAFETY: both handles are live, and member is a writable BOOL. Recheck
    // membership on the handle so a reused PID never makes us wait on another job.
    if unsafe { IsProcessInJob(process.as_raw_handle(), job, &mut member) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((member != 0).then_some(process))
}

/// Check presence without opening a process under its DACL. A failed snapshot
/// proves nothing; in that case leave every unresolved PID available for retry.
fn retain_live_pids(pending: &mut BTreeMap<u32, Option<OwnedHandle>>) -> io::Result<()> {
    // SAFETY: the successful snapshot is owned here, and the entry has the required size.
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = OwnedHandle::from_raw_handle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = BTreeSet::new();
        let mut available = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while available != 0 {
            if pending.contains_key(&entry.th32ProcessID) {
                found.insert(entry.th32ProcessID);
            }
            available = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
            return Err(error);
        }
        pending.retain(|pid, _| found.contains(pid));
        Ok(())
    }
}

/// The job's PID list is variable-length and can grow between queries.
fn process_ids(job: HANDLE) -> io::Result<Vec<u32>> {
    let mut words = vec![0usize; 16];
    let offset = offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList) / size_of::<usize>();
    loop {
        let bytes = u32::try_from(size_of_val(words.as_slice())).map_err(io::Error::other)?;
        // SAFETY: the word buffer has the alignment and space for the header and inline PIDs.
        let ok = unsafe {
            QueryInformationJobObject(
                job,
                JobObjectBasicProcessIdList,
                words.as_mut_ptr().cast(),
                bytes,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_MORE_DATA as i32) {
                return Err(error);
            }
        } else {
            // SAFETY: the successful query initialized the header in the aligned buffer.
            let list = unsafe { &*words.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() };
            if list.NumberOfProcessIdsInList == list.NumberOfAssignedProcesses {
                let count = list.NumberOfProcessIdsInList as usize;
                return words[offset..offset + count]
                    .iter()
                    .map(|&pid| u32::try_from(pid).map_err(io::Error::other))
                    .collect();
            }
        }
        // Grow geometrically even if membership changed during the query. The API takes
        // a DWORD buffer size; fail before allocating a buffer it cannot accept.
        bytes
            .checked_mul(2)
            .ok_or_else(|| io::Error::other("Job process list too large"))?;
        words
            .try_reserve_exact(words.len())
            .map_err(io::Error::other)?;
        words.resize(words.len() * 2, 0);
    }
}
