//! Questions for the user (spec 5.3, 5.5, rules 8, 27, 28): `ask_user`, the user's answer and
//! closing. The worker side (`ask_leader`, `answer_worker`, forwarding) is step 10; a question
//! that forwards a worker's one is already understood here, so the answer carries it.

use serde_json::{Value, json};

use super::prompts::{ForwardedQuestion, LeaderNotice, SubtaskRef};
use super::tools::ToolFailure;
use super::{Conductor, LeaderError, Res};
use crate::id::QuestionId;
use crate::log::OrchestratorRecord;
use crate::mcp::tools::AskUserArgs;
use crate::store::rows::{Party, QuestionPatch, QuestionRow, QuestionState};
use crate::store::unix_millis;
use crate::store::writer::apply::NewEntry;
use crate::store::writer::apply::RowChange;

/// The longest answer, like the user's other free text.
const ANSWER_MAX: usize = crate::mcp::tools::TEXT_MAX;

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
