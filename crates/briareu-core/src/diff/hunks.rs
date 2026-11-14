//! The line diff: patience with a deadline, context, folds and the lines to show (spec 16.1).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

use super::lines::{self, Terminator};
use super::{CONTEXT_LINES, CodeHunk, CodeLine, CodeLineKind, DIFF_DEADLINE};

/// A run of the diff.
enum Seg {
    Equal {
        old: usize,
        new: usize,
        len: usize,
    },
    Change {
        old: usize,
        old_len: usize,
        new: usize,
        new_len: usize,
    },
}

/// The result of the line diff, before any line is rendered.
pub(super) struct Diffed {
    segs: Vec<Seg>,
    pub(super) added: u32,
    pub(super) removed: u32,
}

/// Diffs two sides line by line, each line compared with its terminator.
pub(super) fn diff(old: &[&[u8]], new: &[&[u8]]) -> Diffed {
    let deadline = Instant::now() + Duration::from_secs(DIFF_DEADLINE);
    let ops = capture_diff_slices_deadline(Algorithm::Patience, old, new, Some(deadline));
    let mut segs: Vec<Seg> = Vec::new();
    for op in ops {
        match op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => segs.push(Seg::Equal {
                old: old_index,
                new: new_index,
                len,
            }),
            DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => change(&mut segs, old_index, old_len, new_index, 0),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => change(&mut segs, old_index, 0, new_index, new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => change(&mut segs, old_index, old_len, new_index, new_len),
        }
    }
    let (mut added, mut removed) = (0usize, 0usize);
    for seg in &segs {
        if let Seg::Change {
            old_len, new_len, ..
        } = seg
        {
            removed += old_len;
            added += new_len;
        }
    }
    Diffed {
        segs,
        added: u32::try_from(added).unwrap_or(u32::MAX),
        removed: u32::try_from(removed).unwrap_or(u32::MAX),
    }
}

/// Appends a change, merging it into a change right before it.
fn change(segs: &mut Vec<Seg>, old: usize, old_len: usize, new: usize, new_len: usize) {
    if let Some(Seg::Change {
        old_len: ol,
        new_len: nl,
        ..
    }) = segs.last_mut()
    {
        *ol += old_len;
        *nl += new_len;
    } else {
        segs.push(Seg::Change {
            old,
            old_len,
            new,
            new_len,
        });
    }
}

/// What rendering the hunks produced besides the hunks.
pub(super) struct Rendered {
    pub(super) hunks: Vec<CodeHunk>,
    pub(super) folded_after: u32,
    pub(super) lines_cut: u32,
    pub(super) replaced_characters: u32,
}

struct Builder {
    start_old: usize,
    start_new: usize,
    folded_before: u32,
    old_lines: u32,
    new_lines: u32,
    lines: Vec<CodeLine>,
}

impl Builder {
    fn new(start_old: usize, start_new: usize, folded_before: usize) -> Self {
        Self {
            start_old,
            start_new,
            folded_before: u32::try_from(folded_before).unwrap_or(u32::MAX),
            old_lines: 0,
            new_lines: 0,
            lines: Vec::new(),
        }
    }

    fn finish(self) -> CodeHunk {
        CodeHunk {
            old_start: u32::try_from(self.start_old).unwrap_or(u32::MAX)
                + u32::from(self.old_lines > 0),
            old_lines: self.old_lines,
            new_start: u32::try_from(self.start_new).unwrap_or(u32::MAX)
                + u32::from(self.new_lines > 0),
            new_lines: self.new_lines,
            folded_before: self.folded_before,
            lines: self.lines,
        }
    }
}

struct Ctx<'a> {
    old: &'a [&'a [u8]],
    new: &'a [&'a [u8]],
    marker_flags: Option<&'a [bool]>,
    lines_cut: u32,
    replaced: u32,
}

