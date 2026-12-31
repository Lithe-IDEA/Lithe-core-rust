//! Local language servers that `SystemProcessLauncher` starts.

use crate::support::{OutputWatch, TempDir, DEADLINE, FIXTURE};
use lithe_lsp_transport::process::{
    LspProcessHandle, LspProcessLauncher, LspProcessSpec, SystemProcessLauncher,
};
use lithe_platform_tests::Mode;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// A launched server that is disposed when the test ends, also when an
/// assertion fails first.
struct Server {
    handle: Arc<dyn LspProcessHandle>,
    output: OutputWatch,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.handle.close_input();
        let _ = self.handle.dispose(DEADLINE);
    }
}

fn launch(
    executable: PathBuf,
    arguments: &[&str],
    directory: &TempDir,
    environment: BTreeMap<String, String>,
) -> Server {
    let streams = SystemProcessLauncher
        .launch(LspProcessSpec {
            executable,
            remote_commands: Vec::new(),
            remote_executable: None,
            remote_path_prepend: Vec::new(),
            arguments: arguments
                .iter()
                .map(|argument| argument.to_string())
                .collect(),
            working_directory: directory.path().to_path_buf(),
            environment,
        })
        .expect("launch the language server");
    Server {
        handle: streams.handle,
        output: OutputWatch::new(streams.output),
    }
}

/// A server whose process starts the actual runtime, like a launcher script.
fn launch_parent(directory: &TempDir) -> Server {
    let server = launch(
        PathBuf::from(FIXTURE),
        &[Mode::Parent.name()],
        directory,
        BTreeMap::new(),
    );
    server.output.ready();
    server
}

#[test]
fn closing_server_output_drains_unread_bytes_after_the_root_exits() {
    use std::io::Read;
    use std::time::Instant;
    let directory = TempDir::new("lithe lsp queued pipes");
    let streams = SystemProcessLauncher
        .launch(LspProcessSpec {
            remote_commands: Vec::new(),
            remote_executable: None,
            remote_path_prepend: Vec::new(),
            executable: PathBuf::from(FIXTURE),
            arguments: vec![Mode::Burst.name().into(), "31".into(), "13".into()],
            working_directory: directory.path().to_path_buf(),
            environment: BTreeMap::new(),
        })
        .unwrap();
    // Hold both readers back until the child has finished writing.
    let deadline = Instant::now() + DEADLINE;
    while streams.handle.exit_status().is_none() && Instant::now() < deadline {
        std::thread::yield_now();
    }
    let status = streams.handle.exit_status();
    streams.handle.dispose(DEADLINE).unwrap();
    assert_eq!(status, Some(Some(0)));
    streams.handle.close_output().unwrap();
    streams.handle.close_output().unwrap();
    for (mut reader, expected) in [
        (streams.output, vec![b'O'; 31]),
        (streams.errors, vec![b'E'; 13]),
    ] {
        let mut bytes = Vec::new();
        let mut small = [0; 3];
        loop {
            let count = reader.read(&mut small).unwrap();
            if count == 0 {
                break;
            }
            bytes.extend_from_slice(&small[..count]);
        }
        assert_eq!(bytes, expected);
    }
}

#[test]
fn closing_server_output_releases_readers_while_the_writer_is_alive() {
    let directory = TempDir::new("lithe lsp held pipes");
    let server = launch(
        PathBuf::from(FIXTURE),
        &[Mode::Hold.name()],
        &directory,
        BTreeMap::new(),
    );
    server.output.ready();
    server.handle.close_output().unwrap();
    server
        .output
        .wait_closed("a writer outside the tree must not keep the reader blocked");
    assert!(server.handle.exit_status().is_none());
    server.handle.close_output().unwrap();
}

#[test]
fn terminating_a_language_server_ends_the_processes_it_started() {
    let directory = TempDir::new("lithe lsp terminate");
    let server = launch_parent(&directory);

    server.handle.terminate();

    // The runtime shares the output pipe, so the stream closes only once the
    // runtime is gone too, not just the process that started it.
    server
        .output
        .wait_closed("terminating the server should end the process it started");
    assert!(server.handle.take_termination_failure().is_none());
    server
        .handle
        .dispose(DEADLINE)
        .expect("a terminated server is disposed");
}

