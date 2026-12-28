use super::{
    merge_layout, merge_layout_command, merge_words, MergeChangeKind, MergeLayoutRequest,
    MergeResolutionKind,
};
use crate::MAX_TEXT_BYTES;
use lithe_protocol::ErrorCode;
use serde_json::json;

fn request(ours: &str, theirs: &str, base: Option<&str>, result: &str) -> MergeLayoutRequest {
    MergeLayoutRequest {
        ours: ours.into(),
        theirs: theirs.into(),
        base: base.map(Into::into),
        result: result.into(),
        ignore_whitespace: false,
    }
}

#[test]
fn parses_blocks_with_labels_and_diff3_sections() {
    let result = "a\n<<<<<<< HEAD\nx\n||||||| base\nb\n=======\ny\n>>>>>>> feature\nz\n";
    let layout = merge_layout(&request("a\nx\nz\n", "a\ny\nz\n", None, result)).unwrap();
    assert_eq!(layout.blocks.len(), 1);
    let block = &layout.blocks[0];
    assert_eq!(block.whole.lines, [1, 8]);
    assert_eq!(block.ours.lines, [2, 3]);
    assert_eq!(block.base.unwrap().lines, [4, 5]);
    assert_eq!(block.theirs.lines, [6, 7]);
    assert_eq!(block.ours_label, "HEAD");
    assert_eq!(block.theirs_label, "feature");
    assert_eq!(
        &result[block.whole.bytes[0]..block.whole.bytes[1]],
        &result[2..result.len() - 2]
    );
    // Both sides changed the diff3 ancestor `b`, so the block needs the user.
    assert!(block.resolution.is_none());
}

#[test]
fn skips_incomplete_markers() {
    let result = "<<<<<<< HEAD\nx\n<<<<<<< HEAD\ny\n=======\nz\n>>>>>>> b\n<<<<<<<not\n";
    let layout = merge_layout(&request("", "", None, result)).unwrap();
    assert_eq!(layout.blocks.len(), 1);
    assert_eq!(layout.blocks[0].whole.lines, [2, 7]);
}

#[test]
fn fragments_map_each_side_to_its_block() {
    let ours = "one\ntwo\nmine\nfour\nfive\n";
    let theirs = "one\ntwo\ntheirs\nfour\nFIVE\n";
    // The result took theirs' `FIVE` already and keeps a block for line 3.
    let result = "one\ntwo\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> b\nfour\nFIVE\n";
    let layout = merge_layout(&request(ours, theirs, None, result)).unwrap();
    assert_eq!(layout.result_line_count, 10);
    assert_eq!(layout.ours.line_count, 6);
    let ours_fragments: Vec<_> = layout
        .ours
        .fragments
        .iter()
        .map(|f| (f.side, f.result, f.block))
        .collect();
    assert_eq!(
        ours_fragments,
        vec![([2, 3], [2, 7], Some(0)), ([4, 5], [8, 9], None)]
    );
    let theirs_fragments: Vec<_> = layout
        .theirs
        .fragments
        .iter()
        .map(|f| (f.side, f.result, f.block))
        .collect();
    assert_eq!(theirs_fragments, vec![([2, 3], [2, 7], Some(0))]);
}

#[test]
fn empty_sections_map_to_an_insertion_point() {
    let ours = "a\nb\n";
    let theirs = "a\nnew\nb\n";
    let result = "a\n<<<<<<< HEAD\n=======\nnew\n>>>>>>> t\nb\n";
    let base = "a\nb\n";
    let layout = merge_layout(&request(ours, theirs, Some(base), result)).unwrap();
    assert_eq!(layout.ours.fragments[0].side, [1, 1]);
    assert_eq!(layout.ours.fragments[0].result, [1, 5]);
    assert_eq!(layout.theirs.fragments[0].side, [1, 2]);
    let resolution = layout.blocks[0].resolution.as_ref().unwrap();
    assert_eq!(resolution.kind, MergeResolutionKind::OneSided);
    assert_eq!(resolution.text, "new\n");
}

