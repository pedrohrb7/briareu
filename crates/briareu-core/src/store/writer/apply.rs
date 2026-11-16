//! `WriteMsg::Apply`: orchestrator decisions as one atomic change set (spec 3.3).
//!
//! The set runs inside the savepoint the writer already opens per message, so a refused
//! transition or a constraint error undoes all of it. Every row it changes ends up with the id
//! of the set's last entry as `last_event_id`, whatever the kind of row: that is what lets a
//! client catching up from a cursor find the rows that changed.

use rusqlite::{OptionalExtension, named_params, params};

use super::{Ack, BatchState, WriteError, Writer, json};
use crate::id::{
    ApplyId, CheckId, FirstCommitId, InboxId, NoticeId, OrchestrationId, QuestionId, SummaryId,
    TaskId, WorkerId,
};
use crate::log::EntryBody;
use crate::state::{StateReason, WorkerState};
use crate::store::rows::{
    ApplyPatch, ApplyRow, CheckPatch, CheckRow, InboxPatch, InboxRow, NoticePatch, NoticeRow,
    OrchestrationInsert, OrchestrationPatch, PlanVersionPatch, PlanVersionRow, QuestionPatch,
    QuestionRow, SummaryPatch, SummaryRow, TaskPatch, TaskRow, WorkerInsert, WorkerPatch,
};
use crate::store::unix_millis;

/// One log entry of a change set, written to the log of `worker_id` (the leader row for
/// orchestration-level records).
#[derive(Debug)]
pub(crate) struct NewEntry {
    pub(crate) worker_id: WorkerId,
    pub(crate) body: EntryBody,
}

/// Orchestrator decisions applied atomically.
#[derive(Debug)]
pub(crate) struct ChangeSet {
    /// Every row and log the set touches belongs to this orchestration.
    pub(crate) orchestration_id: OrchestrationId,
    /// At least one: a row change without an entry is invisible to a client catching up.
    pub(crate) entries: Vec<NewEntry>,
    /// Applied in order, before the entries are written.
    pub(crate) changes: Vec<RowChange>,
    /// Answered after the commit with the id of the last entry.
    pub(crate) ack: Option<Ack<u64>>,
}

/// One row change of a [`ChangeSet`].
#[derive(Debug)]
pub(crate) enum RowChange {
    InsertOrchestration(OrchestrationInsert),
    /// Gives a note of a first commit to the set's orchestration (Design 17.6). Applied after
    /// the orchestration's insert; a note another creation claimed first changes nothing.
    ClaimFirstCommit(FirstCommitId),
    PatchOrchestration(OrchestrationPatch),
    InsertTask(TaskRow),
    PatchTask(TaskId, TaskPatch),
    /// A worker in its first state (`queued`, or `starting` for the leader), with its
    /// `state_changed` entry.
    InsertWorker(WorkerInsert),
    PatchWorker(WorkerId, WorkerPatch),
    /// A checked state change, with its own `state_changed` entry like `WriteMsg::Transition`.
    TransitionWorker {
        id: WorkerId,
        to: WorkerState,
        reason: Option<StateReason>,
        message: Option<String>,
        patch: WorkerPatch,
    },
    InsertPlanVersion(PlanVersionRow),
    PatchPlanVersion(OrchestrationId, u32, PlanVersionPatch),
    InsertQuestion(QuestionRow),
    PatchQuestion(QuestionId, QuestionPatch),
    InsertInbox(InboxRow),
    PatchInbox(InboxId, InboxPatch),
    InsertCheck(CheckRow),
    PatchCheck(CheckId, CheckPatch),
    InsertSummary(SummaryRow),
    PatchSummary(SummaryId, SummaryPatch),
    /// An apply in its first state, `applying`. A second apply in flight for the orchestration
    /// is refused by the `one_apply_in_flight` index.
    InsertApply(ApplyRow),
    PatchApply(ApplyId, ApplyPatch),
    InsertNotice(NoticeRow),
    PatchNotice(NoticeId, NoticePatch),
}

/// A row a change set changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Touched {
    Worker(WorkerId),
    Orchestration(OrchestrationId),
    Task(TaskId),
    Plan(OrchestrationId, u32),
    Question(QuestionId),
    Inbox(InboxId),
    Check(CheckId),
    Summary(SummaryId),
    Apply(ApplyId),
    Notice(NoticeId),
}

