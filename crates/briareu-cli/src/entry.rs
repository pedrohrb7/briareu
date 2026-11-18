//! One log entry as text, in full: the CLI never prints a cut value.

use std::collections::HashMap;

use briareu_core::api::{EntryBody, LogEntryView, OrchestratorRecord, RunnerRecord};
use briareu_core::event::{AgentEvent, FileChange, RunResult, SubagentStatus};

use crate::apply_text;
use crate::format::{self, terminal_safe};

/// Continuation lines are indented under the header.
const INDENT: &str = "        ";

/// The agent each `Agent` call started, learned from the `subagent` events seen so far, so an
/// event a subagent produced can say whose it is.
#[derive(Default)]
pub struct Subagents(HashMap<String, String>);

impl Subagents {
    fn learn(&mut self, body: &EntryBody) {
        if let EntryBody::Agent {
            event:
                AgentEvent::Subagent {
                    call_id,
                    agent: Some(agent),
                    ..
                },
        } = body
        {
            self.0.insert(call_id.clone(), agent.clone());
        }
    }

    /// `[subagent name]`, the name falling back to the call id while it is not known.
    fn tag(&self, call_id: &str) -> String {
        let name = self.0.get(call_id).map_or(call_id, String::as_str);
        format!("[subagent {}]", terminal_safe(name))
    }
}

/// The `Agent` call of the subagent that produced an event, when it came from one.
fn parent_of(event: &AgentEvent) -> Option<&str> {
    match event {
        AgentEvent::Message { parent_call_id, .. }
        | AgentEvent::ToolCall { parent_call_id, .. }
        | AgentEvent::Command { parent_call_id, .. }
        | AgentEvent::ToolResult { parent_call_id, .. }
        | AgentEvent::FileChanged { parent_call_id, .. } => parent_call_id.as_deref(),
        _ => None,
    }
}

/// The entry is the session's report of what it loaded.
pub fn is_config_loaded(entry: &LogEntryView) -> bool {
    matches!(
        &entry.body,
        EntryBody::Agent {
            event: AgentEvent::ConfigLoaded { .. }
        }
    )
}

/// `seq  time  source/kind  summary`, then the long text (if any) indented below. Events a
/// subagent produced start with `[subagent <name>]`; `subagents` carries the names across the
/// entries of one log, in order.
pub fn render_with(entry: &LogEntryView, subagents: &mut Subagents) -> String {
    subagents.learn(&entry.body);
    let (kind, mut summary, body) = describe(&entry.body, subagents);
    if let EntryBody::Agent { event } = &entry.body
        && let Some(parent) = parent_of(event)
    {
        let tag = subagents.tag(parent);
        summary = if summary.is_empty() {
            tag
        } else {
            format!("{tag} {summary}")
        };
    }
    let mut out = format!("{:>5}  {}  {kind}", entry.seq, format::clock(entry.ts),);
    if !summary.is_empty() {
        out.push_str("  ");
        out.push_str(&summary);
    }
    for line in body.lines() {
        out.push('\n');
        out.push_str(INDENT);
        out.push_str(line);
    }
    out
}

/// The label, a one-line summary and a multi-line body (empty when there is none).
fn describe(body: &EntryBody, subagents: &Subagents) -> (String, String, String) {
    match body {
        EntryBody::Agent { event } => {
            let (kind, summary, text) = agent(event, subagents);
            (format!("agent/{kind}"), summary, text)
        }
        EntryBody::Runner { record } => {
            let (kind, summary, text) = runner(record);
            (format!("runner/{kind}"), summary, text)
        }
        EntryBody::Orchestrator { record } => {
            let (kind, summary, text) = orchestrator(record);
            (format!("orchestrator/{kind}"), summary, text)
        }
    }
}

/// Short text goes on the header line, anything with a line break goes below it.
fn inline_or_body(summary: String, text: &str) -> (String, String) {
    if text.contains('\n') {
        (summary, text.to_owned())
    } else if summary.is_empty() {
        (text.to_owned(), String::new())
    } else {
        (format!("{summary} {text}"), String::new())
    }
}

