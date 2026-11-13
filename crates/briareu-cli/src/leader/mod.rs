//! The loop `lead` and `resume` share: follow one leader orchestration, show what happens as
//! calm one-line events, print what needs the user in full and take the user's commands.
//!
//! Human mode reads typed commands. `--json` mode is a scriptable client: every stream message
//! is a JSON line on stdout and every stdin line is an `ApiRequest` answered as
//! `{"response": ...}`. The first line is the orchestration the command created or opened, as
//! the response of the request the CLI made for the client.

mod input;
mod model;
mod render;

use briareu_core::api::{
    ApiError, ApiErrorCode, ApiRequest, ApiResponse, Briareu, EntryScope, MergeBlocker,
    OrchestrationDetail, StreamMessage, SubscribeRequest,
};

pub use model::Model;

use crate::commands::{print_json, print_lines};
use crate::error::{CliError, notice};
use crate::format;
use crate::signals::Interrupt;
use input::Command;

/// How the loop ended.
pub enum Outcome {
    /// Completed (and merged, or nothing more is asked of the loop).
    Completed,
    /// Cancelled by the user or from outside.
    Cancelled,
    /// Ctrl-C or SIGTERM.
    Interrupted,
    /// stdout is a closed pipe; handled like an interruption.
    OutputClosed,
    /// The user quit, or stdin closed while the orchestration waits for the user.
    Left { stdin_closed: bool },
}

/// What the loop reports to the command that started it.
pub struct Ended {
    pub outcome: Outcome,
    pub short_id: String,
}

/// Follows `detail` until it ends. `first` is the response printed first in `--json` mode.
/// A closed stdout ends the loop as [`Outcome::OutputClosed`], so the short id survives for
/// the resume hint.
pub async fn drive(
    core: &Briareu,
    detail: OrchestrationDetail,
    first: ApiResponse,
    json: bool,
    interrupt: &mut Interrupt,
) -> Result<Ended, CliError> {
    let short_id = detail.summary.short_id.clone();
    let outcome = match follow(core, detail, first, json, interrupt).await {
        Ok(outcome) => outcome,
        Err(CliError::OutputClosed) => Outcome::OutputClosed,
        Err(error) => return Err(error),
    };
    Ok(Ended { outcome, short_id })
}

async fn follow(
    core: &Briareu,
    detail: OrchestrationDetail,
    first: ApiResponse,
    json: bool,
    interrupt: &mut Interrupt,
) -> Result<Outcome, CliError> {
    let model = Model::from_detail(&detail);
    let id = model.id();
    let mut subscription = core
        .subscribe(SubscribeRequest {
            from: detail.cursor,
            entries: EntryScope::Orchestration { id },
        })
        .await?;
    let mut session = Session {
        core,
        json,
        model,
        quit: false,
        merge_hint_given: false,
    };
    let result = match session.announce(&detail, &first) {
        Ok(()) => session.run_loop(&mut subscription, interrupt).await,
        Err(error) => Err(error),
    };
    match result {
        Err(CliError::OutputClosed) => Ok(session.closed_outcome()),
        other => other,
    }
}

impl Session<'_> {
    /// What a closed stdout means now: the end it already reached, or an interruption while
    /// work can still run.
    fn closed_outcome(&self) -> Outcome {
        if self.model.is_cancelled() {
            Outcome::Cancelled
        } else if completed_and_cleaned_up(
            self.model.is_completed(),
            self.model.summary.cleanup.is_some(),
        ) {
            Outcome::Completed
        } else {
            Outcome::OutputClosed
        }
    }

    /// The first output: the created or opened orchestration.
    fn announce(
        &mut self,
        detail: &OrchestrationDetail,
        first: &ApiResponse,
    ) -> Result<(), CliError> {
        if self.json {
            print_json(&serde_json::json!({ "response": first }))?;
        } else {
            print_lines(&intro(detail))?;
            print_lines(&self.model.overview())?;
            self.print_needs()?;
            self.print_merge_hint()?;
        }
        Ok(())
    }

    async fn run_loop(
        &mut self,
        subscription: &mut briareu_core::api::Subscription,
        interrupt: &mut Interrupt,
    ) -> Result<Outcome, CliError> {
        let session = self;
        let mut stdin = input::spawn();
        let mut stdin_closed = false;
        let outcome = loop {
            if let Some(outcome) = session.outcome(stdin_closed) {
                break outcome;
            }
            tokio::select! {
                biased;
                () = interrupt.wait() => break Outcome::Interrupted,
                message = subscription.next() => {
                    let message = message.ok_or_else(|| {
                        CliError::Internal("the event stream ended unexpectedly".to_owned())
                    })?;
                    session.on_message(&message)?;
                }
                line = stdin.recv(), if !stdin_closed => match line {
                    Some(line) => session.on_line(&line).await?,
                    None => stdin_closed = true,
                },
            }
        };
        Ok(outcome)
    }
}

