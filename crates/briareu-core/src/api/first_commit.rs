//! The wire types of the first commit (spec 17.8): the offer a repository refusal carries, the
//! preview, its entries, the outcome and the failures. Each wraps the crate-private types of
//! the engine and the orchestrator, so the engine can change without changing the wire.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::first_commit as engine;
use crate::orchestrator::first_commit as core;
use crate::store::rows::FirstCommitRow;

/// A folder Briareu never makes a first commit in (rule 59).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ProtectedFolder {
    /// The user's home folder.
    Home,
    /// The root of the filesystem.
    FilesystemRoot,
    /// The root of a drive or a mount point.
    DriveRoot,
}

impl From<engine::Protected> for ProtectedFolder {
    fn from(reason: engine::Protected) -> Self {
        match reason {
            engine::Protected::Home => Self::Home,
            engine::Protected::FilesystemRoot => Self::FilesystemRoot,
            engine::Protected::DriveRoot => Self::DriveRoot,
        }
    }
}

/// What a `repo_not_git` or `repo_no_commits` refusal offers (rule 58, 59).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FirstCommitOffer {
    /// Briareu can make the first commit; `init` when `git init` is needed first.
    Offered { folder: String, init: bool },
    /// The folder is inside a repository with no commits whose top folder is `root`.
    InsideRepository { root: String },
    /// A folder Briareu never commits in.
    ProtectedFolder { reason: ProtectedFolder },
}

impl From<crate::orchestrator::FirstCommitOffer> for FirstCommitOffer {
    fn from(offer: crate::orchestrator::FirstCommitOffer) -> Self {
        use crate::orchestrator::FirstCommitOffer as Core;
        match offer {
            Core::Offered { folder, init } => Self::Offered {
                folder: folder.to_string_lossy().into_owned(),
                init,
            },
            Core::InsideRepository { root } => Self::InsideRepository {
                root: root.to_string_lossy().into_owned(),
            },
            Core::ProtectedFolder { reason } => Self::ProtectedFolder {
                reason: reason.into(),
            },
        }
    }
}

/// Why the first commit is not possible (`first_commit_blocked`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FirstCommitBlocker {
    /// The repository already has a commit.
    HasCommits,
    InsideRepository {
        root: String,
    },
    ProtectedFolder {
        reason: ProtectedFolder,
    },
    BareRepository,
}

impl From<engine::Blocker> for FirstCommitBlocker {
    fn from(blocker: engine::Blocker) -> Self {
        match blocker {
            engine::Blocker::HasCommits => Self::HasCommits,
            engine::Blocker::InsideRepository { root } => Self::InsideRepository {
                root: root.to_string_lossy().into_owned(),
            },
            engine::Blocker::Protected { reason } => Self::ProtectedFolder {
                reason: reason.into(),
            },
            engine::Blocker::BareRepository => Self::BareRepository,
        }
    }
}

/// What the first commit does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FirstCommitAction {
    /// `git init`, then the commit.
    InitAndCommit,
    /// The commit in the repository the folder already is.
    Commit,
}

impl From<engine::Action> for FirstCommitAction {
    fn from(action: engine::Action) -> Self {
        match action {
            engine::Action::InitAndCommit => Self::InitAndCommit,
            engine::Action::Commit => Self::Commit,
        }
    }
}

/// The name and the email git would use, read from the environment and the user's git
/// configuration; either can be missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct IdentityDefaults {
    pub name: Option<String>,
    pub email: Option<String>,
}

impl From<engine::IdentityDefaults> for IdentityDefaults {
    fn from(identity: engine::IdentityDefaults) -> Self {
        Self {
            name: identity.name,
            email: identity.email,
        }
    }
}

/// What a line of the commit's file list is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Folder,
    File,
    Symlink,
    /// A nested repository, committed as a link to it.
    Submodule,
}

impl From<engine::EntryKind> for EntryKind {
    fn from(kind: engine::EntryKind) -> Self {
        match kind {
            engine::EntryKind::Folder => Self::Folder,
            engine::EntryKind::File => Self::File,
            engine::EntryKind::Symlink => Self::Symlink,
            engine::EntryKind::Submodule => Self::Submodule,
        }
    }
}

