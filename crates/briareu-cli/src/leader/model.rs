//! What the CLI knows about one leader orchestration, kept up to date from the subscription,
//! and the calm one-line-per-event text each change produces.
//!
//! Rows arrive as views (`last_event_id` decides which copy is newer). A line is produced by
//! comparing a row with the copy held before, so a row delivered twice says nothing twice. The
//! items that need the user (a plan, a question, a summary, a stopped leader) are printed in
//! full once, the first time they are seen.

use std::collections::{BTreeMap, HashMap, HashSet};

use briareu_core::api::{
    CheckId, CheckView, EntryBody, InboxId, LeaderAction, LeaderMessageView, LogBatch,
    OrchestrationDetail, OrchestrationId, OrchestrationStage, OrchestrationSummary,
    OrchestratorRecord, Party, PlanStatus, PlanVersionView, QuestionId, QuestionState,
    QuestionView, ReviewSummaryView, SubtaskStatus, SubtaskView, SummaryId, SummaryState, TaskId,
    WorkerId, WorkerRole, WorkerState, WorkerView,
};

use super::render;
use crate::apply_text;
use crate::format;

/// Something that waits for the user. Printed once per appearance.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Need {
    Plan(u32),
    Question(QuestionId),
    Review(SummaryId),
    Leader(&'static str),
}

pub struct Model {
    pub summary: OrchestrationSummary,
    workers: HashMap<WorkerId, WorkerView>,
    subtasks: HashMap<TaskId, SubtaskView>,
    plans: BTreeMap<u32, PlanVersionView>,
    questions: HashMap<QuestionId, QuestionView>,
    checks: HashMap<CheckId, CheckView>,
    summaries: HashMap<SummaryId, ReviewSummaryView>,
    messages: HashMap<InboxId, LeaderMessageView>,
    seen_entry: u64,
    announced: HashSet<Need>,
}

fn by_id<K: std::hash::Hash + Eq, V>(
    rows: impl IntoIterator<Item = V>,
    key: fn(&V) -> K,
) -> HashMap<K, V> {
    rows.into_iter().map(|row| (key(&row), row)).collect()
}

/// Whether `incoming` is newer than the held copy (or there is none).
fn newer(held: Option<u64>, incoming: u64) -> bool {
    held.is_none_or(|held| incoming > held)
}

impl Model {
    pub fn from_detail(detail: &OrchestrationDetail) -> Self {
        Self {
            summary: detail.summary.clone(),
            workers: by_id(detail.workers.iter().cloned(), |w| w.id),
            subtasks: by_id(detail.subtasks.iter().cloned(), |s| s.id),
            plans: detail
                .plans
                .iter()
                .map(|p| (p.version, p.clone()))
                .collect(),
            questions: by_id(detail.questions.iter().cloned(), |q| q.id),
            checks: by_id(detail.checks.iter().cloned(), |c| c.id),
            summaries: by_id(detail.summaries.iter().cloned(), |s| s.id),
            messages: by_id(detail.leader_messages.iter().cloned(), |m| m.id),
            seen_entry: detail.cursor,
            announced: HashSet::new(),
        }
    }

    pub fn id(&self) -> OrchestrationId {
        self.summary.id
    }

    pub fn stage(&self) -> Option<OrchestrationStage> {
        self.summary.stage
    }

    pub fn is_completed(&self) -> bool {
        self.stage() == Some(OrchestrationStage::Completed)
    }

    pub fn is_cancelled(&self) -> bool {
        self.stage() == Some(OrchestrationStage::Cancelled)
    }

    pub fn leader(&self) -> Option<&WorkerView> {
        self.workers
            .values()
            .find(|worker| worker.role == WorkerRole::Leader)
    }

    /// The plan waiting for the user's decision.
    pub fn pending_plan(&self) -> Option<&PlanVersionView> {
        self.plans
            .values()
            .rev()
            .find(|plan| plan.status == PlanStatus::Pending)
    }

    pub fn latest_plan(&self) -> Option<&PlanVersionView> {
        self.plans.values().next_back()
    }

    /// The summary waiting for the user's decision.
    pub fn pending_summary(&self) -> Option<&ReviewSummaryView> {
        self.summaries
            .values()
            .filter(|summary| summary.state == SummaryState::Pending)
            .max_by_key(|summary| summary.round)
    }

