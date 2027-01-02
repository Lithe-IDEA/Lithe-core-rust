//! Conversion of LSP snippets into insertion-ready plain text and tab stops.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Deepest nesting of placeholders that is still read as snippet syntax.
const MAX_DEPTH: usize = 16;
/// Longest text that repeated tab stops may still add to, so that a short
/// snippet cannot expand without bound.
const MAX_REPEATED_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
/// LSP snippet whose placeholders should be reduced to insertion text.
pub struct PlainSnippetRequest {
    /// Snippet in LSP snippet syntax.
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Insertion text of a snippet and the places its tab stops have in it.
pub struct PlainSnippet {
    /// Text without snippet syntax; placeholders keep their default text.
    pub text: String,
    /// Tab stops in the order Tab visits them, the final one last. Empty for a
    /// snippet without tab stops.
    pub stops: Vec<SnippetStop>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// UTF-8 byte range of one tab stop's default text.
pub struct SnippetStop {
    /// First byte.
    pub start: usize,
    /// Byte after the last one.
    pub end: usize,
}

/// Removes snippet control syntax, preserving default placeholder text, and
/// reports where the tab stops are.
pub fn plain_snippet(request: PlainSnippetRequest) -> PlainSnippet {
    let mut parser = Parser {
        rest: &request.value,
        text: String::with_capacity(request.value.len()),
        stops: BTreeMap::new(),
    };
    parser.read(0);
    let Parser {
        text, mut stops, ..
    } = parser;
    let last = stops.remove(&0);
    let mut stops: Vec<SnippetStop> = stops.into_values().collect();
    if let Some(last) = last {
        stops.push(last);
    } else if !stops.is_empty() {
        stops.push(SnippetStop {
            start: text.len(),
            end: text.len(),
        });
    }
    PlainSnippet { text, stops }
}

/// Removes snippet control syntax from `value`, keeping each placeholder's
/// default text.
pub fn snippet_plain_text(value: &str) -> String {
    plain_snippet(PlainSnippetRequest {
        value: value.to_owned(),
    })
    .text
}

struct Parser<'a> {
    rest: &'a str,
    text: String,
    /// The first occurrence of each tab stop, by its number.
    stops: BTreeMap<u32, SnippetStop>,
}

impl Parser<'_> {
    fn next(&mut self) -> Option<char> {
        let character = self.rest.chars().next()?;
        self.rest = &self.rest[character.len_utf8()..];
        Some(character)
    }

    fn take(&mut self, expected: char) -> bool {
        match self.rest.strip_prefix(expected) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    /// The decimal number the rest starts with. One too large for a tab stop
    /// is not a number here, so it stays literal text.
    fn number(&mut self) -> Option<u32> {
        let digits = self.rest.bytes().take_while(u8::is_ascii_digit).count();
        let number = self.rest[..digits].parse().ok()?;
        self.rest = &self.rest[digits..];
        Some(number)
    }

    /// Reads to the end, or inside a placeholder to its closing brace.
    fn read(&mut self, depth: usize) {
        while let Some(character) = self.next() {
            match character {
                '}' if depth > 0 => return,
                '\\' => match self.rest.chars().next() {
                    Some(escaped @ ('$' | '}' | '\\')) => {
                        self.next();
                        self.text.push(escaped);
                    }
                    _ => self.text.push('\\'),
                },
                '$' => self.stop(depth),
                _ => self.text.push(character),
            }
        }
    }

    /// Reads what follows a dollar sign. Variables have no value here, so they
    /// stay as they are written.
    fn stop(&mut self, depth: usize) {
        if let Some(number) = self.number() {
            self.place(number, |_| {});
            return;
        }
        let before = self.rest;
        if depth < MAX_DEPTH && self.take('{') {
            if let Some(number) = self.number() {
                if self.take('}') {
                    self.place(number, |_| {});
                    return;
                }
                if self.take(':') {
                    self.place(number, |parser| parser.read(depth + 1));
                    return;
                }
                if self.take('|') {
                    self.place(number, Self::first_choice);
                    return;
                }
            }
            self.rest = before;
        }
        self.text.push('$');
    }

    /// Writes one occurrence of a tab stop. Only the first is visited; one
    /// without text of its own repeats the text the first has.
    fn place(&mut self, number: u32, write: impl FnOnce(&mut Self)) {
        let start = self.text.len();
        write(self);
        match self.stops.get(&number) {
            Some(first) if self.text.len() == start => {
                if start + (first.end - first.start) <= MAX_REPEATED_BYTES {
                    let repeated = self.text[first.start..first.end].to_owned();
                    self.text.push_str(&repeated);
                }
            }
            Some(_) => {}
            None => {
                let end = self.text.len();
                self.stops.insert(number, SnippetStop { start, end });
            }
        }
    }

    /// Writes the first of the choices of `${1|one,two|}`.
    fn first_choice(&mut self) {
        let mut first = true;
        while let Some(character) = self.next() {
            let character = match character {
                '\\' => match self.rest.chars().next() {
                    Some(escaped @ ('$' | '}' | '\\' | ',' | '|')) => {
                        self.next();
                        escaped
                    }
                    _ => '\\',
                },
                '|' if self.take('}') => return,
                ',' => {
                    first = false;
                    continue;
                }
                _ => character,
            };
            if first {
                self.text.push(character);
            }
        }
    }
}