impl Writer {
    /// Applies a change set; the writer's per-message savepoint undoes it when this fails.
    pub(super) fn apply(
        &mut self,
        set: ChangeSet,
        batch: &mut BatchState,
    ) -> Result<u64, WriteError> {
        if set.entries.is_empty() {
            return Err(WriteError::NoEntry);
        }
        batch.set_touched = Some(Vec::new());
        let result = self.apply_inner(set, batch);
        let touched = batch.set_touched.take().unwrap_or_default();
        let last = result?;
        for touched in touched {
            self.set_row_last_event(touched, last)?;
        }
        Ok(last)
    }

    fn apply_inner(&mut self, set: ChangeSet, batch: &mut BatchState) -> Result<u64, WriteError> {
        let orchestration_id = set.orchestration_id;
        let ts = unix_millis();
        for change in set.changes {
            self.apply_change(orchestration_id, change, ts, batch)?;
        }
        let mut last = 0;
        for entry in set.entries {
            self.expect_in(orchestration_id, entry.worker_id)?;
            last = self.insert_entry(entry.worker_id, None, ts, entry.body, batch)?;
        }
        Ok(last)
    }

    /// The worker must exist and belong to the set's orchestration.
    fn expect_in(
        &mut self,
        orchestration_id: OrchestrationId,
        worker_id: WorkerId,
    ) -> Result<(), WriteError> {
        let found = self.counters(worker_id)?.orchestration_id;
        if found == orchestration_id {
            Ok(())
        } else {
            Err(WriteError::WrongOrchestration {
                expected: orchestration_id,
                found,
            })
        }
    }

    fn expect_same(expected: OrchestrationId, found: OrchestrationId) -> Result<(), WriteError> {
        if expected == found {
            Ok(())
        } else {
            Err(WriteError::WrongOrchestration { expected, found })
        }
    }

    fn apply_change(
        &mut self,
        orchestration_id: OrchestrationId,
        change: RowChange,
        ts: u64,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        match change {
            RowChange::InsertOrchestration(insert) => {
                Self::expect_same(orchestration_id, insert.id)?;
                self.insert_orchestration(&insert, batch)
            }
            RowChange::ClaimFirstCommit(id) => self.claim_first_commit(id, orchestration_id),
            RowChange::PatchOrchestration(patch) => {
                self.patch_orchestration(orchestration_id, &patch, ts, batch)
            }
            RowChange::InsertTask(task) => {
                Self::expect_same(orchestration_id, task.orchestration_id)?;
                self.insert_task(&task, batch)
            }
            RowChange::PatchTask(id, patch) => self.patch_task(id, &patch, batch),
            RowChange::InsertWorker(worker) => {
                Self::expect_same(orchestration_id, worker.orchestration_id)?;
                self.insert_worker(&worker, ts, batch).map(|_| ())
            }
            RowChange::PatchWorker(id, patch) => {
                self.expect_in(orchestration_id, id)?;
                self.update_worker(id, None, &patch, None, batch)?;
                // An empty patch still counts as a change of the row.
                batch.note_worker(id);
                Ok(())
            }
            RowChange::TransitionWorker {
                id,
                to,
                reason,
                message,
                patch,
            } => {
                self.expect_in(orchestration_id, id)?;
                self.transition(id, to, reason, message, patch, batch)
                    .map(|_| ())
            }
            RowChange::InsertPlanVersion(row) => {
                Self::expect_same(orchestration_id, row.orchestration_id)?;
                self.insert_plan_version(&row, batch)
            }
            RowChange::PatchPlanVersion(orchestration, version, patch) => {
                Self::expect_same(orchestration_id, orchestration)?;
                self.patch_plan_version(orchestration, version, &patch, batch)
            }
            RowChange::InsertQuestion(row) => {
                Self::expect_same(orchestration_id, row.orchestration_id)?;
                self.insert_question(&row, batch)
            }
            RowChange::PatchQuestion(id, patch) => self.patch_question(id, &patch, batch),
            RowChange::InsertInbox(row) => {
                Self::expect_same(orchestration_id, row.orchestration_id)?;
                self.insert_inbox(&row, batch)
            }
            RowChange::PatchInbox(id, patch) => self.patch_inbox(id, &patch, batch),
            RowChange::InsertCheck(row) => {
                Self::expect_same(orchestration_id, row.orchestration_id)?;
                self.insert_check(&row, batch)
            }
            RowChange::PatchCheck(id, patch) => self.patch_check(id, &patch, batch),
            RowChange::InsertSummary(row) => {
                Self::expect_same(orchestration_id, row.orchestration_id)?;
                self.insert_summary(&row, batch)
            }
            RowChange::PatchSummary(id, patch) => self.patch_summary(id, &patch, batch),
            RowChange::InsertApply(row) => {
                Self::expect_same(orchestration_id, row.orchestration_id)?;
                if let Some(worker_id) = row.worker_id {
                    self.expect_in(orchestration_id, worker_id)?;
                }
                self.insert_apply(&row, batch)
            }
            RowChange::PatchApply(id, patch) => {
                self.patch_apply(orchestration_id, id, &patch, batch)
            }
            RowChange::InsertNotice(row) => {
                Self::expect_same(orchestration_id, row.orchestration_id)?;
                self.expect_in(orchestration_id, row.worker_id)?;
                self.insert_notice(&row, batch)
            }
            RowChange::PatchNotice(id, patch) => {
                self.patch_notice(orchestration_id, id, &patch, batch)
            }
        }
    }

