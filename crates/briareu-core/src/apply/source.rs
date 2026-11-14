//! The three sides of an apply (spec 2.1): which paths the agent and the user changed, and the
//! version of a path each side holds, always in working-tree form.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::Path;

use super::plan::Entry;
use super::{Agent, ApplyError, Target};
use crate::git::{Git, GitError, RawChange, RawStatus};

const GITLINK: u32 = 0o160_000;
const SYMLINK: u32 = 0o120_000;

/// One path the agent changed, with git's view of both ends.
#[derive(Debug, Clone)]
pub(super) struct PathChange {
    pub(super) path: String,
    pub(super) old_mode: u32,
    pub(super) old_oid: String,
    pub(super) new_mode: u32,
    pub(super) new_oid: String,
}

impl From<RawChange> for PathChange {
    fn from(raw: RawChange) -> Self {
        Self {
            path: raw.path,
            old_mode: raw.old_mode,
            old_oid: raw.old_oid,
            new_mode: raw.new_mode,
            new_oid: raw.new_oid,
        }
    }
}

/// What the agent changed.
pub(super) struct AgentChanges {
    pub(super) changes: Vec<PathChange>,
    /// Renames git pairs with `-M` (old path to new path); labels only.
    pub(super) renames: HashMap<String, String>,
    /// A manual worktree holds changes beyond its branch tip.
    pub(super) included_uncommitted: bool,
}

/// `P_A`: the paths the agent changed against the base.
pub(super) async fn agent_changes(git: &Git, target: &Target) -> Result<AgentChanges, ApplyError> {
    match &target.agent {
        Agent::Commit { tip } => {
            let raw = git
                .diff_commits_raw(&target.folder, &target.base, tip, false)
                .await?;
            let paired = git
                .diff_commits_raw(&target.folder, &target.base, tip, true)
                .await?;
            Ok(AgentChanges {
                changes: raw.into_iter().map(PathChange::from).collect(),
                renames: rename_pairs(paired),
                included_uncommitted: false,
            })
        }
        Agent::Worktree { path } => {
            let raw = git.diff_worktree_raw(path, &target.base, false).await?;
            let untracked = git.untracked_files(path).await?;
            let paired = git.diff_worktree_raw(path, &target.base, true).await?;
            let beyond_tip = !git.diff_worktree_raw(path, "HEAD", false).await?.is_empty()
                || !untracked.is_empty();
            let mut changes: Vec<PathChange> = raw
                .into_iter()
                .filter(|c| c.status != RawStatus::Unmerged)
                .map(PathChange::from)
                .collect();
            let known: HashSet<String> = changes.iter().map(|c| c.path.clone()).collect();
            changes.extend(
                untracked
                    .into_iter()
                    .filter(|p| !known.contains(p))
                    .map(|path| PathChange {
                        path,
                        old_mode: 0,
                        old_oid: String::new(),
                        new_mode: 0o100_644,
                        new_oid: String::new(),
                    }),
            );
            changes.sort_by(|a, b| a.path.cmp(&b.path));
            Ok(AgentChanges {
                changes,
                renames: rename_pairs(paired),
                included_uncommitted: beyond_tip,
            })
        }
    }
}

fn rename_pairs(raw: Vec<RawChange>) -> HashMap<String, String> {
    raw.into_iter()
        .filter(|c| c.status == RawStatus::Renamed)
        .filter_map(|c| c.old_path.map(|old| (old, c.path)))
        .collect()
}

/// `P_U`: what the user changed in the folder against the base (a commit since the start counts),
/// untracked files included. A path deleted from the index but present on disk shows in both
/// lists and is the user's modification.
pub(super) async fn user_changes(
    git: &Git,
    folder: &Path,
    base: &str,
) -> Result<HashSet<String>, GitError> {
    let mut set: HashSet<String> = git
        .diff_worktree_raw(folder, base, false)
        .await?
        .into_iter()
        .map(|c| c.path)
        .collect();
    set.extend(git.untracked_files(folder).await?);
    Ok(set)
}

/// The renames the user made (old path to new path), for labels only.
pub(super) async fn user_renames(
    git: &Git,
    folder: &Path,
    base: &str,
) -> Result<HashMap<String, String>, GitError> {
    Ok(rename_pairs(
        git.diff_worktree_raw(folder, base, true).await?,
    ))
}

/// A version of a path stored in git, in working-tree form as `folder` would check it out.
pub(super) async fn git_entry(
    git: &Git,
    folder: &Path,
    mode: u32,
    oid: &str,
    path: &str,
) -> Result<Entry, GitError> {
    match mode {
        0 => Ok(Entry::Absent),
        GITLINK => Ok(Entry::Gitlink {
            oid: oid.to_owned(),
        }),
        SYMLINK => {
            let bytes = git.filtered_blob(folder, oid, path).await?;
            Ok(Entry::Symlink {
                target: String::from_utf8_lossy(&bytes).into_owned(),
            })
        }
        _ => Ok(Entry::File {
            exec: mode & 0o111 != 0,
            bytes: git.filtered_blob(folder, oid, path).await?,
        }),
    }
}

/// A path on disk below `root`. A directory, a device or anything that is not a file or a link
/// reads as absent; the folder checks refuse writing over those.
pub(super) fn read_disk(root: &Path, path: &str) -> io::Result<Entry> {
    let target = root.join(path);
    let metadata = match fs::symlink_metadata(&target) {
        Ok(m) => m,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(Entry::Absent);
        }
        Err(e) => return Err(e),
    };
    let kind = metadata.file_type();
    if kind.is_symlink() {
        let link = fs::read_link(&target)?;
        return Ok(Entry::Symlink {
            target: link.to_string_lossy().into_owned(),
        });
    }
    if kind.is_file() {
        return Ok(Entry::File {
            exec: exec_bit(&metadata),
            bytes: fs::read(&target)?,
        });
    }
    Ok(Entry::Absent)
}

#[cfg(unix)]
fn exec_bit(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn exec_bit(_metadata: &fs::Metadata) -> bool {
    false
}
