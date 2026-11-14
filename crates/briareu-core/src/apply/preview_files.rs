//! The file versions a preview judged (spec 16.2), kept instead of dropped so the orchestrator can
//! cache them per preview token and build the diffs of the apply dialog from them.
//!
//! The engine already holds every version in memory while it analyzes; [`PreviewFiles`] is that
//! analysis in the diff module's own terms ([`Version`]). A version over
//! [`MAX_VERSION_BYTES`] is kept as [`Version::TooLarge`], its content dropped.

use std::collections::{HashMap, HashSet};

use super::plan::{ConflictKind, Entry, MergeJob};
use super::{Item, Preview, Resolved};
use crate::diff::{MAX_VERSION_BYTES, Version};
use crate::git::ConflictStyle;

impl Version {
    /// A version of the apply engine's [`Entry`]; a file over [`MAX_VERSION_BYTES`] becomes
    /// [`Version::TooLarge`] without copying its content.
    pub(crate) fn from_entry(entry: &Entry, binary_attribute: bool) -> Self {
        match entry {
            Entry::Absent => Self::Absent,
            Entry::File { exec, bytes } => {
                if bytes.len() as u64 > MAX_VERSION_BYTES {
                    Self::TooLarge {
                        size: bytes.len() as u64,
                        exec: *exec,
                    }
                } else {
                    Self::File {
                        exec: *exec,
                        bytes: bytes.clone(),
                        binary_attribute,
                    }
                }
            }
            Entry::Symlink { target } => Self::Symlink {
                target: target.clone(),
            },
            Entry::Gitlink { oid } => Self::Gitlink { oid: oid.clone() },
        }
    }

    /// Bytes of content this version keeps in memory.
    fn kept_bytes(&self) -> u64 {
        match self {
            Self::File { bytes, .. } => bytes.len() as u64,
            Self::Symlink { target } => target.len() as u64,
            Self::Gitlink { oid } => oid.len() as u64,
            Self::Absent | Self::TooLarge { .. } => 0,
        }
    }
}

/// The inputs of a text merge, kept so the marker flags can rerun it with another marker size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeInputs {
    /// The base version; empty when both sides added the file.
    pub(crate) base: Vec<u8>,
    /// The folder's file.
    pub(crate) ours: Vec<u8>,
    /// The agents' file.
    pub(crate) theirs: Vec<u8>,
    pub(crate) both_added: bool,
}

impl MergeInputs {
    /// `None` when any input is over the diff limit: nothing is kept then.
    fn of(job: &MergeJob) -> Option<Self> {
        let limit = usize::try_from(MAX_VERSION_BYTES).unwrap_or(usize::MAX);
        [&job.base, &job.ours, &job.theirs]
            .iter()
            .all(|bytes| bytes.len() <= limit)
            .then(|| Self {
                base: job.base.clone(),
                ours: job.ours.clone(),
                theirs: job.theirs.clone(),
                both_added: job.both_added,
            })
    }

    fn kept_bytes(&self) -> u64 {
        (self.base.len() + self.ours.len() + self.theirs.len()) as u64
    }
}

/// What the preview decided for one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PreviewResolution {
    /// The apply writes `after` (`Absent` deletes the path); `combined` when it is the merge of
    /// both sides.
    Write { after: Version, combined: bool },
    /// The folder already has the agent's version.
    Unchanged,
    /// The path cannot be applied as it is.
    Conflict {
        kind: ConflictKind,
        /// The file with conflict markers, for the kinds that have them (the exact bytes the
        /// markers mode writes).
        markers: Option<Version>,
        /// The merge that produced `markers`.
        merge: Option<MergeInputs>,
    },
}

/// One path of the agents' changes with its three versions and the verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewItem {
    pub(crate) path: String,
    /// The base version (`B`).
    pub(crate) base: Version,
    /// The folder's file at preview time.
    pub(crate) user: Version,
    /// The agents' version.
    pub(crate) agent: Version,
    pub(crate) resolution: PreviewResolution,
}