/// Turns the way the loop ended into the command's result, with a last word on stderr.
pub fn finish(ended: &Ended) -> Result<(), CliError> {
    let short = &ended.short_id;
    match &ended.outcome {
        Outcome::Completed => Ok(()),
        Outcome::Cancelled => Err(CliError::Cancelled),
        Outcome::Interrupted => {
            notice(format_args!(
                "briareu: interrupted; the leader and the running workers were stopped and are marked interrupted"
            ));
            notice(format_args!(
                "briareu: continue with `briareu resume {short}`"
            ));
            Err(CliError::Interrupted)
        }
        Outcome::OutputClosed => {
            notice(format_args!(
                "briareu: output closed; the leader and the running workers were stopped and are marked interrupted"
            ));
            notice(format_args!(
                "briareu: continue with `briareu resume {short}`"
            ));
            Err(CliError::Interrupted)
        }
        Outcome::Left { stdin_closed } => {
            if *stdin_closed {
                notice(format_args!(
                    "briareu: stdin was closed while the orchestration waits for you"
                ));
            }
            notice(format_args!(
                "briareu: left orchestration {short}; continue with `briareu resume {short}`"
            ));
            Ok(())
        }
    }
}

fn intro(detail: &OrchestrationDetail) -> Vec<String> {
    let summary = &detail.summary;
    let leader = detail
        .workers
        .iter()
        .find(|w| w.role == briareu_core::api::WorkerRole::Leader);
    vec![
        format!(
            "Orchestration {}: {}",
            summary.short_id,
            format::one_line(&summary.goal, 120)
        ),
        format!(
            "Leader {}{}, base {} on {}, branch {}",
            leader.map_or("?", |l| l.provider.as_str()),
            leader
                .and_then(|l| l.model.as_deref())
                .map_or_else(String::new, |m| format!(" ({m})")),
            render::commit(&summary.base_commit),
            summary.base_ref.as_deref().unwrap_or("(detached HEAD)"),
            summary.orchestration_branch.as_deref().unwrap_or("-"),
        ),
        "Type a command (`help` lists them). Plan editing stays in the desktop app.".to_owned(),
    ]
}

struct Session<'a> {
    core: &'a Briareu,
    json: bool,
    model: Model,
    quit: bool,
    merge_hint_given: bool,
}

