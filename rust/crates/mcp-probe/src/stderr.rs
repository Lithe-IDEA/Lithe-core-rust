//! A short summary of what a server wrote to its standard error, without
//! the values of its variables.
//!
//! What a server writes there is its own text and may quote anything it was
//! given, the values of its environment variables included. A summary is
//! therefore made only on request, never logged, and:
//!
//! 1. starts at the first full line: when the tail starts in the middle of
//!    what the server wrote, its first line is dropped, so a value cut in
//!    two by the start of the tail cannot show in part;
//! 2. drops terminal escape sequences and every control character but line
//!    breaks;
//! 3. replaces each value it is given with [`REDACTED`]: a value of at least
//!    [`WORD_VALUE_BYTES`] bytes wherever it occurs, a shorter one only where
//!    it stands as a whole word, between characters that are not letters,
//!    digits or `_`, so that a short value such as `1` does not cut every
//!    number apart;
//! 4. keeps the last [`MAX_LINES`] lines that are not blank, each cut to
//!    [`MAX_LINE_CHARS`] characters, at most [`MAX_BYTES`] bytes together.
//!
//! The values are replaced before anything is cut, so no cut can leave part
//! of one. Text a server read from elsewhere, such as a file, is not known
//! here and is not replaced.

/// What stands where a value was.
pub const REDACTED: &str = "[redacted]";
/// Values shorter than this many bytes are replaced only as whole words.
pub const WORD_VALUE_BYTES: usize = 4;
/// Most lines a summary keeps.
pub const MAX_LINES: usize = 8;
/// Longest line a summary keeps, in characters.
pub const MAX_LINE_CHARS: usize = 256;
/// Most bytes a summary keeps.
pub const MAX_BYTES: usize = 2048;

/// The summary of a server's standard error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The kept lines, joined with `\n`.
    pub text: String,
    /// Whether anything the tail held was left out or cut.
    pub truncated: bool,
}

/// The summary of `tail`, the end of a server's standard error, with each of
/// `secrets` replaced; `cut` says the tail starts in the middle of what the
/// server wrote. `None` when no line is left.
pub fn summarize(tail: &[u8], cut: bool, secrets: &[&str]) -> Option<Summary> {
    let mut text = String::from_utf8_lossy(tail).into_owned();
    let mut truncated = cut;
    if cut {
        text = match text.find('\n') {
            Some(end) => text[end + 1..].to_string(),
            None => String::new(),
        };
    }
    let mut text = strip_controls(&text);
    let mut secrets: Vec<&str> = secrets
        .iter()
        .copied()
        .filter(|secret| !secret.is_empty())
        .collect();
    // Longer values first, so a value that holds a shorter one is replaced
    // whole.
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    for secret in secrets {
        text = replace(&text, secret);
    }
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if lines.len() > MAX_LINES {
        truncated = true;
    }
    let mut kept: Vec<String> = Vec::new();
    let mut bytes = 0;
    for line in lines.iter().rev().take(MAX_LINES) {
        let line = line.trim_end();
        let mut short: String = line.chars().take(MAX_LINE_CHARS).collect();
        if short.len() < line.len() {
            short.push('…');
            truncated = true;
        }
        if bytes + short.len() + 1 > MAX_BYTES {
            truncated = true;
            break;
        }
        bytes += short.len() + 1;
        kept.push(short);
    }
    if kept.is_empty() {
        return None;
    }
    kept.reverse();
    Some(Summary {
        text: kept.join("\n"),
        truncated,
    })
}

/// `text` without terminal escape sequences (`ESC [` … final byte, and
/// `ESC` with one more character) and without control characters other than
/// `\n`; a tab becomes a space.
fn strip_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\u{1b}' => {
                if characters.peek() == Some(&'[') {
                    characters.next();
                    for next in characters.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&next) {
                            break;
                        }
                    }
                } else {
                    characters.next();
                }
            }
            '\n' => out.push('\n'),
            '\t' => out.push(' '),
            character if character.is_control() => {}
            character => out.push(character),
        }
    }
    out
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// `text` with `secret` replaced as [`summarize`] describes.
fn replace(text: &str, secret: &str) -> String {
    if secret.len() >= WORD_VALUE_BYTES {
        return text.replace(secret, REDACTED);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut before: Option<char> = None;
    while let Some(at) = rest.find(secret) {
        let head = &rest[..at];
        let after = rest[at + secret.len()..].chars().next();
        let previous = head.chars().next_back().or(before);
        let whole = !previous.is_some_and(is_word) && !after.is_some_and(is_word);
        out.push_str(head);
        if whole {
            out.push_str(REDACTED);
        } else {
            out.push_str(secret);
        }
        before = secret.chars().next_back();
        rest = &rest[at + secret.len()..];
    }
    out.push_str(rest);
    out
}