impl Ctx<'_> {
    fn line(
        &mut self,
        builder: &mut Builder,
        kind: CodeLineKind,
        old_idx: Option<usize>,
        new_idx: Option<usize>,
        eol_only: bool,
    ) {
        let raw = match (kind, old_idx, new_idx) {
            (CodeLineKind::Added, _, Some(n)) => self.new[n],
            (_, Some(o), _) => self.old[o],
            _ => &[][..],
        };
        let (content, _) = lines::strip(raw);
        let decoded = lines::decode(content);
        self.lines_cut += u32::from(decoded.cut);
        self.replaced += decoded.replaced;
        let marker = kind == CodeLineKind::Added
            && new_idx.is_some_and(|n| {
                self.marker_flags
                    .and_then(|f| f.get(n))
                    .copied()
                    .unwrap_or(false)
            });
        if old_idx.is_some() && kind != CodeLineKind::Added {
            builder.old_lines += 1;
        }
        if new_idx.is_some() && kind != CodeLineKind::Removed {
            builder.new_lines += 1;
        }
        builder.lines.push(CodeLine {
            kind,
            old_number: old_idx.map(|i| u32::try_from(i + 1).unwrap_or(u32::MAX)),
            new_number: match kind {
                CodeLineKind::Removed => None,
                _ => new_idx.map(|i| u32::try_from(i + 1).unwrap_or(u32::MAX)),
            },
            text: decoded.text,
            cut: decoded.cut,
            eol_only,
            marker,
        });
    }

    fn equal(&mut self, builder: &mut Builder, old: usize, new: usize, len: usize) {
        for i in 0..len {
            self.line(
                builder,
                CodeLineKind::Context,
                Some(old + i),
                Some(new + i),
                false,
            );
        }
    }

    fn change(&mut self, builder: &mut Builder, seg: (usize, usize, usize, usize)) {
        let (old, old_len, new, new_len) = seg;
        let mut added_terms: HashMap<&[u8], Vec<Terminator>> = HashMap::new();
        let mut removed_terms: HashMap<&[u8], Vec<Terminator>> = HashMap::new();
        for line in &self.new[new..new + new_len] {
            let (content, term) = lines::strip(line);
            added_terms.entry(content).or_default().push(term);
        }
        for line in &self.old[old..old + old_len] {
            let (content, term) = lines::strip(line);
            removed_terms.entry(content).or_default().push(term);
        }
        for i in 0..old_len {
            let (content, term) = lines::strip(self.old[old + i]);
            let eol_only = added_terms
                .get(content)
                .is_some_and(|terms| terms.iter().any(|t| *t != term));
            self.line(
                builder,
                CodeLineKind::Removed,
                Some(old + i),
                None,
                eol_only,
            );
        }
        for i in 0..new_len {
            let (content, term) = lines::strip(self.new[new + i]);
            let eol_only = removed_terms
                .get(content)
                .is_some_and(|terms| terms.iter().any(|t| *t != term));
            self.line(builder, CodeLineKind::Added, None, Some(new + i), eol_only);
        }
    }
}

/// Renders the hunks: three lines of context, hunks merged when the gap between their changes
/// is at most `2 * CONTEXT_LINES`, or one hunk with every line when `whole_file`.
pub(super) fn render(
    old: &[&[u8]],
    new: &[&[u8]],
    diffed: &Diffed,
    whole_file: bool,
    marker_flags: Option<&[bool]>,
) -> Rendered {
    let mut ctx = Ctx {
        old,
        new,
        marker_flags,
        lines_cut: 0,
        replaced: 0,
    };
    let mut hunks: Vec<CodeHunk> = Vec::new();
    let mut folded_after = 0usize;
    let mut current: Option<Builder> = if whole_file {
        Some(Builder::new(0, 0, 0))
    } else {
        None
    };
    let last = diffed.segs.len().saturating_sub(1);
    let has_change = diffed.segs.iter().any(|s| matches!(s, Seg::Change { .. }));
    for (i, seg) in diffed.segs.iter().enumerate() {
        match *seg {
            Seg::Change {
                old,
                old_len,
                new,
                new_len,
            } => {
                let builder = current.get_or_insert_with(|| Builder::new(old, new, 0));
                ctx.change(builder, (old, old_len, new, new_len));
            }
            Seg::Equal { old, new, len } => {
                if whole_file {
                    if let Some(b) = current.as_mut() {
                        ctx.equal(b, old, new, len);
                    }
                } else if !has_change {
                    folded_after = len;
                } else if i == 0 {
                    let take = len.min(CONTEXT_LINES);
                    let mut b = Builder::new(old + len - take, new + len - take, len - take);
                    ctx.equal(&mut b, old + len - take, new + len - take, take);
                    current = Some(b);
                } else if i == last {
                    let take = len.min(CONTEXT_LINES);
                    if let Some(b) = current.as_mut() {
                        ctx.equal(b, old, new, take);
                    }
                    folded_after = len - take;
                } else if len <= 2 * CONTEXT_LINES {
                    if let Some(b) = current.as_mut() {
                        ctx.equal(b, old, new, len);
                    }
                } else {
                    if let Some(mut b) = current.take() {
                        ctx.equal(&mut b, old, new, CONTEXT_LINES);
                        hunks.push(b.finish());
                    }
                    let skip = len - CONTEXT_LINES;
                    let mut b = Builder::new(old + skip, new + skip, len - 2 * CONTEXT_LINES);
                    ctx.equal(&mut b, old + skip, new + skip, CONTEXT_LINES);
                    current = Some(b);
                }
            }
        }
    }
    if let Some(b) = current.take()
        && !b.lines.is_empty()
    {
        hunks.push(b.finish());
    }
    Rendered {
        hunks,
        folded_after: u32::try_from(folded_after).unwrap_or(u32::MAX),
        lines_cut: ctx.lines_cut,
        replaced_characters: ctx.replaced,
    }
}
