//! One log entry as text, in full: the CLI never prints a cut value.

use orquestra_core::api::{EntryBody, LogEntryView, RunnerRecord};
use orquestra_core::event::{AgentEvent, FileChange, RunResult};

use crate::format;

/// Continuation lines are indented under the header.
const INDENT: &str = "        ";

/// `seq  time  source/kind  summary`, then the long text (if any) indented below.
pub fn render(entry: &LogEntryView) -> String {
    let (kind, summary, body) = describe(&entry.body);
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
fn describe(body: &EntryBody) -> (String, String, String) {
    match body {
        EntryBody::Agent { event } => {
            let (kind, summary, text) = agent(event);
            (format!("agent/{kind}"), summary, text)
        }
        EntryBody::Runner { record } => {
            let (kind, summary, text) = runner(record);
            (format!("runner/{kind}"), summary, text)
        }
        // Rendered as plain JSON until the CLI shows leader orchestrations (phase 2a, step 12).
        EntryBody::Orchestrator { record } => {
            let value = serde_json::to_value(record).unwrap_or_default();
            let kind = value
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("record")
                .to_owned();
            let text = serde_json::to_string_pretty(&value).unwrap_or_default();
            (format!("orchestrator/{kind}"), String::new(), text)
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

fn agent(event: &AgentEvent) -> (&'static str, String, String) {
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
        AgentEvent::Message { text } => {
            let (summary, body) = inline_or_body(String::new(), text);
            ("message", summary, body)
        }
        AgentEvent::ToolCall {
            call_id,
            tool,
            input,
        } => (
            "tool_call",
            format!("{tool} ({call_id})"),
            serde_json::to_string_pretty(input).unwrap_or_else(|_| input.to_string()),
        ),
        AgentEvent::Command { call_id, command } => {
            let (summary, body) = inline_or_body(format!("({call_id}) $"), command);
            ("command", summary, body)
        }
        AgentEvent::ToolResult {
            call_id,
            is_error,
            output,
        } => {
            let status = if *is_error { "error" } else { "ok" };
            let (summary, body) = inline_or_body(format!("{status} ({call_id})"), output);
            ("tool_result", summary, body)
        }
        AgentEvent::FileChanged { path, change } => {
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
        RunnerRecord::ChangedFiles { files } => (
            "changed_files",
            format!("{} file(s)", files.len()),
            files
                .iter()
                .map(|file| format!("{} {}", file.status, file.path))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        RunnerRecord::ChangedFilesError { message } => {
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
    fn a_short_message_stays_on_the_header_line() {
        let text = render(&entry(EntryBody::Agent {
            event: AgentEvent::Message {
                text: "hello".into(),
            },
        }));

        assert_eq!(text, "    7  21:30:05.123  agent/message  hello");
    }

    #[test]
    fn a_long_multi_line_output_is_printed_in_full_and_indented() {
        let output = (0..300)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let text = render(&entry(EntryBody::Agent {
            event: AgentEvent::ToolResult {
                call_id: "c1".into(),
                is_error: false,
                output,
            },
        }));

        assert!(text.starts_with("    7  21:30:05.123  agent/tool_result  ok (c1)\n"));
        assert_eq!(text.lines().count(), 301);
        assert!(text.ends_with("        line 299"));
    }
}