    pub fn question_by_ref(&self, reference: &str) -> Option<&QuestionView> {
        self.questions
            .values()
            .find(|question| question.reference.eq_ignore_ascii_case(reference))
    }

    fn sorted_subtasks(&self) -> Vec<&SubtaskView> {
        let mut subtasks: Vec<&SubtaskView> = self.subtasks.values().collect();
        subtasks.sort_by_key(|subtask| subtask.position);
        subtasks
    }

    fn open_user_questions(&self) -> Vec<&QuestionView> {
        let mut open: Vec<&QuestionView> = self
            .questions
            .values()
            .filter(|q| q.state == QuestionState::Open && q.addressed_to == Party::User)
            .collect();
        open.sort_by_key(|q| (q.created_at, q.reference.clone()));
        open
    }

    fn checks_sorted(&self) -> Vec<&CheckView> {
        let mut checks: Vec<&CheckView> = self.checks.values().collect();
        checks.sort_by_key(|check| check.requested_at);
        checks
    }

    // ---- the orchestration as a whole ---------------------------------------------------------

    /// Stage, leader and one line per subtask.
    pub fn overview(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let stage = self.stage().map_or("unknown", render::stage);
        lines.push(format!("stage: {stage}"));
        if let Some(leader) = self.leader() {
            let mut text = format!("leader: {}", leader.state);
            if let Some(failure) = &leader.failure
                && leader.state.is_final(WorkerRole::Leader)
            {
                text.push_str(&format!(" ({})", format::failure(failure)));
            }
            lines.push(text);
        }
        let subtasks = self.sorted_subtasks();
        if subtasks.is_empty() {
            lines.push("subtasks: none yet".to_owned());
        }
        for subtask in subtasks {
            lines.push(self.subtask_overview(subtask));
        }
        lines
    }

    fn subtask_overview(&self, subtask: &SubtaskView) -> String {
        let mut line = format!(
            "  {:<4}{} - {}",
            subtask.reference,
            format::one_line(&subtask.title, 60),
            render::subtask_status(subtask.status)
        );
        if !subtask.depends_on.is_empty() {
            let after: Vec<&str> = subtask
                .depends_on
                .iter()
                .map(|link| link.reference.as_str())
                .collect();
            line.push_str(&format!(" (after {})", after.join(", ")));
        }
        if !subtask.blocked_by.is_empty() {
            line.push_str(&format!(" (blocked by {})", subtask.blocked_by.join(", ")));
        }
        if let Some(version) = subtask.held_by_version {
            line.push_str(&format!(" (held by plan v{version})"));
        }
        if subtask.attempts > 1 {
            line.push_str(&format!(", attempt {}", subtask.attempts));
        }
        line
    }

