//! Injection selectors match scope paths from the outermost scope inwards.
//! Top-level alternatives carry their own left or right priority.

use regex::Regex;
use std::{iter::Peekable, sync::LazyLock};

pub(super) enum Selector {
    Path(Vec<String>),
    Not(Box<Selector>),
    All(Vec<Selector>),
    Any(Vec<Selector>),
}

impl Selector {
    pub fn parse(source: &str) -> Vec<(i8, Self)> {
        static TOKEN: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"[LR]:|[\w.:][\w.:\-]*|[,|\-()]").unwrap());
        let mut words = TOKEN.find_iter(source).map(|m| m.as_str()).peekable();
        let mut parts = Vec::new();
        while let Some(&word) = words.peek() {
            let priority = match word {
                "L:" => -1,
                "R:" => 1,
                _ => 0,
            };
            if priority != 0 {
                words.next();
            }
            parts.push((priority, Self::conjunction(&mut words, 0)));
            if words.next() != Some(",") {
                break;
            }
        }
        parts
    }

    fn conjunction<'a>(words: &mut Peekable<impl Iterator<Item = &'a str>>, depth: usize) -> Self {
        let mut terms = Vec::new();
        while let Some(term) = Self::operand(words, depth) {
            terms.push(term);
        }
        Self::All(terms)
    }

    fn operand<'a>(
        words: &mut Peekable<impl Iterator<Item = &'a str>>,
        depth: usize,
    ) -> Option<Self> {
        if depth > 64 {
            return None;
        }
        match *words.peek()? {
            "-" => {
                words.next();
                Some(match Self::operand(words, depth + 1) {
                    Some(term) => Self::Not(Box::new(term)),
                    None => Self::Any(Vec::new()),
                })
            }
            "(" => {
                words.next();
                let mut terms = vec![Self::conjunction(words, depth + 1)];
                while matches!(words.peek(), Some(&"|" | &",")) {
                    words.next();
                    terms.push(Self::conjunction(words, depth + 1));
                }
                words.next_if_eq(&")");
                Some(Self::Any(terms))
            }
            "," | "|" | ")" => None,
            _ => {
                let mut path = Vec::new();
                while let Some(word) = words.next_if(|s| !matches!(*s, "-" | "(" | ")" | "|" | ","))
                {
                    path.push(word.to_owned());
                }
                Some(Self::Path(path))
            }
        }
    }

    pub fn applies(&self, scopes: &[std::sync::Arc<str>]) -> bool {
        match self {
            Self::Path(path) => {
                let mut scopes = scopes.iter();
                path.iter().all(|name| {
                    scopes.any(|s| {
                        s.strip_prefix(name.as_str())
                            .is_some_and(|tail| tail.is_empty() || tail.starts_with('.'))
                    })
                })
            }
            Self::Not(term) => !term.applies(scopes),
            Self::All(terms) => terms.iter().all(|t| t.applies(scopes)),
            Self::Any(terms) => terms.iter().any(|t| t.applies(scopes)),
        }
    }
}
