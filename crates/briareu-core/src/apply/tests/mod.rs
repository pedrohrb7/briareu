//! The engine against real repositories (spec Testing, "Real-repository matrix").
//!
//! These are unit tests, not `tests/apply_*.rs`: the engine is crate-private, like the store
//! (see `crates/briareu-core/CLAUDE.md`). Each case builds the base, agent and user states with
//! real git, previews, applies, checks the folder byte for byte and that nothing was written to
//! the index, refs, stash or object database, then undoes.

mod conflicts;
mod faults;
mod folder;
mod manual;
mod preview_files;
mod undo;

use std::cell::Cell;
use std::path::Path;

use super::{Agent, CommitOutcome, Engine, SnapshotSlot, Target};
use crate::git::Git;
use crate::store::rows::ApplyMode;
use crate::support::repo::{TempRepo, temp_repo};

/// The third marker label of the test targets.
pub(super) const LABEL: &str = "Briareu 0123abcd";

/// A repository on `main` with its base commit, and a data directory for snapshots.
pub(super) struct Scene {
    pub(super) repo: TempRepo,
    pub(super) data: tempfile::TempDir,
    pub(super) base: String,
    slots: Cell<u32>,
}

impl Scene {
    /// A repository whose base commit also holds `files`.
    pub(super) fn new(files: &[(&str, &str)]) -> Self {
        let repo = temp_repo();
        for (path, text) in files {
            repo.write(path, text.as_bytes());
        }
        let base = if files.is_empty() {
            repo.git(&["rev-parse", "HEAD"]).trim().to_owned()
        } else {
            repo.commit_all("base")
        };
        Self {
            repo,
            data: tempfile::tempdir().expect("data directory"),
            base,
            slots: Cell::new(0),
        }
    }

    pub(super) fn path(&self) -> &Path {
        self.repo.path()
    }

    /// A branch `name` cut from `from`, with the commit `edit` makes; the folder goes back to
    /// `main`. Returns the tip.
    pub(super) fn agent(&self, name: &str, from: &str, edit: impl FnOnce(&TempRepo)) -> String {
        self.repo.git(&["checkout", "-q", "-b", name, from]);
        edit(&self.repo);
        let tip = self.repo.commit_all(&format!("agent {name}"));
        self.repo.git(&["checkout", "-q", "main"]);
        tip
    }

    pub(super) fn target(&self, tip: &str) -> Target {
        Target {
            folder: self.path().to_path_buf(),
            base: self.base.clone(),
            agent: Agent::Commit {
                tip: tip.to_owned(),
            },
            marker_label: LABEL.to_owned(),
        }
    }

    pub(super) fn engine(&self) -> Engine {
        Engine::new(Git::default())
    }

    pub(super) fn slot(&self) -> SnapshotSlot {
        let n = self.slots.get() + 1;
        self.slots.set(n);
        SnapshotSlot {
            apply_id: format!("a{n:07x}-0000-4000-8000-000000000000"),
            dir: self.data.path().join(format!("applies/{n}")),
        }
    }

    pub(super) fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path().join(rel))
            .unwrap_or_else(|e| panic!("reading {rel}: {e}"))
    }

    pub(super) fn exists(&self, rel: &str) -> bool {
        std::fs::symlink_metadata(self.path().join(rel)).is_ok()
    }

    pub(super) fn remove(&self, rel: &str) {
        std::fs::remove_file(self.path().join(rel)).expect("remove");
    }

    /// Everything an apply must never change: `HEAD`, the index entries, the refs, the stash and
    /// the object count.
    pub(super) fn fingerprint(&self) -> String {
        [
            self.repo.git(&["rev-parse", "HEAD"]),
            self.repo.git(&["ls-files", "-s"]),
            self.repo.git(&["for-each-ref"]),
            self.repo.git(&["stash", "list"]),
            self.repo.git(&["count-objects", "-v"]),
        ]
        .join("\n--\n")
    }

    /// The folder's files (not `.git`) with their contents, sorted.
    pub(super) fn tree(&self) -> Vec<(String, Vec<u8>)> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
            let mut entries: Vec<_> = std::fs::read_dir(dir)
                .expect("read_dir")
                .map(|e| e.expect("entry"))
                .collect();
            entries.sort_by_key(std::fs::DirEntry::file_name);
            for entry in entries {
                let path = entry.path();
                let rel = path
                    .strip_prefix(root)
                    .expect("inside")
                    .to_string_lossy()
                    .into_owned();
                if rel == ".git" {
                    continue;
                }
                let kind = entry.file_type().expect("type");
                if kind.is_dir() {
                    walk(root, &path, out);
                } else if kind.is_symlink() {
                    let target = std::fs::read_link(&path).expect("link");
                    out.push((rel, format!("-> {}", target.display()).into_bytes()));
                } else {
                    out.push((rel, std::fs::read(&path).expect("read")));
                }
            }
        }
        let mut out = Vec::new();
        walk(self.path(), self.path(), &mut out);
        out
    }
}

/// Previews and applies in one go, as a user confirming the preview would.
pub(super) async fn run(
    scene: &Scene,
    engine: &Engine,
    target: &Target,
    mode: ApplyMode,
) -> (CommitOutcome, SnapshotSlot) {
    let preview = engine.prepare(target).await.expect("prepare");
    let slot = scene.slot();
    let outcome = engine
        .commit(target, &preview.preview.token, mode, &slot)
        .await
        .expect("commit");
    (outcome, slot)
}

pub(super) fn applied(outcome: CommitOutcome) -> Vec<crate::log::AppliedFile> {
    match outcome {
        CommitOutcome::Applied { files } => files,
        CommitOutcome::RolledBack(report) => panic!("rolled back: {report:?}"),
        CommitOutcome::Changed(_) => panic!("changed"),
        CommitOutcome::Conflicts(preview) => panic!("conflicts: {:?}", preview.preview.conflicts),
    }
}

pub(super) fn outcome_of<'a>(
    files: &'a [crate::log::AppliedFile],
    path: &str,
) -> &'a crate::log::AppliedFile {
    files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("no row for {path} in {files:?}"))
}