    /// The sections `show` adds for a leader orchestration.
    pub fn show_sections(&self) -> Vec<String> {
        let summary = &self.summary;
        let mut lines = Vec::new();
        lines.push(format!(
            "Mode:        leader ({}{})",
            self.leader().map_or("?", |leader| leader.provider.as_str()),
            self.leader()
                .and_then(|leader| leader.model.as_deref())
                .map_or_else(String::new, |model| format!(", model {model}"))
        ));
        lines.push(format!(
            "Stage:       {}",
            summary.stage.map_or("unknown", render::stage)
        ));
        if let Some(branch) = &summary.orchestration_branch {
            lines.push(format!("Branch:      {branch}"));
        }
        if let Some(leader) = self.leader() {
            let mut state = leader.state.to_string();
            if let Some(failure) = &leader.failure
                && leader.state.is_final(WorkerRole::Leader)
            {
                state.push_str(&format!(" - {}", format::failure(failure)));
            }
            lines.push(format!("Leader:      {state}"));
        }

        lines.push(String::new());
        match self
            .plans
            .values()
            .rev()
            .find(|p| p.status == PlanStatus::Approved)
        {
            Some(plan) => lines.push(format!("Current plan: v{} (approved)", plan.version)),
            None => lines.push("Current plan: none approved yet".to_owned()),
        }
        let subtasks = self.sorted_subtasks();
        if subtasks.is_empty() {
            lines.push("  (no subtasks)".to_owned());
        }
        lines.extend(subtasks.iter().map(|s| self.subtask_overview(s)));
        if let Some(plan) = self.pending_plan() {
            lines.push(String::new());
            lines.push(format!("Plan {}", render::plan_title(plan)));
            lines.extend(render::plan_lines(plan));
        }

        let open = self.open_user_questions();
        let to_leader: Vec<&QuestionView> = self
            .questions
            .values()
            .filter(|q| q.state == QuestionState::Open && q.addressed_to == Party::Leader)
            .collect();
        if !open.is_empty() || !to_leader.is_empty() {
            lines.push(String::new());
            lines.push("Open questions:".to_owned());
        }
        for question in open.into_iter().chain(to_leader) {
            lines.push(format!(
                "  {} to {}, asked by {}:",
                question.reference,
                match question.addressed_to {
                    Party::User => "you",
                    Party::Leader => "the leader",
                },
                question
                    .asked_by
                    .subtask_ref
                    .as_deref()
                    .unwrap_or("the leader")
            ));
            lines.extend(render::question_lines(question, self.forwarded(question)));
        }

        let checks = self.checks_sorted();
        if !checks.is_empty() {
            lines.push(String::new());
            lines.push("Checks:".to_owned());
            for check in checks {
                lines.extend(render::check_lines(check));
            }
        }

        if let Some(latest) = self.summaries.values().max_by_key(|s| s.round) {
            lines.push(String::new());
            lines.push(format!(
                "Latest summary: round {} ({})",
                latest.round,
                match latest.state {
                    SummaryState::Pending => "pending",
                    SummaryState::Approved => "approved",
                    SummaryState::ChangesRequested => "changes requested",
                }
            ));
            let checks: Vec<&CheckView> = latest
                .body
                .checks
                .iter()
                .filter_map(|reference| self.checks.values().find(|c| &c.reference == reference))
                .collect();
            lines.extend(render::summary_lines(latest, &checks));
            if let Some(feedback) = &latest.feedback {
                lines.push("  Feedback:".to_owned());
                lines.extend(render::indented(feedback, "    "));
            }
        }

        lines.push(String::new());
        // Briareu no longer merges; only an orchestration merged before Apply has a record.
        if let Some(merge) = &summary.merge {
            lines.push(format!(
                "Merge:       merged at {} ({}), before Apply replaced the merge",
                render::commit(&merge.commit),
                format::timestamp(merge.at)
            ));
        }
        match &summary.cleanup {
            Some(report) => {
                lines.extend(render::cleanup_lines(report).into_iter().enumerate().map(
                    |(index, line)| {
                        if index == 0 {
                            format!("Cleanup:     {}", line.trim_start_matches("cleanup: "))
                        } else {
                            line
                        }
                    },
                ))
            }
            None => lines.push("Cleanup:     not done".to_owned()),
        }
        lines
    }

    /// The question a user question forwards, when the worker's question is still known.
    fn forwarded(&self, question: &QuestionView) -> Option<&QuestionView> {
        question
            .forwards_question_id
            .and_then(|id| self.questions.get(&id))
    }

    // ---- what needs the user -------------------------------------------------------------------

    fn current_needs(&self) -> Vec<(Need, Vec<String>)> {
        let mut needs = Vec::new();
        if matches!(
            self.stage(),
            Some(OrchestrationStage::Completed | OrchestrationStage::Cancelled)
        ) {
            return needs;
        }
        if let Some(action) = self.summary.needs_user.leader_action {
            needs.push(self.leader_need(action));
        }
        if let Some(plan) = self.pending_plan() {
            let mut block = vec![format!(
                "Needs you: plan {} waits for your decision",
                render::plan_title(plan)
            )];
            block.extend(render::plan_lines(plan));
            block.push(
                "  Commands: approve, reject <feedback>. Plan editing is in the desktop app."
                    .to_owned(),
            );
            needs.push((Need::Plan(plan.version), block));
        }
        for question in self.open_user_questions() {
            let from = question.asked_by.subtask_ref.as_deref().map_or_else(
                || "the leader".to_owned(),
                |reference| format!("worker {reference}"),
            );
            let mut block = vec![format!(
                "Needs you: question {} from {from}",
                question.reference
            )];
            block.extend(render::question_lines(question, self.forwarded(question)));
            block.push(format!("  Command: answer {} <text>", question.reference));
            needs.push((Need::Question(question.id), block));
        }
        if let Some(summary) = self.pending_summary() {
            let checks: Vec<&CheckView> = summary
                .body
                .checks
                .iter()
                .filter_map(|reference| self.checks.values().find(|c| &c.reference == reference))
                .collect();
            let mut block = vec![format!(
                "Needs you: the result of round {} waits for your review",
                summary.round
            )];
            block.extend(render::summary_lines(summary, &checks));
            block.push("  Commands: approve-result, changes <feedback>".to_owned());
            needs.push((Need::Review(summary.id), block));
        }
        needs
    }

