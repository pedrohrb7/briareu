//! The words and the line format of code diffs in the terminal (spec 16.8, rule 57): one
//! column, no color, the sign of each line as the only signal. Every function returns plain
//! lines; every text that comes from the repository or an agent (paths, line contents, targets,
//! labels) goes through `terminal_safe` here, so a function's result is safe on its own.

use briareu_core::api::{
    ApplyFileDiff, ApplyFileView, ChangeDiff, CodeChange, CodeDiff, CodeDiffBody, CodeHunk,
    CodeLine, CodeLineKind, FolderRef, LineEnding, MarkersView, OrchestrationDetail,
    TooLargeReason, WorkerId,
};

use crate::apply_text;
use crate::format::terminal_safe;

/// The most lines of a file the core shows whole (`WHOLE_FILE_MAX_LINES`).
const WHOLE_FILE_LINES: &str = "20,000";

/// Where each [`FolderRef`] of a "too large" body points (spec 16.1).
#[derive(Debug, Clone, Default)]
pub struct Folders {
    /// The user's folder (`repo_path`).
    pub user: String,
    /// Every worker's worktree.
    pub workers: Vec<(WorkerId, String)>,
    /// The orchestration branch's worktree, when the orchestration has one.
    pub orchestration: Option<String>,
}

impl Folders {
    pub fn of(detail: &OrchestrationDetail) -> Self {
        Self {
            user: detail.summary.repo_path.clone(),
            workers: detail
                .workers
                .iter()
                .map(|worker| (worker.id, worker.worktree_path.clone()))
                .collect(),
            orchestration: detail.summary.orchestration_worktree.clone(),
        }
    }

    fn path(&self, folder: &FolderRef) -> Option<&str> {
        match folder {
            FolderRef::UserFolder => Some(self.user.as_str()),
            FolderRef::Worker { worker_id } => self
                .workers
                .iter()
                .find(|(id, _)| id == worker_id)
                .map(|(_, path)| path.as_str()),
            FolderRef::Orchestration => self.orchestration.as_deref(),
        }
        .filter(|path| !path.is_empty())
    }
}

fn safe(text: &str) -> String {
    terminal_safe(text).into_owned()
}

/// Sizes as the labels of binary and large files read them.
fn size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} bytes")
    } else if value < KB * KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{:.1} MB", value / (KB * KB))
    }
}

fn line_ending(ending: LineEnding) -> &'static str {
    match ending {
        LineEnding::Lf => "LF",
        LineEnding::Crlf => "CRLF",
        LineEnding::Mixed => "mixed",
    }
}

// ---- one diff ------------------------------------------------------------------------------------

/// `=== path (changed, +12 -3)`: what happened to the file and its line counts.
fn header(diff: &CodeDiff) -> String {
    let mut parts = vec![match diff.change {
        CodeChange::Added => "added".to_owned(),
        CodeChange::Modified => "changed".to_owned(),
        CodeChange::Deleted => "deleted".to_owned(),
        CodeChange::Unchanged => "unchanged".to_owned(),
        CodeChange::Renamed => match &diff.old_path {
            Some(old) => format!("renamed from {old}"),
            None => "renamed".to_owned(),
        },
    }];
    if let Some(mode) = &diff.mode {
        parts.push(
            if mode.executable {
                "now executable"
            } else {
                "no longer executable"
            }
            .to_owned(),
        );
    }
    if let (Some(added), Some(removed)) = (diff.added, diff.removed) {
        parts.push(format!("+{added} -{removed}"));
    }
    safe(&format!("=== {} ({})", diff.path, parts.join(", ")))
}

/// The header and the body of one file's diff. `whole` says the caller asked for the whole file.
pub fn code_diff_lines(diff: &CodeDiff, folders: &Folders, whole: bool) -> Vec<String> {
    let mut lines = vec![header(diff)];
    lines.extend(body_lines(diff, folders, whole));
    lines
}

