//! Subscriptions with catch-up (spec 5.3).
//!
//! A subscription is a task on the core's runtime that feeds a bounded channel; the client
//! pulls with [`Subscription::next`]. The task:
//!
//! 1. subscribes to the store's broadcast first (that receiver is the buffer);
//! 2. catches up from the client's cursor: in one read transaction it reads the current max
//!    entry id `M`, the rows that changed after the cursor and the first page of entries in
//!    scope; further pages of at most 1000 entries are read up to `M` (entries are immutable
//!    and ids never reused, so pages need no shared transaction), then sends `CaughtUp { M }`;
//! 3. forwards live batches, dropping what is at or below the cursor it already sent;
//! 4. on `Lagged`, catches up again from the cursor it last sent.
//!
//! Summaries are recomputed from the database for every orchestration that has a changed row
//! or a changed worker, plan version, question, review summary, apply or notice, because an orchestration's
//! totals, counts and `needs_user` change when only one of those does, while the orchestration
//! row (and the store's `CommittedBatch`) does not say so.
//!
//! The detail rows of the leader tables (subtasks, plans, questions, checks, review summaries,
//! messages; of any orchestration, applies and notices) are sent only for the orchestrations in the
//! entry scope, like entries. Their views
//! are made of several rows (a subtask follows its workers, the plan versions and its
//! dependencies), so for every orchestration with a change in any of those tables the views
//! are rebuilt and the ones with a `last_event_id` above the cursor are sent.

use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::Connection;
use tokio::runtime::Handle;
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::types::{
    ApplyView, CheckView, EntryScope, LeaderMessageView, LogBatch, NoticeView,
    OrchestrationSummary, PlanVersionView, QuestionView, ReviewSummaryView, StreamMessage,
    SubscribeRequest, SubscriptionId, SubtaskView, WorkerView,
};
use super::views::{Reader, Rows, entry_view, summary_of};
use crate::id::OrchestrationId;
use crate::log::LogEntry;
use crate::store::rows::{OrchestrationMode, WorkerRow};
use crate::store::{CommittedBatch, open_reader, read};

/// Most entries in one `Batch` message.
const PAGE: u32 = 1000;

/// Messages buffered between the feed task and the client. A client slower than this lets the
/// broadcast lag, which the feed handles by catching up again.
const OUT_CAPACITY: usize = 64;

/// A live stream of [`StreamMessage`]s. Dropping it ends the feed task.
#[derive(Debug)]
pub struct Subscription {
    id: SubscriptionId,
    rx: mpsc::Receiver<StreamMessage>,
    task: JoinHandle<()>,
}

impl Subscription {
    /// The id the handle gave this subscription.
    pub fn id(&self) -> SubscriptionId {
        self.id
    }

