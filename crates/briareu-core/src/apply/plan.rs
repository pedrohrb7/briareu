//! Per-path decisions (spec 2.2). Pure: three versions of a path in, one decision out, no git
//! and no disk. The engine runs `git merge-file` when a decision asks for it and feeds the
//! outcome back through [`after_merge`].

use crate::git::MergeFileOutcome;
use crate::log::ApplyChange;

text_enum! {
    /// Why a path cannot be applied as it is (rule 8).
    pub enum ConflictKind {
        SameLines => "same_lines",
        BothAdded => "both_added",
        DeletedByYou => "deleted_by_you",
        DeletedByAgent => "deleted_by_agent",
        RenamedByYou => "renamed_by_you",
        RenamedByAgent => "renamed_by_agent",
        Binary => "binary",
        Mode => "mode",
        Submodule => "submodule",
        FileDirectory => "file_directory",
        IgnoredFile => "ignored_file",
        SymlinkInPath => "symlink_in_path",
        CaseClash => "case_clash",
        OutsideSparse => "outside_sparse",
    }
}

/// One version of a path, in working-tree form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Entry {
    Absent,
    File { exec: bool, bytes: Vec<u8> },
    Symlink { target: String },
    Gitlink { oid: String },
}

impl Entry {
    fn file_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::File { bytes, .. } => Some(bytes),
            _ => None,
        }
    }

    fn is_symlink(&self) -> bool {
        matches!(self, Self::Symlink { .. })
    }
}

/// The three versions of one path and what is known about it.
#[derive(Debug)]
pub(crate) struct Sides<'a> {
    /// Where the last non-undone apply left the folder (or the base commit).
    pub(crate) base: &'a Entry,
    /// The agent's version.
    pub(crate) agent: &'a Entry,
    /// The folder's version, read from disk.
    pub(crate) user: &'a Entry,
    /// The user changed this path since the base (it is in `P_U`).
    pub(crate) user_changed: bool,
    /// `.gitattributes` says never merge this path as text.
    pub(crate) binary_attribute: bool,
}

/// What to do with a path whose two sides both changed it as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeJob {
    /// The base version; empty when both sides added the file.
    pub(crate) base: Vec<u8>,
    pub(crate) ours: Vec<u8>,
    pub(crate) theirs: Vec<u8>,
    /// The mode the result takes (already resolved).
    pub(crate) exec: bool,
    /// The mode the folder's file has now.
    pub(crate) user_exec: bool,
    pub(crate) both_added: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decision {
    /// Nothing to write: the folder already has the agent's version.
    Unchanged,
    /// Write this version (an `Absent` entry deletes the path).
    Write(Entry),
    /// Run a three-way merge, then [`after_merge`].
    Merge(MergeJob),
    Conflict(ConflictKind),
}

/// What a finished merge means for the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Merged {
    /// The merged file differs from the user's: write it, combined.
    Combined(Entry),
    /// The merge result is what the user already has.
    Unchanged,
    /// Text conflict; `markers` is the file with conflict markers.
    Conflict {
        kind: ConflictKind,
        markers: Vec<u8>,
    },
    /// Git refused the inputs as binary.
    Binary,
}