#[test]
fn disposing_a_language_server_ends_the_processes_it_started() {
    let directory = TempDir::new("lithe lsp dispose");
    let server = launch_parent(&directory);

    server
        .handle
        .dispose(DEADLINE)
        .expect("every process of the server ends");

    server
        .output
        .wait_closed("disposing the server should end the process it started");
    assert!(server.handle.exit_status().is_some());
}

#[cfg(windows)]
fn disable_debug_privilege_for_test_thread() -> impl Drop {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Security::{
            AdjustTokenPrivileges, ImpersonateSelf, LookupPrivilegeValueW, RevertToSelf,
            SecurityImpersonation, SE_DEBUG_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
        },
        System::Threading::{GetCurrentThread, OpenThreadToken},
    };

    struct RestoreThreadIdentity;
    impl Drop for RestoreThreadIdentity {
        fn drop(&mut self) {
            // SAFETY: the guard stays on the test thread that called ImpersonateSelf.
            assert_ne!(
                unsafe { RevertToSelf() },
                0,
                "restore the test thread identity"
            );
        }
    }

    // SAFETY: only the current test thread uses this copy of its process token.
    unsafe {
        assert_ne!(
            ImpersonateSelf(SecurityImpersonation),
            0,
            "copy the test identity"
        );
        let restore = RestoreThreadIdentity;
        let mut raw = std::ptr::null_mut();
        assert_ne!(
            OpenThreadToken(GetCurrentThread(), TOKEN_ADJUST_PRIVILEGES, 1, &mut raw),
            0
        );
        let token = OwnedHandle::from_raw_handle(raw);
        let mut change = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };
        assert_ne!(
            LookupPrivilegeValueW(
                std::ptr::null(),
                SE_DEBUG_NAME,
                &mut change.Privileges[0].Luid
            ),
            0
        );
        // Zero attributes disable the privilege; it can already be absent on a standard runner.
        assert_ne!(
            AdjustTokenPrivileges(
                token.as_raw_handle(),
                0,
                &change,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut()
            ),
            0
        );
        restore
    }
}

#[cfg(windows)]
#[test]
fn disposal_recovers_after_a_helper_denies_reopening_its_handle() {
    check_restricted_helper_disposal(Mode::Parent);
}

#[cfg(windows)]
#[test]
fn disposal_rechecks_a_restricted_helper_after_its_parent_exits() {
    check_restricted_helper_disposal(Mode::Abandon);
}

#[cfg(windows)]
fn check_restricted_helper_disposal(mode: Mode) {
    use std::mem::size_of;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_ACCESS_DENIED, ERROR_SUCCESS, WAIT_OBJECT_0},
        Security::{
            Authorization::{SetSecurityInfo, SE_KERNEL_OBJECT},
            InitializeAcl, ACL, ACL_REVISION, DACL_SECURITY_INFORMATION,
        },
        Storage::FileSystem::WRITE_DAC,
        System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE,
        },
    };

    let directory = TempDir::new("lithe lsp restricted helper");
    let server = launch(
        PathBuf::from(FIXTURE),
        &[mode.name()],
        &directory,
        BTreeMap::new(),
    );
    let pid = server.output.ready();
    // Change permissions only on this disposable child. Keep an independent exit witness
    // open through both disposals, as a debugger or process monitor can do.
    // SAFETY: the owned fixture handle and initialized ACL remain valid for each call.
    let helper = unsafe {
        let raw = OpenProcess(WRITE_DAC | PROCESS_SYNCHRONIZE, 0, pid);
        assert!(
            !raw.is_null(),
            "open the test helper: {}",
            std::io::Error::last_os_error()
        );
        // SAFETY: OpenProcess transferred ownership. The empty ACL occupies one ACL header.
        let handle = OwnedHandle::from_raw_handle(raw);
        let mut acl = ACL::default();
        assert_ne!(
            InitializeAcl(&mut acl, size_of::<ACL>() as u32, ACL_REVISION),
            0
        );
        assert_eq!(
            SetSecurityInfo(
                raw,
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &acl,
                std::ptr::null()
            ),
            ERROR_SUCCESS
        );
        handle
    };
    // Elevated CI runners can bypass a process DACL with SeDebugPrivilege. Exercise
    // both the access check and the real cleanup with the same unprivileged observer.
    let _identity = disable_debug_privilege_for_test_thread();
    // SAFETY: OpenProcess returns an owned handle on success.
    unsafe {
        let reopened = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        if !reopened.is_null() {
            drop(OwnedHandle::from_raw_handle(reopened));
            panic!("the test helper still grants observation access");
        }
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(ERROR_ACCESS_DENIED as i32)
        );
    }
    if mode == Mode::Abandon {
        // Reap the launcher first so dispose must observe the restricted
        // helper itself, without an earlier terminate call to prime the job.
        let deadline = std::time::Instant::now() + DEADLINE;
        while server.handle.exit_status().is_none() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(server.handle.exit_status(), Some(Some(0)));
        server.handle.dispose(DEADLINE).expect("dispose the helper");
    } else {
        server.handle.terminate();
    }
    // SAFETY: helper remains open with SYNCHRONIZE access throughout this bounded wait.
    assert_eq!(
        unsafe { WaitForSingleObject(helper.as_raw_handle(), DEADLINE.as_millis() as u32) },
        WAIT_OBJECT_0
    );
    server
        .output
        .wait_closed("the server and its restricted helper exit");
    server
        .handle
        .dispose(DEADLINE)
        .expect("disposal rechecks the exited tree");
    server
        .handle
        .dispose(DEADLINE)
        .expect("disposal stays idempotent");
}