#[test]
fn resolves_identical_and_whitespace_blocks() {
    let result =
        "<<<<<<< a\nsame\n=======\nsame\n>>>>>>> b\n<<<<<<< a\nx  = 1\n=======\nx = 1\n>>>>>>> b\n";
    let mut req = request("same\nx  = 1\n", "same\nx = 1\n", None, result);
    let layout = merge_layout(&req).unwrap();
    assert_eq!(
        layout.blocks[0].resolution.as_ref().unwrap().kind,
        MergeResolutionKind::Identical
    );
    assert!(layout.blocks[1].resolution.is_none());
    req.ignore_whitespace = true;
    let layout = merge_layout(&req).unwrap();
    let resolution = layout.blocks[1].resolution.as_ref().unwrap();
    assert_eq!(resolution.kind, MergeResolutionKind::Whitespace);
    assert_eq!(resolution.text, "x  = 1\n");
}

#[test]
fn resolves_words_changed_on_different_sides() {
    let base = "fn call(alpha, beta) {}\n";
    let ours = "fn call(first, beta) {}\n";
    let theirs = "fn call(alpha, second) {}\n";
    let result = format!("<<<<<<< a\n{ours}=======\n{theirs}>>>>>>> b\n");
    let layout = merge_layout(&request(ours, theirs, Some(base), &result)).unwrap();
    let resolution = layout.blocks[0].resolution.as_ref().unwrap();
    assert_eq!(resolution.kind, MergeResolutionKind::Words);
    assert_eq!(resolution.text, "fn call(first, second) {}\n");
}

#[test]
fn words_that_touch_stay_a_conflict() {
    assert_eq!(merge_words("a b", "x b", "a y"), Some("x y".into()));
    assert_eq!(merge_words("ab", "xb", "ay"), None);
    assert_eq!(merge_words("a b", "c b", "d b"), None);
    assert_eq!(merge_words("a b", "c b", "c b"), Some("c b".into()));
    assert_eq!(merge_words("a b", "a b c", "a b d"), None);
}

#[test]
fn diff3_section_is_the_ancestor_when_no_base_text() {
    let result = "<<<<<<< a\nkeep\n||||||| o\nkeep\n=======\nchanged\n>>>>>>> b\n";
    let layout = merge_layout(&request("keep\n", "changed\n", None, result)).unwrap();
    let resolution = layout.blocks[0].resolution.as_ref().unwrap();
    assert_eq!(resolution.kind, MergeResolutionKind::OneSided);
    assert_eq!(resolution.text, "changed\n");
}

#[test]
fn changes_and_words_are_against_the_ancestor() {
    let base = "a\nb\nc\nd\n";
    let ours = "a\nB2\nc\nnew\nd\n";
    let theirs = "a\nb\nd\n";
    let layout = merge_layout(&request(ours, theirs, Some(base), ours)).unwrap();
    let kinds: Vec<_> = layout
        .ours
        .changes
        .iter()
        .map(|c| (c.lines, c.kind))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ([1, 2], MergeChangeKind::Modified),
            ([3, 4], MergeChangeKind::Added)
        ]
    );
    assert_eq!(
        layout
            .theirs
            .changes
            .iter()
            .map(|c| (c.lines, c.kind))
            .collect::<Vec<_>>(),
        vec![([2, 2], MergeChangeKind::Removed)]
    );
    assert!(layout.ours.words.iter().all(|w| w.line == 1));
}

#[test]
fn words_compare_the_sides_when_there_is_no_ancestor() {
    let ours = "let x = 1;\n";
    let theirs = "let x = 2;\n";
    let result = format!("<<<<<<< a\n{ours}=======\n{theirs}>>>>>>> b\n");
    let layout = merge_layout(&request(ours, theirs, None, &result)).unwrap();
    assert_eq!(layout.ours.words.len(), 1);
    assert_eq!(layout.ours.words[0].line, 0);
    assert_eq!(layout.theirs.words[0].columns, layout.ours.words[0].columns);
}

#[test]
fn crlf_lines_match_editor_lines() {
    let result = "a\r\n<<<<<<< a\r\nx\r\n=======\r\ny\r\n>>>>>>> b\r\n";
    let layout = merge_layout(&request("a\r\nx\r\n", "a\r\ny\r\n", None, result)).unwrap();
    assert_eq!(layout.blocks[0].whole.lines, [1, 6]);
    assert_eq!(layout.ours.fragments[0].side, [1, 2]);
}

