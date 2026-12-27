//! Markdown source edits. Only the host owns the live buffer and undo stack.

use crate::markdown::dialect;
use comrak::{nodes::NodeValue, parse_document, Arena};
use serde::{Deserialize, Serialize};

/// A line window and its selection, relative to source in UTF-16 units.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MarkdownEditRequest {
    /// Read-only context ending at the start of the window.
    #[serde(default)]
    prefix: String,
    source: String,
    selection_start: usize,
    selection_length: usize,
    #[serde(default)]
    crlf: bool,
    /// Query available actions or resolve one explicit formatting action.
    action: Action,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Action {
    Format,
    Bold,
    Italic,
    Strikethrough,
    InlineCode,
    Link,
    Slash,
}

/// One atomic change. Offsets refer to the window before and after replacement.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownEdit {
    action: &'static str,
    replaced_start: usize,
    replaced_length: usize,
    text: String,
    selection_start: usize,
    selection_length: usize,
    /// True for an existing link. Selecting its address must not create an edit.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    select_only: bool,
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn boundary(text: &str, mut offset: usize) -> Option<usize> {
    for (index, ch) in text.char_indices() {
        if offset == 0 {
            return Some(index);
        }
        offset = offset.checked_sub(ch.len_utf16())?;
    }
    (offset == 0).then_some(text.len())
}

fn slash(before: &str, after: &str, caret: usize, crlf: bool) -> Vec<MarkdownEdit> {
    let line = before.rsplit('\n').next().unwrap_or_default();
    let Some((indent, query)) = line.split_once('/') else {
        return vec![];
    };
    if indent.len() > 3
        || !indent.bytes().all(|ch| ch == b' ')
        || !after
            .split('\n')
            .next()
            .unwrap_or_default()
            .trim()
            .is_empty()
        || query.len() > 64
        || !query.chars().all(char::is_alphanumeric)
    {
        return vec![];
    }
    let query = query.to_ascii_lowercase();
    let newline = format!("{}{indent}", if crlf { "\r\n" } else { "\n" });
    let length = units(&query) + 1;
    let start = caret - length;
    let mut result = Vec::new();
    let mut add = |action, aliases: &str, text: String, offset| {
        if aliases
            .split_whitespace()
            .any(|alias| alias.starts_with(&query))
        {
            result.push(MarkdownEdit {
                action,
                replaced_start: start,
                replaced_length: length,
                text,
                selection_start: start + offset,
                selection_length: 0,
                select_only: false,
            });
        }
    };
    for (i, id) in ["h1", "h2", "h3", "h4", "h5", "h6"].into_iter().enumerate() {
        let level = i + 1;
        add(
            id,
            &format!("{id} heading{level} 标题{level}"),
            format!("{} ", "#".repeat(level)),
            level + 1,
        );
    }
    add(
        "table",
        "table 表格",
        format!("|  |  |{newline}| --- | --- |{newline}|  |  |"),
        2,
    );
    add(
        "code",
        "code codeblock 代码块",
        format!("```{newline}{newline}```"),
        3 + units(&newline),
    );
    add("quote", "quote blockquote 引用", "> ".into(), 2);
    // Three dashes can turn the preceding paragraph into a setext heading.
    add(
        "divider",
        "divider hr rule separator 分隔线 分割线 水平线",
        format!("***{newline}"),
        3 + units(&newline),
    );
    add(
        "bulletList",
        "bulletlist bulleted unorderedlist list ul 无序列表 列表 项目符号",
        "- ".into(),
        2,
    );
    add(
        "orderedList",
        "orderedlist numberedlist list ol 有序列表 编号列表 列表",
        "1. ".into(),
        3,
    );
    add(
        "taskList",
        "tasklist todo checklist list 任务列表 待办 清单 列表",
        "- [ ] ".into(),
        6,
    );
    result
}

/// CommonMark trims one padding space on each side of a code span. Use it
/// only when a backtick at the edge would otherwise merge with a delimiter.
fn wrap_code(body: &str, edit: &mut MarkdownEdit, preview: bool) -> bool {
    let longest = if body.contains('`') {
        body.split(|c| c != '`').map(str::len).max().unwrap_or(0)
    } else {
        0
    };
    // Comrak accepts delimiters of at most 80 backticks.
    if longest >= 80 || body.contains(['\r', '\n']) {
        return false;
    }
    let pad = if body.starts_with('`') || body.ends_with('`') {
        " "
    } else {
        ""
    };
    edit.selection_start += longest + 1 + pad.len();
    if !preview {
        let mark = "`".repeat(longest + 1);
        edit.text = format!("{mark}{pad}{body}{pad}{mark}");
    }
    true
}

