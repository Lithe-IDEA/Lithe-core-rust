//! Command lines a user copies into a shell, quoted for the shell each
//! platform opens by default: a POSIX shell (`sh`, `bash`, `zsh`) on Unix
//! and PowerShell on Windows.
//!
//! The text is only shown and copied; nothing here runs it. A program that
//! starts a process passes the arguments themselves, never this text.

use crate::Platform;

/// The characters PowerShell reads as a single quote. Inside a single-quoted
/// string each is escaped by doubling it.
const POWERSHELL_SINGLE_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];

/// One word of a command line for the shell of `platform`, quoted only when
/// the shell would otherwise split, expand or reinterpret it. `None` when the
/// word cannot be carried by a pasted line: it holds a control character, or,
/// for PowerShell, a double quote, which Windows PowerShell 5.1 drops from
/// the arguments it passes to a program.
pub fn quote_word(word: &str, platform: Platform) -> Option<String> {
    if word.chars().any(char::is_control) {
        return None;
    }
    match platform {
        Platform::Unix => Some(if is_plain_posix_word(word) {
            word.to_owned()
        } else {
            format!("'{}'", word.replace('\'', "'\\''"))
        }),
        Platform::Windows => {
            if word.contains('"') {
                return None;
            }
            Some(if is_plain_powershell_word(word) {
                word.to_owned()
            } else {
                let mut quoted = String::with_capacity(word.len() + 2);
                quoted.push('\'');
                for character in word.chars() {
                    if POWERSHELL_SINGLE_QUOTES.contains(&character) {
                        quoted.push(character);
                    }
                    quoted.push(character);
                }
                quoted.push('\'');
                quoted
            })
        }
    }
}

/// A command line that runs `program` with `arguments`, in `directory` when
/// one is given. `None` when any part cannot be carried (see [`quote_word`]).
///
/// On Unix: `cd <directory> && <program> <arguments>`. On Windows, for
/// PowerShell: `Set-Location -LiteralPath <directory>; & <program>
/// <arguments>`; the call operator lets a quoted program path run.
pub fn command_line(
    directory: Option<&str>,
    program: &str,
    arguments: &[String],
    platform: Platform,
) -> Option<String> {
    let mut words = Vec::with_capacity(arguments.len() + 1);
    words.push(match platform {
        Platform::Unix => quote_word(program, platform)?,
        Platform::Windows => format!("& {}", quote_word(program, platform)?),
    });
    for argument in arguments {
        words.push(quote_word(argument, platform)?);
    }
    let run = words.join(" ");
    let Some(directory) = directory else {
        return Some(run);
    };
    let directory = quote_word(directory, platform)?;
    Some(match platform {
        Platform::Unix => format!("cd {directory} && {run}"),
        Platform::Windows => format!("Set-Location -LiteralPath {directory}; {run}"),
    })
}

/// A word a POSIX shell takes literally: letters, digits and `_./:=@%+,-`,
/// not starting with `=` (a `zsh` path expansion) or `%` (a job in some
/// shells). Tildes, globs, braces, quotes and spaces need quoting.
fn is_plain_posix_word(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with(['=', '%'])
        && word.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'_' | b'.' | b'/' | b':' | b'=' | b'@' | b'%' | b'+' | b',' | b'-'
                )
        })
}

/// A word PowerShell passes to a program unchanged: an option or a name of
/// letters, digits, `_` and `-` that starts with a letter after at most two
/// dashes. Anything else is quoted, because PowerShell reads bare words as
/// numbers (`0x10`), variables, splats, script blocks or its stop-parsing
/// token `--%`.
fn is_plain_powershell_word(word: &str) -> bool {
    let name = word
        .strip_prefix("--")
        .or_else(|| word.strip_prefix('-'))
        .unwrap_or(word);
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn posix_quotes_only_what_the_shell_would_change() {
        let unix = Platform::Unix;
        assert_eq!(quote_word("--resume", unix).as_deref(), Some("--resume"));
        assert_eq!(
            quote_word("0a1b-2c:3d.e_f", unix).as_deref(),
            Some("0a1b-2c:3d.e_f")
        );
        assert_eq!(quote_word("", unix).as_deref(), Some("''"));
        assert_eq!(
            quote_word("my project", unix).as_deref(),
            Some("'my project'")
        );
        assert_eq!(quote_word("it's", unix).as_deref(), Some("'it'\\''s'"));
        assert_eq!(quote_word("$(id)", unix).as_deref(), Some("'$(id)'"));
        assert_eq!(quote_word("~/x", unix).as_deref(), Some("'~/x'"));
        assert_eq!(quote_word("=ls", unix).as_deref(), Some("'=ls'"));
        assert_eq!(quote_word("*.rs", unix).as_deref(), Some("'*.rs'"));
        assert_eq!(quote_word("a\\b", unix).as_deref(), Some("'a\\b'"));
        assert_eq!(quote_word("a\nb", unix), None);
    }

    #[test]
    fn powershell_quotes_numbers_variables_and_every_single_quote() {
        let windows = Platform::Windows;
        assert_eq!(quote_word("--resume", windows).as_deref(), Some("--resume"));
        assert_eq!(quote_word("resume", windows).as_deref(), Some("resume"));
        // A bare 0x10 would reach the program as 16.
        assert_eq!(quote_word("0x10", windows).as_deref(), Some("'0x10'"));
        assert_eq!(
            quote_word("$env:PATH", windows).as_deref(),
            Some("'$env:PATH'")
        );
        assert_eq!(quote_word("@args", windows).as_deref(), Some("'@args'"));
        assert_eq!(quote_word("--%", windows).as_deref(), Some("'--%'"));
        assert_eq!(quote_word("it's", windows).as_deref(), Some("'it''s'"));
        assert_eq!(
            quote_word("it\u{2019}s", windows).as_deref(),
            Some("'it\u{2019}\u{2019}s'")
        );
        assert_eq!(quote_word("", windows).as_deref(), Some("''"));
        assert_eq!(quote_word("say \"hi\"", windows), None);
        assert_eq!(quote_word("a\rb", windows), None);
    }

    #[test]
    fn command_lines_change_directory_then_run_the_program() {
        assert_eq!(
            command_line(
                Some("/Users/me/my project"),
                "/usr/local/bin/sample",
                &arguments(&["--resume", "0a1b"]),
                Platform::Unix
            )
            .as_deref(),
            Some("cd '/Users/me/my project' && /usr/local/bin/sample --resume 0a1b")
        );
        assert_eq!(
            command_line(
                Some("C:\\Users\\me\\it's"),
                "C:\\Program Files\\Sample\\sample.exe",
                &arguments(&["resume", "0a1b"]),
                Platform::Windows
            )
            .as_deref(),
            Some(
                "Set-Location -LiteralPath 'C:\\Users\\me\\it''s'; & 'C:\\Program Files\\Sample\\sample.exe' resume '0a1b'"
            )
        );
        assert_eq!(
            command_line(None, "/bin/sample", &arguments(&["a b"]), Platform::Unix).as_deref(),
            Some("/bin/sample 'a b'")
        );
        for platform in Platform::ALL {
            assert_eq!(
                command_line(Some("/tmp/a\nb"), "/bin/sample", &[], platform),
                None
            );
            assert_eq!(
                command_line(None, "/bin/sample", &arguments(&["a\u{1b}b"]), platform),
                None
            );
        }
    }
}
