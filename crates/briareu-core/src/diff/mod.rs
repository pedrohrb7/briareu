//! Code diffs for the viewer (spec 16.1): pure, no git, no disk, no store. Two versions of a
//! path in, one [`CodeDiff`] out; callers run it in `spawn_blocking`.
//!
//! The body of a diff is the first row that matches, in this order: submodule, symlink, a
//! version too large, binary, equal bytes, only line endings, too many changed lines, text.

mod hunks;
mod lines;
pub mod markers;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::id::WorkerId;

/// A version over this many bytes is not read for a diff (1 MiB).
pub const MAX_VERSION_BYTES: u64 = 1_048_576;
/// More added plus removed lines than this and the diff is not shown.
pub const MAX_CHANGED_LINES: u32 = 5_000;
/// A line longer than this many characters is cut.
pub const MAX_LINE_CHARS: usize = 2_000;
/// Whole-file view is offered up to this many lines of the longer side.
pub const WHOLE_FILE_MAX_LINES: usize = 20_000;
/// Unchanged lines kept around a change.
pub const CONTEXT_LINES: usize = 3;
/// The line diff stops refining after this many seconds (the result stays correct).
pub const DIFF_DEADLINE: u64 = 2;
/// Git's own test for binary content: a NUL in the first bytes.
const BINARY_PROBE: usize = 8000;

/// One side of a diff, in working-tree form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Version {
    Absent,
    File {
        exec: bool,
        bytes: Vec<u8>,
        /// `merge=binary` or `-merge` applies to the path.
        binary_attribute: bool,
    },
    Symlink {
        target: String,
    },
    Gitlink {
        oid: String,
    },
    /// A file over [`MAX_VERSION_BYTES`]; its content was never read.
    TooLarge {
        size: u64,
        exec: bool,
    },
}

impl Version {
    /// A file; one over the limit becomes [`Version::TooLarge`].
    pub fn file(exec: bool, bytes: Vec<u8>, binary_attribute: bool) -> Self {
        if bytes.len() as u64 > MAX_VERSION_BYTES {
            Self::TooLarge {
                size: bytes.len() as u64,
                exec,
            }
        } else {
            Self::File {
                exec,
                bytes,
                binary_attribute,
            }
        }
    }

    fn exec(&self) -> Option<bool> {
        match self {
            Self::File { exec, .. } | Self::TooLarge { exec, .. } => Some(*exec),
            _ => None,
        }
    }

    fn code_version(&self) -> Option<CodeVersion> {
        match self {
            Self::Absent => None,
            Self::File { bytes, .. } => Some(CodeVersion {
                kind: CodeVersionKind::File,
                size: bytes.len() as u64,
            }),
            Self::TooLarge { size, .. } => Some(CodeVersion {
                kind: CodeVersionKind::File,
                size: *size,
            }),
            Self::Symlink { target } => Some(CodeVersion {
                kind: CodeVersionKind::Symlink,
                size: target.len() as u64,
            }),
            Self::Gitlink { .. } => Some(CodeVersion {
                kind: CodeVersionKind::Submodule,
                size: 0,
            }),
        }
    }

    fn is_binary(&self) -> bool {
        match self {
            Self::File {
                bytes,
                binary_attribute,
                ..
            } => *binary_attribute || bytes.iter().take(BINARY_PROBE).any(|b| *b == 0),
            _ => false,
        }
    }
}

/// What the caller asks of [`compute`].
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Return every line in one hunk (honored only when `whole_file_available`).
    pub whole_file: bool,
    /// Marker-line flags of the new side (see [`markers::flags`]); only added lines are marked.
    pub marker_flags: Option<Vec<bool>>,
}

/// What happens to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum CodeChange {
    Added,
    Modified,
    Deleted,
    Renamed,
    Unchanged,
}

/// The kind of a version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum CodeVersionKind {
    File,
    Symlink,
    Submodule,
}

/// A side of the diff as the header shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CodeVersion {
    pub kind: CodeVersionKind,
    /// Bytes of a file, of a link target; 0 for a submodule.
    pub size: u64,
}

/// The executable bit changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ModeChange {
    /// The new side is executable.
    pub executable: bool,
}

/// The line ending style of a side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    Lf,
    Crlf,
    Mixed,
}

/// Why a diff is not shown for size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum TooLargeReason {
    VersionSize,
    ChangedLines,
    PreviewSize,
}