/// Plan a toolbar or slash action without changing the source. Empty means the
/// context is ineligible, including ambiguous or out-of-window selections.
pub fn markdown_edit_plan(req: MarkdownEditRequest) -> Vec<MarkdownEdit> {
    let source = &req.source;
    if source.len() + req.prefix.len() > 1 << 20 {
        return vec![];
    }
    let Some(start) = boundary(source, req.selection_start) else {
        return vec![];
    };
    let Some(length) = boundary(&source[start..], req.selection_length) else {
        return vec![];
    };
    let end = start + length;
    let slash_items = if req.action == Action::Slash && length == 0 {
        slash(
            &source[..start],
            &source[start..],
            req.selection_start,
            req.crlf,
        )
    } else {
        vec![]
    };
    if req.action == Action::Slash && slash_items.is_empty() {
        return vec![];
    }
    let selected = &source[start..end];
    let body = selected.trim();
    if req.action != Action::Slash
        && (body.is_empty() || body.split('\n').any(|line| line.trim().is_empty()))
    {
        return vec![];
    }
    let left = if req.action == Action::Slash {
        source[..start].rfind('/').unwrap_or(start)
    } else {
        start + selected.len() - selected.trim_start().len()
    };
    let right = if req.action == Action::Slash {
        start
    } else {
        left + body.len()
    };
    let full = format!("{}{source}", req.prefix);
    let from = req.prefix.len() + left;
    let to = req.prefix.len() + right;
    // A line window may end before the closing front matter delimiter.
    // Stay conservative while still inside the leading YAML block.
    if let Some(rest) = full[..from]
        .strip_prefix("---\n")
        .or_else(|| full[..from].strip_prefix("---\r\n"))
    {
        if !rest.lines().any(|line| line == "---") {
            return vec![];
        }
    }
    let lines: Vec<_> = std::iter::once(0)
        .chain(full.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let arena = Arena::new();
    let doc = parse_document(&arena, &full, &dialect());
    let mut link = None;
    let mut strong = false;
    let mut emph = false;
    let mut strike = false;
    for node in doc.descendants() {
        let data = node.data();
        let pos = data.sourcepos;
        let Some(&base) = lines.get(pos.start.line.saturating_sub(1)) else {
            continue;
        };
        let a = base + pos.start.column.saturating_sub(1);
        let b = lines
            .get(pos.end.line.saturating_sub(1))
            .map_or(full.len(), |base| base + pos.end.column);
        if a >= to || b <= from {
            continue;
        }
        match &data.value {
            NodeValue::Code(code) => {
                // Only the entire literal or the entire span can be unwrapped.
                // A partial selection must stay protected like a fenced block.
                if !matches!(req.action, Action::Format | Action::InlineCode)
                    || a < req.prefix.len()
                    || !((a == from && b == to) || (a < from && b > to && body == code.literal))
                {
                    return vec![];
                }
                let Some(span) = full.get(a..b) else {
                    return vec![];
                };
                let mark = "`".repeat(code.num_backticks);
                let Some(raw) = span.strip_prefix(&mark).and_then(|s| s.strip_suffix(&mark)) else {
                    return vec![];
                };
                if raw.contains(['\r', '\n']) {
                    return vec![];
                }
                let offset = units(&full[req.prefix.len()..a]);
                return vec![MarkdownEdit {
                    action: "inlineCode",
                    replaced_start: offset,
                    replaced_length: units(span),
                    text: if req.action == Action::Format {
                        String::new()
                    } else {
                        code.literal.to_string()
                    },
                    selection_start: offset,
                    selection_length: units(&code.literal),
                    select_only: false,
                }];
            }
            NodeValue::CodeBlock(_)
            | NodeValue::HtmlBlock(_)
            | NodeValue::HtmlInline(_)
            | NodeValue::FrontMatter(_)
            | NodeValue::Image(_) => return vec![],
            NodeValue::Link(_) => {
                if a < req.prefix.len() || b > full.len() || a > from || b < to {
                    return vec![];
                }
                link = Some((a - req.prefix.len(), b - req.prefix.len()));
            }
            NodeValue::Strong | NodeValue::Emph | NodeValue::Strikethrough => {
                // Do not take a delimiter from one side of an existing span.
                if (a < from && from < b && b < to) || (from < a && a < to && to < b) {
                    return vec![];
                }
                if matches!(data.value, NodeValue::Strikethrough) {
                    strike |= a + 2 == from && b == to + 2;
                } else if matches!(data.value, NodeValue::Strong) {
                    strong |= a + 2 == from && b == to + 2;
                } else {
                    emph |= a + 1 == from && b == to + 1;
                }
            }
            _ => {}
        }
    }
    if req.action == Action::Slash {
        return if link.is_none() { slash_items } else { vec![] };
    }
    let before = &source[..left];
    if before.ends_with('\\') || body.ends_with('\\') {
        return vec![];
    }
    let start = units(before);
    let len = units(body);
    let mut result = vec![];
    for (kind, action, mark, toggle) in [
        (Action::Bold, "bold", "**", strong),
        (Action::Italic, "italic", "*", emph),
        (Action::Strikethrough, "strikethrough", "~~", strike),
        (Action::InlineCode, "inlineCode", "", false),
        (Action::Link, "link", "", false),
    ] {
        if req.action != Action::Format && req.action != kind {
            continue;
        }
        let mut edit = MarkdownEdit {
            action,
            replaced_start: start,
            replaced_length: len,
            text: String::new(),
            selection_start: start,
            selection_length: len,
            select_only: false,
        };
        if kind == Action::InlineCode {
            if before.ends_with('`')
                || source[right..].starts_with('`')
                || !wrap_code(body, &mut edit, req.action == Action::Format)
            {
                continue;
            }
        } else if kind == Action::Link {
            if let Some((a, b)) = link {
                let Some(raw) = source.get(a..b) else {
                    continue;
                };
                let Some((label, destination)) = raw
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(')'))
                    .and_then(|s| s.split_once("]("))
                else {
                    continue;
                };
                edit.select_only = true;
                edit.selection_start = units(&source[..a]) + units(label) + 3;
                edit.selection_length = units(destination);
            } else {
                if body.contains(['[', ']', '\n']) {
                    continue;
                }
                edit.selection_start = start + len + 3;
                edit.selection_length = 0;
                if req.action != Action::Format {
                    edit.text = format!("[{body}]()");
                }
            }
        } else if toggle {
            // A clipped window or source positions covering non-ASCII text
            // must never allow stripping an unrelated pair of characters.
            let surrounds = |m: &str| before.ends_with(m) && source[right..].starts_with(m);
            if !(surrounds(mark)
                || (kind == Action::Bold && surrounds("__"))
                || (kind == Action::Italic && surrounds("_")))
            {
                continue;
            }
            edit.replaced_start -= mark.len();
            edit.replaced_length += 2 * mark.len();
            edit.selection_start -= mark.len();
            if req.action != Action::Format {
                edit.text = body.to_string();
            }
        } else {
            if kind == Action::Strikethrough
                && (before.ends_with('~')
                    || source[right..].starts_with('~')
                    || body.starts_with('~')
                    || body.ends_with('~'))
            {
                continue;
            }
            edit.selection_start += mark.len();
            if req.action != Action::Format {
                edit.text = format!("{mark}{body}{mark}");
            }
        }
        result.push(edit);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_only_in_blank_prose() {
        for source in [
            "https://host/",
            "src/a",
            "    /",
            "x /",
            "/usr/bin",
            "```\n/",
            "~~~sql\n/",
            "---\n/\n---",
            "/\ttext",
        ] {
            let caret = source.find('/').unwrap() + 1;
            let req = MarkdownEditRequest {
                source: source.into(),
                prefix: String::new(),
                action: Action::Slash,
                selection_start: caret,
                selection_length: 0,
                crlf: false,
            };
            assert!(markdown_edit_plan(req).is_empty(), "{source}");
        }
    }

    #[test]
    fn slash_templates_leave_the_caret_inside() {
        for (query, expected, caret) in [
            ("/code", "```\n\n```", 4),
            ("/引用", "> ", 2),
            ("/标题3", "### ", 4),
            ("/分隔线", "***\n", 4),
            ("/bulleted", "- ", 2),
            ("/有序", "1. ", 3),
            ("/todo", "- [ ] ", 6),
        ] {
            let edits = markdown_edit_plan(MarkdownEditRequest {
                source: query.into(),
                prefix: String::new(),
                action: Action::Slash,
                selection_start: units(query),
                selection_length: 0,
                crlf: false,
            });
            assert_eq!(edits.len(), 1);
            assert_eq!(edits[0].text, expected);
            assert_eq!(edits[0].selection_start, caret);
        }
    }

    #[test]
    fn inline_code_preserves_backticks_and_protects_partial_selections() {
        let plan = |s: &str, start, len| {
            markdown_edit_plan(MarkdownEditRequest {
                source: s.into(),
                prefix: String::new(),
                action: Action::InlineCode,
                selection_start: start,
                selection_length: len,
                crlf: false,
            })
        };
        let wrapped = &plan("`🙂", 0, 3)[0];
        assert_eq!(wrapped.text, "`` `🙂 ``");
        assert_eq!(wrapped.selection_start, 3);
        assert_eq!(plan(&wrapped.text, 3, 3)[0].text, "`🙂");
        assert_eq!(plan("`abc`", 0, 5)[0].text, "abc");
        assert!(plan("`abc`", 1, 2).is_empty());
        assert!(plan("a\nb", 0, 3).is_empty());
    }

    #[test]
    fn links_and_inline_code() {
        let plan = |s: &str, start, len| {
            markdown_edit_plan(MarkdownEditRequest {
                source: s.into(),
                prefix: String::new(),
                action: Action::Link,
                selection_start: start,
                selection_length: len,
                crlf: false,
            })
        };
        assert!(plan("`abc`", 1, 3).is_empty());
        let link = plan("[abc](url)", 1, 3);
        assert!(link[0].select_only);
        assert_eq!((link[0].selection_start, link[0].selection_length), (6, 3));
        assert_eq!(plan(" abc ", 0, 5)[0].text, "[abc]()");
        assert!(plan("🙂", 1, 1).is_empty());
    }
}
