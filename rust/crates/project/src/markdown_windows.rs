//! Sparse line starts for windowed Markdown. Only fences crossing a cut need metadata.

use lithe_protocol::{cancellation, CoreError, ErrorCode};
use serde::Serialize;

const SPAN: usize = 64 << 10;
const MAX_SOURCE: usize = 2 << 30;

/// Absolute UTF-8 offsets into the immutable snapshot. End is exclusive, including the closing line.
#[derive(Clone, Copy, Serialize)]
struct Block {
    start: usize,
    body: usize,
    end: usize,
    line: usize,
}

/// A line boundary and, for a continuation, the exact enclosing source block.
#[derive(Serialize)]
pub struct MarkdownWindowCut {
    offset: usize,
    line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    block: Option<Block>,
}

// The scanner only needs the opening marker, its length, and whether the rest
// contains a backtick or any nonblank character. Never buffer an entire long line.
#[derive(Default)]
struct Line {
    indent: usize,
    quoted: bool,
    marker: u8,
    run: usize,
    tail: bool,
    nonblank: bool,
    tick: bool,
}

impl Line {
    fn push(&mut self, byte: u8, allow_quote: bool) {
        if self.tail {
            self.tick |= byte == b'`';
            self.nonblank |= !matches!(byte, b' ' | b'\t' | b'\r');
        } else if self.run != 0 && byte == self.marker {
            self.run += 1;
        } else if self.run == 0 && byte == b' ' {
            self.indent += 1;
        } else if self.run == 0 && self.indent <= 3 && byte == b'>' && allow_quote {
            self.indent = 0;
            self.quoted = true;
        } else if self.run == 0 && self.indent <= 3 && matches!(byte, b'`' | b'~') {
            self.marker = byte;
            self.run = 1;
        } else {
            self.tail = true;
            self.tick = byte == b'`';
            self.nonblank = !matches!(byte, b' ' | b'\t' | b'\r');
        }
    }
}

/// Scans a borrowed document once. A short read or cancellation invalidates the entire index.
pub fn markdown_window_cuts(
    length: usize,
    mut read: impl FnMut(usize, &mut [u8]) -> usize,
) -> Result<Vec<MarkdownWindowCut>, CoreError> {
    if length > MAX_SOURCE {
        return Err(
            CoreError::new(ErrorCode::InvalidRequest, "Markdown source too large")
                .with_details("source_too_large"),
        );
    }
    let mut cuts = vec![MarkdownWindowCut {
        offset: 0,
        line: 1,
        block: None,
    }];
    let mut fence: Option<(Line, Block, usize)> = None;
    let mut line = Line::default();
    let (mut start, mut number, mut last) = (0, 1, 0);
    let mut buf = vec![0; SPAN];
    for offset in (0..length).step_by(SPAN) {
        cancellation::check()?;
        let size = SPAN.min(length - offset);
        if read(offset, &mut buf[..size]) != size {
            return Err(
                CoreError::new(ErrorCode::InvalidRequest, "Markdown source read failed")
                    .with_details("source_read_failed"),
            );
        }
        for (i, &byte) in buf[..size].iter().enumerate() {
            if byte != b'\n' {
                line.push(byte, fence.as_ref().is_none_or(|(open, _, _)| open.quoted));
                continue;
            }
            let next = offset + i + 1;
            let blank = line.run == 0 && !line.quoted && !line.nonblank;
            if let Some((open, _, first)) = &fence {
                if line.marker == open.marker && line.run >= open.run && !line.nonblank {
                    for cut in &mut cuts[*first..] {
                        if let Some(block) = &mut cut.block {
                            block.end = next;
                        }
                    }
                    fence = None;
                }
            } else if line.run >= 3 && !(line.marker == b'`' && line.tick) {
                let block = Block {
                    start,
                    body: next,
                    end: length,
                    line: number,
                };
                fence = Some((line, block, cuts.len()));
            }
            start = next;
            number += 1;
            line = Line::default();
            if next < length
                && next - last >= SPAN
                && (fence.is_some() || blank || next - last >= 2 * SPAN)
            {
                cuts.push(MarkdownWindowCut {
                    offset: next,
                    line: number,
                    block: fence.as_ref().map(|(_, block, _)| *block),
                });
                last = next;
            }
        }
    }
    Ok(cuts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fences_survive_chunk_boundaries_and_ignore_short_closers() {
        for (open, close, fenced) in [
            ("````go", "````", true),
            ("   ~~~", "~~~", true),
            ("> ```", "> ```", true),
            ("    ```", "```", false),
            ("```a`b", "```", false),
            ("``", "``", false),
        ] {
            let text = format!("{open}\r\n{}\n``\n{close}\nend", "x".repeat(SPAN * 2));
            let cuts = markdown_window_cuts(text.len(), |at, bytes| {
                bytes.copy_from_slice(&text.as_bytes()[at..at + bytes.len()]);
                bytes.len()
            })
            .unwrap();
            assert_eq!(cuts[1].block.is_some(), fenced, "{open}");
            if let Some(block) = cuts[1].block {
                assert_eq!(&text[block.end..], "end", "{open}");
            }
        }
        assert!(markdown_window_cuts(1, |_, _| 0).is_err());
    }
}
