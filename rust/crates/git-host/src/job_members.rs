//! Exit observation for members of a Windows job being terminated.

use std::io;
use std::mem::{offset_of, size_of, size_of_val};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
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

/// Handles held from before a kill until the processes have finished exiting.
pub(super) struct Members(Vec<OwnedHandle>);

impl Members {
    pub(super) fn capture(job: HANDLE) -> io::Result<Self> {
        let mut handles = Vec::new();
        for pid in process_ids(job)? {
            let pid = u32::try_from(pid).map_err(io::Error::other)?;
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
                    continue; // The member exited between listing and opening it.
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
            if member != 0 {
                handles.push(process);
            }
        }
        Ok(Self(handles))
    }

    pub(super) fn any_running(&mut self) -> io::Result<bool> {
        for handle in &self.0 {
            // SAFETY: the owned process handle has SYNCHRONIZE access. The caller
            // supplies the disposal deadline and polls this nonblocking check.
            match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
                WAIT_OBJECT_0 => (),
                WAIT_TIMEOUT => return Ok(true),
                _ => return Err(io::Error::last_os_error()),
            }
        }
        self.0.clear();
        Ok(false)
    }
}

/// The job's PID list is variable-length and can grow between queries.
fn process_ids(job: HANDLE) -> io::Result<Vec<usize>> {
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
                return Ok(words[offset..offset + count].to_vec());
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