/// Applies the rows of spec 2.2 to one path.
pub(crate) fn decide(sides: &Sides<'_>) -> Decision {
    let (b, a, u) = (sides.base, sides.agent, sides.user);
    if u == a {
        return Decision::Unchanged;
    }
    if matches!(b, Entry::Gitlink { .. }) || matches!(a, Entry::Gitlink { .. }) {
        return Decision::Conflict(ConflictKind::Submodule);
    }
    if !sides.user_changed || u == b {
        return Decision::Write(a.clone());
    }
    // Both sides changed the path (or the user deleted it).
    if *u == Entry::Absent {
        return Decision::Conflict(ConflictKind::DeletedByYou);
    }
    if *a == Entry::Absent {
        return Decision::Conflict(ConflictKind::DeletedByAgent);
    }
    if [b, a, u]
        .iter()
        .any(|e| e.is_symlink() || matches!(e, Entry::Gitlink { .. }))
    {
        return Decision::Conflict(ConflictKind::Binary);
    }
    let (
        Entry::File {
            exec: exec_a,
            bytes: bytes_a,
        },
        Entry::File {
            exec: exec_u,
            bytes: bytes_u,
        },
    ) = (a, u)
    else {
        return Decision::Conflict(ConflictKind::Binary);
    };
    let both_added = *b == Entry::Absent;
    let exec = match b {
        Entry::File { exec: exec_b, .. } => {
            let agent_changed = exec_a != exec_b;
            let user_changed = exec_u != exec_b;
            if agent_changed && user_changed && exec_a != exec_u {
                return Decision::Conflict(ConflictKind::Mode);
            }
            if agent_changed && !user_changed {
                *exec_a
            } else {
                *exec_u
            }
        }
        _ => {
            if exec_a != exec_u {
                return Decision::Conflict(ConflictKind::Mode);
            }
            *exec_u
        }
    };
    let base_bytes = b.file_bytes();
    let content = if bytes_a == bytes_u || base_bytes == Some(bytes_a.as_slice()) {
        Some(bytes_u.clone())
    } else if base_bytes == Some(bytes_u.as_slice()) {
        Some(bytes_a.clone())
    } else {
        None
    };
    match content {
        Some(bytes) => write_unless_same(Entry::File { exec, bytes }, u),
        None => {
            let base = base_bytes.unwrap_or_default();
            if sides.binary_attribute || [base, bytes_a, bytes_u].into_iter().any(looks_binary) {
                Decision::Conflict(ConflictKind::Binary)
            } else {
                Decision::Merge(MergeJob {
                    base: base.to_vec(),
                    ours: bytes_u.clone(),
                    theirs: bytes_a.clone(),
                    exec,
                    user_exec: *exec_u,
                    both_added,
                })
            }
        }
    }
}

fn write_unless_same(entry: Entry, user: &Entry) -> Decision {
    if entry == *user {
        Decision::Unchanged
    } else {
        Decision::Write(entry)
    }
}

/// Git's own test for binary content: a NUL byte in the first 8000 bytes.
pub(crate) fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|b| *b == 0)
}

/// Turns the outcome of `git merge-file` for `job` into a result.
pub(crate) fn after_merge(job: &MergeJob, outcome: MergeFileOutcome) -> Merged {
    match outcome {
        MergeFileOutcome::Clean(bytes) => {
            if bytes == job.ours && job.exec == job.user_exec {
                Merged::Unchanged
            } else {
                Merged::Combined(Entry::File {
                    exec: job.exec,
                    bytes,
                })
            }
        }
        MergeFileOutcome::Conflicted { content, .. } => Merged::Conflict {
            kind: if job.both_added {
                ConflictKind::BothAdded
            } else {
                ConflictKind::SameLines
            },
            markers: content,
        },
        MergeFileOutcome::Binary => Merged::Binary,
    }
}