    fn leader_need(&self, action: LeaderAction) -> (Need, Vec<String>) {
        let (key, what) = match action {
            LeaderAction::Restart => ("restart", "the leader stopped"),
            LeaderAction::Resume => ("resume", "the leader was interrupted"),
        };
        let mut head = format!("Needs you: {what}");
        if let Some(failure) = self.leader().and_then(|leader| leader.failure.as_ref())
            && action == LeaderAction::Restart
        {
            head.push_str(&format!(" ({})", format::failure(failure)));
        }
        let mut block = vec![head];
        // The advice that goes with the failure, for example how to install the agent CLI.
        if action == LeaderAction::Restart
            && let Some(leader) = self.leader()
        {
            block.extend(
                leader
                    .hints
                    .iter()
                    .map(|hint| format!("  Hint: {}", format::hint(hint))),
            );
        }
        let interrupted: Vec<String> = self
            .sorted_subtasks()
            .into_iter()
            .filter(|s| s.status == SubtaskStatus::Interrupted)
            .map(render::subtask_label)
            .collect();
        if !interrupted.is_empty() {
            block.push("  Interrupted subtasks:".to_owned());
            block.extend(interrupted.into_iter().map(|label| format!("    {label}")));
        }
        block.push("  Command: restart".to_owned());
        (Need::Leader(key), block)
    }

    /// Whether anything waits for the user.
    pub fn waits_for_user(&self) -> bool {
        !self.current_needs().is_empty()
    }

    /// Every item that waits for the user now, in full (the `status` command).
    pub fn needs_now(&self) -> Vec<String> {
        join_blocks(self.current_needs().into_iter().map(|(_, block)| block))
    }

    /// The items that appeared since the last call, in full.
    pub fn new_needs(&mut self) -> Vec<String> {
        let current = self.current_needs();
        let keys: HashSet<Need> = current.iter().map(|(need, _)| need.clone()).collect();
        self.announced.retain(|need| keys.contains(need));
        let fresh: Vec<Vec<String>> = current
            .into_iter()
            .filter(|(need, _)| self.announced.insert(need.clone()))
            .map(|(_, block)| block)
            .collect();
        join_blocks(fresh)
    }

    // ---- changes -------------------------------------------------------------------------------