    /// Gives a row the id of the set's last entry.
    fn set_row_last_event(&mut self, touched: Touched, last: u64) -> Result<(), WriteError> {
        let conn = &self.conn;
        match touched {
            Touched::Worker(id) => conn.execute(
                "UPDATE workers SET last_event_id = ?2 WHERE id = ?1",
                params![id, last],
            ),
            Touched::Orchestration(id) => conn.execute(
                "UPDATE orchestrations SET last_event_id = ?2 WHERE id = ?1",
                params![id, last],
            ),
            Touched::Task(id) => conn.execute(
                "UPDATE tasks SET last_event_id = ?2 WHERE id = ?1",
                params![id, last],
            ),
            Touched::Plan(orchestration_id, version) => conn.execute(
                "UPDATE plan_versions SET last_event_id = ?3 \
                 WHERE orchestration_id = ?1 AND version = ?2",
                params![orchestration_id, version, last],
            ),
            Touched::Question(id) => conn.execute(
                "UPDATE questions SET last_event_id = ?2 WHERE id = ?1",
                params![id, last],
            ),
            Touched::Inbox(id) => conn.execute(
                "UPDATE leader_inbox SET last_event_id = ?2 WHERE id = ?1",
                params![id, last],
            ),
            Touched::Check(id) => conn.execute(
                "UPDATE checks SET last_event_id = ?2 WHERE id = ?1",
                params![id, last],
            ),
            Touched::Summary(id) => conn.execute(
                "UPDATE review_summaries SET last_event_id = ?2 WHERE id = ?1",
                params![id, last],
            ),
            Touched::Apply(id) => conn.execute(
                "UPDATE applies SET last_event_id = ?2 WHERE id = ?1",
                params![id, last],
            ),
            Touched::Notice(id) => conn.execute(
                "UPDATE notices SET last_event_id = ?2 WHERE id = ?1",
                params![id, last],
            ),
        }?;
        Ok(())
    }