/// The body alone, under a title of the caller's.
fn body_lines(diff: &CodeDiff, folders: &Folders, whole: bool) -> Vec<String> {
    match &diff.body {
        CodeDiffBody::Text {
            hunks,
            folded_after,
            whole_file,
            whole_file_available,
            lines_cut,
            replaced_characters,
            old_no_final_newline,
            new_no_final_newline,
        } => {
            let mut lines = text_lines(
                hunks,
                *folded_after,
                *old_no_final_newline,
                *new_no_final_newline,
            );
            if whole && !whole_file && !whole_file_available {
                lines.push(format!(
                    "The whole file is not shown: it has more than {WHOLE_FILE_LINES} lines."
                ));
            }
            if *lines_cut > 0 {
                lines.push(format!(
                    "{lines_cut} line(s) were shortened to keep the output readable."
                ));
            }
            if *replaced_characters > 0 {
                lines.push(format!(
                    "{replaced_characters} character(s) that are not valid text were replaced."
                ));
            }
            lines
        }
        CodeDiffBody::NoTextChange => vec![if diff.mode.is_some() {
            "Only the file's permissions change.".to_owned()
        } else {
            "No change to the text.".to_owned()
        }],
        CodeDiffBody::LineEndings { from, to } => vec![format!(
            "Only the line endings change (from {} to {}).",
            line_ending(*from),
            line_ending(*to)
        )],
        CodeDiffBody::Binary => vec![binary_label(diff)],
        CodeDiffBody::Symlink {
            old_target,
            new_target,
        } => vec![safe(&match (old_target, new_target) {
            (Some(old), Some(new)) => {
                format!("Symbolic link: target changed from `{old}` to `{new}`.")
            }
            (None, Some(new)) => format!("Symbolic link to `{new}`."),
            (Some(old), None) => format!("Symbolic link to `{old}` removed."),
            (None, None) => "Symbolic link.".to_owned(),
        })],
        CodeDiffBody::Submodule {
            old_commit,
            new_commit,
        } => {
            let short = |commit: &Option<String>| {
                commit
                    .as_deref()
                    .map_or_else(|| "none".to_owned(), |c| c.chars().take(10).collect())
            };
            vec![safe(&format!(
                "Submodule: commit {} -> {}.",
                short(old_commit),
                short(new_commit)
            ))]
        }
        CodeDiffBody::TooLarge {
            reason,
            old_folder,
            new_folder,
        } => too_large_lines(
            diff,
            *reason,
            old_folder.as_ref(),
            new_folder.as_ref(),
            folders,
        ),
        CodeDiffBody::Unavailable { message, .. } => vec![safe(message)],
    }
}

fn binary_label(diff: &CodeDiff) -> String {
    let sizes = match (&diff.old, &diff.new) {
        (Some(old), Some(new)) => {
            format!(" ({} before, {} after)", size(old.size), size(new.size))
        }
        (None, Some(new)) => format!(" ({})", size(new.size)),
        (Some(old), None) => format!(" ({} before)", size(old.size)),
        (None, None) => String::new(),
    };
    format!("Binary file, not shown{sizes}")
}

fn too_large_lines(
    diff: &CodeDiff,
    reason: TooLargeReason,
    old_folder: Option<&FolderRef>,
    new_folder: Option<&FolderRef>,
    folders: &Folders,
) -> Vec<String> {
    let why = match reason {
        TooLargeReason::VersionSize => "the file is over 1 MB",
        TooLargeReason::ChangedLines => "it changes more than 5,000 lines",
        TooLargeReason::PreviewSize => "the preview is too large to keep every file",
    };
    let mut lines = vec![format!("Too large to show: {why}.")];
    let file_in = |folder: &FolderRef, path: &str| {
        folders
            .path(folder)
            .map(|dir| safe(&format!("{}/{path}", dir.trim_end_matches('/'))))
    };
    let old_path = diff.old_path.as_deref().unwrap_or(&diff.path);
    let old = old_folder.and_then(|folder| file_in(folder, old_path));
    let new = new_folder.and_then(|folder| file_in(folder, &diff.path));
    match (old, new) {
        (Some(old), Some(new)) if old != new => {
            lines.push(format!(
                "Open the version before in `{old}` and the version after in `{new}`."
            ));
        }
        (Some(path), _) | (None, Some(path)) => lines.push(format!("Open it in `{path}`.")),
        (None, None) => {}
    }
    lines
}

