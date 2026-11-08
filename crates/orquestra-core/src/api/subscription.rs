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
//! or a changed worker, because an orchestration's totals and counts change when only a worker
//! does, while the orchestration row (and the store's `CommittedBatch`) does not say so.

use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::Connection;
use tokio::runtime::Handle;
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::types::{
    EntryScope, LogBatch, OrchestrationSummary, StreamMessage, SubscribeRequest, SubscriptionId,
    WorkerView,
};
use super::views::{Reader, entry_view, summary_of};
use crate::id::OrchestrationId;
use crate::log::LogEntry;
use crate::store::rows::WorkerRow;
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
        let Some((end, first, workers, orchestrations)) = self
            .blocking(move |conn| {
                let tx = conn.unchecked_transaction()?;
                let end = read::max_event_id(&tx)?;
                let orchestration_rows = read::orchestrations_changed_after(&tx, from)?;
                let worker_rows = read::workers_changed_after(&tx, from)?;
                let first = match filter {
                    Some(filter) => read::entries_between(&tx, filter, from, end, PAGE)?,
                    None => Vec::new(),
                };
                let workers = Reader::default().worker_views(&tx, &worker_rows)?;
                let orchestrations = orchestration_rows
                    .iter()
                    .map(|row| summary_of(&tx, row))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok((
                    end,
                    first.into_iter().map(|e| entry_view(e, false)).collect(),
                    workers,
                    orchestrations,
                ))
            })
            .await
        else {
            return false;
        };

        let mut page: Vec<_> = first;
        let mut workers = workers;
        let mut orchestrations = orchestrations;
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
            if !page.is_empty() || !workers.is_empty() || !orchestrations.is_empty() {
                let batch = LogBatch {
                    cursor,
                    entries: std::mem::take(&mut page),
                    workers: std::mem::take(&mut workers),
                    orchestrations: std::mem::take(&mut orchestrations),
                };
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
        let mut touched: Vec<OrchestrationId> = Vec::new();
        let ids = batch
            .orchestrations
            .iter()
            .filter(|row| row.last_event_id > cursor)
            .map(|row| row.id)
            .chain(workers.iter().map(|worker| worker.orchestration_id));
        for id in ids {
            if !touched.contains(&id) {
                touched.push(id);
            }
        }
        self.cursor = batch.cursor;
        if entries.is_empty() && workers.is_empty() && touched.is_empty() {
            return true;
        }

        let Some((worker_views, orchestrations)) = self
            .blocking(
                move |conn| -> rusqlite::Result<(Vec<WorkerView>, Vec<OrchestrationSummary>)> {
                    let views = Reader::default().worker_views(conn, &workers)?;
                    let mut summaries = Vec::with_capacity(touched.len());
                    for id in touched {
                        if let Some(row) = read::orchestration(conn, id)? {
                            summaries.push(summary_of(conn, &row)?);
                        }
                    }
                    Ok((views, summaries))
                },
            )
            .await
        else {
            return false;
        };
        let message = StreamMessage::Batch(LogBatch {
            cursor: batch.cursor,
            entries: entries.into_iter().map(|e| entry_view(e, false)).collect(),
            workers: worker_views,
            orchestrations,
        });
        send(&self.out, &self.cancel, message).await
    }
}
