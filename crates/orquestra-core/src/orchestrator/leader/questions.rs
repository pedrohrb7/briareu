//! Questions (spec 4, 5.3, 5.5, rules 8, 26, 27, 28).
//!
//! - The leader asks the user: `ask_user`, the user's answer, a question that passes a worker's
//!   one on (`about_question`).
//! - A worker asks the leader: `ask_leader` moves the worker `running -> waiting`, queues a
//!   `worker_question` notice and keeps the call open; `answer_worker` moves it back to `running`
//!   and only then returns the answer as the call's result. A wait ends, and the question is
//!   closed, when the worker stops or the call is cancelled.

use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::ConductorCommand;
use super::prompts::{ForwardedQuestion, LeaderNotice, SubtaskRef};
use super::tools::ToolFailure;
use super::{Conductor, LeaderError, Res};
use crate::id::QuestionId;
use crate::id::WorkerId;
use crate::log::OrchestratorRecord;
use crate::mcp::tools::{AnswerWorkerArgs, AskLeaderArgs, AskUserArgs, ToolReply};
use crate::state::WorkerState;
use crate::store::rows::{Party, QuestionPatch, QuestionRow, QuestionState, WorkerPatch};
use crate::store::unix_millis;
use crate::store::writer::apply::NewEntry;
use crate::store::writer::apply::RowChange;

/// The longest answer, like the user's other free text.
const ANSWER_MAX: usize = crate::mcp::tools::TEXT_MAX;

/// An `ask_leader` call that waits for its answer.
pub(super) struct PendingAsk {
    pub(super) question_id: QuestionId,
    reply: Option<oneshot::Sender<ToolReply>>,
    /// Cancelled when the call is answered or dropped, which ends the task that watches it.
    settled: CancellationToken,
}

impl PendingAsk {
    /// Answers the call.
    fn answer(mut self, reply: ToolReply) {
        if let Some(sender) = self.reply.take() {
            // The handler may have given up.
            let _ = sender.send(reply);
        }
    }
}

impl Drop for PendingAsk {
    fn drop(&mut self) {
        self.settled.cancel();
    }
}

impl Conductor {
    fn next_question_ref(&self) -> String {
        let highest = super::Model::highest_ref(
            'q',
            self.model.questions.iter().map(|q| q.reference.as_str()),
        );
        format!("q{}", highest + 1)
    }

    /// `ask_user` (rules 8, 27, 28). The call returns at once; the answer comes as a notice.
    pub(super) async fn ask_user(
        &mut self,
        args: AskUserArgs,
        tool_use_id: Option<String>,
    ) -> Result<Value, ToolFailure> {
        if self.model.is_terminal() {
            return Err(ToolFailure::Refused(format!(
                "the orchestration is {}; nobody can answer",
                self.model.phase().as_str()
            )));
        }
        let forwards = match args.about_question.as_deref() {
            None => None,
            Some(reference) => {
                let found = self.model.questions.iter().find(|q| {
                    q.reference == reference
                        && q.state == QuestionState::Open
                        && q.addressed_to == Party::Leader
                });
                match found {
                    Some(question) => Some(question.id),
                    None => {
                        return Err(ToolFailure::Refused(format!(
                            "`{reference}` is not an open worker question addressed to you"
                        )));
                    }
                }
            }
        };
        let reference = self.next_question_ref();
        let id = QuestionId::new();
        let row = QuestionRow {
            id,
            orchestration_id: self.id,
            reference: reference.clone(),
            asked_by_worker_id: self.model.leader.id,
            addressed_to: Party::User,
            forwards_question_id: forwards,
            question: args.question,
            context: args.context,
            suggestion: args.suggestion,
            tool_use_id,
            state: QuestionState::Open,
            answer: None,
            answered_by: None,
            close_reason: None,
            created_at: unix_millis(),
            answered_at: None,
            last_event_id: 0,
        };
        let entry = self.leader_entry(OrchestratorRecord::QuestionAsked {
            question_id: id,
            reference: reference.clone(),
            addressed_to: Party::User.as_str().to_owned(),
            forwards,
        });
        self.apply(vec![entry], vec![RowChange::InsertQuestion(row)])
            .await?;
        Ok(json!({
            "question": reference,
            "status": "sent; the answer will arrive as a message",
        }))
    }