    /// The next message, waiting for one. `None` when the subscription ended: the core shut
    /// down or the feed failed. The client then subscribes again from its last cursor.
    pub async fn next(&mut self) -> Option<StreamMessage> {
        self.rx.recv().await
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn filter_of(scope: EntryScope) -> Option<read::EntryFilter> {
    match scope {
        EntryScope::None => None,
        EntryScope::All => Some(read::EntryFilter::All),
        EntryScope::Orchestration { id } => Some(read::EntryFilter::Orchestration(id)),
        EntryScope::Worker { id } => Some(read::EntryFilter::Worker(id)),
    }
}

fn in_scope(scope: EntryScope, entry: &LogEntry) -> bool {
    match scope {
        EntryScope::None => false,
        EntryScope::All => true,
        EntryScope::Orchestration { id } => entry.orchestration_id == id,
        EntryScope::Worker { id } => entry.worker_id == id,
    }
}

/// Whether the detail rows of an orchestration are in the scope of a subscription.
fn detail_in_scope(scope: EntryScope, id: OrchestrationId) -> bool {
    match scope {
        EntryScope::All => true,
        EntryScope::Orchestration { id: wanted } => wanted == id,
        EntryScope::None | EntryScope::Worker { .. } => false,
    }
}

/// The detail rows of a batch.
#[derive(Default)]
struct Detail {
    subtasks: Vec<SubtaskView>,
    plans: Vec<PlanVersionView>,
    questions: Vec<QuestionView>,
    checks: Vec<CheckView>,
    summaries: Vec<ReviewSummaryView>,
    leader_messages: Vec<LeaderMessageView>,
    applies: Vec<ApplyView>,
    notices: Vec<NoticeView>,
}

impl Detail {
    fn is_empty(&self) -> bool {
        self.subtasks.is_empty()
            && self.plans.is_empty()
            && self.questions.is_empty()
            && self.checks.is_empty()
            && self.summaries.is_empty()
            && self.leader_messages.is_empty()
            && self.applies.is_empty()
            && self.notices.is_empty()
    }

    /// The detail rows with a `last_event_id` above `after` of the orchestrations in `touched`
    /// that are in `scope`: every row of a leader orchestration, and the applies and notices of
    /// a manual one.
    fn read(
        conn: &Connection,
        scope: EntryScope,
        touched: &[OrchestrationId],
        after: u64,
    ) -> rusqlite::Result<Self> {
        let mut detail = Self::default();
        for id in touched.iter().filter(|id| detail_in_scope(scope, **id)) {
            let Some(row) = read::orchestration(conn, *id)? else {
                continue;
            };
            let rows = Rows::load(conn, &row, true)?;
            // A new apply changes whether the older ones can be undone, so all of them go when
            // any changed.
            if rows.applies.iter().any(|apply| apply.last_event_id > after) {
                detail.applies.extend(rows.apply_views());
            }
            detail.notices.extend(
                rows.notice_views()
                    .into_iter()
                    .filter(|notice| notice.last_event_id > after),
            );
            if row.mode != OrchestrationMode::Leader {
                continue;
            }
            detail.subtasks.extend(
                rows.subtask_views()
                    .into_iter()
                    .filter(|view| view.last_event_id > after),
            );
            detail.plans.extend(
                rows.plans
                    .iter()
                    .filter(|plan| plan.last_event_id > after)
                    .map(|plan| rows.plan_view(plan, false)),
            );
            detail.questions.extend(
                rows.questions
                    .iter()
                    .filter(|question| question.last_event_id > after)
                    .map(|question| rows.question_view(question)),
            );
            detail.checks.extend(
                rows.checks
                    .iter()
                    .filter(|check| check.last_event_id > after)
                    .map(|check| rows.check_view(check)),
            );
            detail.summaries.extend(
                rows.summaries
                    .iter()
                    .filter(|summary| summary.last_event_id > after)
                    .map(Rows::summary_view),
            );
            detail.leader_messages.extend(
                rows.inbox
                    .iter()
                    .filter(|row| row.last_event_id > after)
                    .filter_map(Rows::message_view),
            );
        }
        Ok(detail)
    }
}

/// `workers` plus every other worker of the orchestrations whose own row changed. A worker view
/// holds facts read from disk (`worktree_exists`) that change with the orchestration (its
/// clean-up) and not with the worker's row, so a changed orchestration sends them again.
fn with_siblings(
    conn: &Connection,
    changed: &[OrchestrationId],
    mut workers: Vec<WorkerRow>,
) -> rusqlite::Result<Vec<WorkerRow>> {
    for id in changed {
        for worker in read::workers_of(conn, *id)? {
            if !workers.iter().any(|known| known.id == worker.id) {
                workers.push(worker);
            }
        }
    }
    Ok(workers)
}

/// Appends `id` unless it is there already.
fn add_unique(ids: &mut Vec<OrchestrationId>, id: OrchestrationId) {
    if !ids.contains(&id) {
        ids.push(id);
    }
}

/// Starts the feed task of a validated request.
pub(super) fn start(
    id: SubscriptionId,
    request: SubscribeRequest,
    events: broadcast::Receiver<Arc<CommittedBatch>>,
    db_path: PathBuf,
    runtime: &Handle,
    cancel: CancellationToken,
) -> Subscription {
    let (out, rx) = mpsc::channel(OUT_CAPACITY);
    let feed = Feed {
        db_path,
        runtime: runtime.clone(),
        scope: request.entries,
        events,
        out,
        cursor: request.from,
        conn: None,
        cancel,
    };
    let task = runtime.spawn(feed.run());
    Subscription { id, rx, task }
}

/// Delivers a message; `false` when the client or the core is gone.
async fn send(
    out: &mpsc::Sender<StreamMessage>,
    cancel: &CancellationToken,
    message: StreamMessage,
) -> bool {
    tokio::select! {
        () = cancel.cancelled() => false,
        sent = out.send(message) => sent.is_ok(),
    }
}

fn batch_of(
    cursor: u64,
    entries: Vec<super::types::LogEntryView>,
    workers: Vec<WorkerView>,
    orchestrations: Vec<OrchestrationSummary>,
    detail: Detail,
) -> LogBatch {
    LogBatch {
        cursor,
        entries,
        workers,
        orchestrations,
        subtasks: detail.subtasks,
        plans: detail.plans,
        questions: detail.questions,
        checks: detail.checks,
        summaries: detail.summaries,
        leader_messages: detail.leader_messages,
        applies: detail.applies,
        notices: detail.notices,
    }
}

struct Feed {
    db_path: PathBuf,
    runtime: Handle,
    scope: EntryScope,
    events: broadcast::Receiver<Arc<CommittedBatch>>,
    out: mpsc::Sender<StreamMessage>,
    /// The newest cursor sent so far (the client's, before the first catch-up).
    cursor: u64,
    conn: Option<Connection>,
    cancel: CancellationToken,
}

impl Feed {
    async fn run(mut self) {
        if !self.catch_up().await {
            return;
        }
        loop {
            let received = tokio::select! {
                biased;
                () = self.cancel.cancelled() => return,
                received = self.events.recv() => received,
            };
            let keep_going = match received {
                Ok(batch) => self.forward(&batch).await,
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    tracing::warn!(
                        missed,
                        cursor = self.cursor,
                        "subscription lagged; catching up"
                    );
                    self.catch_up().await
                }
                Err(broadcast::error::RecvError::Closed) => false,
            };
            if !keep_going {
                return;
            }
        }
    }

    /// Runs `query` on the blocking pool with this feed's reader connection.
    async fn blocking<T: Send + 'static>(
        &mut self,
        query: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Option<T> {
        let conn = match self.conn.take() {
            Some(conn) => conn,
            None => match open_reader(&self.db_path) {
                Ok(conn) => conn,
                Err(error) => {
                    tracing::error!(%error, "subscription could not open a reader");
                    return None;
                }
            },
        };
        let joined = self
            .runtime
            .spawn_blocking(move || {
                let result = query(&conn);
                (conn, result)
            })
            .await;
        match joined {
            Ok((conn, Ok(value))) => {
                self.conn = Some(conn);
                Some(value)
            }
            Ok((conn, Err(error))) => {
                self.conn = Some(conn);
                tracing::error!(%error, "subscription read failed");
                None
            }
            Err(error) => {
                tracing::error!(%error, "subscription read task failed");
                None
            }
        }
    }

    /// Sends everything after `self.cursor` up to the current end of the log, then `CaughtUp`.
    async fn catch_up(&mut self) -> bool {
        let from = self.cursor;
        let scope = self.scope;
        let filter = filter_of(scope);
        let Some((end, first, workers, orchestrations, detail)) = self
            .blocking(move |conn| {
                let tx = conn.unchecked_transaction()?;
                let end = read::max_event_id(&tx)?;
                let orchestration_rows = read::orchestrations_changed_after(&tx, from)?;
                let changed: Vec<OrchestrationId> =
                    orchestration_rows.iter().map(|row| row.id).collect();
                let worker_rows =
                    with_siblings(&tx, &changed, read::workers_changed_after(&tx, from)?)?;
                let first = match filter {
                    Some(filter) => read::entries_between(&tx, filter, from, end, PAGE)?,
                    None => Vec::new(),
                };
                let workers = Reader::default().worker_views(&tx, &worker_rows)?;
                let orchestrations = orchestration_rows
                    .iter()
                    .map(|row| summary_of(&tx, row))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                // Every orchestration with a changed row in any table of its detail.
                let mut touched = Vec::new();
                let ids = read::tasks_changed_after(&tx, from)?
                    .into_iter()
                    .map(|row| row.orchestration_id)
                    .chain(worker_rows.iter().map(|row| row.orchestration_id))
                    .chain(
                        read::plan_versions_changed_after(&tx, from)?
                            .into_iter()
                            .map(|row| row.orchestration_id),
                    )
                    .chain(
                        read::questions_changed_after(&tx, from)?
                            .into_iter()
                            .map(|row| row.orchestration_id),
                    )
                    .chain(
                        read::inbox_changed_after(&tx, from)?
                            .into_iter()
                            .map(|row| row.orchestration_id),
                    )
                    .chain(
                        read::checks_changed_after(&tx, from)?
                            .into_iter()
                            .map(|row| row.orchestration_id),
                    )
                    .chain(
                        read::summaries_changed_after(&tx, from)?
                            .into_iter()
                            .map(|row| row.orchestration_id),
                    )
                    .chain(
                        read::applies_changed_after(&tx, from)?
                            .into_iter()
                            .map(|row| row.orchestration_id),
                    )
                    .chain(
                        read::notices_changed_after(&tx, from)?
                            .into_iter()
                            .map(|row| row.orchestration_id),
                    );
                for id in ids {
                    add_unique(&mut touched, id);
                }
                let detail = Detail::read(&tx, scope, &touched, from)?;
                Ok((
                    end,
                    first.into_iter().map(|e| entry_view(e, false)).collect(),
                    workers,
                    orchestrations,
                    detail,
                ))
            })
            .await
        else {
            return false;
        };

        let mut page: Vec<_> = first;
        let mut workers = workers;
        let mut orchestrations = orchestrations;
        let mut detail = detail;
        loop {
            let last_page = page.len() < PAGE as usize;
            let last_id = page
                .last()
                .map(|entry: &super::types::LogEntryView| entry.id);
            let next = if last_page { None } else { last_id };
            let cursor = if last_page {
                end
            } else {
                last_id.unwrap_or(end)
            };
            if !page.is_empty()
                || !workers.is_empty()
                || !orchestrations.is_empty()
                || !detail.is_empty()
            {
                let batch = batch_of(
                    cursor,
                    std::mem::take(&mut page),
                    std::mem::take(&mut workers),
                    std::mem::take(&mut orchestrations),
                    std::mem::take(&mut detail),
                );
                if !send(&self.out, &self.cancel, StreamMessage::Batch(batch)).await {
                    return false;
                }
            }
            let (Some(after), Some(filter)) = (next, filter) else {
                break;
            };
            let Some(entries) = self
                .blocking(move |conn| {
                    Ok(read::entries_between(conn, filter, after, end, PAGE)?
                        .into_iter()
                        .map(|e| entry_view(e, false))
                        .collect::<Vec<_>>())
                })
                .await
            else {
                return false;
            };
            page = entries;
        }

        self.cursor = self.cursor.max(end);
        send(
            &self.out,
            &self.cancel,
            StreamMessage::CaughtUp {
                cursor: self.cursor,
            },
        )
        .await
    }

    /// Forwards one live batch: entries in scope above the cursor, the rows above it and the
    /// recomputed summary of every orchestration the batch touched through itself or a worker.
    async fn forward(&mut self, batch: &CommittedBatch) -> bool {
        if batch.cursor <= self.cursor {
            return true;
        }
        let cursor = self.cursor;
        let scope = self.scope;
        let entries: Vec<LogEntry> = batch
            .entries
            .iter()
            .filter(|entry| entry.id > cursor && in_scope(scope, entry))
            .cloned()
            .collect();
        let workers: Vec<WorkerRow> = batch
            .workers
            .iter()
            .filter(|worker| worker.last_event_id > cursor)
            .cloned()
            .collect();
        // The summary of an orchestration changes with its own row, its workers, plan
        // versions, questions, review summaries, applies and notices.
        let mut touched: Vec<OrchestrationId> = Vec::new();
        let ids = batch
            .orchestrations
            .iter()
            .filter(|row| row.last_event_id > cursor)
            .map(|row| row.id)
            .chain(workers.iter().map(|worker| worker.orchestration_id))
            .chain(
                batch
                    .plans
                    .iter()
                    .filter(|row| row.last_event_id > cursor)
                    .map(|row| row.orchestration_id),
            )
            .chain(
                batch
                    .questions
                    .iter()
                    .filter(|row| row.last_event_id > cursor)
                    .map(|row| row.orchestration_id),
            )
            .chain(
                batch
                    .summaries
                    .iter()
                    .filter(|row| row.last_event_id > cursor)
                    .map(|row| row.orchestration_id),
            )
            .chain(
                batch
                    .applies
                    .iter()
                    .filter(|row| row.last_event_id > cursor)
                    .map(|row| row.orchestration_id),
            )
            .chain(
                batch
                    .notices
                    .iter()
                    .filter(|row| row.last_event_id > cursor)
                    .map(|row| row.orchestration_id),
            );
        for id in ids {
            add_unique(&mut touched, id);
        }
        // The detail rows also follow tasks, inbox rows and checks.
        let mut detail_touched = touched.clone();
        let detail_ids = batch
            .tasks
            .iter()
            .filter(|row| row.last_event_id > cursor)
            .map(|row| row.orchestration_id)
            .chain(
                batch
                    .inbox
                    .iter()
                    .filter(|row| row.last_event_id > cursor)
                    .map(|row| row.orchestration_id),
            )
            .chain(
                batch
                    .checks
                    .iter()
                    .filter(|row| row.last_event_id > cursor)
                    .map(|row| row.orchestration_id),
            );
        for id in detail_ids {
            add_unique(&mut detail_touched, id);
        }
        self.cursor = batch.cursor;
        if entries.is_empty() && workers.is_empty() && detail_touched.is_empty() {
            return true;
        }

        let changed: Vec<OrchestrationId> = batch
            .orchestrations
            .iter()
            .filter(|row| row.last_event_id > cursor)
            .map(|row| row.id)
            .collect();
        let Some((worker_views, orchestrations, detail)) =
            self
                .blocking(
                    move |conn| -> rusqlite::Result<(
                        Vec<WorkerView>,
                        Vec<OrchestrationSummary>,
                        Detail,
                    )> {
                        let workers = with_siblings(conn, &changed, workers)?;
                        let views = Reader::default().worker_views(conn, &workers)?;
                        let mut summaries = Vec::with_capacity(touched.len());
                        for id in touched {
                            if let Some(row) = read::orchestration(conn, id)? {
                                summaries.push(summary_of(conn, &row)?);
                            }
                        }
                        let detail = Detail::read(conn, scope, &detail_touched, cursor)?;
                        Ok((views, summaries, detail))
                    },
                )
                .await
        else {
            return false;
        };
        let message = StreamMessage::Batch(batch_of(
            batch.cursor,
            entries.into_iter().map(|e| entry_view(e, false)).collect(),
            worker_views,
            orchestrations,
            detail,
        ));
        send(&self.out, &self.cancel, message).await
    }
}