/// `40-52`, one number for a single line, `-` for none.
fn range(start: u32, count: u32) -> String {
    match count {
        0 => "-".to_owned(),
        1 => start.to_string(),
        _ => format!("{start}-{}", start.saturating_add(count - 1)),
    }
}

fn unchanged_lines(count: u32) -> String {
    format!(
        "... {count} unchanged line{} ...",
        if count == 1 { "" } else { "s" }
    )
}

fn text_lines(
    hunks: &[CodeHunk],
    folded_after: u32,
    old_no_final_newline: bool,
    new_no_final_newline: bool,
) -> Vec<String> {
    let width = hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .flat_map(|line| [line.old_number, line.new_number])
        .flatten()
        .max()
        .map_or(1, |number| number.to_string().len());
    // The last line of each side is known only when nothing is folded after the last hunk.
    let (last_old, last_new) = match (hunks.last(), folded_after) {
        (Some(last), 0) => (
            last.lines.iter().filter_map(|l| l.old_number).max(),
            last.lines.iter().filter_map(|l| l.new_number).max(),
        ),
        _ => (None, None),
    };
    let mut out = Vec::new();
    for hunk in hunks {
        if hunk.folded_before > 0 {
            out.push(unchanged_lines(hunk.folded_before));
        }
        out.push(format!(
            "@@ {} -> {} @@",
            range(hunk.old_start, hunk.old_lines),
            range(hunk.new_start, hunk.new_lines)
        ));
        for line in &hunk.lines {
            out.push(code_line(line, width));
            let ends_old =
                old_no_final_newline && line.old_number.is_some() && line.old_number == last_old;
            let ends_new =
                new_no_final_newline && line.new_number.is_some() && line.new_number == last_new;
            if ends_old || ends_new {
                out.push("\\ No newline at end of file".to_owned());
            }
        }
    }
    if folded_after > 0 {
        out.push(unchanged_lines(folded_after));
    }
    out
}

fn code_line(line: &CodeLine, width: usize) -> String {
    let number =
        |value: Option<u32>| value.map_or_else(|| " ".repeat(width), |n| format!("{n:>width$}"));
    let sign = match (line.kind, line.marker) {
        (CodeLineKind::Context, _) => " ",
        (CodeLineKind::Added, false) => "+",
        (CodeLineKind::Added, true) => "+!",
        (CodeLineKind::Removed, false) => "-",
        (CodeLineKind::Removed, true) => "-!",
    };
    let text = line.text.trim_end_matches(['\n', '\r']);
    let mut out = format!(
        "{} {} {sign} {}",
        number(line.old_number),
        number(line.new_number),
        safe(text)
    );
    if line.eol_only {
        out.push_str(" (line ending changes)");
    }
    if line.cut {
        out.push_str(" (line shortened)");
    }
    out
}

// ---- an apply preview's file -------------------------------------------------------------------------

const MARKERS_LEGEND: &str = "Lines with ! are the conflict markers `apply markers` would add.";