#[test]
fn command_rejects_bad_requests_and_large_texts() {
    let error = merge_layout_command(json!({ "ours": "" })).unwrap_err();
    assert!(matches!(error.code, ErrorCode::InvalidRequest));
    let big = "x".repeat(MAX_TEXT_BYTES + 1);
    let error = merge_layout_command(json!({
        "ours": big, "theirs": "", "result": "",
    }))
    .unwrap_err();
    assert!(matches!(error.code, ErrorCode::InvalidRequest));
    let value = merge_layout_command(json!({
        "ours": "a\n", "theirs": "b\n", "result": "<<<<<<< x\na\n=======\nb\n>>>>>>> y\n",
    }))
    .unwrap();
    assert_eq!(value["blocks"][0]["oursLabel"], "x");
    assert!(value["blocks"][0].get("base").is_none());
    assert_eq!(value["ours"]["fragments"][0]["block"], 0);
}

#[test]
fn rejects_ambiguous_extra_divider_inside_block() {
    let result = "<<<<<<< HEAD\nHeading\n=======\nleft\n=======\nright\n>>>>>>> branch\n";
    let layout = merge_layout(&request(
        "Heading\n=======\nleft\n",
        "right\n",
        Some("orig\n"),
        result,
    ))
    .unwrap();
    assert!(
        layout.blocks.is_empty(),
        "ambiguous extra divider must be rejected: {:?}",
        layout.blocks
    );
}

#[test]
fn does_not_lose_eof_newline_deletion_in_auto_resolve() {
    let base = "alpha\n";
    let ours = "alpha";
    let theirs = "beta\n";
    // Git inserts a trailing newline after `alpha` before the `=======` marker.
    let result = "<<<<<<< HEAD\nalpha\n=======\nbeta\n>>>>>>> branch\n";
    let layout = merge_layout(&request(ours, theirs, Some(base), result)).unwrap();
    assert_eq!(layout.blocks.len(), 1);
    assert!(
        layout.blocks[0].resolution.is_none(),
        "deleting trailing newline is a real conflict, not one-sided: {:?}",
        layout.blocks[0].resolution
    );
}

#[test]
fn omits_ambiguous_base_text_when_shared_lines_split_ancestor_replacement() {
    let base = "old1\nold2\nold3\nold4\nold5\nold6\n";
    let ours = "ours1\ns1\ns2\ns3\ns4\nours2\n";
    let theirs = "theirs1\ns1\ns2\ns3\ns4\ntheirs2\n";
    let result = concat!(
        "<<<<<<< HEAD\nours1\n=======\ntheirs1\n>>>>>>> branch\n",
        "s1\ns2\ns3\ns4\n",
        "<<<<<<< HEAD\nours2\n=======\ntheirs2\n>>>>>>> branch\n",
    );
    let layout = merge_layout(&request(ours, theirs, Some(base), result)).unwrap();
    assert_eq!(layout.blocks.len(), 2);
    assert!(
        layout.blocks[0].base_text.is_none() && layout.blocks[1].base_text.is_none(),
        "split replacement must not duplicate ancestor across both blocks: {:?}",
        layout.blocks
    );
}

#[test]
fn mid_file_diff3_block_preserves_trailing_newline_when_base_lacks_eof_newline() {
    let base = "z\nmiddle\nz";
    let ours = "a\nmiddle\nz";
    let theirs = "b\nmiddle\nz";
    let result = "<<<<<<< HEAD\na\n||||||| base\nz\n=======\nb\n>>>>>>> feature\nmiddle\nz";
    let layout = merge_layout(&request(ours, theirs, Some(base), result)).unwrap();
    assert_eq!(layout.blocks.len(), 1);
    assert_eq!(layout.blocks[0].base_text.as_deref(), Some("z\n"));

    let eof_result = "a\nmiddle\n<<<<<<< HEAD\nx\n||||||| base\nz\n=======\ny\n>>>>>>> feature\n";
    let eof_layout = merge_layout(&request(
        "a\nmiddle\nx",
        "a\nmiddle\ny",
        Some(base),
        eof_result,
    ))
    .unwrap();
    assert_eq!(eof_layout.blocks.len(), 1);
    assert_eq!(eof_layout.blocks[0].base_text.as_deref(), Some("z"));
}