/// One line of the commit's file list: a folder with everything under it rolled up, or one
/// entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FirstCommitEntry {
    /// From the top of the folder, with `/`.
    pub path: String,
    pub name: String,
    pub kind: EntryKind,
    /// Entries under a folder; 1 for anything else.
    pub files: u32,
    pub bytes: u64,
}

impl From<engine::Entry> for FirstCommitEntry {
    fn from(entry: engine::Entry) -> Self {
        Self {
            path: entry.path,
            name: entry.name,
            kind: entry.kind.into(),
            files: entry.files,
            bytes: entry.bytes,
        }
    }
}

/// What a warning is about (rules 68 to 71).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FlagKind {
    Secret,
    BuildOutput,
    LargeFile,
    LargeCommit,
}

impl From<engine::FlagKind> for FlagKind {
    fn from(kind: engine::FlagKind) -> Self {
        match kind {
            engine::FlagKind::Secret => Self::Secret,
            engine::FlagKind::BuildOutput => Self::BuildOutput,
            engine::FlagKind::LargeFile => Self::LargeFile,
            engine::FlagKind::LargeCommit => Self::LargeCommit,
        }
    }
}

/// One warning of the preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FlaggedEntry {
    pub kind: FlagKind,
    /// The file or folder; `None` for the large-commit line.
    pub path: Option<String>,
    pub files: u32,
    pub bytes: u64,
}

impl From<engine::Flagged> for FlaggedEntry {
    fn from(flagged: engine::Flagged) -> Self {
        Self {
            kind: flagged.kind.into(),
            path: flagged.path,
            files: flagged.files,
            bytes: flagged.bytes,
        }
    }
}

/// What the first commit would hold. Paths, modes and sizes only, never content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FirstCommitPreview {
    /// Ties the confirmation to this preview (rule 73).
    pub token: String,
    /// The canonical top folder.
    pub folder: String,
    /// Unix milliseconds the preview was computed at.
    pub as_of: u64,
    pub action: FirstCommitAction,
    pub branch: String,
    pub message: String,
    pub identity: IdentityDefaults,
    pub files: u32,
    pub bytes: u64,
    /// Entries the user had staged that are still in the commit.
    pub staged: u32,
    /// The folder has a `.gitignore` at its top level, whether or not the commit includes it (a
    /// `.gitignore` that ignores itself counts; a symlink with that name counts, even a dangling one).
    pub top_gitignore: bool,
    /// The folder holds nothing but, possibly, its `.git`. With `files == 0` and this false, every
    /// file in the folder is ignored: the commit is empty either way.
    pub folder_empty: bool,
    /// Nested repositories left out of the commit.
    pub nested_repositories: Vec<String>,
    /// The top level of the commit's tree.
    pub top: Vec<FirstCommitEntry>,
    pub flagged: Vec<FlaggedEntry>,
    /// Warnings cut beyond the limit.
    pub flagged_omitted: u32,
}

impl From<core::Previewed> for FirstCommitPreview {
    fn from(previewed: core::Previewed) -> Self {
        let core::Previewed { preview, as_of } = previewed;
        let top = preview.top().into_iter().map(Into::into).collect();
        Self {
            token: preview.token,
            folder: preview.folder.to_string_lossy().into_owned(),
            as_of,
            action: preview.action.into(),
            branch: preview.branch,
            message: engine::MESSAGE.to_owned(),
            identity: preview.identity.into(),
            files: preview.files,
            bytes: preview.bytes,
            staged: preview.staged,
            top_gitignore: preview.top_gitignore,
            folder_empty: preview.folder_empty,
            nested_repositories: preview.nested_repositories,
            top,
            flagged: preview.flagged.into_iter().map(Into::into).collect(),
            flagged_omitted: preview.flagged_omitted,
        }
    }
}

/// Parameters of `preview_first_commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PreviewFirstCommitParams {
    pub folder: String,
}