    fn patch_orchestration(
        &mut self,
        id: OrchestrationId,
        patch: &OrchestrationPatch,
        ts: u64,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        if patch.phase.is_some() {
            let leader: Option<bool> = self
                .conn
                .query_row(
                    "SELECT mode = 'leader' FROM orchestrations WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .map(Some)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })?;
            if leader == Some(false) {
                return Err(WriteError::NotLeaderOrchestration(id));
            }
        }
        let changed = self
            .conn
            .prepare_cached(
                "UPDATE orchestrations SET \
                   phase = COALESCE(:phase, phase), \
                   orchestration_tip = COALESCE(:tip, orchestration_tip), \
                   current_plan_version = COALESCE(:current, current_plan_version), \
                   pending_plan_version = CASE WHEN :pending_set THEN :pending \
                     ELSE pending_plan_version END, \
                   cleanup = COALESCE(:cleanup, cleanup), \
                   merged_at = COALESCE(:merged_at, merged_at), \
                   merge_commit = COALESCE(:merge_commit, merge_commit), \
                   finished_at = CASE WHEN :terminal AND finished_at IS NULL \
                     THEN :ts ELSE finished_at END \
                 WHERE id = :id",
            )?
            .execute(named_params! {
                ":id": id,
                ":phase": patch.phase,
                ":tip": patch.orchestration_tip,
                ":current": patch.current_plan_version,
                ":pending_set": patch.pending_plan_version.is_some(),
                ":pending": patch.pending_plan_version.flatten(),
                ":cleanup": json(patch.cleanup.as_ref())?,
                ":merged_at": patch.merged_at,
                ":merge_commit": patch.merge_commit,
                ":terminal": patch.phase.is_some_and(|phase| phase.is_terminal()),
                ":ts": ts,
            })?;
        if changed == 0 {
            return Err(unknown("orchestration", id));
        }
        batch.note_orchestration(id);
        Ok(())
    }

    fn patch_task(
        &mut self,
        id: TaskId,
        patch: &TaskPatch,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let changed = self
            .conn
            .prepare_cached(
                "UPDATE tasks SET \
                   position = COALESCE(:position, position), \
                   title = COALESCE(:title, title), \
                   brief = COALESCE(:brief, brief), \
                   provider = COALESCE(:provider, provider), \
                   model = CASE WHEN :model_set THEN :model ELSE model END, \
                   depends_on = COALESCE(:depends_on, depends_on), \
                   changed_in_version = COALESCE(:changed_in_version, changed_in_version), \
                   removed_in_version = CASE WHEN :removed_set THEN :removed \
                     ELSE removed_in_version END, \
                   accepted_worker_id = COALESCE(:accepted_worker_id, accepted_worker_id), \
                   accepted_at = COALESCE(:accepted_at, accepted_at), \
                   accept_commit = COALESCE(:accept_commit, accept_commit), \
                   conflict = CASE WHEN :conflict_set THEN :conflict ELSE conflict END \
                 WHERE id = :id",
            )?
            .execute(named_params! {
                ":id": id,
                ":position": patch.position,
                ":title": patch.title,
                ":brief": patch.brief,
                ":provider": patch.provider,
                ":model_set": patch.model.is_some(),
                ":model": patch.model.clone().flatten(),
                ":depends_on": json(patch.depends_on.as_ref())?,
                ":changed_in_version": patch.changed_in_version,
                ":removed_set": patch.removed_in_version.is_some(),
                ":removed": patch.removed_in_version.flatten(),
                ":accepted_worker_id": patch.accepted_worker_id,
                ":accepted_at": patch.accepted_at,
                ":accept_commit": patch.accept_commit,
                ":conflict_set": patch.conflict.is_some(),
                ":conflict": json(patch.conflict.as_ref().and_then(Option::as_ref))?,
            })?;
        if changed == 0 {
            return Err(unknown("task", id));
        }
        batch.note_task(id);
        Ok(())
    }

    fn insert_plan_version(
        &mut self,
        row: &PlanVersionRow,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        self.conn.execute(
            "INSERT INTO plan_versions (orchestration_id, version, author, based_on, edits_version, \
               rationale, plan, status, feedback, created_at, decided_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                row.orchestration_id,
                row.version,
                row.author,
                row.based_on,
                row.edits_version,
                row.rationale,
                serde_json::to_string(&row.plan)?,
                row.status,
                row.feedback,
                row.created_at,
                row.decided_at,
            ],
        )?;
        batch.note_plan(row.orchestration_id, row.version);
        Ok(())
    }

    fn patch_plan_version(
        &mut self,
        orchestration_id: OrchestrationId,
        version: u32,
        patch: &PlanVersionPatch,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let changed = self.conn.execute(
            "UPDATE plan_versions SET status = COALESCE(?3, status), \
               feedback = COALESCE(?4, feedback), decided_at = COALESCE(?5, decided_at) \
             WHERE orchestration_id = ?1 AND version = ?2",
            params![
                orchestration_id,
                version,
                patch.status,
                patch.feedback,
                patch.decided_at
            ],
        )?;
        if changed == 0 {
            return Err(unknown(
                "plan version",
                format!("{orchestration_id}/{version}"),
            ));
        }
        batch.note_plan(orchestration_id, version);
        Ok(())
    }