    /// Folds one batch in and returns the lines it adds. The items that need the user are
    /// separate: [`Model::new_needs`].
    pub fn apply(&mut self, batch: &LogBatch) -> Vec<String> {
        let id = self.id();
        let mut lines = Vec::new();

        for plan in batch.plans.iter().filter(|p| p.orchestration_id == id) {
            let held = self.plans.get(&plan.version);
            if !newer(held.map(|p| p.last_event_id), plan.last_event_id) {
                continue;
            }
            plan_line(held, plan, &mut lines);
            self.plans.insert(plan.version, plan.clone());
        }
        for question in batch.questions.iter().filter(|q| q.orchestration_id == id) {
            let held = self.questions.get(&question.id);
            if !newer(held.map(|q| q.last_event_id), question.last_event_id) {
                continue;
            }
            self.question_line(held, question, &mut lines);
            self.questions.insert(question.id, question.clone());
        }
        for worker in batch.workers.iter().filter(|w| w.orchestration_id == id) {
            let held = self.workers.get(&worker.id);
            if !newer(held.map(|w| w.last_event_id), worker.last_event_id) {
                continue;
            }
            if worker.role == WorkerRole::Leader {
                leader_line(held, worker, &mut lines);
            }
            self.workers.insert(worker.id, worker.clone());
        }
        // Subtask views carry no orchestration id; a batch of this scope holds only its own.
        for subtask in &batch.subtasks {
            let held = self.subtasks.get(&subtask.id);
            if !newer(held.map(|s| s.last_event_id), subtask.last_event_id) {
                continue;
            }
            self.subtask_line(held, subtask, &mut lines);
            self.subtasks.insert(subtask.id, subtask.clone());
        }
        for check in batch.checks.iter().filter(|c| c.orchestration_id == id) {
            let held = self.checks.get(&check.id);
            if !newer(held.map(|c| c.last_event_id), check.last_event_id) {
                continue;
            }
            check_line(held, check, &mut lines);
            self.checks.insert(check.id, check.clone());
        }
        for summary in batch.summaries.iter().filter(|s| s.orchestration_id == id) {
            let held = self.summaries.get(&summary.id);
            if !newer(held.map(|s| s.last_event_id), summary.last_event_id) {
                continue;
            }
            summary_line(held, summary, &mut lines);
            self.summaries.insert(summary.id, summary.clone());
        }
        for message in batch
            .leader_messages
            .iter()
            .filter(|m| m.orchestration_id == id)
        {
            let held = self.messages.get(&message.id);
            if !newer(held.map(|m| m.last_event_id), message.last_event_id) {
                continue;
            }
            if message.delivered_at.is_some() && held.is_none_or(|m| m.delivered_at.is_none()) {
                lines.push(format!("message {} delivered to the leader", message.seq));
            }
            self.messages.insert(message.id, message.clone());
        }
        if let Some(summary) = batch.orchestrations.iter().find(|s| s.id == id)
            && summary.last_event_id >= self.summary.last_event_id
        {
            self.summary_lines(summary, &mut lines);
            self.summary = summary.clone();
        }

        for entry in &batch.entries {
            if entry.id <= self.seen_entry {
                continue;
            }
            self.seen_entry = entry.id;
            if entry.orchestration_id != id {
                continue;
            }
            if let EntryBody::Orchestrator { record } = &entry.body {
                self.record_line(entry.worker_id, record, &mut lines);
            }
        }
        lines
    }

    /// The worker's subtask ref (`s2`) for a sentence, else `the worker`.
    fn subject(&self, worker_id: WorkerId) -> String {
        self.workers
            .get(&worker_id)
            .and_then(|worker| worker.task_id)
            .and_then(|task_id| self.subtasks.get(&task_id))
            .map_or_else(
                || "the worker".to_owned(),
                |subtask| subtask.reference.clone(),
            )
    }

    /// Entries that no row tells: refusals the user may want to know about, and the two
    /// repository records (Design 8.2).
    fn record_line(
        &self,
        worker_id: WorkerId,
        record: &OrchestratorRecord,
        lines: &mut Vec<String>,
    ) {
        match record {
            OrchestratorRecord::RepositoryChanged { refs, head } => lines.push(
                apply_text::repository_changed(&self.subject(worker_id), refs, head.as_ref()),
            ),
            OrchestratorRecord::RepositoryUnchecked { reason } => lines.push(
                apply_text::repository_unchecked(&self.subject(worker_id), reason),
            ),
            OrchestratorRecord::SubagentRefused { agent, reason, .. } => {
                let is_leader = self
                    .workers
                    .get(&worker_id)
                    .is_some_and(|worker| worker.role == WorkerRole::Leader);
                let subject = if is_leader {
                    "the leader".to_owned()
                } else {
                    self.subject(worker_id)
                };
                lines.push(format!(
                    "{subject}: {}",
                    format::subagent_refused(agent, *reason)
                ));
            }
            other => free_record_line(other, lines),
        }
    }

    fn summary_lines(&self, next: &OrchestrationSummary, lines: &mut Vec<String>) {
        if next.stage != self.summary.stage
            && let Some(stage) = next.stage
        {
            lines.push(format!("stage: {}", render::stage(stage)));
        }
        if self.summary.cleanup.is_none()
            && let Some(report) = &next.cleanup
        {
            lines.extend(render::cleanup_lines(report));
        }
        // The merge is reported by the command that asked for it.
    }