/// Parameters of `get_first_commit_entries`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GetFirstCommitEntriesParams {
    pub folder: String,
    /// The `token` of the preview on screen.
    pub token: String,
    /// A folder of that preview; `""` is the top.
    pub dir: String,
    /// Every file under `dir`, folders left out, instead of its children.
    pub recursive: bool,
}

/// The entries of one folder of a preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FirstCommitEntries {
    pub dir: String,
    pub entries: Vec<FirstCommitEntry>,
}

/// Parameters of `cancel_first_commit_preview`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CancelFirstCommitPreviewParams {
    pub folder: String,
}

/// The answer of `cancel_first_commit_preview`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CancelledPreview {
    /// A preview of the folder was running and was cancelled.
    pub cancelled: bool,
}

/// Parameters of `make_first_commit`: what the user confirmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MakeFirstCommitParams {
    pub folder: String,
    /// The `token` of the preview the user saw.
    pub token: String,
    pub name: String,
    pub email: String,
    /// The user ticked "I checked these files"; required when the preview flagged anything.
    pub files_checked: bool,
}

/// The first commit Briareu made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FirstCommitBrief {
    pub commit: String,
    pub branch: String,
    pub files: u32,
    /// Unix milliseconds.
    pub made_at: u64,
}

impl From<engine::Made> for FirstCommitBrief {
    fn from(made: engine::Made) -> Self {
        Self {
            commit: made.commit,
            branch: made.branch,
            files: made.files,
            made_at: made.made_at,
        }
    }
}

impl From<&FirstCommitRow> for FirstCommitBrief {
    fn from(row: &FirstCommitRow) -> Self {
        Self {
            commit: row.commit_id.clone(),
            branch: row.branch.clone(),
            files: row.files,
            made_at: row.made_at,
        }
    }
}

/// What `make_first_commit` ended with when it was not an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum FirstCommitOutcome {
    /// The commit was made.
    Committed { first_commit: FirstCommitBrief },
    /// The folder is not what the user confirmed: nothing was done. Review the new preview.
    Changed { preview: Box<FirstCommitPreview> },
    /// The folder has a commit that is not Briareu's: nothing was done.
    AlreadyHasCommit {
        head_ref: Option<String>,
        head_commit: String,
    },
}

impl From<core::FirstCommitResult> for FirstCommitOutcome {
    fn from(result: core::FirstCommitResult) -> Self {
        match result {
            core::FirstCommitResult::Committed(made) => Self::Committed {
                first_commit: made.into(),
            },
            core::FirstCommitResult::Changed(previewed) => Self::Changed {
                preview: Box::new((*previewed).into()),
            },
            core::FirstCommitResult::AlreadyHasCommit {
                head_ref,
                head_commit,
            } => Self::AlreadyHasCommit {
                head_ref,
                head_commit,
            },
        }
    }
}

/// The step a failure happened at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FirstCommitStage {
    /// Reading the folder (preview).
    Read,
    /// `git init`.
    Init,
    /// Staging the files.
    Stage,
    /// `git commit`, hooks included.
    Commit,
    /// A hook changed the staged files, so Briareu's commit was removed.
    HookChangedFiles,
    /// Checking the commit that was made.
    Verify,
}

impl From<engine::Stage> for FirstCommitStage {
    fn from(stage: engine::Stage) -> Self {
        match stage {
            engine::Stage::Read => Self::Read,
            engine::Stage::Init => Self::Init,
            engine::Stage::Staging => Self::Stage,
            engine::Stage::Commit => Self::Commit,
            engine::Stage::HookChangedFiles => Self::HookChangedFiles,
            engine::Stage::Verify => Self::Verify,
        }
    }
}

/// A first commit that failed: no commit was made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FirstCommitFailure {
    pub stage: FirstCommitStage,
    pub message: String,
    /// What git and the hooks printed, cut at 64 KiB.
    pub output: String,
    /// `git init` ran and its empty `.git` stays.
    pub initialized: bool,
}

impl From<engine::Failure> for FirstCommitFailure {
    fn from(failure: engine::Failure) -> Self {
        Self {
            stage: failure.stage.into(),
            message: failure.message,
            output: failure.output,
            initialized: failure.initialized,
        }
    }
}