/// One file of an apply preview: the changes the apply would write, or for a conflict the
/// two changes and what the markers mode would write.
pub fn apply_file_lines(file: &ApplyFileDiff, folders: &Folders, whole: bool) -> Vec<String> {
    match &file.view {
        ApplyFileView::Write { diff, combined } => {
            let mut lines = code_diff_lines(diff, folders, whole);
            if *combined {
                lines.push("Combined with your edits to this file.".to_owned());
            }
            lines
        }
        ApplyFileView::AlreadyInFolder => vec![
            safe(&format!("=== {} (already in your folder)", file.path)),
            "Your folder already has the agents' version; nothing to write.".to_owned(),
        ],
        ApplyFileView::Conflict {
            conflict,
            yours,
            agents,
            markers,
        } => {
            let mut lines = vec![safe(&format!(
                "=== {} (conflict: {})",
                file.path,
                apply_text::conflict_kind(conflict.kind)
            ))];
            lines.push(titled("Your change", yours));
            lines.extend(body_lines(yours, folders, whole));
            lines.push(titled("The agents' change", agents));
            lines.extend(body_lines(agents, folders, whole));
            match &**markers {
                MarkersView::WithMarkers { diff, marker_lines } => {
                    lines.push(format!(
                        "With conflict markers ({marker_lines} marker line{})",
                        if *marker_lines == 1 { "" } else { "s" }
                    ));
                    lines.extend(body_lines(diff, folders, whole));
                    lines.push(MARKERS_LEGEND.to_owned());
                }
                MarkersView::KeepsYours { agent_version } => lines.push(match agent_version {
                    Some(version) => safe(&format!(
                        "Your version stays; the agents' version is in `{version}`"
                    )),
                    None => "Your version stays.".to_owned(),
                }),
            }
            lines
        }
    }
}

fn titled(title: &str, diff: &CodeDiff) -> String {
    match (diff.added, diff.removed) {
        (Some(added), Some(removed)) => format!("{title} (+{added} -{removed})"),
        _ => title.to_owned(),
    }
}

/// One file of a worker's result or of the orchestration branch.
pub fn change_diff_lines(change: &ChangeDiff, folders: &Folders, whole: bool) -> Vec<String> {
    code_diff_lines(&change.diff, folders, whole)
}

#[cfg(test)]
mod tests {
    use super::*;
    use briareu_core::api::{CodeVersion, CodeVersionKind};

    fn line(kind: CodeLineKind, old: Option<u32>, new: Option<u32>, text: &str) -> CodeLine {
        CodeLine {
            kind,
            old_number: old,
            new_number: new,
            text: text.to_owned(),
            cut: false,
            eol_only: false,
            marker: false,
        }
    }

    fn diff(body: CodeDiffBody) -> CodeDiff {
        CodeDiff {
            path: "src/a.rs".into(),
            old_path: None,
            change: CodeChange::Modified,
            old: None,
            new: None,
            mode: None,
            added: Some(1),
            removed: Some(1),
            body,
        }
    }

    fn text(hunks: Vec<CodeHunk>, folded_after: u32) -> CodeDiffBody {
        CodeDiffBody::Text {
            hunks,
            folded_after,
            whole_file: false,
            whole_file_available: true,
            lines_cut: 0,
            replaced_characters: 0,
            old_no_final_newline: false,
            new_no_final_newline: false,
        }
    }

    #[test]
    fn the_line_format_signs_numbers_and_folds() {
        let mut marker = line(
            CodeLineKind::Added,
            None,
            Some(48),
            ">>>>>>> Briareu aec2d48a",
        );
        marker.marker = true;
        let mut eol = line(CodeLineKind::Added, None, Some(49), "x");
        eol.eol_only = true;
        eol.cut = true;
        let hunk = CodeHunk {
            old_start: 40,
            old_lines: 13,
            new_start: 40,
            new_lines: 22,
            folded_before: 3,
            lines: vec![
                line(CodeLineKind::Context, Some(40), Some(40), "unchanged text"),
                line(CodeLineKind::Removed, Some(41), None, "removed text"),
                line(CodeLineKind::Added, None, Some(41), "added text"),
                marker,
                eol,
            ],
        };
        let lines = code_diff_lines(&diff(text(vec![hunk], 120)), &Folders::default(), false);
        assert_eq!(
            lines,
            [
                "=== src/a.rs (changed, +1 -1)",
                "... 3 unchanged lines ...",
                "@@ 40-52 -> 40-61 @@",
                "40 40   unchanged text",
                "41    - removed text",
                "   41 + added text",
                "   48 +! >>>>>>> Briareu aec2d48a",
                "   49 + x (line ending changes) (line shortened)",
                "... 120 unchanged lines ...",
            ]
        );
    }