impl Session<'_> {
    /// Whether the loop is done. Called before every wait.
    fn outcome(&self, stdin_closed: bool) -> Option<Outcome> {
        let summary = &self.model.summary;
        if self.model.is_cancelled() {
            return Some(Outcome::Cancelled);
        }
        // A completed orchestration is done once its clean-up ran and there is nothing left
        // to merge, or nobody can ask for the merge any more.
        if completed_and_cleaned_up(self.model.is_completed(), summary.cleanup.is_some())
            && (summary.merge.is_some() || stdin_closed)
        {
            return Some(Outcome::Completed);
        }
        if self.quit {
            return Some(Outcome::Left {
                stdin_closed: false,
            });
        }
        if stdin_closed && self.model.waits_for_user() {
            return Some(Outcome::Left { stdin_closed: true });
        }
        None
    }

    fn on_message(&mut self, message: &StreamMessage) -> Result<(), CliError> {
        // The model first, so a closed stdout is judged against the state this message reached.
        let lines = match message {
            StreamMessage::Batch(batch) => Some(self.model.apply(batch)),
            _ => None,
        };
        if self.json {
            print_json(message)?;
        }
        let Some(lines) = lines else {
            return Ok(());
        };
        if !self.json {
            print_lines(&lines)?;
            self.print_needs()?;
            self.print_merge_hint()?;
        }
        Ok(())
    }

    fn print_needs(&mut self) -> Result<(), CliError> {
        print_lines(&self.model.new_needs())?;
        Ok(())
    }

    /// Once the clean-up is done on a completed orchestration, says how to merge.
    fn print_merge_hint(&mut self) -> Result<(), CliError> {
        let summary = &self.model.summary;
        if self.merge_hint_given
            || !self.model.is_completed()
            || summary.cleanup.is_none()
            || summary.merge.is_some()
        {
            return Ok(());
        }
        self.merge_hint_given = true;
        let target = summary.base_ref.as_deref().unwrap_or("your branch");
        print_lines(&[
            String::new(),
            format!("Completed. Commands: merge (into {target}), quit"),
        ])?;
        Ok(())
    }

    async fn on_line(&mut self, line: &str) -> Result<(), CliError> {
        if self.json {
            if line.trim().is_empty() {
                return Ok(());
            }
            let reply = self.json_request(line).await;
            print_json(&serde_json::json!({ "response": reply }))?;
            return Ok(());
        }
        match input::parse(line) {
            Ok(None) => {}
            Ok(Some(command)) => match self.run(command).await {
                Ok(lines) => print_lines(&lines)?,
                Err(lines) => report(&lines),
            },
            Err(message) => report(&[message]),
        }
        Ok(())
    }

    /// One `ApiRequest` line: the response, or the error, as a JSON value.
    async fn json_request(&self, line: &str) -> serde_json::Value {
        let request: ApiRequest = match serde_json::from_str(line) {
            Ok(request) => request,
            Err(error) => {
                return to_value(&ApiError {
                    code: ApiErrorCode::InvalidInput,
                    message: format!("not an ApiRequest: {error}"),
                    fields: Vec::new(),
                    details: None,
                });
            }
        };
        match self.core.dispatch(request).await {
            Ok(response) => to_value(&response),
            Err(error) => to_value(&error),
        }
    }

    /// Runs a typed command. `Ok` lines go to stdout, `Err` lines to stderr.
    async fn run(&mut self, command: Command) -> Result<Vec<String>, Vec<String>> {
        let core = self.core;
        let id = self.model.id();
        match command {
            Command::Help => Ok(input::HELP.iter().map(|line| format!("  {line}")).collect()),
            Command::Status => {
                let mut lines = self.model.overview();
                lines.extend(self.model.needs_now());
                Ok(lines)
            }
            Command::Plan => {
                let version = self
                    .model
                    .pending_plan()
                    .or_else(|| self.model.latest_plan())
                    .map(|plan| plan.version)
                    .ok_or_else(|| vec!["there is no plan yet".to_owned()])?;
                let plan = core
                    .get_plan_version(id, version)
                    .await
                    .map_err(api_lines)?;
                let mut lines = vec![format!("Plan {}", render::plan_title(&plan))];
                lines.extend(render::plan_lines(&plan));
                Ok(lines)
            }
            Command::Approve => {
                let version = self.pending_plan_version()?;
                core.approve_plan(id, version, None)
                    .await
                    .map_err(api_lines)?;
                Ok(Vec::new())
            }
            Command::Reject(feedback) => {
                let version = self.pending_plan_version()?;
                core.reject_plan(id, version, feedback)
                    .await
                    .map_err(api_lines)?;
                Ok(Vec::new())
            }
            Command::Answer { reference, text } => {
                let question = self
                    .model
                    .question_by_ref(&reference)
                    .ok_or_else(|| vec![format!("there is no question {reference}")])?;
                core.answer_question(question.id, text)
                    .await
                    .map_err(api_lines)?;
                Ok(Vec::new())
            }
            Command::Tell(text) => {
                let message = core
                    .send_leader_message(id, text)
                    .await
                    .map_err(api_lines)?;
                Ok(vec![format!("message {} sent to the leader", message.seq)])
            }
            Command::ApproveResult => {
                let summary = self.pending_summary_id()?;
                core.approve_result(id, summary).await.map_err(api_lines)?;
                Ok(Vec::new())
            }
            Command::Changes(feedback) => {
                let summary = self.pending_summary_id()?;
                core.request_changes(id, summary, feedback)
                    .await
                    .map_err(api_lines)?;
                Ok(Vec::new())
            }
            Command::Merge => {
                let outcome = core.merge_into_base(id).await.map_err(api_lines)?;
                Ok(merge_lines(
                    &outcome,
                    self.model.summary.base_ref.as_deref(),
                ))
            }
            Command::Restart => {
                core.restart_leader(id).await.map_err(api_lines)?;
                Ok(vec!["restarting the leader".to_owned()])
            }
            Command::Cancel => {
                core.cancel_orchestration(id).await.map_err(api_lines)?;
                Ok(Vec::new())
            }
            Command::Quit => {
                self.quit = true;
                Ok(Vec::new())
            }
        }
    }

    fn pending_plan_version(&self) -> Result<u32, Vec<String>> {
        self.model
            .pending_plan()
            .map(|plan| plan.version)
            .ok_or_else(|| vec!["no plan waits for your decision".to_owned()])
    }

    fn pending_summary_id(&self) -> Result<briareu_core::api::SummaryId, Vec<String>> {
        self.model
            .pending_summary()
            .map(|summary| summary.id)
            .ok_or_else(|| vec!["no result waits for your review".to_owned()])
    }
}

