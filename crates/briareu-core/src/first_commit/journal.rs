//! The commit's journal (Design 17.5): one `journal.json` per attempt, written atomically and
//! synced before the step it names, so a crash leaves enough to tell what happened. It never
//! holds the identity.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

/// The file inside an attempt's folder.
pub(super) const FILE: &str = "journal.json";

/// How far the commit got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    Started,
    Initialized,
    Committing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Journal {
    pub(super) version: u32,
    pub(super) attempt_id: String,
    pub(super) folder: PathBuf,
    pub(super) init: bool,
    pub(super) branch: String,
    pub(super) token: String,
    pub(super) state: State,
    /// The tree the commit must have, once known (`Committing`).
    pub(super) tree: Option<String>,
    /// SHA-256 of the folder's `.git/index` before the commit, or `absent`.
    pub(super) index_before: Option<String>,
    /// How many files the commit holds, for the note after a recovery.
    pub(super) files: u32,
    pub(super) started_at: u64,
}

impl Journal {
    /// Writes the journal to `dir`: a temporary file, synced, renamed, then the folder synced.
    pub(super) async fn write(&self, dir: &Path) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let temp = dir.join(format!("{FILE}.tmp"));
        let mut file = tokio::fs::File::create(&temp).await?;
        file.write_all(&bytes).await?;
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(&temp, dir.join(FILE)).await?;
        #[cfg(unix)]
        tokio::fs::File::open(dir).await?.sync_all().await?;
        Ok(())
    }

    /// The journal of `dir`, or `None` when there is none or it cannot be read.
    pub(super) async fn read(dir: &Path) -> Option<Self> {
        let bytes = tokio::fs::read(dir.join(FILE)).await.ok()?;
        serde_json::from_slice(&bytes).ok()
    }
}
