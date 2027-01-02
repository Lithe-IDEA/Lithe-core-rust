//! Snippets a plugin declares in `contributes.snippets`, offered as completion
//! items without a backend.

use crate::providers::{completion, invalid};
use lithe_protocol::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const MAX_SNIPPETS: usize = 512;
const MAX_LANGUAGES: usize = 32;
const MAX_PREFIX_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 256;
const MAX_BODY_BYTES: usize = 16 * 1024;
/// Completion item kind `Snippet` and insert text format `Snippet` of LSP.
const KIND_SNIPPET: u64 = 15;
const FORMAT_SNIPPET: u64 = 2;

/// One snippet: what the user types, and the text it becomes.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Snippet {
    /// The word that offers the snippet.
    prefix: String,
    /// Text in LSP snippet syntax.
    body: String,
    /// Shown next to the prefix in the completion list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    /// Language IDs the snippet is offered in.
    languages: Vec<String>,
}

impl Snippet {
    fn valid(&self) -> bool {
        let line = |value: &str, limit: usize| {
            (1..=limit).contains(&value.chars().count()) && !value.chars().any(char::is_control)
        };
        line(&self.prefix, MAX_PREFIX_CHARS)
            && !self.prefix.contains(char::is_whitespace)
            && !self.body.is_empty()
            && self.body.len() <= MAX_BODY_BYTES
            && self
                .description
                .as_ref()
                .is_none_or(|text| line(text, MAX_DESCRIPTION_CHARS))
            && (1..=MAX_LANGUAGES).contains(&self.languages.len())
            && self
                .languages
                .iter()
                .all(|language| line(language, MAX_PREFIX_CHARS))
    }

    fn serves(&self, language: &str) -> bool {
        self.languages
            .iter()
            .any(|served| served.eq_ignore_ascii_case(language))
    }

    /// The UTF-16 length of what is typed of the prefix at the end of `line`,
    /// 0 on an empty place where every snippet fits, or `None` when what is
    /// typed there is something else.
    fn typed(&self, line: &str) -> Option<usize> {
        let longest = line
            .char_indices()
            .rev()
            .take(self.prefix.chars().count())
            .filter(|(start, first)| {
                let before = line[..*start].chars().next_back();
                !(word(*first) && before.is_some_and(word))
                    && starts_with_ignoring_case(&self.prefix, &line[*start..])
            })
            .last();
        match longest {
            Some((start, _)) => Some(line[start..].encode_utf16().count()),
            None => line
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace)
                .then_some(0),
        }
    }
}

fn word(character: char) -> bool {
    character == '_' || character.is_alphanumeric()
}

fn starts_with_ignoring_case(value: &str, start: &str) -> bool {
    let mut value = value.chars().flat_map(char::to_lowercase);
    start
        .chars()
        .flat_map(char::to_lowercase)
        .all(|expected| value.next() == Some(expected))
}

/// Validates the `snippets` section of a manifest's contributions.
pub fn validate(snippets: &[Snippet]) -> Result<(), &'static str> {
    if snippets.len() > MAX_SNIPPETS {
        return Err("A plugin contributes at most 512 snippets");
    }
    if !snippets.iter().all(Snippet::valid) {
        return Err("Invalid contributed snippet");
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    #[serde(rename = "languageID")]
    language_id: String,
    line: u32,
    /// UTF-16 column of the caret.
    character: u32,
    /// Text of the line before the caret.
    line_prefix: String,
    /// Snippet lists in the order they are offered.
    sources: Vec<Vec<Snippet>>,
}

/// The snippets that fit what is typed before the caret, as the completion
/// items a provider could have answered. Lines after the first are indented
/// like the line the snippet is inserted in.
pub(crate) fn completions(value: Value) -> Result<Value, CoreError> {
    let request: Request = serde_json::from_value(value)
        .map_err(|_| invalid("Invalid snippet completion request."))?;
    if request.sources.iter().any(|list| validate(list).is_err()) {
        return Err(invalid("Invalid snippet completion request."));
    }
    let code = request.line_prefix.trim_start_matches([' ', '\t']);
    let indent = &request.line_prefix[..request.line_prefix.len() - code.len()];
    let mut items = Vec::new();
    for snippet in request.sources.iter().flatten() {
        if !snippet.serves(&request.language_id) {
            continue;
        }
        let Some(typed) = snippet.typed(&request.line_prefix) else {
            continue;
        };
        let Some(start) = u32::try_from(typed)
            .ok()
            .and_then(|typed| request.character.checked_sub(typed))
        else {
            return Err(invalid("The caret lies before the text that precedes it."));
        };
        let body = snippet
            .body
            .replace("\r\n", "\n")
            .replace('\n', &format!("\n{indent}"));
        let mut item = json!({
            "label": snippet.prefix, "kind": KIND_SNIPPET, "insertTextFormat": FORMAT_SNIPPET,
            "textEdit": { "range": {
                "start": { "line": request.line, "character": start },
                "end": { "line": request.line, "character": request.character },
            }, "newText": body },
        });
        if let Some(description) = &snippet.description {
            item["detail"] = json!(description);
        }
        items.push(item);
    }
    completion(Value::Array(items))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(line: &str, snippets: Value) -> Vec<Value> {
        let character = line.encode_utf16().count();
        let answer = completions(json!({
            "languageID": "Sample", "line": 3, "character": character, "linePrefix": line, "sources": [snippets],
        }))
        .unwrap();
        answer["items"].as_array().unwrap().clone()
    }

    #[test]
    fn a_snippet_replaces_what_is_typed_of_its_prefix() {
        let snippets = json!([
            {"prefix":"for","body":"for ${1:i} {\n\t$0\n}","description":"Loop","languages":["sample"]},
            {"prefix":"for-each","body":"each","languages":["sample","other"]},
            {"prefix":"other","body":"x","languages":["other"]},
        ]);
        let items = offered("  😀 Fo", snippets.clone());
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["label"], "for");
        assert_eq!(items[0]["detail"], "Loop");
        assert_eq!(items[0]["insertTextFormat"], 2);
        let edit = &items[0]["textEdit"];
        assert_eq!(edit["newText"], "for ${1:i} {\n  \t$0\n  }");
        assert_eq!(edit["range"]["start"], json!({"line":3,"character":5}));
        assert_eq!(edit["range"]["end"], json!({"line":3,"character":7}));

        let labels = |line: &str| {
            offered(line, snippets.clone())
                .iter()
                .map(|item| item["label"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(labels("for-e"), ["for-each"]);
        assert_eq!(labels(""), ["for", "for-each"]);
        assert_eq!(labels("a "), ["for", "for-each"]);
        // The middle of another word and a member access are other completions.
        assert_eq!(labels("befor"), [""; 0]);
        assert_eq!(labels("value."), [""; 0]);
    }

    #[test]
    fn a_snippet_names_its_languages_and_has_a_body() {
        let base = json!({"prefix":"for","body":"x","languages":["sample"]});
        let check = |patch: Value| {
            let mut value = base.clone();
            value
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            serde_json::from_value::<Snippet>(value).is_ok_and(|snippet| snippet.valid())
        };
        assert!(check(json!({})));
        for patch in [
            json!({"prefix":""}),
            json!({"prefix":"two words"}),
            json!({"prefix":"x".repeat(65)}),
            json!({"body":""}),
            json!({"body":"x".repeat(MAX_BODY_BYTES + 1)}),
            json!({"description":"two\nlines"}),
            json!({"languages":[]}),
            json!({"languages":["bad\u{0}"]}),
            json!({"scope":"sample"}),
        ] {
            assert!(!check(patch.clone()), "{patch}");
        }
    }
}
