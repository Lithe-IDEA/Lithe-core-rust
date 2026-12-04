use crate::command::Launch;
use crate::running::{find, runs_program};
use lithe_platform::processes::{ProcessRecord, ProcessStart};
use lithe_platform::Platform;

fn record(
    process_id: u32,
    parent: Option<u32>,
    start: u64,
    executable: &str,
    arguments: &[&str],
) -> ProcessRecord {
    ProcessRecord {
        process_id,
        parent_process_id: parent,
        start: ProcessStart {
            key: start,
            unix_ms: Some(start as i64),
        },
        executable: Some(executable.to_string()),
        arguments: arguments
            .iter()
            .map(|argument| argument.to_string())
            .collect(),
    }
}

fn launches() -> Vec<Launch> {
    vec![
        Launch::new("npx", &["-y".into(), "pkg".into()], Platform::Unix).unwrap(),
        Launch::new("/opt/other-server", &[], Platform::Unix).unwrap(),
    ]
}

/// An agent CLI (10) that started `pkg` through a shell (11 → 12 → 13), the
/// other server (14), and a process with a reused parent ID (20).
fn table() -> Vec<ProcessRecord> {
    vec![
        record(1, None, 1, "/sbin/launchd", &["/sbin/launchd"]),
        record(
            10,
            Some(1),
            10,
            "/usr/bin/node",
            &["node", "/opt/agent/cli.js"],
        ),
        record(
            11,
            Some(10),
            11,
            "/bin/sh",
            &["/bin/sh", "-c", "npx -y pkg"],
        ),
        record(
            12,
            Some(11),
            12,
            "/usr/bin/node",
            &["node", "/usr/bin/npx", "-y", "pkg"],
        ),
        record(
            13,
            Some(12),
            13,
            "/usr/bin/node",
            &["node", "/cache/pkg/index.js"],
        ),
        record(
            14,
            Some(10),
            14,
            "/opt/other-server",
            &["/opt/other-server"],
        ),
        // Names 12 as its parent but started before it: 12's ID was reused.
        record(20, Some(12), 5, "/usr/bin/npx", &["npx", "-y", "pkg"]),
    ]
}

#[test]
fn only_the_topmost_process_of_each_server_is_reported() {
    let table = table();
    let found = find(&table, &launches(), &[], Platform::Unix);
    let reported: Vec<(u32, Vec<usize>, Vec<u32>)> = found
        .iter()
        .map(|running| {
            (
                running.process.process_id,
                running.servers.clone(),
                running
                    .descendants
                    .iter()
                    .map(|record| record.process_id)
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        reported,
        vec![
            (20, vec![0], vec![]),
            (11, vec![0], vec![12, 13]),
            (14, vec![1], vec![]),
        ]
    );
}

#[test]
fn excluded_processes_and_their_descendants_are_never_reported() {
    let table = table();
    let found = find(&table, &launches(), &[&table[2]], Platform::Unix);
    let reported: Vec<u32> = found
        .iter()
        .map(|running| running.process.process_id)
        .collect();
    assert_eq!(reported, vec![20, 14]);
}

#[test]
fn a_program_is_known_by_its_executable_or_its_first_words() {
    let table = table();
    let agent = vec!["/opt/agent/cli.js".to_string()];
    assert!(runs_program(&table[1], &agent, Platform::Unix));
    assert!(!runs_program(&table[2], &agent, Platform::Unix));
    let by_name = vec!["/home/me/.local/bin/agent".to_string()];
    let started_by_name = record(30, None, 30, "/opt/agent/2.0/agent", &["agent", "--flag"]);
    assert!(runs_program(&started_by_name, &by_name, Platform::Unix));
    let windows = record(
        40,
        None,
        40,
        r"C:\Program Files\nodejs\node.exe",
        &[
            r#""C:\Program Files\nodejs\node.exe" "C:\Users\me\AppData\Roaming\npm\node_modules\agent\cli.js" --x"#,
        ],
    );
    assert!(runs_program(
        &windows,
        &[r"c:\users\me\appdata\roaming\npm\node_modules\agent\cli.js".to_string()],
        Platform::Windows
    ));
    assert!(runs_program(
        &windows,
        &[r"C:\Program Files\nodejs\NODE.EXE".to_string()],
        Platform::Windows
    ));
    assert!(!runs_program(&windows, &[String::new()], Platform::Windows));
}