/// A completed orchestration has fully ended only once its clean-up ran; before that the
/// leader session or the clean-up can still be running.
fn completed_and_cleaned_up(completed: bool, cleanup_done: bool) -> bool {
    completed && cleanup_done
}

fn to_value<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or_else(|error| {
        serde_json::json!({ "code": "internal", "message": format!("cannot encode the response: {error}") })
    })
}

fn merge_lines(outcome: &briareu_core::api::MergeOutcome, target: Option<&str>) -> Vec<String> {
    let target = target.unwrap_or("your branch");
    if outcome.merged {
        let commit = outcome
            .commit
            .as_deref()
            .map_or_else(String::new, render::commit);
        return vec![format!("merged into {target} at {commit}")];
    }
    let mut lines = vec![match &outcome.blocker {
        Some(blocker) => format!("not merged: {blocker}"),
        None => "not merged".to_owned(),
    }];
    if let Some(MergeBlocker::DirtyTree { paths, .. }) = &outcome.blocker {
        lines.push("  uncommitted:".to_owned());
        lines.extend(paths.iter().map(|path| format!("    {path}")));
        lines.push("  Commit or stash them, then merge again. Nothing was changed.".to_owned());
    }
    if let Some(files) = &outcome.conflicts {
        lines.push("  conflicts in:".to_owned());
        lines.extend(files.iter().map(|file| format!("    {file}")));
    }
    lines
}

/// An `ApiError` as the lines of an error report.
fn api_lines(error: ApiError) -> Vec<String> {
    let mut lines = vec![error.message];
    lines.extend(
        error
            .fields
            .iter()
            .map(|field| format!("  {}: {}", field.field, field.message)),
    );
    lines
}

/// Errors of typed commands go to stderr, escaped like everything else.
fn report(lines: &[String]) {
    for (index, line) in lines.iter().enumerate() {
        let prefix = if index == 0 { "error: " } else { "" };
        notice(format_args!("{prefix}{}", format::terminal_safe(line)));
    }
}

#[cfg(test)]
mod ended_tests {
    use super::completed_and_cleaned_up;

    #[test]
    fn completed_has_not_ended_before_the_cleanup_ran() {
        assert!(!completed_and_cleaned_up(true, false));
        assert!(!completed_and_cleaned_up(false, true));
        assert!(completed_and_cleaned_up(true, true));
    }
}
