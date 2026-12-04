use crate::command::{find_program, program_name, variable, words, Launch};
use lithe_platform::Platform;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn a_path_search_finds_the_first_directory_that_holds_the_program() {
    let files = ["/opt/b/server", "/opt/c/server"];
    let found = find_program(
        "server",
        "/home/me",
        Some("/opt/a::/opt/b:/opt/c"),
        None,
        Platform::Unix,
        |candidate| files.contains(&candidate),
    );
    assert_eq!(found, Some(PathBuf::from("/opt/b/server")));
}

#[test]
fn a_command_with_a_separator_is_a_path_from_the_directory() {
    let found = find_program(
        "bin/server",
        "/home/me",
        Some("/opt/a"),
        None,
        Platform::Unix,
        |candidate| candidate == "/home/me/bin/server",
    );
    assert_eq!(found, Some(PathBuf::from("/home/me/bin/server")));
    let absolute = find_program(
        "/usr/bin/server",
        "/home/me",
        None,
        None,
        Platform::Unix,
        |_| true,
    );
    assert_eq!(absolute, Some(PathBuf::from("/usr/bin/server")));
}

#[test]
fn nothing_is_found_without_a_path_or_a_matching_file() {
    assert_eq!(
        find_program("server", "/home/me", None, None, Platform::Unix, |_| true),
        None
    );
    assert_eq!(
        find_program(
            "server",
            "/home/me",
            Some("/opt/a"),
            None,
            Platform::Unix,
            |_| false
        ),
        None
    );
    assert_eq!(
        find_program(
            "  ",
            "/home/me",
            Some("/opt/a"),
            None,
            Platform::Unix,
            |_| true
        ),
        None
    );
}

#[test]
fn windows_tries_each_pathext_extension_in_order() {
    let files = [r"C:\tools\npx.cmd", r"C:\tools\npx.exe"];
    let found = find_program(
        "npx",
        r"C:\Users\me",
        Some(r#""C:\tools";C:\other"#),
        Some(".EXE;.CMD"),
        Platform::Windows,
        |candidate| files.contains(&candidate),
    );
    assert_eq!(found, Some(PathBuf::from(r"C:\tools\npx.exe")));
    let default_pathext = find_program(
        "npx",
        r"C:\Users\me",
        Some(r"C:\tools"),
        None,
        Platform::Windows,
        |candidate| candidate == r"C:\tools\npx.cmd",
    );
    assert_eq!(default_pathext, Some(PathBuf::from(r"C:\tools\npx.cmd")));
}

#[test]
fn windows_takes_a_name_with_an_extension_as_it_is() {
    let found = find_program(
        "server.EXE",
        r"C:\Users\me",
        Some(r"C:\tools"),
        None,
        Platform::Windows,
        |candidate| candidate == r"C:\tools\server.EXE",
    );
    assert_eq!(found, Some(PathBuf::from(r"C:\tools\server.EXE")));
}

#[test]
fn variables_are_found_by_the_system_s_rule_for_names() {
    let environment = BTreeMap::from([("Path".to_string(), "/opt".to_string())]);
    assert_eq!(
        variable(&environment, "PATH", Platform::Windows),
        Some("/opt")
    );
    assert_eq!(variable(&environment, "PATH", Platform::Unix), None);
}

#[test]
fn program_names_drop_directories_and_windows_extensions() {
    assert_eq!(program_name("/usr/local/bin/npx", Platform::Unix), "npx");
    assert_eq!(program_name("npx.cmd", Platform::Unix), "npx.cmd");
    assert_eq!(program_name(r"C:\Tools\NPX.CMD", Platform::Windows), "npx");
    assert_eq!(program_name("C:/Tools/uvx.exe", Platform::Windows), "uvx");
    assert_eq!(program_name(".exe", Platform::Windows), ".exe");
}

#[test]
fn words_split_arguments_and_drop_quotes() {
    assert_eq!(
        words(&strings(&["cmd", "/c", "\"npx -y pkg\""])),
        strings(&["cmd", "/c", "npx", "-y", "pkg"])
    );
}

#[test]
fn a_process_starts_a_server_when_it_ends_with_its_arguments_after_its_program() {
    let launch = Launch::new("npx", &strings(&["-y", "pkg@1"]), Platform::Unix).unwrap();
    // Directly, through the interpreter of a script, and through a shell.
    assert!(launch.launches(&strings(&["npx", "-y", "pkg@1"]), Platform::Unix));
    assert!(launch.launches(
        &strings(&["node", "/usr/local/bin/npx", "-y", "pkg@1"]),
        Platform::Unix
    ));
    assert!(launch.launches(&strings(&["sh", "-c", "npx -y pkg@1"]), Platform::Unix));
    // Other arguments, other programs, or the arguments alone do not.
    assert!(!launch.launches(&strings(&["npx", "-y", "pkg@2"]), Platform::Unix));
    assert!(!launch.launches(&strings(&["uvx", "-y", "pkg@1"]), Platform::Unix));
    assert!(!launch.launches(&strings(&["-y", "pkg@1"]), Platform::Unix));
    assert!(!launch.launches(&strings(&["npx", "-y", "pkg@1", "--extra"]), Platform::Unix));
    // Unix compares exactly.
    assert!(!launch.launches(&strings(&["NPX", "-y", "pkg@1"]), Platform::Unix));
}

#[test]
fn windows_compares_one_command_line_ignoring_case_and_extensions() {
    let launch = Launch::new("npx", &strings(&["-y", "Pkg"]), Platform::Windows).unwrap();
    assert!(launch.launches(
        &strings(&[r#""C:\Program Files\nodejs\NPX.CMD" -y pkg"#]),
        Platform::Windows
    ));
    assert!(launch.launches(
        &strings(&[r#"C:\Windows\system32\cmd.exe /d /s /c "npx -y pkg""#]),
        Platform::Windows
    ));
    assert!(!launch.launches(&strings(&["npx -y other"]), Platform::Windows));
}

#[test]
fn a_server_without_arguments_matches_only_a_command_line_ending_with_its_program() {
    let launch = Launch::new("/opt/bin/server", &[], Platform::Unix).unwrap();
    assert!(launch.launches(&strings(&["/opt/bin/server"]), Platform::Unix));
    assert!(launch.launches(&strings(&["sh", "-c", "server"]), Platform::Unix));
    assert!(!launch.launches(&strings(&["server", "--other"]), Platform::Unix));
    let interpreter = Launch::new("python3", &[], Platform::Unix).unwrap();
    assert!(!interpreter.launches(&strings(&["python3", "app.py"]), Platform::Unix));
}

#[test]
fn a_command_is_one_program_even_with_spaces_in_its_path() {
    let launch = Launch::new(
        r"C:\Program Files\nodejs\npx.cmd",
        &strings(&["-y", "pkg"]),
        Platform::Windows,
    )
    .unwrap();
    assert!(launch.launches(
        &strings(&[r#""C:\Program Files\nodejs\npx.cmd" -y pkg"#]),
        Platform::Windows
    ));
    assert!(launch.launches(
        &strings(&[r#"C:\WINDOWS\system32\cmd.exe /c npx -y pkg"#]),
        Platform::Windows
    ));
    let unix = Launch::new("/home/me/My Tools/server", &[], Platform::Unix).unwrap();
    assert!(unix.launches(&strings(&["/home/me/My Tools/server"]), Platform::Unix));
    assert!(Launch::new("  ", &[], Platform::Unix).is_none());
}
