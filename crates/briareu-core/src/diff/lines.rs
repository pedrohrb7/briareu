//! Splitting bytes into lines, line endings, UTF-8 decoding and the cut of long lines (spec
//! 16.1, rules 33, 39).

use super::{LineEnding, MAX_LINE_CHARS};

/// How a line ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Terminator {
    None,
    Lf,
    Crlf,
}

/// Splits `bytes` into lines; each keeps its terminator, so a line whose ending alone changed
/// compares as different. An empty input has no lines.
pub(super) fn split(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split_inclusive(|b| *b == b'\n').collect()
}

/// The content of a line without its terminator, and the terminator.
pub(super) fn strip(line: &[u8]) -> (&[u8], Terminator) {
    match line {
        [rest @ .., b'\r', b'\n'] => (rest, Terminator::Crlf),
        [rest @ .., b'\n'] => (rest, Terminator::Lf),
        _ => (line, Terminator::None),
    }
}

/// Whether the two sides are equal once every CRLF is read as LF.
pub(super) fn equal_ignoring_crlf(old: &[u8], new: &[u8]) -> bool {
    let mut a = normalized(old);
    let mut b = normalized(new);
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (x, y) if x == y => {}
            _ => return false,
        }
    }
}

fn normalized(bytes: &[u8]) -> impl Iterator<Item = u8> + '_ {
    bytes
        .iter()
        .enumerate()
        .filter(move |(i, b)| !(**b == b'\r' && bytes.get(i + 1) == Some(&b'\n')))
        .map(|(_, b)| *b)
}

/// The line ending style of a side: `lf` when no line ends in CRLF (also a side without any
/// line break), `crlf` when every line break is CRLF, else `mixed`.
pub(super) fn line_ending(bytes: &[u8]) -> LineEnding {
    let (mut crlf, mut lf) = (0usize, 0usize);
    for line in split(bytes) {
        match strip(line).1 {
            Terminator::Crlf => crlf += 1,
            Terminator::Lf => lf += 1,
            Terminator::None => {}
        }
    }
    match (crlf, lf) {
        (0, _) => LineEnding::Lf,
        (_, 0) => LineEnding::Crlf,
        _ => LineEnding::Mixed,
    }
}

/// A line ready to show.
pub(super) struct Decoded {
    pub(super) text: String,
    /// The line was longer than [`MAX_LINE_CHARS`] and was cut.
    pub(super) cut: bool,
    /// Invalid UTF-8 sequences replaced by U+FFFD.
    pub(super) replaced: u32,
}

/// Decodes `content` (a line without its terminator): invalid UTF-8 becomes U+FFFD (one per
/// invalid sequence, as `String::from_utf8_lossy`), and a line over [`MAX_LINE_CHARS`]
/// characters is cut on a character boundary.
pub(super) fn decode(content: &[u8]) -> Decoded {
    let mut text = String::new();
    let mut replaced = 0u32;
    let mut chars = 0usize;
    let mut cut = false;
    'chunks: for chunk in content.utf8_chunks() {
        for ch in chunk.valid().chars() {
            if chars == MAX_LINE_CHARS {
                cut = true;
                break 'chunks;
            }
            text.push(ch);
            chars += 1;
        }
        if !chunk.invalid().is_empty() {
            if chars == MAX_LINE_CHARS {
                cut = true;
                break;
            }
            text.push(char::REPLACEMENT_CHARACTER);
            chars += 1;
            replaced += 1;
        }
    }
    Decoded {
        text,
        cut,
        replaced,
    }
}