    /// Rule 28: the user's free-text answer goes to the leader as a `user_answer` notice.
    pub(super) async fn answer_question(&mut self, reference: &str, answer: String) -> Res<()> {
        self.model.ensure_open()?;
        let question = self
            .model
            .questions
            .iter()
            .find(|q| q.reference == reference)
            .cloned()
            .ok_or_else(|| LeaderError::QuestionNotFound(reference.to_owned()))?;
        if question.state != QuestionState::Open || question.addressed_to != Party::User {
            return Err(LeaderError::QuestionNotOpen(reference.to_owned()).into());
        }
        let answer = answer.trim().to_owned();
        let problem = if answer.is_empty() {
            Some("must not be empty")
        } else if answer.chars().count() > ANSWER_MAX {
            Some("is too long")
        } else {
            None
        };
        if let Some(message) = problem {
            return Err(
                LeaderError::InvalidInput(vec![crate::orchestrator::FieldError {
                    field: "answer".to_owned(),
                    message: message.to_owned(),
                }])
                .into(),
            );
        }

        let forwarded = question
            .forwards_question_id
            .and_then(|forwarded_id| self.forwarded_question(forwarded_id));
        let notice = LeaderNotice::UserAnswer {
            question_ref: question.reference.clone(),
            question: question.question.clone(),
            answer: answer.clone(),
            forwarded,
        };
        let mut changes = vec![RowChange::PatchQuestion(
            question.id,
            QuestionPatch {
                state: Some(QuestionState::Answered),
                answer: Some(answer),
                answered_by: Some(Party::User),
                close_reason: None,
                answered_at: Some(unix_millis()),
            },
        )];
        changes.extend(self.notice_changes(&[notice]));
        let entry = NewEntry {
            worker_id: question.asked_by_worker_id,
            body: crate::log::EntryBody::Orchestrator {
                record: OrchestratorRecord::QuestionAnswered {
                    question_id: question.id,
                    by: Party::User.as_str().to_owned(),
                },
            },
        };
        self.apply(vec![entry], changes).await?;
        self.after_change().await;
        Ok(())
    }

    /// The worker question a question of the leader passes on, with its subtask.
    fn forwarded_question(&self, id: QuestionId) -> Option<ForwardedQuestion> {
        let forwarded = self.model.questions.iter().find(|q| q.id == id)?;
        let worker = self
            .model
            .workers
            .iter()
            .find(|w| w.id == forwarded.asked_by_worker_id)?;
        let task = self
            .model
            .tasks
            .iter()
            .find(|t| Some(t.id) == worker.task_id)?;
        Some(ForwardedQuestion {
            question_ref: forwarded.reference.clone(),
            subtask: SubtaskRef {
                reference: task.reference.clone()?,
                title: task.title.clone(),
            },
            question: forwarded.question.clone(),
        })
    }

    /// Changes and entries that close every open question with `reason`.
    pub(super) fn close_open_questions(&self, reason: &str) -> (Vec<RowChange>, Vec<NewEntry>) {
        let mut changes = Vec::new();
        let mut entries = Vec::new();
        for question in self
            .model
            .questions
            .iter()
            .filter(|q| q.state == QuestionState::Open)
        {
            changes.push(RowChange::PatchQuestion(
                question.id,
                QuestionPatch {
                    state: Some(QuestionState::Closed),
                    close_reason: Some(reason.to_owned()),
                    ..QuestionPatch::default()
                },
            ));
            entries.push(NewEntry {
                worker_id: question.asked_by_worker_id,
                body: crate::log::EntryBody::Orchestrator {
                    record: OrchestratorRecord::QuestionClosed {
                        question_id: question.id,
                        reason: reason.to_owned(),
                    },
                },
            });
        }
        (changes, entries)
    }
}

// ---- worker questions ------------------------------------------------------------------------

