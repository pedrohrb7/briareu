//! Claude Code adapter against real `stream-json` output recorded from Claude Code 2.1.319.
//! Fixtures live in `tests/fixtures/claude_code/`; see `docs/concepts/agent-cli-contracts.md`
//! for how to record new ones.

use std::fs;
use std::path::PathBuf;

use orquestra_core::adapter::AgentAdapter;
use orquestra_core::adapter::claude_code::{ClaudeCodeAdapter, WORKER_TOOLS};
use orquestra_core::event::{AgentEvent, FileChange, RunResult, TokenUsage};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/claude_code")
        .join(name)
}

fn replay(name: &str) -> Vec<AgentEvent> {
    let content = fs::read_to_string(fixture_path(name)).expect("fixture exists");
    let mut parser = ClaudeCodeAdapter::new().parser();
    content
        .lines()
        .enumerate()
        .flat_map(|(index, line)| {
            parser
                .parse_line(line)
                .unwrap_or_else(|error| panic!("{name}:{} failed to parse: {error}", index + 1))
        })
        .collect()
}

fn without_usage(events: &[AgentEvent]) -> Vec<&AgentEvent> {
    events
        .iter()
        .filter(|event| !matches!(event, AgentEvent::Usage { .. }))
        .collect()
}

fn completed(events: &[AgentEvent]) -> &RunResult {
    match events.last() {
        Some(AgentEvent::Completed(result)) => result,
        other => panic!("expected the run to end with Completed, got {other:?}"),
    }
}

#[test]
fn every_fixture_line_parses() {
    for name in [
        "bash_tool.jsonl",
        "write_edit.jsonl",
        "model_error.jsonl",
        "with_user_hooks.jsonl",
    ] {
        let events = replay(name);
        assert!(
            matches!(events.first(), Some(AgentEvent::SessionStarted { .. })),
            "{name} should start with SessionStarted"
        );
        completed(&events);
    }
}

#[test]
fn shell_commands_become_command_events_with_their_output() {
    let events = replay("bash_tool.jsonl");

    let call_id = "toolu_013nJdy8EyRNhwnkxyAdq1Jx".to_string();
    let main_events = without_usage(&events);
    assert_eq!(main_events.len(), 5, "{main_events:#?}");
    assert!(matches!(
        main_events[0],
        AgentEvent::SessionStarted { session_id, model, cli_version, .. }
            if session_id == "501b5f34-0c4c-4503-92ce-76afe04742c8"
                && model.as_deref() == Some("claude-haiku-5-5")
                && cli_version.as_deref() == Some("2.1.319")
    ));
    assert_eq!(
        main_events[1],
        &AgentEvent::Command {
            call_id: call_id.clone(),
            command: "printf 'hello orquestra\\n' > hello.txt && cat hello.txt".into(),
        }
    );
    assert_eq!(
        main_events[2],
        &AgentEvent::ToolResult {
            call_id,
            is_error: false,
            output: "hello orquestra".into(),
        }
    );
    assert!(
        matches!(main_events[3], AgentEvent::Message { text } if text.starts_with("I created"))
    );
}

#[test]
fn files_written_through_the_shell_are_not_reported() {
    // The agent created hello.txt with a shell redirect. The stream has no structured trace of
    // it, which is why the worktree's git status is the source of truth for changed files.
    let events = replay("bash_tool.jsonl");

    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::FileChanged { .. }))
    );
}

#[test]
fn write_and_edit_tools_report_file_changes_relative_to_the_worktree() {
    let events = replay("write_edit.jsonl");

    let changes: Vec<(&str, FileChange)> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::FileChanged { path, change } => Some((path.as_str(), *change)),
            _ => None,
        })
        .collect();
    assert_eq!(
        changes,
        [
            ("notes.md", FileChange::Created),
            ("notes.md", FileChange::Modified)
        ]
    );

    let tools: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ToolCall { tool, .. } => Some(tool.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(tools, ["Write", "Edit"]);
}

#[test]
fn session_reports_the_restricted_worker_tool_set() {
    let events = replay("write_edit.jsonl");

    let Some(AgentEvent::SessionStarted { tools, .. }) = events.first() else {
        panic!("expected SessionStarted first");
    };
    let mut expected: Vec<&str> = WORKER_TOOLS.to_vec();
    expected.sort_unstable();
    assert_eq!(tools, &expected);
}

#[test]
fn successful_run_reports_provider_totals() {
    let events = replay("bash_tool.jsonl");

    let result = completed(&events);
    assert!(!result.is_error);
    assert_eq!(
        result.session_id.as_deref(),
        Some("501b5f34-0c4c-4503-92ce-76afe04742c8")
    );
    assert_eq!(result.cost_usd, Some(0.0018191000000000001));
    assert_eq!(result.num_turns, Some(2));
    assert_eq!(result.duration_ms, Some(4790));
    assert_eq!(
        result.usage,
        TokenUsage {
            input: 4,
            output: 218,
            cache_read: 29590,
            cache_write: 7069,
        }
    );
}

#[test]
fn live_usage_is_keyed_by_message_id() {
    let events = replay("write_edit.jsonl");

    let ids: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Usage { message_id, .. } => message_id.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(
        ids,
        [
            "msg_011Cgp8Hy2zA4CC3TZi26GQc",
            "msg_011Cgp8J78AeaafxuBX2cef7",
            "msg_011Cgp8JEaP4kt9PFSXu4LKu"
        ]
    );
}

#[test]
fn failed_run_is_an_error_even_when_the_subtype_says_success() {
    let events = replay("model_error.jsonl");

    let result = completed(&events);
    assert!(result.is_error);
    assert!(
        result
            .text
            .as_deref()
            .is_some_and(|text| text.contains("issue with the selected model"))
    );
    assert_eq!(result.cost_usd, Some(0.0));
}

#[test]
fn api_errors_written_by_the_cli_are_errors_not_agent_messages() {
    let events = replay("model_error.jsonl");

    let kinds: Vec<&AgentEvent> = events
        .iter()
        .filter(|event| !matches!(event, AgentEvent::SessionStarted { .. }))
        .collect();
    assert_eq!(kinds.len(), 2, "{kinds:#?}");
    assert!(
        matches!(kinds[0], AgentEvent::Error { message } if message.contains("not-a-real-model"))
    );
    assert!(matches!(kinds[1], AgentEvent::Completed(_)));
}

#[test]
fn hook_and_status_lines_from_user_settings_are_ignored() {
    let events = replay("with_user_hooks.jsonl");

    let main_events = without_usage(&events);
    assert_eq!(main_events.len(), 3, "{main_events:#?}");
    assert!(matches!(main_events[1], AgentEvent::Message { text } if text == "ok"));
}
