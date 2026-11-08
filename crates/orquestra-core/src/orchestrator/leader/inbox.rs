//! The leader inbox (spec 5.5, rules 19, 21, 27, 28a, 30, 37): everything Orquestra tells the
//! leader is an inbox row first, then a line on the leader's stdin.
//!
//! - **Delivery** happens while a leader process runs (`starting`, `running`, `idle`): every
//!   undelivered row is written in `seq` order. The row is marked delivered (with a
//!   `leader_input` entry) before the text goes to the runner, so a crash in between re-sends
//!   rather than loses it. A row written mid-turn is folded into the running turn by the CLI.
//! - **Settling**: the runner reports each line it wrote and each `result`; a `result` settles
//!   the rows written before it.
//! - **While the leader is stopped** rows accumulate. A launch delivers first the message that
//!   opens the process, then the rows delivered before but never settled (marked "re-sent"),
//!   then the undelivered ones. A `dormant` leader is resumed lazily by the first new row.

use super::Conductor;
pub(super) use super::prompts::LeaderNotice;
use super::session::LaunchKind;
use crate::id::InboxId;
use crate::log::OrchestratorRecord;
use crate::state::WorkerState;
use crate::store::rows::{InboxPatch, InboxRow};
use crate::store::unix_millis;
use crate::store::writer::apply::RowChange;

impl Conductor {
    /// The `seq` of the next inbox row.
    pub(super) fn next_seq(&self) -> u32 {
        self.model
            .inbox
            .iter()
            .map(|row| row.seq)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// A new, undelivered inbox row for `notice`.
    pub(super) fn new_inbox_row(&self, seq: u32, notice: &LeaderNotice) -> InboxRow {
        InboxRow {
            id: InboxId::new(),
            orchestration_id: self.id,
            seq,
            kind: notice.kind().to_owned(),
            body: notice.to_json(),
            created_at: unix_millis(),
            delivered_at: None,
            delivered_run: None,
            settled_at: None,
            last_event_id: 0,
        }
    }

    /// The rows still to tell the leader of launch `run`, in `seq` order, with whether each is
    /// a re-send (written to an earlier launch and never settled).
    pub(super) fn pending_rows(&self, run: u32) -> Vec<(InboxRow, bool)> {
        let mut rows: Vec<(InboxRow, bool)> = self
            .model
            .inbox
            .iter()
            .filter_map(|row| {
                if row.delivered_at.is_none() {
                    Some((row.clone(), false))
                } else if row.settled_at.is_none() && row.delivered_run != Some(run) {
                    Some((row.clone(), true))
                } else {
                    None
                }
            })
            .collect();
        rows.sort_by_key(|(row, _)| row.seq);
        rows
    }

    /// Writes every pending row to the running leader, in order.
    pub(super) async fn deliver_pending(&mut self) {
        if self.halting || self.model.is_terminal() {
            return;
        }
        let Some(run) = self.session.as_ref().map(|session| session.run) else {
            return;
        };
        for (row, resent) in self.pending_rows(run) {
            let Some(input) = self
                .session
                .as_ref()
                .filter(|session| !session.stopping)
                .and_then(|session| session.input.clone())
            else {
                return;
            };
            // Room in the channel is reserved first, so a full channel leaves the row pending.
            let Ok(permit) = input.try_reserve_owned() else {
                return;
            };
            let notice = match LeaderNotice::from_json(&row.body) {
                Ok(notice) => notice,
                Err(error) => {
                    tracing::error!(%error, inbox_id = %row.id, "an inbox row cannot be read");
                    continue;
                }
            };
            let text = notice.render(row.seq, resent);
            let entry = self.leader_entry(OrchestratorRecord::LeaderInput {
                notice_kind: row.kind.clone(),
                inbox_id: row.id,
                text: text.clone(),
            });
            let patch = InboxPatch {
                delivered_at: Some(unix_millis()),
                delivered_run: Some(run),
                settled_at: None,
            };
            if let Err(error) = self
                .apply(vec![entry], vec![RowChange::PatchInbox(row.id, patch)])
                .await
            {
                tracing::error!(%error, inbox_id = %row.id, "could not record a delivery");
                return;
            }
            permit.send(text);
            if let Some(session) = &mut self.session {
                session.in_flight.push_back(row.id);
            }
        }
    }

    /// A `result` line ended a turn: the rows written before it are settled.
    pub(super) async fn settle_written(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        let ids = std::mem::take(&mut session.written);
        if ids.is_empty() {
            return;
        }
        let now = unix_millis();
        let changes = ids
            .iter()
            .map(|id| {
                RowChange::PatchInbox(
                    *id,
                    InboxPatch {
                        settled_at: Some(now),
                        ..InboxPatch::default()
                    },
                )
            })
            .collect();
        let entry = self.leader_entry(OrchestratorRecord::InboxSettled { inbox_ids: ids });
        if let Err(error) = self.apply(vec![entry], changes).await {
            tracing::error!(%error, "could not settle inbox rows");
        }
    }

    /// A `dormant` leader with something to hear is launched with `--resume` (lazy resume).
    pub(super) async fn resume_if_dormant(&mut self) -> bool {
        if self.halting
            || self.session.is_some()
            || self.model.is_terminal()
            || self.model.leader.state != WorkerState::Dormant
            || self.pending_rows(self.model.leader.attempt + 1).is_empty()
        {
            return false;
        }
        if let Err(error) = self.launch(LaunchKind::Resume { cause: None }).await {
            tracing::error!(%error, "the dormant leader could not be resumed");
        }
        true
    }

    /// Queues `notices` as new rows in one change set together with `changes` and `entries`.
    pub(super) fn notice_changes(&self, notices: &[LeaderNotice]) -> Vec<RowChange> {
        let first = self.next_seq();
        notices
            .iter()
            .zip(first..)
            .map(|(notice, seq)| RowChange::InsertInbox(self.new_inbox_row(seq, notice)))
            .collect()
    }
}
