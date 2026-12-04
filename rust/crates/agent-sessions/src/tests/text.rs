//! Index terms and search queries.

use crate::text::{
    index_terms, match_expression, preview, snippet, Snippet, MAX_QUERY_TERMS, PREVIEW_CHARS,
    SNIPPET_AFTER_CHARS, SNIPPET_BEFORE_CHARS,
};

#[test]
fn unspaced_runs_become_pairs_and_a_last_character() {
    assert_eq!(index_terms("今天去公园 ABC"), "今天 天去 去公 公园 园 abc");
    assert_eq!(index_terms("中"), "中");
    assert_eq!(index_terms("こんにちは"), "こん んに にち ちは は");
    assert_eq!(index_terms("한국어"), "한국 국어 어");
    assert_eq!(index_terms("用Rust写代码"), "用 rust 写代 代码 码");
    assert_eq!(index_terms(""), "");
    assert_eq!(index_terms("..., !!!"), "");
}

#[test]
fn queries_match_pairs_exactly_and_words_as_prefixes() {
    assert_eq!(
        match_expression("数据库").as_deref(),
        Some(r#""数据" "据库""#)
    );
    assert_eq!(match_expression("中").as_deref(), Some(r#""中"*"#));
    assert_eq!(
        match_expression("Connect to DB").as_deref(),
        Some(r#""connect"* "to"* "db"*"#)
    );
    assert_eq!(match_expression("db DB Db").as_deref(), Some(r#""db"*"#));
    assert_eq!(match_expression("!!!"), None);
    assert_eq!(match_expression(""), None);
}

#[test]
fn query_syntax_never_reaches_the_index() {
    assert_eq!(
        match_expression(r#"foo" OR bar*"#).as_deref(),
        Some(r#""foo"* "or"* "bar"*"#)
    );
    assert_eq!(
        match_expression("NEAR(a b) -c ^d col:e").as_deref(),
        Some(r#""near"* "a"* "b"* "c"* "d"* "col"* "e"*"#)
    );
    assert_eq!(
        match_expression("snake_case").as_deref(),
        Some(r#""snake"* "case"*"#)
    );
}

#[test]
fn long_words_are_cut_at_a_character_boundary() {
    assert_eq!(index_terms(&"a".repeat(100)), "a".repeat(64));
    assert_eq!(index_terms(&"é".repeat(40)), "é".repeat(32));
    // Query words are cut the same way, so they still match the index.
    assert_eq!(
        match_expression(&"a".repeat(100)),
        Some(format!("\"{}\"*", "a".repeat(64)))
    );
}

#[test]
fn a_query_keeps_its_first_terms() {
    let words: Vec<String> = (0..40).map(|number| format!("w{number}")).collect();
    let expression = match_expression(&words.join(" ")).expect("a query");
    let terms: Vec<&str> = expression.split(' ').collect();
    assert_eq!(terms.len(), MAX_QUERY_TERMS);
    assert_eq!(terms[0], r#""w0"*"#);
    assert_eq!(
        terms[MAX_QUERY_TERMS - 1],
        format!("\"w{}\"*", MAX_QUERY_TERMS - 1)
    );
}

/// The marked parts of a snippet, as text.
fn marked(snippet: &Snippet) -> Vec<&str> {
    snippet
        .matches
        .iter()
        .map(|[start, end]| &snippet.text[*start..*end])
        .collect()
}

#[test]
fn snippets_mark_every_word_of_the_query_in_any_case() {
    let found = snippet(
        ["Connect the database, then CONNECTION pool"],
        "connect DB pool",
    )
    .unwrap();
    assert_eq!(found.text, "Connect the database, then CONNECTION pool");
    // A word is marked where it starts a word of the text, as far as it
    // goes; "db" starts no word, so "database" is not marked.
    assert_eq!(marked(&found), ["Connect", "CONNECT", "pool"]);
    assert_eq!(found.matches, [[0, 7], [27, 34], [38, 42]]);
}

#[test]
fn snippets_mark_unspaced_text_by_pairs_and_single_characters() {
    let found = snippet(["我们在用数据库，数据很多"], "数据库").unwrap();
    // The query's two pairs overlap and merge into one range; the later
    // occurrence of its first pair is marked alone.
    assert_eq!(marked(&found), ["数据库", "数据"]);
    assert_eq!(found.matches, [[12, 21], [24, 30]]);
    let single = snippet(["中文和中国"], "中").unwrap();
    assert_eq!(marked(&single), ["中", "中"]);
    // Pairs must stand next to each other, as in the index.
    let apart = snippet(["数 据"], "数据").unwrap();
    assert!(apart.matches.is_empty());
}

#[test]
fn snippets_cut_round_the_first_match_with_ellipses() {
    let before = "a".repeat(100);
    let after = "b".repeat(300);
    let text = format!("{before} needle {after}");
    let found = snippet([text.as_str()], "needle").unwrap();
    let characters: Vec<char> = found.text.chars().collect();
    assert_eq!(characters.first(), Some(&'…'));
    assert_eq!(characters.last(), Some(&'…'));
    // The ellipsis, the characters before, the word and the characters after.
    assert_eq!(
        characters.len(),
        1 + SNIPPET_BEFORE_CHARS + "needle".len() + SNIPPET_AFTER_CHARS + 1
    );
    assert_eq!(marked(&found), ["needle"]);

    // A match near the start keeps the start without an ellipsis.
    let found = snippet(["needle at the start"], "needle").unwrap();
    assert_eq!(found.text, "needle at the start");
    // Line breaks and runs of spaces become one space; control characters go.
    let found = snippet(["  first\n\n  second\u{7}\tthird  "], "third").unwrap();
    assert_eq!(found.text, "first second third");
    assert_eq!(marked(&found), ["third"]);
}

#[test]
fn snippets_take_the_first_text_with_a_match_or_the_first_with_text() {
    let found = snippet(["", "nothing here", "the needle"], "needle").unwrap();
    assert_eq!(found.text, "the needle");
    let long = "x".repeat(500);
    let without = snippet(["", long.as_str(), "other"], "needle").unwrap();
    assert!(without.matches.is_empty());
    assert_eq!(without.text.chars().count(), SNIPPET_AFTER_CHARS + 1);
    assert!(without.text.ends_with('…') && !without.text.starts_with('…'));
    assert_eq!(snippet(["", "  "], "needle"), None);
    // A query without terms marks nothing but still gives the start.
    assert_eq!(snippet(["text"], "!!!").unwrap().text, "text");
}

#[test]
fn snippets_merge_overlapping_and_touching_matches() {
    // "con" and "connect" both start "connection": one range.
    let found = snippet(["connection"], "con connect").unwrap();
    assert_eq!(found.matches, [[0, 7]]);
    // Each pair overlaps the next: one range.
    let found = snippet(["数据库存"], "数据 据库 库存").unwrap();
    assert_eq!(marked(&found), ["数据库存"]);
    // Two single characters side by side touch: one range.
    let found = snippet(["中文"], "中 文").unwrap();
    assert_eq!(found.matches, [[0, 6]]);
    // A match cut by the snippet's end is marked up to the cut: the first
    // match ends at character 8, so the snippet ends at 128, inside the
    // second "needle", which starts at 124.
    let text = format!("a needle {} needlework", "b".repeat(114));
    let found = snippet([text.as_str()], "needle").unwrap();
    assert_eq!(marked(&found), ["needle", "need"]);
    assert!(found.text.ends_with("need…"));
}

#[test]
fn previews_join_the_texts_on_one_line_and_cut_their_start() {
    // Empty texts are skipped; the rest join with one space, whitespace runs
    // collapse and control characters go.
    assert_eq!(
        preview(["", "  Fix the\n\nbuild\u{7}  ", "[Image #1]"]).as_deref(),
        Some("Fix the build [Image #1]")
    );
    assert_eq!(preview(["", " \n "]), None);
    // A long prompt keeps its first characters, with an ellipsis only where
    // it was cut; a prompt of exactly the limit is whole.
    let long = "修".repeat(PREVIEW_CHARS + 30);
    let cut = preview([long.as_str()]).unwrap();
    assert_eq!(cut.chars().count(), PREVIEW_CHARS + 1);
    assert!(cut.ends_with('…') && !cut.starts_with('…'));
    let exact = "x".repeat(PREVIEW_CHARS);
    assert_eq!(preview([exact.as_str()]).unwrap(), exact);
    // Texts after the limit are never read into the preview.
    let first = "y".repeat(PREVIEW_CHARS);
    let joined = preview([first.as_str(), "z"]).unwrap();
    assert_eq!(joined, format!("{first}…"));
}
