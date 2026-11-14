//! `git merge-file` on temporary files (spec 2.2, 2.3).

use std::path::Path;

use super::ApplyError;
use super::plan::MergeJob;
use crate::git::{ConflictStyle, Git, MergeFileOutcome};

/// Merges the job's three versions. The files live in a private temporary directory that is
/// removed when the call returns; `folder` is only where git runs. `marker_size` is `None` for
/// what the engine writes.
pub(super) async fn three_way(
    git: &Git,
    folder: &Path,
    job: &MergeJob,
    labels: [&str; 3],
    style: ConflictStyle,
    marker_size: Option<u8>,
) -> Result<MergeFileOutcome, ApplyError> {
    let tmp = tempfile::Builder::new()
        .prefix("briareu-merge-")
        .tempdir()
        .map_err(ApplyError::Io)?;
    let ours = tmp.path().join("ours");
    let base = tmp.path().join("base");
    let theirs = tmp.path().join("theirs");
    tokio::fs::write(&ours, &job.ours).await?;
    tokio::fs::write(&base, &job.base).await?;
    tokio::fs::write(&theirs, &job.theirs).await?;
    Ok(git
        .merge_file(folder, &ours, &base, &theirs, labels, style, marker_size)
        .await?)
}