    fn insert_question(
        &mut self,
        row: &QuestionRow,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        self.conn.execute(
            "INSERT INTO questions (id, orchestration_id, ref, asked_by_worker_id, addressed_to, \
               forwards_question_id, question, context, tool_use_id, state, answer, answered_by, \
               close_reason, created_at, answered_at, suggestion) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                row.id,
                row.orchestration_id,
                row.reference,
                row.asked_by_worker_id,
                row.addressed_to,
                row.forwards_question_id,
                row.question,
                row.context,
                row.tool_use_id,
                row.state,
                row.answer,
                row.answered_by,
                row.close_reason,
                row.created_at,
                row.answered_at,
                row.suggestion,
            ],
        )?;
        batch.note_question(row.id);
        Ok(())
    }

    fn patch_question(
        &mut self,
        id: QuestionId,
        patch: &QuestionPatch,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let changed = self.conn.execute(
            "UPDATE questions SET state = COALESCE(?2, state), answer = COALESCE(?3, answer), \
               answered_by = COALESCE(?4, answered_by), close_reason = COALESCE(?5, close_reason), \
               answered_at = COALESCE(?6, answered_at) WHERE id = ?1",
            params![
                id,
                patch.state,
                patch.answer,
                patch.answered_by,
                patch.close_reason,
                patch.answered_at
            ],
        )?;
        if changed == 0 {
            return Err(unknown("question", id));
        }
        batch.note_question(id);
        Ok(())
    }

    fn insert_inbox(&mut self, row: &InboxRow, batch: &mut BatchState) -> Result<(), WriteError> {
        self.conn.execute(
            "INSERT INTO leader_inbox (id, orchestration_id, seq, kind, body, created_at, \
               delivered_at, delivered_run, settled_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                row.id,
                row.orchestration_id,
                row.seq,
                row.kind,
                serde_json::to_string(&row.body)?,
                row.created_at,
                row.delivered_at,
                row.delivered_run,
                row.settled_at,
            ],
        )?;
        batch.note_inbox(row.id);
        Ok(())
    }

    fn patch_inbox(
        &mut self,
        id: InboxId,
        patch: &InboxPatch,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let changed = self.conn.execute(
            "UPDATE leader_inbox SET delivered_at = COALESCE(?2, delivered_at), \
               delivered_run = COALESCE(?3, delivered_run), settled_at = COALESCE(?4, settled_at) \
             WHERE id = ?1",
            params![
                id,
                patch.delivered_at,
                patch.delivered_run,
                patch.settled_at
            ],
        )?;
        if changed == 0 {
            return Err(unknown("inbox row", id));
        }
        batch.note_inbox(id);
        Ok(())
    }

    fn insert_check(&mut self, row: &CheckRow, batch: &mut BatchState) -> Result<(), WriteError> {
        self.conn.execute(
            "INSERT INTO checks (id, orchestration_id, ref, commands, state, results, requested_at, \
               ended_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                row.id,
                row.orchestration_id,
                row.reference,
                serde_json::to_string(&row.commands)?,
                row.state,
                serde_json::to_string(&row.results)?,
                row.requested_at,
                row.ended_at,
            ],
        )?;
        batch.note_check(row.id);
        Ok(())
    }

    fn patch_check(
        &mut self,
        id: CheckId,
        patch: &CheckPatch,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let changed = self.conn.execute(
            "UPDATE checks SET state = COALESCE(?2, state), results = COALESCE(?3, results), \
               ended_at = COALESCE(?4, ended_at) WHERE id = ?1",
            params![
                id,
                patch.state,
                json(patch.results.as_ref())?,
                patch.ended_at
            ],
        )?;
        if changed == 0 {
            return Err(unknown("check", id));
        }
        batch.note_check(id);
        Ok(())
    }

    fn insert_summary(
        &mut self,
        row: &SummaryRow,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        self.conn.execute(
            "INSERT INTO review_summaries (id, orchestration_id, round, plan_version, body, \
               changed_files, branch_commit, state, feedback, created_at, decided_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                row.id,
                row.orchestration_id,
                row.round,
                row.plan_version,
                serde_json::to_string(&row.body)?,
                serde_json::to_string(&row.changed_files)?,
                row.branch_commit,
                row.state,
                row.feedback,
                row.created_at,
                row.decided_at,
            ],
        )?;
        batch.note_summary(row.id);
        Ok(())
    }

    fn patch_summary(
        &mut self,
        id: SummaryId,
        patch: &SummaryPatch,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let changed = self.conn.execute(
            "UPDATE review_summaries SET state = COALESCE(?2, state), \
               feedback = COALESCE(?3, feedback), decided_at = COALESCE(?4, decided_at) \
             WHERE id = ?1",
            params![id, patch.state, patch.feedback, patch.decided_at],
        )?;
        if changed == 0 {
            return Err(unknown("review summary", id));
        }
        batch.note_summary(id);
        Ok(())
    }

    fn insert_apply(&mut self, row: &ApplyRow, batch: &mut BatchState) -> Result<(), WriteError> {
        self.conn.execute(
            "INSERT INTO applies (id, orchestration_id, seq, source, worker_id, folder, \
               folder_head, folder_branch, from_commit, to_commit, included_uncommitted, mode, \
               state, subtasks, files, rollback, undo_report, snapshot_dir, snapshot_pruned, \
               created_at, applied_at, undone_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
               ?18, ?19, ?20, ?21, ?22)",
            params![
                row.id,
                row.orchestration_id,
                row.seq,
                row.source,
                row.worker_id,
                row.folder,
                row.folder_head,
                row.folder_branch,
                row.from_commit,
                row.to_commit,
                row.included_uncommitted,
                row.mode,
                row.state,
                serde_json::to_string(&row.subtasks)?,
                serde_json::to_string(&row.files)?,
                json(row.rollback.as_ref())?,
                json(row.undo_report.as_ref())?,
                row.snapshot_dir,
                row.snapshot_pruned,
                row.created_at,
                row.applied_at,
                row.undone_at,
            ],
        )?;
        batch.note_apply(row.id);
        Ok(())
    }

    fn patch_apply(
        &mut self,
        orchestration_id: OrchestrationId,
        id: ApplyId,
        patch: &ApplyPatch,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let found: Option<OrchestrationId> = self
            .conn
            .query_row(
                "SELECT orchestration_id FROM applies WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        Self::expect_same(orchestration_id, found.ok_or_else(|| unknown("apply", id))?)?;
        self.conn.execute(
            "UPDATE applies SET state = COALESCE(?2, state), files = COALESCE(?3, files), \
               rollback = COALESCE(?4, rollback), undo_report = COALESCE(?5, undo_report), \
               snapshot_pruned = COALESCE(?6, snapshot_pruned), \
               applied_at = COALESCE(?7, applied_at), undone_at = COALESCE(?8, undone_at) \
             WHERE id = ?1",
            params![
                id,
                patch.state,
                json(patch.files.as_ref())?,
                json(patch.rollback.as_ref())?,
                json(patch.undo_report.as_ref())?,
                patch.snapshot_pruned,
                patch.applied_at,
                patch.undone_at,
            ],
        )?;
        batch.note_apply(id);
        Ok(())
    }

    fn insert_notice(&mut self, row: &NoticeRow, batch: &mut BatchState) -> Result<(), WriteError> {
        self.conn.execute(
            "INSERT INTO notices (id, orchestration_id, worker_id, kind, apply_id, body, \
               created_at, dismissed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                row.id,
                row.orchestration_id,
                row.worker_id,
                row.kind,
                row.apply_id,
                serde_json::to_string(&row.body)?,
                row.created_at,
                row.dismissed_at,
            ],
        )?;
        batch.note_notice(row.id);
        Ok(())
    }

    fn patch_notice(
        &mut self,
        orchestration_id: OrchestrationId,
        id: NoticeId,
        patch: &NoticePatch,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let found: Option<OrchestrationId> = self
            .conn
            .query_row(
                "SELECT orchestration_id FROM notices WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        Self::expect_same(
            orchestration_id,
            found.ok_or_else(|| unknown("notice", id))?,
        )?;
        self.conn.execute(
            "UPDATE notices SET dismissed_at = COALESCE(?2, dismissed_at) WHERE id = ?1",
            params![id, patch.dismissed_at],
        )?;
        batch.note_notice(id);
        Ok(())
    }
}

fn unknown(kind: &'static str, id: impl std::fmt::Display) -> WriteError {
    WriteError::UnknownRow {
        kind,
        id: id.to_string(),
    }
}