/// Why the changes of a result cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DiffUnavailableReason {
    NoRecordedCommit,
    CommitMissing,
    RepositoryMissing,
    UncommittedGone,
    OutsideFolder,
}

impl DiffUnavailableReason {
    /// The sentence the viewer shows (spec 16.3).
    pub fn message(self) -> &'static str {
        match self {
            Self::NoRecordedCommit => {
                "Changes unavailable: Briareu did not record a commit for this result."
            }
            Self::CommitMissing => {
                "Changes unavailable: the repository no longer has the commit of this result (git may have cleaned it up)."
            }
            Self::RepositoryMissing => {
                "Changes unavailable: the repository is missing or is no longer a git repository."
            }
            Self::UncommittedGone => {
                "Changes unavailable: this file was not committed and left with the worker's folder."
            }
            Self::OutsideFolder => {
                "Changes unavailable: the path goes through a symbolic link, which Briareu does not follow."
            }
        }
    }
}

/// A folder the user can open from a "too large" diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FolderRef {
    UserFolder,
    Worker { worker_id: WorkerId },
    Orchestration,
}

/// What a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum CodeLineKind {
    Context,
    Added,
    Removed,
}

/// One line of a hunk, without its terminator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CodeLine {
    pub kind: CodeLineKind,
    /// 1-based, on the old side (context and removed lines).
    pub old_number: Option<u32>,
    /// 1-based, on the new side (context and added lines).
    pub new_number: Option<u32>,
    pub text: String,
    /// The line was longer than the limit and shows its first characters only.
    pub cut: bool,
    /// Only the line ending of this line changed.
    pub eol_only: bool,
    /// An added line that is a conflict marker the apply would write.
    pub marker: bool,
}

/// A run of changes with its context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CodeHunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    /// Unchanged lines hidden before this hunk.
    pub folded_before: u32,
    pub lines: Vec<CodeLine>,
}

/// What the viewer shows for one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CodeDiffBody {
    Text {
        hunks: Vec<CodeHunk>,
        /// Unchanged lines hidden after the last hunk.
        folded_after: u32,
        whole_file: bool,
        whole_file_available: bool,
        lines_cut: u32,
        replaced_characters: u32,
        old_no_final_newline: bool,
        new_no_final_newline: bool,
    },
    NoTextChange,
    LineEndings {
        from: LineEnding,
        to: LineEnding,
    },
    Binary,
    Symlink {
        old_target: Option<String>,
        new_target: Option<String>,
    },
    Submodule {
        old_commit: Option<String>,
        new_commit: Option<String>,
    },
    TooLarge {
        reason: TooLargeReason,
        old_folder: Option<FolderRef>,
        new_folder: Option<FolderRef>,
    },
    Unavailable {
        reason: DiffUnavailableReason,
        message: String,
    },
}

/// The diff of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CodeDiff {
    pub path: String,
    /// The old path of a rename.
    pub old_path: Option<String>,
    pub change: CodeChange,
    pub old: Option<CodeVersion>,
    pub new: Option<CodeVersion>,
    /// Both sides are files and the executable bit differs.
    pub mode: Option<ModeChange>,
    /// `None` when no line diff was computed.
    pub added: Option<u32>,
    pub removed: Option<u32>,
    pub body: CodeDiffBody,
}

impl CodeDiff {
    /// A diff whose changes cannot be read (spec 16.3); the caller knows the path and change.
    pub fn unavailable(
        path: &str,
        old_path: Option<&str>,
        change: CodeChange,
        reason: DiffUnavailableReason,
    ) -> Self {
        Self {
            path: path.to_owned(),
            old_path: old_path.map(str::to_owned),
            change,
            old: None,
            new: None,
            mode: None,
            added: None,
            removed: None,
            body: CodeDiffBody::Unavailable {
                reason,
                message: reason.message().to_owned(),
            },
        }
    }
}

/// Diffs `old` against `new` for `path` (`old_path` for a rename, whose old side is the file
/// at that path).
pub fn compute(
    path: &str,
    old_path: Option<&str>,
    old: &Version,
    new: &Version,
    options: &Options,
) -> CodeDiff {
    let mut diff = CodeDiff {
        path: path.to_owned(),
        old_path: old_path.map(str::to_owned),
        change: change_of(old_path.is_some(), old, new),
        old: old.code_version(),
        new: new.code_version(),
        mode: match (old.exec(), new.exec()) {
            (Some(a), Some(b)) if a != b => Some(ModeChange { executable: b }),
            _ => None,
        },
        added: None,
        removed: None,
        body: CodeDiffBody::NoTextChange,
    };
    diff.body = body_of(old, new, options, &mut diff);
    diff
}

