use crate::stderr::{summarize, MAX_LINES, MAX_LINE_CHARS, REDACTED};

#[test]
fn values_are_replaced_before_anything_is_cut() {
    let tail = b"starting\nusing token sk-live-123456 for api\n";
    let summary = summarize(tail, false, &["sk-live-123456"]).unwrap();
    assert_eq!(
        summary.text,
        format!("starting\nusing token {REDACTED} for api")
    );
    assert!(!summary.truncated);
}

#[test]
fn a_longer_value_is_replaced_whole_before_a_shorter_one_inside_it() {
    let summary = summarize(b"key=abcdef-secret\n", false, &["abcd", "abcdef-secret"]).unwrap();
    assert_eq!(summary.text, format!("key={REDACTED}"));
}

#[test]
fn short_values_are_replaced_only_as_whole_words() {
    let summary = summarize(b"port 1 of 12 and id=1\n", false, &["1"]).unwrap();
    assert_eq!(
        summary.text,
        format!("port {REDACTED} of 12 and id={REDACTED}")
    );
}

#[test]
fn a_cut_tail_drops_its_first_partial_line() {
    let summary = summarize(b"cret-value\nnext line\n", true, &["secret-value"]).unwrap();
    assert_eq!(summary.text, "next line");
    assert!(summary.truncated);
    assert!(summarize(b"only a partial line", true, &[]).is_none());
}

#[test]
fn escapes_and_controls_are_dropped_and_lines_bounded() {
    let summary = summarize(b"\x1b[31mred\x1b[0m\tdone\x07\n\n  \n", false, &[]).unwrap();
    assert_eq!(summary.text, "red done");
    let many: String = (0..MAX_LINES + 3)
        .map(|index| format!("line {index}\n"))
        .collect();
    let summary = summarize(many.as_bytes(), false, &[]).unwrap();
    assert_eq!(summary.text.lines().count(), MAX_LINES);
    assert!(summary.text.ends_with(&format!("line {}", MAX_LINES + 2)));
    assert!(summary.truncated);
    let long = "x".repeat(MAX_LINE_CHARS + 10);
    let summary = summarize(long.as_bytes(), false, &[]).unwrap();
    assert_eq!(summary.text.chars().count(), MAX_LINE_CHARS + 1);
    assert!(summary.truncated);
}

#[test]
fn nothing_written_has_no_summary() {
    assert!(summarize(b"", false, &[]).is_none());
    assert!(summarize(b"\n \n", false, &["x"]).is_none());
}
