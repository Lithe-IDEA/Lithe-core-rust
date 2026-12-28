//! The rules a check and the process list share about a `stdio` server's
//! command: where a `PATH` search finds its program, and whether a running
//! process's command line is one that starts it.
//!
//! Both rules take a [`Platform`], so each system's rule is tested on every
//! build machine; production passes [`Platform::HOST`].
//!
//! A process starts a server when its command line ends with the server's
//! arguments and, before them, names the server's program:
//!
//! - Both command lines are compared as words: each argument split at
//!   whitespace, without double quotes. Windows keeps a process's command
//!   line as one string, and a CLI may start a server through a shell, as
//!   `cmd /c "npx -y server"` or `sh -c "npx -y server"`; read as words, all
//!   of these end the same way.
//! - The program is compared by its name: the last part of its path, and on
//!   Windows without a `PATHEXT` extension and ignoring case, as a `PATH`
//!   search finds it. A script started through its interpreter names the
//!   script, as `node /usr/local/bin/npx -y server` does. A path with
//!   spaces splits into words too, and its last word still ends with the
//!   program's name; a program whose own name has a space is therefore not
//!   recognized.
//! - A server without arguments matches only a command line whose last word
//!   names its program, so a server that is a bare interpreter does not match
//!   every process of that interpreter.
//! - Words compare exactly on Unix and ignoring ASCII case on Windows.
//!
//! No server, program or CLI is known by name.

use lithe_platform::Platform;
use std::path::PathBuf;

/// `PATHEXT` when the environment has none, as Windows starts with.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// The environment variables a lookup reads, found by name as the system
/// compares names: exactly on Unix, ignoring case on Windows.
pub fn variable<'a>(
    environment: impl IntoIterator<Item = (&'a String, &'a String)>,
    name: &str,
    platform: Platform,
) -> Option<&'a str> {
    environment
        .into_iter()
        .find(|(key, _)| match platform {
            Platform::Unix => key.as_str() == name,
            Platform::Windows => key.eq_ignore_ascii_case(name),
        })
        .map(|(_, value)| value.as_str())
}

/// Where the program `command` is, as a `PATH` search finds it from
/// `directory`, or `None` when there is none.
///
/// - A command with a path separator is a path, relative to `directory`
///   unless absolute.
/// - Any other command is looked for in each directory of `path`, in order.
/// - On Windows a name without one of `pathext`'s extensions (default
///   `.COM;.EXE;.BAT;.CMD`) is looked for with each of them, in order; a
///   name that has one is looked for as it is.
///
/// `is_file` says whether a candidate is a file; production passes the
/// file system's answer.
pub fn find_program(
    command: &str,
    directory: &str,
    path: Option<&str>,
    pathext: Option<&str>,
    platform: Platform,
    is_file: impl Fn(&str) -> bool,
) -> Option<PathBuf> {
    let command = command.trim();
    if command.is_empty() || command.contains('\0') {
        return None;
    }
    let extensions = extensions(command, pathext, platform);
    let candidates: Vec<String> = if has_separator(command, platform) {
        let base = if lithe_platform::paths::is_absolute_path(command, platform) {
            command.to_string()
        } else {
            lithe_platform::paths::join_native(directory, command, platform)
        };
        extensions
            .iter()
            .map(|ext| format!("{base}{ext}"))
            .collect()
    } else {
        let separator = if platform.is_windows() { ';' } else { ':' };
        path.unwrap_or_default()
            .split(separator)
            .map(|entry| entry.trim().trim_matches('"'))
            .filter(|entry| !entry.is_empty())
            .flat_map(|entry| {
                extensions.iter().map(move |ext| {
                    format!(
                        "{}{ext}",
                        lithe_platform::paths::join_native(entry, command, platform)
                    )
                })
            })
            .collect()
    };
    candidates
        .into_iter()
        .find(|candidate| is_file(candidate))
        .map(PathBuf::from)
}

fn has_separator(command: &str, platform: Platform) -> bool {
    command.contains('/') || (platform.is_windows() && command.contains('\\'))
}

/// The suffixes a lookup appends to `command`: none on Unix; on Windows none
/// when the name already has an executable extension, else each of
/// `pathext`'s.
fn extensions(command: &str, pathext: Option<&str>, platform: Platform) -> Vec<String> {
    if !platform.is_windows() {
        return vec![String::new()];
    }
    let known = pathext_list(pathext);
    let name = last_part(command, platform).to_ascii_lowercase();
    if known.iter().any(|ext| name.ends_with(ext.as_str())) {
        return vec![String::new()];
    }
    known
}

fn pathext_list(pathext: Option<&str>) -> Vec<String> {
    pathext
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(DEFAULT_PATHEXT)
        .split(';')
        .map(|ext| ext.trim().to_ascii_lowercase())
        .filter(|ext| ext.starts_with('.') && ext.len() > 1)
        .collect()
}

fn last_part(word: &str, platform: Platform) -> &str {
    let separators: &[char] = if platform.is_windows() {
        &['/', '\\']
    } else {
        &['/']
    };
    word.rsplit(separators).next().unwrap_or(word)
}

/// The name a program is compared by: the last part of its path; on
/// Windows lowercase and without a final `PATHEXT` extension.
pub fn program_name(word: &str, platform: Platform) -> String {
    let name = last_part(word, platform);
    if !platform.is_windows() {
        return name.to_string();
    }
    let name = name.to_ascii_lowercase();
    pathext_list(None)
        .iter()
        .find_map(|ext| name.strip_suffix(ext.as_str()))
        .filter(|stem| !stem.is_empty())
        .map_or(name.clone(), str::to_string)
}

/// The words a command line is compared by: each argument split at
/// whitespace, without double quotes.
pub fn words(arguments: &[String]) -> Vec<String> {
    arguments
        .iter()
        .flat_map(|argument| {
            argument
                .replace('"', " ")
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// A `stdio` server's command line, as [`Launch::launches`] compares
/// process command lines with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    program: String,
    arguments: Vec<String>,
}

impl Launch {
    /// The command line of a server that runs the program `command`, as
    /// [`find_program`] finds it, with `arguments`; `None` when `command` is
    /// blank.
    pub fn new(command: &str, arguments: &[String], platform: Platform) -> Option<Self> {
        let command = command.trim();
        if command.is_empty() {
            return None;
        }
        Some(Self {
            program: program_name(command, platform),
            arguments: words(arguments),
        })
    }

    /// Whether a process whose arguments are `process_arguments` (its
    /// argument vector, or on Windows its command line as one entry) starts
    /// this server, by the rule of the module.
    pub fn launches(&self, process_arguments: &[String], platform: Platform) -> bool {
        let process = words(process_arguments);
        if process.len() <= self.arguments.len() {
            return false;
        }
        let split = process.len() - self.arguments.len();
        let (before, after) = process.split_at(split);
        let same = |left: &String, right: &String| match platform {
            Platform::Unix => left == right,
            Platform::Windows => left.eq_ignore_ascii_case(right),
        };
        if !after.iter().zip(&self.arguments).all(|(a, b)| same(a, b)) {
            return false;
        }
        let names = |word: &String| program_name(word, platform) == self.program;
        if self.arguments.is_empty() {
            before.last().is_some_and(names)
        } else {
            before.iter().any(names)
        }
    }
}
