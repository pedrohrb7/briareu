//! The repository check after every worker (Design 8.2, addendum 2026-11-13).
//!
//! The git guard classifies git commands, and the sandbox's deny-list covers only the paths that
//! exist at launch, so a worker can still move the user's refs by other means (a shell
//! redirect into `.git`, an allowlisted script, a new ref). The runner records the repository's
//! refs and `HEAD` in `run/<worker id>-<attempt>.refs.json` right before it spawns the agent
//! (`runner::RunExtras`); when the run ends, [`Inner::check_repository`] reads them again and
//! writes what differs as one `repository_changed` record and notice on the worker's log, or a
//! `repository_unchecked` pair when the check could not finish. It is detection after the fact,
//! not prevention, and it cannot tell the worker's changes from the user's own.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::Inner;
use crate::git::RefSnapshot;
use crate::id::{OrchestrationId, WorkerId};
use crate::log::{EntryBody, HeadChange, NoticeBody, OrchestratorRecord, RefChange, RefChangeKind};
use crate::store::read;
use crate::store::rows::{NoticeKind, NoticeRow};
use crate::store::unix_millis;
use crate::store::writer::apply::{NewEntry, RowChange};

/// Where the runner writes the snapshot of one worker run.
pub(crate) fn snapshot_path(data_dir: &Path, worker_id: WorkerId, attempt: u32) -> PathBuf {
    data_dir
        .join("run")
        .join(format!("{worker_id}-{attempt}.refs.json"))
}