#[cfg(windows)]
mod batch {
    //! `cmd.exe` scripts that start the actual language server.

    use super::{launch, TempDir, FIXTURE};
    use lithe_platform_tests::{Mode, ECHO_FILE_ENV};
    use std::collections::BTreeMap;

    /// Variable through which a test script finds the fixture program.
    const FIXTURE_ENV: &str = "LITHE_TEST_FIXTURE";

    fn script(directory: &TempDir, name: &str, mode: Mode) -> std::path::PathBuf {
        let path = directory.path().join(name);
        std::fs::write(
            &path,
            format!("@echo off\r\n\"%{FIXTURE_ENV}%\" {} %*\r\n", mode.name()),
        )
        .expect("batch script");
        path
    }

    #[test]
    fn batch_language_server_preserves_spaced_paths_and_shell_metacharacters() {
        let directory = TempDir::new("lithe lsp batch");
        // The script forwards `%*` to a native Windows program, which parses
        // the command line the way a real native language server does.
        let executable = script(&directory, "scripted server.cmd", Mode::EchoArguments);
        let echo_file = directory.path().join("arguments.txt");
        let arguments = [
            "workspace&echo_injected",
            "percent%PATH%value",
            "bang!value",
            "caret^value",
            "paren(value)",
            "quoted\"value",
            r"C:\workspace data\",
        ];
        let server = launch(
            executable,
            &arguments,
            &directory,
            BTreeMap::from([
                (FIXTURE_ENV.to_string(), FIXTURE.to_string()),
                (
                    ECHO_FILE_ENV.to_string(),
                    echo_file.to_string_lossy().into_owned(),
                ),
            ]),
        );
        server.handle.close_input();
        server
            .output
            .wait_closed("the script and the program it starts should exit");

        let echoed = std::fs::read_to_string(&echo_file).expect("echoed arguments");
        assert_eq!(echoed, arguments.join("\n"));
    }

    #[test]
    fn terminating_a_batch_language_server_ends_the_process_it_started() {
        let directory = TempDir::new("lithe lsp batch tree");
        let executable = script(&directory, "holding server.cmd", Mode::Hold);
        let server = launch(
            executable,
            &[],
            &directory,
            BTreeMap::from([(FIXTURE_ENV.to_string(), FIXTURE.to_string())]),
        );
        server.output.ready();

        server.handle.terminate();

        // The program holds the stdout pipe; it closes only once that program
        // is gone too, not just the cmd.exe that started it.
        server
            .output
            .wait_closed("terminating the server should end the process its script started");
    }
}