    #[test]
    fn numbers_align_to_the_widest_and_texts_are_escaped() {
        let hunk = CodeHunk {
            old_start: 8,
            old_lines: 3,
            new_start: 8,
            new_lines: 3,
            folded_before: 0,
            lines: vec![
                line(
                    CodeLineKind::Removed,
                    Some(9),
                    None,
                    "a\u{1b}[2J\u{202e}b\r",
                ),
                line(CodeLineKind::Added, None, Some(100), "x"),
            ],
        };
        let lines = code_diff_lines(&diff(text(vec![hunk], 0)), &Folders::default(), false);
        assert_eq!(lines[2], "  9     - a\\u{1b}[2J\\u{202e}b");
        assert_eq!(lines[3], "    100 + x");
    }

    #[test]
    fn a_side_without_a_final_newline_is_marked_after_its_last_line() {
        let hunk = CodeHunk {
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 1,
            folded_before: 0,
            lines: vec![
                line(CodeLineKind::Removed, Some(1), None, "a"),
                line(CodeLineKind::Added, None, Some(1), "b"),
            ],
        };
        let body = CodeDiffBody::Text {
            hunks: vec![hunk],
            folded_after: 0,
            whole_file: false,
            whole_file_available: true,
            lines_cut: 0,
            replaced_characters: 0,
            old_no_final_newline: false,
            new_no_final_newline: true,
        };
        let lines = code_diff_lines(&diff(body), &Folders::default(), false);
        assert_eq!(
            &lines[2..],
            ["1   - a", "  1 + b", "\\ No newline at end of file"]
        );
    }

    #[test]
    fn labels_read_as_sentences() {
        let mut binary = diff(CodeDiffBody::Binary);
        binary.old = Some(CodeVersion {
            kind: CodeVersionKind::File,
            size: 12_700,
        });
        binary.new = Some(CodeVersion {
            kind: CodeVersionKind::File,
            size: 13_312,
        });
        let lines = code_diff_lines(&binary, &Folders::default(), false);
        assert_eq!(
            lines[1],
            "Binary file, not shown (12.4 KB before, 13.0 KB after)"
        );
        let endings = diff(CodeDiffBody::LineEndings {
            from: LineEnding::Lf,
            to: LineEnding::Crlf,
        });
        assert_eq!(
            code_diff_lines(&endings, &Folders::default(), false)[1],
            "Only the line endings change (from LF to CRLF)."
        );
        assert_eq!(size(10), "10 bytes");
    }

    #[test]
    fn too_large_names_the_folder_to_open() {
        let worker: WorkerId = "00000000-0000-4000-8000-000000000001"
            .parse()
            .expect("a worker id");
        let folders = Folders {
            user: "/home/me/project".into(),
            workers: vec![(worker, "/data/wt/w1".into())],
            orchestration: None,
        };
        let body = CodeDiffBody::TooLarge {
            reason: TooLargeReason::VersionSize,
            old_folder: Some(FolderRef::UserFolder),
            new_folder: Some(FolderRef::Worker { worker_id: worker }),
        };
        let lines = code_diff_lines(&diff(body), &folders, false);
        assert_eq!(lines[1], "Too large to show: the file is over 1 MB.");
        assert_eq!(
            lines[2],
            "Open the version before in `/home/me/project/src/a.rs` and the version after in `/data/wt/w1/src/a.rs`."
        );
        let orchestration = CodeDiffBody::TooLarge {
            reason: TooLargeReason::ChangedLines,
            old_folder: None,
            new_folder: Some(FolderRef::Orchestration),
        };
        // No worktree known: the label stays without a path.
        assert_eq!(
            code_diff_lines(&diff(orchestration), &folders, false).len(),
            2
        );
    }

    #[test]
    fn ranges_are_short() {
        assert_eq!(range(5, 0), "-");
        assert_eq!(range(5, 1), "5");
        assert_eq!(range(5, 3), "5-7");
    }
}