    fn subtask_line(
        &self,
        held: Option<&SubtaskView>,
        subtask: &SubtaskView,
        lines: &mut Vec<String>,
    ) {
        let status = subtask.status;
        let changed = held.is_none_or(|h| h.status != status || h.attempts != subtask.attempts);
        if !changed {
            return;
        }
        let label = render::subtask_label(subtask);
        let attempt = if subtask.attempts > 1 {
            format!(" (attempt {})", subtask.attempts)
        } else {
            String::new()
        };
        let worker = subtask
            .latest_worker_id
            .and_then(|id| self.workers.get(&id));
        match status {
            SubtaskStatus::Planned | SubtaskStatus::Ready => {}
            SubtaskStatus::Active => lines.push(format!("{label}: running{attempt}")),
            SubtaskStatus::Succeeded => {
                lines.push(format!("{label}: finished, waiting for the leader"))
            }
            SubtaskStatus::Accepted => {
                let how = match subtask.accepted.as_ref().and_then(|a| a.commit.as_deref()) {
                    Some(commit) => format!("merged as {}", render::commit(commit)),
                    None => "no changes to merge".to_owned(),
                };
                lines.push(format!("{label}: accepted, {how}"));
            }
            SubtaskStatus::Conflict => {
                let files = subtask
                    .conflict
                    .as_ref()
                    .map_or_else(String::new, |c| c.files.join(", "));
                lines.push(format!("{label}: merge conflict in {files}"));
            }
            SubtaskStatus::Failed => {
                let why = worker
                    .and_then(|w| w.failure.as_ref())
                    .map_or_else(String::new, |f| {
                        format!(" ({})", format::one_line(&format::failure(f), 160))
                    });
                lines.push(format!("{label}: failed{why}"));
            }
            SubtaskStatus::Cancelled => {
                let why =
                    worker
                        .and_then(|w| w.cancellation.as_ref())
                        .map_or_else(String::new, |c| match &c.message {
                            Some(message) => {
                                format!(" by {}: {}", c.by, format::one_line(message, 160))
                            }
                            None => format!(" by {}", c.by),
                        });
                lines.push(format!("{label}: cancelled{why}"));
            }
            SubtaskStatus::Interrupted => lines.push(format!("{label}: interrupted")),
            SubtaskStatus::Removed => lines.push(format!("{label}: removed by a replan")),
        }
    }

    fn question_line(
        &self,
        held: Option<&QuestionView>,
        question: &QuestionView,
        lines: &mut Vec<String>,
    ) {
        let state_changed = held.is_none_or(|h| h.state != question.state);
        if !state_changed {
            return;
        }
        let asker = question.asked_by.subtask_ref.as_deref().unwrap_or("leader");
        match (question.state, question.addressed_to) {
            // Questions for the user are printed in full as a Needs-you item.
            (QuestionState::Open, Party::User) => {}
            (QuestionState::Open, Party::Leader) => lines.push(format!(
                "question {} from {asker} to the leader: {}",
                question.reference,
                format::one_line(&question.question, 120)
            )),
            (QuestionState::Answered, _) => lines.push(format!(
                "question {} answered by {}",
                question.reference,
                match question.answered_by {
                    Some(Party::User) => "you",
                    Some(Party::Leader) => "the leader",
                    None => "someone",
                }
            )),
            (QuestionState::Closed, _) => lines.push(format!(
                "question {} closed ({})",
                question.reference,
                question
                    .close_reason
                    .as_deref()
                    .unwrap_or("no reason given")
            )),
        }
    }
}

fn join_blocks(blocks: impl IntoIterator<Item = Vec<String>>) -> Vec<String> {
    let mut lines = Vec::new();
    for block in blocks {
        lines.push(String::new());
        lines.extend(block);
    }
    lines
}

fn plan_line(held: Option<&PlanVersionView>, plan: &PlanVersionView, lines: &mut Vec<String>) {
    match held {
        None => {
            let kind = plan
                .based_on
                .map_or_else(String::new, |base| format!(", replan of v{base}"));
            lines.push(format!(
                "plan v{} {} by {} ({} subtasks{kind})",
                plan.version,
                if plan.status == PlanStatus::Pending {
                    "proposed"
                } else {
                    "recorded"
                },
                match plan.author {
                    Party::Leader => "the leader",
                    Party::User => "you",
                },
                plan.subtasks.len()
            ));
            if plan.status != PlanStatus::Pending {
                lines.push(format!(
                    "plan v{} {}",
                    plan.version,
                    plan_status_word(plan.status)
                ));
            }
        }
        Some(held) if held.status != plan.status => {
            let mut line = format!("plan v{} {}", plan.version, plan_status_word(plan.status));
            if plan.status == PlanStatus::Rejected
                && let Some(feedback) = &plan.feedback
            {
                line.push_str(&format!(": {}", format::one_line(feedback, 160)));
            }
            lines.push(line);
        }
        Some(_) => {}
    }
}

