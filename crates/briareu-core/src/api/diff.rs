//! The wire types of the code diffs and of the conflict-markers confirmation (spec 16.7). Each
//! answer wraps the core's crate-private result types; the diff bodies themselves
//! ([`CodeDiff`]) are shared with the diff module.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::types::ApplyConflict;
use crate::apply as engine;
use crate::diff::CodeDiff;
use crate::id::{OrchestrationId, SummaryId, WorkerId};
use crate::orchestrator::apply::MarkersConfirmation as CoreConfirmation;
use crate::orchestrator::diff as core;

/// What the conflict-markers mode does with a conflicting path (rule 53).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    /// The path gets conflict markers.
    Markers,
    /// The user's version stays whatever the mode.
    KeepYours,
}

impl From<engine::ConflictResolution> for ConflictResolution {
    fn from(resolution: engine::ConflictResolution) -> Self {
        match resolution {
            engine::ConflictResolution::Markers => Self::Markers,
            engine::ConflictResolution::KeepYours => Self::KeepYours,
        }
    }
}

/// The counts the user confirmed before conflict markers are written (rules 52 to 56): the
/// files that get markers and the files that keep the user's version. They must equal the two
/// groups of the preview being applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MarkersConfirmation {
    pub with_markers: u32,
    pub keep_yours: u32,
}

impl MarkersConfirmation {
    /// The two groups of a preview's conflicts: what a client that reviewed the preview
    /// confirms.
    pub fn of(conflicts: &[ApplyConflict]) -> Self {
        let with_markers = conflicts
            .iter()
            .filter(|conflict| conflict.resolution == ConflictResolution::Markers)
            .count();
        Self {
            with_markers: u32::try_from(with_markers).unwrap_or(u32::MAX),
            keep_yours: u32::try_from(conflicts.len() - with_markers).unwrap_or(u32::MAX),
        }
    }
}

impl From<MarkersConfirmation> for CoreConfirmation {
    fn from(counts: MarkersConfirmation) -> Self {
        Self {
            with_markers: counts.with_markers,
            keep_yours: counts.keep_yours,
        }
    }
}

/// The view of an apply preview file a caller wants shown whole (rule 31).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ApplyDiffView {
    Write,
    Yours,
    Agents,
    Markers,
}

impl From<ApplyDiffView> for core::ApplyDiffView {
    fn from(view: ApplyDiffView) -> Self {
        match view {
            ApplyDiffView::Write => Self::Write,
            ApplyDiffView::Yours => Self::Yours,
            ApplyDiffView::Agents => Self::Agents,
            ApplyDiffView::Markers => Self::Markers,
        }
    }
}

/// Parameters of `get_apply_diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GetApplyDiffParams {
    pub orchestration_id: OrchestrationId,
    /// As in `preview_apply`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub worker_id: Option<WorkerId>,
    /// The `token` of the preview on screen.
    pub token: String,
    /// A path of that preview: a written, unchanged or conflicting file (the old path of a
    /// rename also works).
    pub path: String,
    /// The one view to return whole (rule 31).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub whole_file: Option<ApplyDiffView>,
}

/// The diff views of one path of an apply preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApplyFileDiff {
    pub path: String,
    /// Unix milliseconds the preview was computed at.
    pub as_of: u64,
    pub view: ApplyFileView,
}

/// What the preview shows for one path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApplyFileView {
    /// A file the apply writes; `combined` when it merges the user's edits with the agents'.
    Write { diff: CodeDiff, combined: bool },
    /// The folder already has the agents' version.
    AlreadyInFolder,
    /// A conflicting file: the two changes and what the markers mode would write.
    Conflict {
        conflict: Box<ApplyConflict>,
        /// The base against the folder's file.
        yours: Box<CodeDiff>,
        /// The base against the agents' version.
        agents: Box<CodeDiff>,
        markers: Box<MarkersView>,
    },
}

/// What the markers mode does to a conflicting file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MarkersView {
    /// The folder's file against the file the markers mode would write.
    WithMarkers { diff: CodeDiff, marker_lines: u32 },
    /// The user's version stays; the agents' version can be read at `agent_version`.
    KeepsYours { agent_version: Option<String> },
}

impl From<core::ApplyFileDiffData> for ApplyFileDiff {
    fn from(data: core::ApplyFileDiffData) -> Self {
        let view = match data.view {
            core::ApplyFileViewData::Write { diff, combined } => {
                ApplyFileView::Write { diff, combined }
            }
            core::ApplyFileViewData::AlreadyInFolder => ApplyFileView::AlreadyInFolder,
            core::ApplyFileViewData::Conflict(views) => {
                let core::ConflictViews {
                    conflict,
                    yours,
                    agents,
                    markers,
                } = *views;
                ApplyFileView::Conflict {
                    conflict: Box::new(conflict.into()),
                    yours: Box::new(yours),
                    agents: Box::new(agents),
                    markers: Box::new(markers.into()),
                }
            }
        };
        Self {
            path: data.path,
            as_of: data.as_of,
            view,
        }
    }
}

impl From<core::MarkersViewData> for MarkersView {
    fn from(data: core::MarkersViewData) -> Self {
        match data {
            core::MarkersViewData::WithMarkers { diff, marker_lines } => {
                Self::WithMarkers { diff, marker_lines }
            }
            core::MarkersViewData::KeepsYours { agent_version } => {
                Self::KeepsYours { agent_version }
            }
        }
    }
}

/// What a result diff reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChangeSource {
    /// A worker that ended (any attempt).
    Worker { worker_id: WorkerId },
    /// The orchestration branch as a review summary described it.
    Branch { summary_id: SummaryId },
}

impl From<ChangeSource> for core::ChangeSource {
    fn from(source: ChangeSource) -> Self {
        match source {
            ChangeSource::Worker { worker_id } => Self::Worker(worker_id),
            ChangeSource::Branch { summary_id } => Self::Branch(summary_id),
        }
    }
}

/// Parameters of `get_change_diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GetChangeDiffParams {
    pub orchestration_id: OrchestrationId,
    pub source: ChangeSource,
    /// A path of the result's changed-files list (the new path of a rename).
    pub path: String,
    /// Return the whole file instead of the changes with their context (rule 31).
    pub whole_file: bool,
}

/// Where the new side of a result diff was read from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DiffReadFrom {
    /// The worker's worktree, as it is now.
    Worktree,
    /// A recorded commit.
    Commit { commit: String },
    /// Nothing could be read: the diff says why.
    None,
}

/// The diff of one file of a worker's result or of the orchestration branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChangeDiff {
    pub diff: CodeDiff,
    pub read_from: DiffReadFrom,
    /// A manual worker's uncommitted files left with its folder (rule 44).
    pub uncommitted_unavailable: bool,
}

impl From<core::ChangeDiffData> for ChangeDiff {
    fn from(data: core::ChangeDiffData) -> Self {
        Self {
            diff: data.diff,
            read_from: match data.read_from {
                core::ReadFrom::Worktree => DiffReadFrom::Worktree,
                core::ReadFrom::Commit(commit) => DiffReadFrom::Commit { commit },
                core::ReadFrom::None => DiffReadFrom::None,
            },
            uncommitted_unavailable: data.uncommitted_unavailable,
        }
    }
}