fn change_of(renamed: bool, old: &Version, new: &Version) -> CodeChange {
    if renamed {
        CodeChange::Renamed
    } else if *old == Version::Absent && *new != Version::Absent {
        CodeChange::Added
    } else if *new == Version::Absent && *old != Version::Absent {
        CodeChange::Deleted
    } else if old == new {
        CodeChange::Unchanged
    } else {
        CodeChange::Modified
    }
}

fn submodule_or_link_side(version: &Version) -> (Option<String>, Option<String>) {
    match version {
        Version::Gitlink { oid } => (Some(oid.clone()), None),
        Version::Symlink { target } => (None, Some(target.clone())),
        _ => (None, None),
    }
}

fn body_of(old: &Version, new: &Version, options: &Options, head: &mut CodeDiff) -> CodeDiffBody {
    let is = |v: &Version, f: fn(&Version) -> bool| f(v);
    if is(old, |v| matches!(v, Version::Gitlink { .. }))
        || is(new, |v| matches!(v, Version::Gitlink { .. }))
    {
        let commit = |v: &Version| submodule_or_link_side(v).0;
        return CodeDiffBody::Submodule {
            old_commit: commit(old),
            new_commit: commit(new),
        };
    }
    if is(old, |v| matches!(v, Version::Symlink { .. }))
        || is(new, |v| matches!(v, Version::Symlink { .. }))
    {
        let target = |v: &Version| submodule_or_link_side(v).1;
        return CodeDiffBody::Symlink {
            old_target: target(old),
            new_target: target(new),
        };
    }
    if matches!(old, Version::TooLarge { .. }) || matches!(new, Version::TooLarge { .. }) {
        return CodeDiffBody::TooLarge {
            reason: TooLargeReason::VersionSize,
            old_folder: None,
            new_folder: None,
        };
    }
    if old.is_binary() || new.is_binary() {
        return CodeDiffBody::Binary;
    }
    fn bytes(v: &Version) -> &[u8] {
        match v {
            Version::File { bytes, .. } => bytes.as_slice(),
            _ => &[],
        }
    }
    let (old_bytes, new_bytes) = (bytes(old), bytes(new));
    let both_present = *old != Version::Absent && *new != Version::Absent;
    let both_absent = *old == Version::Absent && *new == Version::Absent;
    if (both_present || both_absent) && old_bytes == new_bytes {
        return CodeDiffBody::NoTextChange;
    }
    if both_present && lines::equal_ignoring_crlf(old_bytes, new_bytes) {
        return CodeDiffBody::LineEndings {
            from: lines::line_ending(old_bytes),
            to: lines::line_ending(new_bytes),
        };
    }
    let old_lines = lines::split(old_bytes);
    let new_lines = lines::split(new_bytes);
    let diffed = hunks::diff(&old_lines, &new_lines);
    if diffed.added.saturating_add(diffed.removed) > MAX_CHANGED_LINES {
        head.added = Some(diffed.added);
        head.removed = Some(diffed.removed);
        return CodeDiffBody::TooLarge {
            reason: TooLargeReason::ChangedLines,
            old_folder: None,
            new_folder: None,
        };
    }
    head.added = Some(diffed.added);
    head.removed = Some(diffed.removed);
    let available = old_lines.len().max(new_lines.len()) <= WHOLE_FILE_MAX_LINES;
    let whole_file = options.whole_file && available;
    let rendered = hunks::render(
        &old_lines,
        &new_lines,
        &diffed,
        whole_file,
        options.marker_flags.as_deref(),
    );
    CodeDiffBody::Text {
        hunks: rendered.hunks,
        folded_after: rendered.folded_after,
        whole_file,
        whole_file_available: available,
        lines_cut: rendered.lines_cut,
        replaced_characters: rendered.replaced_characters,
        old_no_final_newline: !old_bytes.is_empty() && !old_bytes.ends_with(b"\n"),
        new_no_final_newline: !new_bytes.is_empty() && !new_bytes.ends_with(b"\n"),
    }
}
