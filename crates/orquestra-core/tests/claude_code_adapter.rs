//! Claude Code adapter against real `stream-json` output recorded from Claude Code 2.1.319.
//! Fixtures live in `tests/fixtures/claude_code/`; see `docs/concepts/agent-cli-contracts.md`
//! for how to record new ones.

use std::fs;
use std::path::PathBuf;

use orquestra_core::adapter::AgentAdapter;
use orquestra_core::adapter::claude_code::{ClaudeCodeAdapter, WORKER_TOOLS};
use orquestra_core::event::{AgentEvent, ErrorCategory, FileChange, RunResult, TokenUsage};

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
    let mut names: Vec<String> = fs::read_dir(fixture_path(""))
        .expect("fixture directory exists")
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".jsonl"))
        .collect();
    names.sort();
    assert!(names.len() >= 8, "fixtures missing: {names:?}");

    for name in &names {
        let events = replay(name);
        assert!(
            matches!(events.first(), Some(AgentEvent::SessionStarted { .. })),
            "{name} should start with SessionStarted"
        );
        completed(&events);
    }
}

#[test]
fn commands_outside_the_allowlist_are_denied_and_the_run_goes_on() {
    let events = replay("permission_denied.jsonl");

    let results: Vec<(&str, bool)> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ToolResult {
                is_error, output, ..
            } => Some((output.as_str(), *is_error)),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 2, "{results:?}");
    assert_eq!(results[0], ("7", false), "the allowlisted node command ran");
    assert!(results[1].1, "python3 is outside the allowlist");
    assert!(
        results[1]
            .0
            .starts_with("Permission for this tool use was denied")
    );
    assert!(!completed(&events).is_error);
}

fn live_denials(events: &[AgentEvent]) -> Vec<(&str, &str)> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::PermissionDenied { tool, summary, .. } => {
                Some((tool.as_str(), summary.as_str()))
            }
            _ => None,
        })
        .collect()
}

fn final_denials(events: &[AgentEvent]) -> Vec<(&str, &str)> {
    completed(events)
        .permission_denials
        .iter()
        .map(|denial| (denial.tool.as_str(), denial.summary.as_str()))
        .collect()
}