impl Conductor {
    /// `ask_leader` (rule 26): writes the question, the `waiting` state and the notice in one
    /// change set. The caller keeps the call open with [`register_ask`](Self::register_ask).
    pub(super) async fn ask_leader(
        &mut self,
        worker_id: WorkerId,
        args: AskLeaderArgs,
        tool_use_id: Option<String>,
    ) -> Result<QuestionId, ToolFailure> {
        if self.model.is_terminal() {
            return Err(ToolFailure::Refused(format!(
                "the orchestration is {}; nobody can answer",
                self.model.phase().as_str()
            )));
        }
        let Some(worker) = self.model.workers.iter().find(|w| w.id == worker_id) else {
            return Err(ToolFailure::Refused("unknown worker".to_owned()));
        };
        match worker.state {
            WorkerState::Running => {}
            WorkerState::Waiting => {
                return Err(ToolFailure::Refused(
                    "you are already waiting for an answer to another question".to_owned(),
                ));
            }
            other => {
                return Err(ToolFailure::Refused(format!(
                    "a worker that is {} cannot ask questions",
                    other.as_str()
                )));
            }
        }
        let attempt = worker.attempt;
        let Some(task) = self.model.task_of(worker) else {
            return Err(ToolFailure::Refused(
                "this worker has no subtask".to_owned(),
            ));
        };
        let subtask = super::Model::subtask_ref(task);

        let reference = self.next_question_ref();
        let id = QuestionId::new();
        let now = unix_millis();
        let row = QuestionRow {
            id,
            orchestration_id: self.id,
            reference: reference.clone(),
            asked_by_worker_id: worker_id,
            addressed_to: Party::Leader,
            forwards_question_id: None,
            question: args.question.clone(),
            context: args.context.clone(),
            suggestion: None,
            tool_use_id,
            state: QuestionState::Open,
            answer: None,
            answered_by: None,
            close_reason: None,
            created_at: now,
            answered_at: None,
            last_event_id: 0,
        };
        let notice = LeaderNotice::WorkerQuestion {
            question_ref: reference.clone(),
            subtask,
            attempt,
            question: args.question,
            context: args.context,
        };
        let mut changes = vec![
            RowChange::InsertQuestion(row),
            RowChange::TransitionWorker {
                id: worker_id,
                to: WorkerState::Waiting,
                reason: None,
                message: None,
                patch: WorkerPatch {
                    waiting_question_id: Some(Some(id)),
                    waiting_since: Some(Some(now)),
                    ..WorkerPatch::default()
                },
            },
        ];
        changes.extend(self.notice_changes(&[notice]));
        let entry = super::entry(
            worker_id,
            OrchestratorRecord::QuestionAsked {
                question_id: id,
                reference,
                addressed_to: Party::Leader.as_str().to_owned(),
                forwards: None,
            },
        );
        self.apply(vec![entry], changes).await?;
        Ok(id)
    }

    /// Keeps the call of a waiting worker open until it is answered, and watches for its
    /// cancellation.
    pub(super) fn register_ask(
        &mut self,
        worker_id: WorkerId,
        question_id: QuestionId,
        reply: oneshot::Sender<ToolReply>,
        cancel: CancellationToken,
    ) {
        let settled = CancellationToken::new();
        let watcher = settled.clone();
        let mailbox = self.mailbox.clone();
        // Ends when the call is cancelled or answered; the pending ask owns `settled`.
        drop(self.inner.runtime.spawn(async move {
            tokio::select! {
                () = cancel.cancelled() => {
                    let _ = mailbox
                        .send(ConductorCommand::AskCancelled { worker_id, question_id })
                        .await;
                }
                () = watcher.cancelled() => {}
            }
        }));
        self.asks.insert(
            worker_id,
            PendingAsk {
                question_id,
                reply: Some(reply),
                settled,
            },
        );
    }