/// The change kind the file list shows for a path.
pub(crate) fn change_of(base: &Entry, agent: &Entry) -> ApplyChange {
    match (base, agent) {
        (Entry::Absent, _) => ApplyChange::Added,
        (_, Entry::Absent) => ApplyChange::Deleted,
        (Entry::File { bytes: b, exec: eb }, Entry::File { bytes: a, exec: ea })
            if b == a && eb != ea =>
        {
            ApplyChange::ModeChanged
        }
        _ => ApplyChange::Modified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> Entry {
        Entry::File {
            exec: false,
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn exec(text: &str) -> Entry {
        Entry::File {
            exec: true,
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn link(target: &str) -> Entry {
        Entry::Symlink {
            target: target.to_owned(),
        }
    }

    fn decide3(b: &Entry, a: &Entry, u: &Entry, user_changed: bool) -> Decision {
        decide(&Sides {
            base: b,
            agent: a,
            user: u,
            user_changed,
            binary_attribute: false,
        })
    }

    #[test]
    fn untouched_by_the_user_is_written() {
        let (b, a) = (file("1\n"), file("2\n"));
        assert_eq!(decide3(&b, &a, &b, false), Decision::Write(a.clone()));
        // A new file: absent in the folder.
        assert_eq!(
            decide3(&Entry::Absent, &a, &Entry::Absent, false),
            Decision::Write(a.clone())
        );
        // A deletion.
        assert_eq!(
            decide3(&b, &Entry::Absent, &b, false),
            Decision::Write(Entry::Absent)
        );
    }

    #[test]
    fn the_user_already_has_it() {
        let (b, a) = (file("1\n"), file("2\n"));
        assert_eq!(decide3(&b, &a, &a, true), Decision::Unchanged);
        assert_eq!(
            decide3(&b, &Entry::Absent, &Entry::Absent, true),
            Decision::Unchanged
        );
    }

    #[test]
    fn both_changed_text_asks_for_a_merge() {
        let b = file("a\nb\nc\n");
        let a = file("A\nb\nc\n");
        let u = file("a\nb\nC\n");
        let Decision::Merge(job) = decide3(&b, &a, &u, true) else {
            panic!("expected a merge");
        };
        assert_eq!(job.base, b"a\nb\nc\n");
        assert_eq!(job.ours, b"a\nb\nC\n");
        assert_eq!(job.theirs, b"A\nb\nc\n");
        assert!(!job.exec && !job.both_added);
    }

    #[test]
    fn both_added_with_different_content_merges_against_an_empty_base() {
        let (a, u) = (file("agent\n"), file("user\n"));
        let Decision::Merge(job) = decide3(&Entry::Absent, &a, &u, true) else {
            panic!("expected a merge");
        };
        assert!(job.base.is_empty() && job.both_added);
    }

    #[test]
    fn deleted_on_one_side_and_changed_on_the_other() {
        let (b, a, u) = (file("1\n"), file("2\n"), file("3\n"));
        assert_eq!(
            decide3(&b, &a, &Entry::Absent, true),
            Decision::Conflict(ConflictKind::DeletedByYou)
        );
        assert_eq!(
            decide3(&b, &Entry::Absent, &u, true),
            Decision::Conflict(ConflictKind::DeletedByAgent)
        );
    }

    #[test]
    fn binary_on_both_sides_conflicts() {
        let b = Entry::File {
            exec: false,
            bytes: vec![0, 1, 2],
        };
        let a = Entry::File {
            exec: false,
            bytes: vec![0, 1, 3],
        };
        let u = Entry::File {
            exec: false,
            bytes: vec![0, 1, 4],
        };
        assert_eq!(
            decide3(&b, &a, &u, true),
            Decision::Conflict(ConflictKind::Binary)
        );
        // Changed by the agent only: written.
        assert_eq!(decide3(&b, &a, &b, false), Decision::Write(a.clone()));
    }

    #[test]
    fn a_binary_attribute_conflicts_even_for_text() {
        let (b, a, u) = (file("a\nb\n"), file("A\nb\n"), file("a\nB\n"));
        let decision = decide(&Sides {
            base: &b,
            agent: &a,
            user: &u,
            user_changed: true,
            binary_attribute: true,
        });
        assert_eq!(decision, Decision::Conflict(ConflictKind::Binary));
    }

    #[test]
    fn nul_after_8000_bytes_is_still_text() {
        let mut bytes = vec![b'x'; 8000];
        bytes.push(0);
        assert!(!looks_binary(&bytes));
        bytes[7999] = 0;
        assert!(looks_binary(&bytes));
    }

    #[test]
    fn symlinks_cannot_be_merged() {
        let (b, a, u) = (link("x"), link("y"), link("z"));
        assert_eq!(
            decide3(&b, &a, &u, true),
            Decision::Conflict(ConflictKind::Binary)
        );
        assert_eq!(decide3(&b, &a, &b, false), Decision::Write(a));
    }

    #[test]
    fn a_submodule_on_the_agent_side_conflicts() {
        let gitlink = Entry::Gitlink {
            oid: "a".repeat(40),
        };
        assert_eq!(
            decide3(&Entry::Absent, &gitlink, &Entry::Absent, false),
            Decision::Conflict(ConflictKind::Submodule)
        );
    }

    #[test]
    fn a_mode_change_by_one_side_is_taken() {
        let (b, a) = (file("same\n"), exec("same\n"));
        // The agent changed only the mode; the user edited the content.
        let u = file("edited\n");
        assert_eq!(decide3(&b, &a, &u, true), Decision::Write(exec("edited\n")));
        // The user changed only the mode; the agent edited the content.
        let (a2, u2) = (file("agent\n"), exec("same\n"));
        assert_eq!(
            decide3(&b, &a2, &u2, true),
            Decision::Write(exec("agent\n"))
        );
    }

    #[test]
    fn a_mode_change_by_both_in_the_same_way_is_fine() {
        let (b, a, u) = (file("1\n"), exec("1\n"), exec("1\n"));
        assert_eq!(decide3(&b, &a, &u, true), Decision::Unchanged);
    }

    #[test]
    fn a_mode_changed_differently_on_both_sides_conflicts() {
        // Base executable; the agent drops the bit, the user keeps it and edits: not a clash.
        let b = exec("1\n");
        assert_eq!(
            decide3(&b, &file("1\n"), &exec("2\n"), true),
            Decision::Write(file("2\n"))
        );
        // Both added with different modes and different content.
        assert_eq!(
            decide3(&Entry::Absent, &exec("x\n"), &file("y\n"), true),
            Decision::Conflict(ConflictKind::Mode)
        );
    }

    #[test]
    fn a_clean_merge_is_combined_and_an_identical_one_is_unchanged() {
        let job = MergeJob {
            base: b"b".to_vec(),
            ours: b"u".to_vec(),
            theirs: b"a".to_vec(),
            exec: false,
            user_exec: false,
            both_added: false,
        };
        assert_eq!(
            after_merge(&job, MergeFileOutcome::Clean(b"m".to_vec())),
            Merged::Combined(file("m"))
        );
        assert_eq!(
            after_merge(&job, MergeFileOutcome::Clean(b"u".to_vec())),
            Merged::Unchanged
        );
    }

    #[test]
    fn a_conflicted_merge_keeps_the_markers_and_names_the_kind() {
        let mut job = MergeJob {
            base: Vec::new(),
            ours: b"u".to_vec(),
            theirs: b"a".to_vec(),
            exec: false,
            user_exec: false,
            both_added: true,
        };
        let outcome = || MergeFileOutcome::Conflicted {
            conflicts: 1,
            content: b"<<<<<<<".to_vec(),
        };
        assert_eq!(
            after_merge(&job, outcome()),
            Merged::Conflict {
                kind: ConflictKind::BothAdded,
                markers: b"<<<<<<<".to_vec()
            }
        );
        job.both_added = false;
        assert!(matches!(
            after_merge(&job, outcome()),
            Merged::Conflict {
                kind: ConflictKind::SameLines,
                ..
            }
        ));
        assert_eq!(after_merge(&job, MergeFileOutcome::Binary), Merged::Binary);
    }

    #[test]
    fn change_kinds() {
        assert_eq!(change_of(&Entry::Absent, &file("x")), ApplyChange::Added);
        assert_eq!(change_of(&file("x"), &Entry::Absent), ApplyChange::Deleted);
        assert_eq!(change_of(&file("x"), &file("y")), ApplyChange::Modified);
        assert_eq!(change_of(&file("x"), &exec("x")), ApplyChange::ModeChanged);
    }
}