/// What the orchestrator recorded: plan versions, notices given to the leader, questions,
/// acceptances, checks, the review and the clean-up, in words.
fn orchestrator(record: &OrchestratorRecord) -> (&'static str, String, String) {
    use OrchestratorRecord as R;
    let ids = |ids: &[briareu_core::api::InboxId]| {
        ids.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    match record {
        R::StageChanged { phase } => ("stage_changed", format!("phase {phase}"), String::new()),
        R::LeaderInput {
            notice_kind, text, ..
        } => (
            "leader_input",
            format!("notice {notice_kind}"),
            text.clone(),
        ),
        R::PlanProposed { version, replan } => (
            "plan_proposed",
            format!("v{version}{}", if *replan { " (replan)" } else { "" }),
            String::new(),
        ),
        R::PlanRefused { errors } => (
            "plan_refused",
            format!("{} error(s)", errors.len()),
            errors
                .iter()
                .map(|e| format!("{}: {}", e.field, e.message))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        R::PlanEdited {
            version,
            from_version,
        } => (
            "plan_edited",
            format!("v{version} from v{from_version}"),
            String::new(),
        ),
        R::PlanApproved { version, feedback } => {
            feedback_record("plan_approved", format!("v{version}"), feedback.as_deref())
        }
        R::PlanRejected { version, feedback } => {
            feedback_record("plan_rejected", format!("v{version}"), feedback.as_deref())
        }
        R::QuestionAsked {
            reference,
            addressed_to,
            forwards,
            ..
        } => (
            "question_asked",
            format!(
                "{reference} to {addressed_to}{}",
                if forwards.is_some() {
                    " (forwarded)"
                } else {
                    ""
                }
            ),
            String::new(),
        ),
        R::QuestionAnswered { by, question_id } => (
            "question_answered",
            format!("{question_id} by {by}"),
            String::new(),
        ),
        R::QuestionClosed {
            question_id,
            reason,
        } => (
            "question_closed",
            format!("{question_id}: {reason}"),
            String::new(),
        ),
        R::InboxSettled { inbox_ids } => ("inbox_settled", ids(inbox_ids), String::new()),
        R::MessageReceived { text, .. } => {
            let (summary, body) = inline_or_body(String::new(), text);
            ("message_received", summary, body)
        }
        R::ResultAccepted { commit } => (
            "result_accepted",
            commit.as_deref().map_or_else(
                || "no changes to merge".to_owned(),
                |c| format!("merged as {c}"),
            ),
            String::new(),
        ),
        R::MergeConflict { files } => ("merge_conflict", files.join(", "), String::new()),
        R::LeftoverCommitted { commit } => ("leftover_committed", commit.clone(), String::new()),
        R::CheckRequested { commands, .. } => {
            ("check_requested", commands.join("; "), String::new())
        }
        R::CheckRefused { commands, reasons } => {
            ("check_refused", commands.join("; "), reasons.join("\n"))
        }
        R::CheckInterrupted { check_id } => {
            ("check_interrupted", check_id.to_string(), String::new())
        }
        R::CheckCancelled { check_id } => ("check_cancelled", check_id.to_string(), String::new()),
        R::CheckCommandFinished {
            index,
            command,
            exit_code,
            signal,
            duration_ms,
            timed_out,
            output,
            output_truncated,
            ..
        } => {
            let end = match (timed_out, exit_code, signal) {
                (true, _, _) => "timed out".to_owned(),
                (_, Some(code), _) => format!("exit {code}"),
                (_, None, Some(signal)) => format!("signal {signal}"),
                _ => "no exit status".to_owned(),
            };
            let cut = if *output_truncated {
                ", output cut"
            } else {
                ""
            };
            (
                "check_command_finished",
                format!(
                    "#{index} $ {command} - {end}, {}{cut}",
                    format::duration(*duration_ms)
                ),
                output.clone(),
            )
        }
        R::SummarySubmitted { summary_id } => {
            ("summary_submitted", summary_id.to_string(), String::new())
        }
        R::ReviewDecided {
            approved, feedback, ..
        } => feedback_record(
            "review_decided",
            if *approved {
                "approved"
            } else {
                "changes requested"
            }
            .to_owned(),
            feedback.as_deref(),
        ),
        R::ToolRefused { tool, message } => {
            let (summary, body) = inline_or_body(format!("{tool}:"), message);
            ("tool_refused", summary, body)
        }
        R::CleanupFinished { report } => (
            "cleanup_finished",
            String::new(),
            serde_json::to_string_pretty(report).unwrap_or_default(),
        ),
        R::MergeIntoBase { branch, outcome } => (
            "merge_into_base",
            format!("{branch}: {outcome}"),
            String::new(),
        ),
        R::WorkerQueued {
            reference,
            attempt,
            base_commit,
        } => (
            "worker_queued",
            format!("{reference} attempt {attempt} from {base_commit}"),
            String::new(),
        ),
        R::WorkerCancelRequested { by, message } => {
            let (summary, body) =
                inline_or_body(format!("by {by}:"), message.as_deref().unwrap_or(""));
            ("worker_cancel_requested", summary, body)
        }
        R::LeaderNotified { notice_kind, .. } => {
            ("leader_notified", notice_kind.clone(), String::new())
        }
        R::DispatchHalted { reason, message } => {
            let (summary, body) = inline_or_body(format!("{reason}:"), message);
            ("dispatch_halted", summary, body)
        }
        R::ApplyPrepared {
            seq,
            source,
            mode,
            files,
            ..
        } => (
            "apply_prepared",
            format!("#{seq} from {source}, {mode}, {} file(s)", files.len()),
            files
                .iter()
                .map(|f| terminal_safe(&f.path).into_owned())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        R::Applied {
            seq,
            folder_branch,
            to_commit,
            changed,
            combined,
            with_markers,
            kept_yours,
            subtask_refs,
            ..
        } => (
            "applied",
            format!(
                "#{seq} on {}: {changed} changed, {combined} combined, {with_markers} with markers, {kept_yours} kept yours ({}) from {}",
                folder_branch.as_deref().map_or_else(
                    || "a detached HEAD".to_owned(),
                    |b| terminal_safe(b).into_owned()
                ),
                subtask_refs
                    .iter()
                    .map(|r| terminal_safe(r).into_owned())
                    .collect::<Vec<_>>()
                    .join(", "),
                to_commit.as_deref().unwrap_or("the worktree"),
            ),
            String::new(),
        ),
        R::ApplyRolledBack {
            reason,
            message,
            left,
            ..
        } => {
            let (summary, mut body) = inline_or_body(format!("{reason}:"), message);
            for path in left {
                if !body.is_empty() {
                    body.push('\n');
                }
                body.push_str("left: ");
                body.push_str(&terminal_safe(path));
            }
            ("apply_rolled_back", summary, body)
        }
        R::UndoStarted { apply_id } => ("undo_started", apply_id.to_string(), String::new()),
        R::Undone { restored, left, .. } => (
            "undone",
            format!("{} restored, {} left", restored.len(), left.len()),
            left.iter()
                .map(|l| format!("{} ({})", terminal_safe(&l.path), l.reason))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        R::NoticeDismissed { notice_id } => {
            ("notice_dismissed", notice_id.to_string(), String::new())
        }
        R::GitCommandRefused {
            command, reason, ..
        } => {
            let (summary, body) = inline_or_body(
                format!("$ {}:", terminal_safe(command)),
                &terminal_safe(reason),
            );
            ("git_command_refused", summary, body)
        }
        R::GitRemoteCommand {
            command, summary, ..
        } => {
            let (summary, body) = inline_or_body(
                format!("$ {}:", terminal_safe(command)),
                &terminal_safe(summary),
            );
            ("git_remote_command", summary, body)
        }
        R::GuardBypassed { tool, .. } => (
            "guard_bypassed",
            format!("{} ran unseen by the guard", terminal_safe(tool)),
            String::new(),
        ),
        R::SubagentRefused { agent, reason, .. } => (
            "subagent_refused",
            format::subagent_refused(agent, *reason),
            String::new(),
        ),
        // The copy of Design 8.2; the log is one worker's, so the subject is "the worker".
        R::RepositoryChanged { refs, head } => (
            "repository_changed",
            apply_text::repository_changed("the worker", refs, head.as_ref()),
            String::new(),
        ),
        R::RepositoryUnchecked { reason } => (
            "repository_unchecked",
            apply_text::repository_unchecked("the worker", reason),
            String::new(),
        ),
    }
}

/// A record with a short label and optional free feedback text.
fn feedback_record(
    kind: &'static str,
    summary: String,
    feedback: Option<&str>,
) -> (&'static str, String, String) {
    match feedback {
        Some(text) => {
            let (summary, body) = inline_or_body(format!("{summary}:"), text);
            (kind, summary, body)
        }
        None => (kind, summary, String::new()),
    }
}

fn agent(event: &AgentEvent, subagents: &Subagents) -> (&'static str, String, String) {
    match event {
        AgentEvent::SessionStarted {
            session_id,
            model,
            tools,
            cli_version,
        } => (
            "session_started",
            format!(
                "session {session_id}, model {}, cli {}, {} tools",
                model.as_deref().unwrap_or("-"),
                cli_version.as_deref().unwrap_or("-"),
                tools.len()
            ),
            String::new(),
        ),
        AgentEvent::Message { text, .. } => {
            let (summary, body) = inline_or_body(String::new(), text);
            ("message", summary, body)
        }
        AgentEvent::ToolCall {
            call_id,
            tool,
            input,
            ..
        } => (
            "tool_call",
            format!("{tool} ({call_id})"),
            serde_json::to_string_pretty(input).unwrap_or_else(|_| input.to_string()),
        ),
        AgentEvent::Command {
            call_id, command, ..
        } => {
            let (summary, body) = inline_or_body(format!("({call_id}) $"), command);
            ("command", summary, body)
        }
        AgentEvent::ToolResult {
            call_id,
            is_error,
            output,
            ..
        } => {
            let status = if *is_error { "error" } else { "ok" };
            let (summary, body) = inline_or_body(format!("{status} ({call_id})"), output);
            ("tool_result", summary, body)
        }
        AgentEvent::FileChanged { path, change, .. } => {
            let change = match change {
                FileChange::Created => "created",
                FileChange::Modified => "modified",
            };
            ("file_changed", format!("{change} {path}"), String::new())
        }
        AgentEvent::Usage { message_id, usage } => (
            "usage",
            format!(
                "{} (message {}), cache {}",
                format::tokens(usage),
                message_id.as_deref().unwrap_or("-"),
                format::cache(usage)
            ),
            String::new(),
        ),
        AgentEvent::PermissionDenied { tool, summary, .. } => {
            let (summary, body) = inline_or_body(format!("{tool}:"), summary);
            ("permission_denied", summary, body)
        }
        AgentEvent::Error { message, .. } => {
            let (summary, body) = inline_or_body(String::new(), message);
            ("error", summary, body)
        }
        AgentEvent::ConfigLoaded { config } => (
            "config_loaded",
            format::loaded_counts(config),
            String::new(),
        ),
        AgentEvent::Subagent {
            call_id,
            agent,
            description,
            status,
            message,
        } => {
            let status = match status {
                SubagentStatus::Started => "started",
                SubagentStatus::Finished => "finished",
                SubagentStatus::Failed => "failed",
            };
            let mut summary = format!(
                "{} {status} ({call_id})",
                terminal_safe(
                    agent
                        .as_deref()
                        .or_else(|| subagents.0.get(call_id).map(String::as_str))
                        .unwrap_or("-")
                )
            );
            if let Some(description) = description {
                summary.push_str(&format!(
                    " {}",
                    terminal_safe(&format::one_line(description, 100))
                ));
            }
            match message {
                Some(message) => {
                    let (summary, body) =
                        inline_or_body(format!("{summary}:"), &terminal_safe(message));
                    ("subagent", summary, body)
                }
                None => ("subagent", summary, String::new()),
            }
        }
        AgentEvent::Completed(result) => completed(result),
    }
}

fn completed(result: &RunResult) -> (&'static str, String, String) {
    let status = if result.is_error { "error" } else { "ok" };
    let mut summary = format!(
        "{status}, {}, cost {}",
        format::tokens(&result.usage),
        format::worker_cost(result.cost_usd, true)
    );
    if let Some(turns) = result.num_turns {
        summary.push_str(&format!(", {turns} turns"));
    }
    if let Some(ms) = result.duration_ms {
        summary.push_str(&format!(", {}", format::duration(ms)));
    }
    if !result.permission_denials.is_empty() {
        summary.push_str(&format!(", {} denial(s)", result.permission_denials.len()));
    }
    (
        "completed",
        summary,
        result.text.clone().unwrap_or_default(),
    )
}

fn runner(record: &RunnerRecord) -> (&'static str, String, String) {
    match record {
        RunnerRecord::StateChanged {
            state,
            reason,
            message,
        } => {
            let mut summary = state.to_string();
            if let Some(reason) = reason {
                summary.push_str(&format!(" ({reason})"));
            }
            match message {
                Some(message) => {
                    let (summary, body) = inline_or_body(format!("{summary}:"), message);
                    ("state_changed", summary, body)
                }
                None => ("state_changed", summary, String::new()),
            }
        }
        RunnerRecord::Spawned { pid, program, args } => (
            "spawned",
            format!("pid {pid}: {program} {}", args.join(" ")),
            String::new(),
        ),
        RunnerRecord::Stderr { text } => {
            let (summary, body) = inline_or_body(String::new(), text);
            ("stderr", summary, body)
        }
        RunnerRecord::ParseError { message } => {
            let (summary, body) = inline_or_body(String::new(), message);
            ("parse_error", summary, body)
        }
        RunnerRecord::CancelRequested => ("cancel_requested", String::new(), String::new()),
        RunnerRecord::Exited { code, signal } => (
            "exited",
            match (code, signal) {
                (Some(code), _) => format!("code {code}"),
                (None, Some(signal)) => format!("signal {signal}"),
                (None, None) => "unknown status".to_owned(),
            },
            String::new(),
        ),
        RunnerRecord::ChangedFiles { files, .. } => (
            "changed_files",
            format!("{} file(s)", files.len()),
            files
                .iter()
                .map(|file| format!("{} {}", file.status, file.path))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        RunnerRecord::ChangedFilesError { message, .. } => {
            let (summary, body) = inline_or_body(String::new(), message);
            ("changed_files_error", summary, body)
        }
        RunnerRecord::OrphanTerminated { pid } => {
            ("orphan_terminated", format!("pid {pid}"), String::new())
        }
        RunnerRecord::OrphanUnverified { pid } => (
            "orphan_unverified",
            format!("pid {pid} could not be tied to the worker and was left alone"),
            String::new(),
        ),
        RunnerRecord::InternalError { message } => {
            let (summary, body) = inline_or_body(String::new(), message);
            ("internal_error", summary, body)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_with_new(entry: &LogEntryView) -> String {
        render_with(entry, &mut Subagents::default())
    }

    fn entry(body: EntryBody) -> LogEntryView {
        let id = "6f1d2c3b-0000-4000-8000-000000000001";
        LogEntryView {
            id: 1,
            orchestration_id: id.parse().expect("a UUID"),
            worker_id: id.parse().expect("a UUID"),
            seq: 7,
            ts: 1_794_087_005_123,
            raw_line_seq: None,
            body,
            truncated: false,
        }
    }

    #[test]
    fn a_subagents_events_carry_its_name_and_a_finish_without_one_is_named_by_its_call() {
        let mut names = Subagents::default();
        let started = AgentEvent::Subagent {
            call_id: "t1".into(),
            agent: Some("rev\u{1b}iewer".into()),
            description: Some("Check it".into()),
            status: SubagentStatus::Started,
            message: None,
        };
        let finished = AgentEvent::Subagent {
            call_id: "t1".into(),
            agent: None,
            description: None,
            status: SubagentStatus::Finished,
            message: None,
        };
        let inside = AgentEvent::Command {
            call_id: "c1".into(),
            command: "ls".into(),
            parent_call_id: Some("t1".into()),
        };
        let unknown = AgentEvent::Message {
            text: "hi".into(),
            parent_call_id: Some("t9".into()),
        };
        let mut lines = Vec::new();
        for event in [started, inside, finished, unknown] {
            lines.push(render_with(&entry(EntryBody::Agent { event }), &mut names));
        }

        assert_eq!(
            lines[0],
            "    7  21:30:05.123  agent/subagent  rev\\u{1b}iewer started (t1) Check it"
        );
        assert_eq!(
            lines[1],
            "    7  21:30:05.123  agent/command  [subagent rev\\u{1b}iewer] (c1) $ ls"
        );
        assert_eq!(
            lines[2],
            "    7  21:30:05.123  agent/subagent  rev\\u{1b}iewer finished (t1)"
        );
        assert_eq!(
            lines[3],
            "    7  21:30:05.123  agent/message  [subagent t9] hi"
        );
    }

    #[test]
    fn a_config_report_and_a_refusal_read_in_words() {
        let loaded = render_with_new(&entry(EntryBody::Agent {
            event: AgentEvent::ConfigLoaded {
                config: Default::default(),
            },
        }));
        let refused = render_with_new(&entry(EntryBody::Orchestrator {
            record: OrchestratorRecord::SubagentRefused {
                tool_use_id: "t1".into(),
                agent: "x\u{1b}y".into(),
                reason: briareu_core::api::SubagentRefusal::UnknownDefinition,
            },
        }));

        assert_eq!(
            loaded,
            "    7  21:30:05.123  agent/config_loaded  0 skills, 0 agents, 0 plugins, 0 MCP servers"
        );
        assert_eq!(
            refused,
            "    7  21:30:05.123  orchestrator/subagent_refused  refused subagent x\\u{1b}y: its definition could not be read"
        );
    }

    #[test]
    fn a_short_message_stays_on_the_header_line() {
        let text = render_with_new(&entry(EntryBody::Agent {
            event: AgentEvent::Message {
                text: "hello".into(),
                parent_call_id: None,
            },
        }));

        assert_eq!(text, "    7  21:30:05.123  agent/message  hello");
    }

    #[test]
    fn the_repository_records_use_the_copy_with_escaped_ref_names() {
        use briareu_core::api::{HeadChange, RefChange, RefChangeKind};

        let changed = render_with_new(&entry(EntryBody::Orchestrator {
            record: OrchestratorRecord::RepositoryChanged {
                refs: vec![
                    RefChange {
                        name: "refs/heads/main".into(),
                        change: RefChangeKind::Moved,
                        from: Some("4f2a91c0000000000000000000000000000000aa".into()),
                        to: Some("9e01b7a0000000000000000000000000000000bb".into()),
                    },
                    RefChange {
                        name: "refs/heads/evil\u{1b}[2J".into(),
                        change: RefChangeKind::Created,
                        from: None,
                        to: Some("9e01b7a".into()),
                    },
                ],
                head: Some(HeadChange {
                    from: "refs/heads/main".into(),
                    to: "refs/heads/other".into(),
                }),
            },
        }));
        let unchecked = render_with_new(&entry(EntryBody::Orchestrator {
            record: OrchestratorRecord::RepositoryUnchecked {
                reason: "git timed out".into(),
            },
        }));

        assert_eq!(
            changed,
            "    7  21:30:05.123  orchestrator/repository_changed  Repository changed while the \
             worker ran: main moved 4f2a91c -> 9e01b7a; new branch evil\\u{1b}[2J; HEAD now \
             points at other (was main)"
        );
        assert_eq!(
            unchecked,
            "    7  21:30:05.123  orchestrator/repository_unchecked  Repository not checked after \
             the worker: git timed out"
        );
    }

    #[test]
    fn a_long_multi_line_output_is_printed_in_full_and_indented() {
        let output = (0..300)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let text = render_with_new(&entry(EntryBody::Agent {
            event: AgentEvent::ToolResult {
                call_id: "c1".into(),
                is_error: false,
                output,
                parent_call_id: None,
            },
        }));

        assert!(text.starts_with("    7  21:30:05.123  agent/tool_result  ok (c1)\n"));
        assert_eq!(text.lines().count(), 301);
        assert!(text.ends_with("        line 299"));
    }
}