impl PreviewItem {
    fn kept_bytes(&self) -> u64 {
        let resolution = match &self.resolution {
            PreviewResolution::Write { after, .. } => after.kept_bytes(),
            PreviewResolution::Unchanged => 0,
            PreviewResolution::Conflict { markers, merge, .. } => {
                markers.as_ref().map_or(0, Version::kept_bytes)
                    + merge.as_ref().map_or(0, MergeInputs::kept_bytes)
            }
        };
        self.base.kept_bytes() + self.user.kept_bytes() + self.agent.kept_bytes() + resolution
    }
}

/// The user's file at the new name, for a `renamed_by_you` conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UserRename {
    pub(crate) to: String,
    pub(crate) file: Version,
}

/// Everything the analysis of a preview held, in the diff module's terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewFiles {
    /// In the order of the agents' changes.
    pub(crate) items: Vec<PreviewItem>,
    /// The agents' renames (old name to new name), for the labels.
    pub(crate) renames: HashMap<String, String>,
    /// `renamed_by_you` conflicts by their path (the old name): the user's file at the new name.
    pub(crate) user_renames: HashMap<String, UserRename>,
    /// The folder's `merge.conflictStyle` the markers were made with.
    pub(crate) style: ConflictStyle,
    /// The third marker label the markers carry.
    pub(crate) marker_label: String,
}

impl PreviewFiles {
    /// The content kept, for the preview cache's budget.
    pub(crate) fn bytes(&self) -> u64 {
        self.items.iter().map(PreviewItem::kept_bytes).sum::<u64>()
            + self
                .user_renames
                .values()
                .map(|rename| rename.file.kept_bytes())
                .sum::<u64>()
    }
}

/// A preview with the versions it judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Prepared {
    pub(crate) preview: Preview,
    pub(crate) files: PreviewFiles,
}

/// What the analysis keeps besides the items.
pub(super) struct Extras {
    pub(super) renames: HashMap<String, String>,
    pub(super) user_renames: HashMap<String, (String, Entry)>,
    /// `merge=binary` or `-merge` applies to these agent paths.
    pub(super) binary_attr: HashSet<String>,
    pub(super) style: ConflictStyle,
    pub(super) marker_label: String,
}

/// Builds the kept versions from the analyzed items.
pub(super) fn build(items: &[Item], extras: Extras) -> PreviewFiles {
    let Extras {
        renames,
        user_renames,
        binary_attr,
        style,
        marker_label,
    } = extras;
    let items = items
        .iter()
        .map(|item| {
            let attr = binary_attr.contains(&item.path);
            let version = |entry: &Entry| Version::from_entry(entry, attr);
            let resolution = match &item.resolved {
                Resolved::Unchanged => PreviewResolution::Unchanged,
                Resolved::Write { after, combined } => PreviewResolution::Write {
                    after: version(after),
                    combined: *combined,
                },
                Resolved::Conflict {
                    conflict,
                    markers,
                    inputs,
                } => PreviewResolution::Conflict {
                    kind: conflict.kind,
                    markers: markers.as_ref().map(|bytes| {
                        version(&Entry::File {
                            // The marker file keeps the folder's mode.
                            exec: matches!(item.user, Entry::File { exec: true, .. }),
                            bytes: bytes.clone(),
                        })
                    }),
                    merge: inputs.clone(),
                },
            };
            PreviewItem {
                path: item.path.clone(),
                base: version(&item.base),
                user: version(&item.user),
                agent: version(&item.agent),
                resolution,
            }
        })
        .collect();
    let user_renames = user_renames
        .into_iter()
        .map(|(path, (to, entry))| {
            let file = Version::from_entry(&entry, false);
            (path, UserRename { to, file })
        })
        .collect();
    PreviewFiles {
        items,
        renames,
        user_renames,
        style,
        marker_label,
    }
}

/// The merge inputs worth keeping for `job`.
pub(super) fn merge_inputs(job: &MergeJob) -> Option<MergeInputs> {
    MergeInputs::of(job)
}