/// Deletes every snapshot file in `run_dir` (`*.refs.json`), which recovery does after it checked
/// the interrupted workers: no worker is active then, so whatever is left belongs to a worker in a
/// final state. A missing directory is fine. Returns how many were removed.
pub(crate) async fn sweep(run_dir: &Path) -> std::io::Result<usize> {
    let mut entries = match tokio::fs::read_dir(run_dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let mut removed = 0;
    while let Some(entry) = entries.next_entry().await? {
        if !entry.file_name().to_string_lossy().ends_with(".refs.json") {
            continue;
        }
        match tokio::fs::remove_file(entry.path()).await {
            Ok(()) => removed += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(removed)
}

/// What the comparison leaves out: the refs Briareu itself manages.
#[derive(Debug, Clone, Default)]
pub(crate) struct Ignore {
    /// `refs/heads/briareu/<short id>/` of the checked orchestration.
    own_prefix: String,
    /// Full ref names of every branch the store records (workers and orchestration branches).
    recorded: HashSet<String>,
    /// `refs/remotes/**` is ignored when the orchestration allows git remotes.
    remotes_allowed: bool,
}

impl Ignore {
    pub(crate) fn new(
        orchestration: &OrchestrationId,
        recorded_branches: impl IntoIterator<Item = String>,
        remotes_allowed: bool,
    ) -> Self {
        Self {
            own_prefix: format!("refs/heads/briareu/{}/", orchestration.short()),
            recorded: recorded_branches
                .into_iter()
                .map(|branch| format!("refs/heads/{branch}"))
                .collect(),
            remotes_allowed,
        }
    }

    fn ignores(&self, name: &str) -> bool {
        name.starts_with(&self.own_prefix)
            || self.recorded.contains(name)
            || (self.remotes_allowed && name.starts_with("refs/remotes/"))
    }
}

/// What differs between two snapshots, after the ignore rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub(crate) refs: Vec<RefChange>,
    pub(crate) head: Option<HeadChange>,
}

impl Changes {
    pub(crate) fn is_empty(&self) -> bool {
        self.refs.is_empty() && self.head.is_none()
    }
}

/// Compares the refs and `HEAD` before and after. A ref git names as broken after (and not
/// before) is reported as `broken` only, not also as deleted.
pub(crate) fn compare(before: &RefSnapshot, after: &RefSnapshot, ignore: &Ignore) -> Changes {
    let mut refs = Vec::new();
    for (name, from) in &before.refs {
        if ignore.ignores(name) {
            continue;
        }
        match after.refs.get(name) {
            Some(to) if to == from => {}
            Some(to) => refs.push(RefChange {
                name: name.clone(),
                change: RefChangeKind::Moved,
                from: Some(from.clone()),
                to: Some(to.clone()),
            }),
            None if after.broken.contains(name) && !before.broken.contains(name) => {}
            None => refs.push(RefChange {
                name: name.clone(),
                change: RefChangeKind::Deleted,
                from: Some(from.clone()),
                to: None,
            }),
        }
    }
    for (name, to) in &after.refs {
        if !before.refs.contains_key(name) && !ignore.ignores(name) {
            refs.push(RefChange {
                name: name.clone(),
                change: RefChangeKind::Created,
                from: None,
                to: Some(to.clone()),
            });
        }
    }
    for name in after.broken.difference(&before.broken) {
        if !ignore.ignores(name) {
            refs.push(RefChange {
                name: name.clone(),
                change: RefChangeKind::Broken,
                from: before.refs.get(name).cloned(),
                to: None,
            });
        }
    }
    refs.sort_by(|a, b| a.name.cmp(&b.name));
    let head = match (&before.head, &after.head) {
        (Some(from), Some(to)) if from != to => Some(HeadChange {
            from: from.clone(),
            to: to.clone(),
        }),
        _ => None,
    };
    Changes { refs, head }
}

/// Drops the changes an earlier `repository_changed` notice of the orchestration already
/// reported (same name, kind and `to`), dismissed or not: overlapping workers see the same
/// change.
pub(crate) fn without_reported(changes: Changes, reported: &[NoticeBody]) -> Changes {
    let refs = changes
        .refs
        .into_iter()
        .filter(|change| {
            !reported.iter().any(|body| {
                body.refs.iter().any(|old| {
                    old.name == change.name && old.change == change.change && old.to == change.to
                })
            })
        })
        .collect();
    let head = changes.head.filter(|change| {
        !reported
            .iter()
            .any(|body| body.head.as_ref().is_some_and(|old| old.to == change.to))
    });
    Changes { refs, head }
}

/// Everything the check of one worker needs.
#[derive(Debug, Clone)]
pub(crate) struct CheckTarget {
    pub(crate) orchestration_id: OrchestrationId,
    pub(crate) worker_id: WorkerId,
    pub(crate) repo_root: PathBuf,
    pub(crate) snapshot_path: PathBuf,
    pub(crate) remotes_allowed: bool,
    /// Why the runner could not write the snapshot it meant to, when it spawned anyway.
    pub(crate) snapshot_error: Option<String>,
    /// A process ran, so a snapshot file that is missing now is a check that cannot be made. A
    /// run that never spawned has no snapshot and nothing to check.
    pub(crate) spawned: bool,
}

/// The check could not finish; the text goes into the record and the notice.
#[derive(Debug)]
struct Unchecked(String);

impl Inner {
    /// Runs the check of one worker, writes its record and notice, and deletes the snapshot
    /// file. Never fails the caller: a problem writing is logged.
    pub(super) async fn check_repository(&self, target: CheckTarget) {
        let outcome = self.compare_with_snapshot(&target).await;
        if let Err(error) = tokio::fs::remove_file(&target.snapshot_path).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not remove a repository snapshot file");
        }
        let written = match outcome {
            Ok(None) => return,
            Ok(Some(changes)) => self.write_repository_changed(&target, changes).await,
            Err(Unchecked(reason)) => self.write_repository_unchecked(&target, reason).await,
        };
        if let Err(error) = written {
            tracing::error!(%error, worker_id = %target.worker_id, "could not record the repository check");
        }
    }

    /// `Ok(None)`: nothing to check (no snapshot was ever taken) or nothing found.
    async fn compare_with_snapshot(
        &self,
        target: &CheckTarget,
    ) -> Result<Option<Changes>, Unchecked> {
        let before = match tokio::fs::read(&target.snapshot_path).await {
            Ok(bytes) => serde_json::from_slice::<RefSnapshot>(&bytes).map_err(|error| {
                Unchecked(format!(
                    "the repository snapshot could not be read: {error}"
                ))
            })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return match &target.snapshot_error {
                    Some(reason) => Err(Unchecked(format!(
                        "the repository was not recorded before the run: {reason}"
                    ))),
                    None if target.spawned => Err(Unchecked(
                        "the repository snapshot taken before the run is missing".to_owned(),
                    )),
                    None => Ok(None),
                };
            }
            Err(error) => {
                return Err(Unchecked(format!(
                    "the repository snapshot could not be read: {error}"
                )));
            }
        };

        let limit = self.config.timing.git_timeout;
        let after =
            match tokio::time::timeout(limit, self.git.ref_snapshot(&target.repo_root)).await {
                Ok(Ok(after)) => after,
                Ok(Err(error)) => {
                    return Err(Unchecked(format!("git could not read the refs: {error}")));
                }
                Err(_) => {
                    return Err(Unchecked(format!(
                        "git did not finish within {} s",
                        limit.as_secs()
                    )));
                }
            };

        let orchestration = target.orchestration_id;
        let (recorded, reported) = self
            .read(move |conn| {
                let recorded = read::recorded_branches(conn)?;
                let reported =
                    read::notices_of_kind(conn, orchestration, NoticeKind::RepositoryChanged)?;
                Ok((recorded, reported))
            })
            .await
            .map_err(|error| {
                Unchecked(format!("Briareu could not read its own records: {error}"))
            })?;
        let ignore = Ignore::new(&orchestration, recorded, target.remotes_allowed);
        let reported: Vec<NoticeBody> = reported.into_iter().map(|row| row.body).collect();
        let changes = without_reported(compare(&before, &after, &ignore), &reported);
        Ok((!changes.is_empty()).then_some(changes))
    }

    async fn write_repository_changed(
        &self,
        target: &CheckTarget,
        changes: Changes,
    ) -> Result<(), super::OrchestratorError> {
        tracing::warn!(
            worker_id = %target.worker_id,
            refs = changes.refs.len(),
            head_changed = changes.head.is_some(),
            "the repository changed while a worker ran"
        );
        let notice = NoticeRow {
            id: crate::id::NoticeId::new(),
            orchestration_id: target.orchestration_id,
            worker_id: target.worker_id,
            kind: NoticeKind::RepositoryChanged,
            apply_id: None,
            body: NoticeBody {
                refs: changes.refs.clone(),
                head: changes.head.clone(),
                ..NoticeBody::default()
            },
            created_at: unix_millis(),
            dismissed_at: None,
            last_event_id: 0,
        };
        let entry = NewEntry {
            worker_id: target.worker_id,
            body: EntryBody::Orchestrator {
                record: OrchestratorRecord::RepositoryChanged {
                    refs: changes.refs,
                    head: changes.head,
                },
            },
        };
        self.write_changes(
            target.orchestration_id,
            vec![entry],
            vec![RowChange::InsertNotice(notice)],
        )
        .await
    }

    async fn write_repository_unchecked(
        &self,
        target: &CheckTarget,
        reason: String,
    ) -> Result<(), super::OrchestratorError> {
        tracing::warn!(worker_id = %target.worker_id, %reason, "the repository was not checked after a worker");
        let notice = NoticeRow {
            id: crate::id::NoticeId::new(),
            orchestration_id: target.orchestration_id,
            worker_id: target.worker_id,
            kind: NoticeKind::RepositoryUnchecked,
            apply_id: None,
            body: NoticeBody {
                message: Some(reason.clone()),
                ..NoticeBody::default()
            },
            created_at: unix_millis(),
            dismissed_at: None,
            last_event_id: 0,
        };
        let entry = NewEntry {
            worker_id: target.worker_id,
            body: EntryBody::Orchestrator {
                record: OrchestratorRecord::RepositoryUnchecked { reason },
            },
        };
        self.write_changes(
            target.orchestration_id,
            vec![entry],
            vec![RowChange::InsertNotice(notice)],
        )
        .await
    }
}
