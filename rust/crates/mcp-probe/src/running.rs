//! Which running processes start a `stdio` server, and which program
//! started them.
//!
//! Each rule reads a table of [`ProcessRecord`]s and nothing else, so it is
//! tested with any table on every build machine; production reads the table
//! with [`lithe_platform::processes::snapshot`].
//!
//! A process starts a server when its command line does by
//! [`Launch::launches`]. A server started through a shell or a launcher
//! such as `npx` is several processes whose command lines all match, so only
//! the topmost of each tree is reported: a process is left out when one of
//! the processes that started it matches one of the same servers. Ending the
//! reported process with its descendants ends the server whole.

use crate::command::{program_name, Launch};
use lithe_platform::processes::{ancestors, descendants, ProcessRecord};
use lithe_platform::Platform;

/// A process that starts one or more servers.
#[derive(Debug)]
pub struct Running<'a> {
    /// The topmost process of its tree that starts the servers.
    pub process: &'a ProcessRecord,
    /// The servers it starts, as indexes into the launches [`find`] got.
    pub servers: Vec<usize>,
    /// The processes it started, and those they started, nearest first.
    pub descendants: Vec<&'a ProcessRecord>,
}

/// The processes of `table` that start one of `launches`, topmost of their
/// trees, in the order of their starts. A process in `excluded`, or started
/// by one, is never reported and never hides another.
pub fn find<'a>(
    table: &'a [ProcessRecord],
    launches: &[Launch],
    excluded: &[&ProcessRecord],
    platform: Platform,
) -> Vec<Running<'a>> {
    let hidden: Vec<&ProcessRecord> = excluded
        .iter()
        .flat_map(|root| std::iter::once(*root).chain(descendants(table, root)))
        .collect();
    let is_hidden = |record: &ProcessRecord| {
        hidden
            .iter()
            .any(|hidden| hidden.process_id == record.process_id && hidden.start == record.start)
    };
    let starts = |record: &ProcessRecord| -> Vec<usize> {
        if is_hidden(record) {
            return Vec::new();
        }
        launches
            .iter()
            .enumerate()
            .filter(|(_, launch)| launch.launches(&record.arguments, platform))
            .map(|(index, _)| index)
            .collect()
    };
    let mut found: Vec<Running<'a>> = table
        .iter()
        .filter_map(|record| {
            let servers = starts(record);
            if servers.is_empty() {
                return None;
            }
            let inside = ancestors(table, record).into_iter().any(|ancestor| {
                starts(ancestor)
                    .iter()
                    .any(|server| servers.contains(server))
            });
            (!inside).then(|| Running {
                process: record,
                servers,
                descendants: descendants(table, record),
            })
        })
        .collect();
    found.sort_by_key(|running| (running.process.start.unix_ms, running.process.process_id));
    found
}

/// Whether `record` runs one of `programs`, each a full path: its executable
/// is one, or one of its first two command-line words (the program, and a
/// script an interpreter runs) is one or names the same program by
/// [`program_name`]. Paths compare exactly on Unix and ignoring ASCII case on
/// Windows.
pub fn runs_program(record: &ProcessRecord, programs: &[String], platform: Platform) -> bool {
    let same = |left: &str, right: &str| match platform {
        Platform::Unix => left == right,
        Platform::Windows => left.eq_ignore_ascii_case(right),
    };
    let executable = record.executable.as_deref();
    let leading = leading_words(&record.arguments, platform, 2);
    programs
        .iter()
        .filter(|program| !program.is_empty())
        .any(|program| {
            let name = program_name(program, platform);
            executable.is_some_and(|executable| same(executable, program))
                || leading
                    .iter()
                    .any(|word| same(word, program) || program_name(word, platform) == name)
        })
}

/// The first `count` words of a command line: the first arguments on Unix;
/// on Windows, whose command line is one string, its first words as Windows
/// splits them, at spaces outside double quotes, quotes removed.
fn leading_words(arguments: &[String], platform: Platform, count: usize) -> Vec<String> {
    if !platform.is_windows() {
        return arguments.iter().take(count).cloned().collect();
    }
    let line = arguments.join(" ");
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut started = false;
    for character in line.chars() {
        match character {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            ' ' | '\t' if !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                    if words.len() == count {
                        return words;
                    }
                }
            }
            character => {
                word.push(character);
                started = true;
            }
        }
    }
    if started && words.len() < count {
        words.push(word);
    }
    words
}