const fn plan_status_word(status: PlanStatus) -> &'static str {
    match status {
        PlanStatus::Pending => "is pending",
        PlanStatus::Approved => "approved",
        PlanStatus::Rejected => "rejected",
        PlanStatus::Edited => "edited",
        PlanStatus::Superseded => "superseded by a newer version",
    }
}

fn leader_line(held: Option<&WorkerView>, leader: &WorkerView, lines: &mut Vec<String>) {
    if held.is_some_and(|h| h.state == leader.state) {
        return;
    }
    // Running and idle flip with every turn; only a state that matters is worth a line.
    match leader.state {
        WorkerState::Failed
        | WorkerState::Interrupted
        | WorkerState::Dormant
        | WorkerState::Cancelled => {
            let mut line = format!("leader: {}", leader.state);
            if let Some(failure) = &leader.failure
                && leader.state == WorkerState::Failed
            {
                line.push_str(&format!(
                    " ({})",
                    format::one_line(&format::failure(failure), 160)
                ));
            }
            lines.push(line);
        }
        _ => {}
    }
}

fn check_line(held: Option<&CheckView>, check: &CheckView, lines: &mut Vec<String>) {
    if held.is_some_and(|h| h.state == check.state) {
        return;
    }
    match check.state {
        briareu_core::api::CheckState::Running => lines.push(format!(
            "check {} running: {}",
            check.reference,
            check
                .commands
                .iter()
                .map(|c| format::one_line(c, 80))
                .collect::<Vec<_>>()
                .join("; ")
        )),
        state => {
            let results: Vec<String> = check
                .results
                .iter()
                .map(|result| {
                    let end = if result.timed_out {
                        "timed out".to_owned()
                    } else {
                        result.exit_code.map_or_else(
                            || "no exit status".to_owned(),
                            |code| format!("exit {code}"),
                        )
                    };
                    format!("{} {end}", format::one_line(&result.command, 80))
                })
                .collect();
            let word = match state {
                briareu_core::api::CheckState::Finished => "finished",
                briareu_core::api::CheckState::Cancelled => "cancelled",
                _ => "interrupted",
            };
            if results.is_empty() {
                lines.push(format!("check {} {word}", check.reference));
            } else {
                lines.push(format!(
                    "check {} {word}: {}",
                    check.reference,
                    results.join("; ")
                ));
            }
        }
    }
}

fn summary_line(
    held: Option<&ReviewSummaryView>,
    summary: &ReviewSummaryView,
    lines: &mut Vec<String>,
) {
    match (held.map(|h| h.state), summary.state) {
        (None, SummaryState::Pending) => {
            lines.push(format!("summary of round {} submitted", summary.round))
        }
        (Some(old), new) if old != new => match new {
            SummaryState::Approved => {
                lines.push(format!("summary of round {} approved", summary.round))
            }
            SummaryState::ChangesRequested => {
                lines.push(format!("changes requested on round {}", summary.round));
            }
            SummaryState::Pending => {}
        },
        _ => {}
    }
}

/// Entries that no row tells: refusals the user may want to know about.
fn free_record_line(record: &OrchestratorRecord, lines: &mut Vec<String>) {
    match record {
        OrchestratorRecord::PlanRefused { errors } => {
            lines.push("the leader's plan was refused:".to_owned());
            lines.extend(errors.iter().map(|error| {
                format!(
                    "  {}: {}",
                    error.field,
                    format::one_line(&error.message, 160)
                )
            }));
        }
        OrchestratorRecord::CheckRefused { commands, reasons } => lines.push(format!(
            "check refused ({}): {}",
            commands
                .iter()
                .map(|c| format::one_line(c, 60))
                .collect::<Vec<_>>()
                .join("; "),
            reasons.join("; ")
        )),
        OrchestratorRecord::DispatchHalted { reason, message } => lines.push(format!(
            "dispatch halted ({reason}): {}",
            format::one_line(message, 160)
        )),
        _ => {}
    }
}