#[test]
fn a_denial_is_reported_live_right_after_its_result_and_in_the_final_list() {
    let events = replay("permission_denied.jsonl");

    let denied = [("Bash", r#"python3 -c "print(42)""#)];
    assert_eq!(live_denials(&events), denied);
    assert_eq!(final_denials(&events), denied);

    let position = events
        .iter()
        .position(|event| matches!(event, AgentEvent::PermissionDenied { .. }))
        .unwrap();
    assert!(
        matches!(
            &events[position - 1],
            AgentEvent::ToolResult { is_error: true, .. }
        ),
        "the denial follows the refused call's result"
    );
    let denial = &completed(&events).permission_denials[0];
    assert_eq!(denial.input["command"], r#"python3 -c "print(42)""#);
    assert!(denial.call_id.is_some());
}

#[test]
fn two_allowlist_rules_let_both_commands_run_and_deny_the_rest() {
    let events = replay("allowlist_two_rules.jsonl");

    let denied = [("Bash", r#"perl -e "print 1""#)];
    assert_eq!(live_denials(&events), denied);
    assert_eq!(final_denials(&events), denied);

    let commands: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Command { command, .. } => Some(command.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        commands,
        [
            r#"node -e "console.log(7)""#,
            "npm test",
            r#"perl -e "print 1""#
        ]
    );
}

#[test]
fn fixtures_without_denials_report_none() {
    for name in [
        "bash_tool.jsonl",
        "write_edit.jsonl",
        "model_error.jsonl",
        "with_user_hooks.jsonl",
    ] {
        let events = replay(name);
        assert!(live_denials(&events).is_empty(), "{name}");
        assert!(final_denials(&events).is_empty(), "{name}");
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
    assert!(matches!(
        kinds[0],
        AgentEvent::Error { message, category }
            if message.contains("not-a-real-model") && *category == ErrorCategory::ModelUnavailable
    ));
    assert!(matches!(kinds[1], AgentEvent::Completed(_)));
}

#[test]
fn hook_and_status_lines_from_user_settings_are_ignored() {
    let events = replay("with_user_hooks.jsonl");

    let main_events = without_usage(&events);
    assert_eq!(main_events.len(), 3, "{main_events:#?}");
    assert!(matches!(main_events[1], AgentEvent::Message { text } if text == "ok"));
}

#[test]
fn a_cli_that_is_not_logged_in_starts_a_session_then_reports_an_authentication_error() {
    // Recorded with an empty CLAUDE_CONFIG_DIR: the CLI prints its init line, then a synthetic
    // error message with the code `authentication_failed`, then a failed result (exit code 1).
    let events = replay("not_logged_in.jsonl");

    assert!(matches!(events[0], AgentEvent::SessionStarted { .. }));
    assert!(matches!(
        &events[1],
        AgentEvent::Error { message, category }
            if message.starts_with("Not logged in") && *category == ErrorCategory::Authentication
    ));
    let result = completed(&events);
    assert!(result.is_error);
    assert_eq!(result.cost_usd, Some(0.0));
}

fn completions(events: &[AgentEvent]) -> Vec<&RunResult> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Completed(result) => Some(result),
            _ => None,
        })
        .collect()
}

#[test]
fn a_multi_turn_leader_session_has_two_inits_two_results_and_mcp_tool_calls() {
    let events = replay("leader_multi_turn.jsonl");

    let inits: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::SessionStarted {
                session_id, tools, ..
            } => {
                assert!(
                    tools
                        .iter()
                        .all(|tool| !matches!(tool.as_str(), "Edit" | "Write" | "Bash"))
                );
                assert!(tools.contains(&"mcp__orquestra__propose_plan".to_owned()));
                Some(session_id.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(inits.len(), 2);
    assert_eq!(inits[0], inits[1], "one session across turns");

    let mcp_tools: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ToolCall { tool, .. } if tool.starts_with("mcp__") => Some(tool.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        mcp_tools,
        ["mcp__orquestra__get_status", "mcp__orquestra__propose_plan"]
    );
    assert_eq!(completions(&events).len(), 2);
}

#[test]
fn model_usage_gives_cumulative_session_totals_across_turns() {
    let events = replay("leader_multi_turn.jsonl");

    let results = completions(&events);
    assert_eq!(
        results[0].session_usage,
        Some(TokenUsage {
            input: 8,
            output: 801,
            cache_read: 25381,
            cache_write: 4351,
        })
    );
    let second = results[1]
        .session_usage
        .expect("second turn reports totals");
    assert_eq!(second.output, 851);
    assert!(
        results[1].usage.output < second.output,
        "result.usage covers the turn only"
    );
    assert_eq!(results[1].cost_usd, Some(0.001661));
}

#[test]
fn a_resumed_leader_continues_the_session_totals() {
    let events = replay("leader_resumed_stream.jsonl");

    let result = completed(&events);
    assert_eq!(
        result.session_usage,
        Some(TokenUsage {
            input: 14,
            output: 1098,
            cache_read: 49684,
            cache_write: 4759,
        })
    );
    assert_eq!(result.cost_usd, Some(0.00199904));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ToolCall { tool, .. } if tool == "mcp__orquestra__get_status"
    )));
}

#[test]
fn tool_progress_lines_produce_no_events_and_no_parse_errors() {
    let content = fs::read_to_string(fixture_path("worker_ask_progress.jsonl")).unwrap();
    let progress: Vec<&str> = content
        .lines()
        .filter(|line| line.contains(r#""type":"tool_progress""#))
        .collect();
    assert_eq!(progress.len(), 2);

    let mut parser = ClaudeCodeAdapter::new().parser();
    for line in progress {
        assert_eq!(parser.parse_line(line).expect("parses"), []);
    }

    let events = replay("worker_ask_progress.jsonl");
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ToolCall { tool, .. } if tool == "mcp__orquestra__ask_leader"
    )));
    assert!(!completed(&events).is_error);
}