    /// `answer_worker` (rule 27): the worker goes back to `running`, then its call returns the
    /// answer.
    pub(super) async fn answer_worker(
        &mut self,
        args: AnswerWorkerArgs,
    ) -> Result<Value, ToolFailure> {
        let Some(question) = self
            .model
            .questions
            .iter()
            .find(|q| {
                q.reference == args.question
                    && q.state == QuestionState::Open
                    && q.addressed_to == Party::Leader
            })
            .cloned()
        else {
            return Err(ToolFailure::Refused(format!(
                "`{}` is not an open question addressed to you",
                args.question
            )));
        };
        let answer = args.answer.trim().to_owned();
        if answer.is_empty() {
            return Err(ToolFailure::Refused(
                "the answer must not be empty".to_owned(),
            ));
        }
        if answer.chars().count() > ANSWER_MAX {
            return Err(ToolFailure::Refused("the answer is too long".to_owned()));
        }
        let worker_id = question.asked_by_worker_id;
        let waiting = self
            .asks
            .get(&worker_id)
            .is_some_and(|ask| ask.question_id == question.id)
            && self.model.workers.iter().any(|w| {
                w.id == worker_id
                    && w.state == WorkerState::Waiting
                    && w.waiting_question_id == Some(question.id)
            });
        if !waiting {
            self.end_wait(worker_id, "worker_ended").await;
            return Err(ToolFailure::Refused(format!(
                "the worker that asked {} is not waiting any more, so the question was closed",
                question.reference
            )));
        }
        let changes = vec![
            RowChange::PatchQuestion(
                question.id,
                QuestionPatch {
                    state: Some(QuestionState::Answered),
                    answer: Some(answer.clone()),
                    answered_by: Some(Party::Leader),
                    close_reason: None,
                    answered_at: Some(unix_millis()),
                },
            ),
            RowChange::TransitionWorker {
                id: worker_id,
                to: WorkerState::Running,
                reason: None,
                message: None,
                patch: WorkerPatch::default(),
            },
        ];
        let entry = super::entry(
            worker_id,
            OrchestratorRecord::QuestionAnswered {
                question_id: question.id,
                by: Party::Leader.as_str().to_owned(),
            },
        );
        if let Err(error) = self.apply(vec![entry], changes).await {
            // The worker stopped meanwhile (the writer refused `waiting -> running`).
            tracing::debug!(%error, "the answer could not be written; the worker moved on");
            self.end_wait(worker_id, "worker_ended").await;
            return Err(ToolFailure::Refused(format!(
                "the worker that asked {} stopped before your answer arrived, so the question was closed",
                question.reference
            )));
        }
        if let Some(ask) = self.asks.remove(&worker_id) {
            ask.answer(Ok(json!({ "answer": answer })));
        }
        Ok(json!({ "delivered": true }))
    }

    /// Ends the wait of a worker: its open question to the leader is closed with `reason` and
    /// the worker goes back to `running` when it still waits. Safe to call when nothing waits.
    pub(super) async fn end_wait(&mut self, worker_id: WorkerId, reason: &str) {
        // Dropped at the end: the watcher of the call stops.
        let pending = self.asks.remove(&worker_id);
        let open = self
            .model
            .questions
            .iter()
            .find(|q| {
                q.asked_by_worker_id == worker_id
                    && q.addressed_to == Party::Leader
                    && q.state == QuestionState::Open
            })
            .cloned();
        if let Some(question) = open {
            let entry = super::entry(
                worker_id,
                OrchestratorRecord::QuestionClosed {
                    question_id: question.id,
                    reason: reason.to_owned(),
                },
            );
            let patch = RowChange::PatchQuestion(
                question.id,
                QuestionPatch {
                    state: Some(QuestionState::Closed),
                    close_reason: Some(reason.to_owned()),
                    ..QuestionPatch::default()
                },
            );
            if let Err(error) = self.apply(vec![entry], vec![patch]).await {
                tracing::warn!(%error, "could not close a worker's question");
            }
        }
        let waits = self
            .model
            .workers
            .iter()
            .any(|w| w.id == worker_id && w.state == WorkerState::Waiting);
        if waits {
            let back = self
                .inner
                .write_transition(
                    worker_id,
                    WorkerState::Running,
                    None,
                    None,
                    WorkerPatch::default(),
                )
                .await;
            if let Err(error) = back {
                // The runner ended the worker first, which is fine.
                tracing::debug!(%error, "the worker could not leave `waiting`");
            }
            if let Err(error) = self.refresh().await {
                tracing::warn!(%error, "could not re-read the orchestration");
            }
        }
        drop(pending);
    }

    /// The call of a waiting worker was cancelled, or its run ended.
    pub(super) async fn on_ask_cancelled(&mut self, worker_id: WorkerId, question_id: QuestionId) {
        if self
            .asks
            .get(&worker_id)
            .is_none_or(|ask| ask.question_id != question_id)
        {
            return;
        }
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "could not re-read the orchestration");
        }
        let alive = self
            .model
            .workers
            .iter()
            .any(|w| w.id == worker_id && w.state.is_active());
        let reason = if alive {
            "call_cancelled"
        } else {
            "worker_ended"
        };
        self.end_wait(worker_id, reason).await;
    }
}
