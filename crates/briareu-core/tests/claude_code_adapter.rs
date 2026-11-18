//! Claude Code adapter against real `stream-json` output recorded from Claude Code 2.1.319.
//! Fixtures live in `tests/fixtures/claude_code/`; see `docs/concepts/agent-cli-contracts.md`
//! for how to record new ones.

use std::fs;
use std::path::PathBuf;

use briareu_core::adapter::AgentAdapter;
use briareu_core::adapter::AgentRole;
use briareu_core::adapter::claude_code::{
    BASE_TOOLS, BUILTIN_AGENTS, COMMAND_AND_EDIT_TOOLS, ClaudeCodeAdapter, MINE_TOOLS,
    NEEDS_A_PERSON_TOOLS, ORCHESTRATION_TOOLS, WORKER_TOOLS, mine_tools,
};
use briareu_core::event::{
    AgentEvent, ErrorCategory, FileChange, LoadedConfig, McpOrigin, McpState, RunResult,
    SubagentStatus, TokenUsage,
};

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

/// The events of a run without the live usage estimates and the `init` line's config report.
fn without_usage(events: &[AgentEvent]) -> Vec<&AgentEvent> {
    events
        .iter()
        .filter(|event| {
            !matches!(
                event,
                AgentEvent::Usage { .. } | AgentEvent::ConfigLoaded { .. }
            )
        })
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
            parent_call_id: None,
        }
    );
    assert_eq!(
        main_events[2],
        &AgentEvent::ToolResult {
            call_id,
            is_error: false,
            output: "hello orquestra".into(),
            parent_call_id: None,
        }
    );
    assert!(
        matches!(main_events[3], AgentEvent::Message { text, .. } if text.starts_with("I created"))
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
            AgentEvent::FileChanged { path, change, .. } => Some((path.as_str(), *change)),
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
        .filter(|event| {
            !matches!(
                event,
                AgentEvent::SessionStarted { .. } | AgentEvent::ConfigLoaded { .. }
            )
        })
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
    assert!(matches!(main_events[1], AgentEvent::Message { text, .. } if text == "ok"));
}

#[test]
fn a_cli_that_is_not_logged_in_starts_a_session_then_reports_an_authentication_error() {
    // Recorded with an empty CLAUDE_CONFIG_DIR: the CLI prints its init line, then a synthetic
    // error message with the code `authentication_failed`, then a failed result (exit code 1).
    let events = replay("not_logged_in.jsonl");

    assert!(matches!(events[0], AgentEvent::SessionStarted { .. }));
    assert!(matches!(events[1], AgentEvent::ConfigLoaded { .. }));
    assert!(matches!(
        &events[2],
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
                assert!(tools.contains(&"mcp__briareu__propose_plan".to_owned()));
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
        ["mcp__briareu__get_status", "mcp__briareu__propose_plan"]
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
            input: 10,
            output: 670,
            cache_read: 29410,
            cache_write: 8042,
        })
    );
    let second = results[1]
        .session_usage
        .expect("second turn reports totals");
    assert_eq!(second.output, 719);
    assert!(
        results[1].usage.output < second.output,
        "result.usage covers the turn only"
    );
    assert_eq!(results[1].cost_usd, Some(0.00237042));
}

#[test]
fn a_resumed_leader_continues_the_session_totals() {
    let events = replay("leader_resumed_stream.jsonl");

    let result = completed(&events);
    assert_eq!(
        result.session_usage,
        Some(TokenUsage {
            input: 16,
            output: 951,
            cache_read: 53964,
            cache_write: 8474,
        })
    );
    assert_eq!(result.cost_usd, Some(0.0027115399999999997));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ToolCall { tool, .. } if tool == "mcp__briareu__get_status"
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
        AgentEvent::ToolCall { tool, .. } if tool == "mcp__briareu__ask_leader"
    )));
    assert!(!completed(&events).is_error);
}

// Recordings of the Mine configuration, Claude Code 2.1.326 (see the "Agent configuration: Mine"
// section of `docs/concepts/agent-cli-contracts.md`).

const MINE_FIXTURES: [&str; 21] = [
    "mine_worker_init.jsonl",
    "mine_leader_subagent.jsonl",
    "mine_worker_subagent_foreground.jsonl",
    "mine_subagent_background.jsonl",
    "mine_subagent_forward_text.jsonl",
    "mine_subagent_no_overlap.jsonl",
    "mine_subagent_worktree.jsonl",
    "mine_monitor.jsonl",
    "mine_hook_rewrite.jsonl",
    "mine_mcp_clash.jsonl",
    "mine_config_refreshed.jsonl",
    "mine_ask_user_question_absent.jsonl",
    "mine_agent_hook_deny.jsonl",
    "mine_agent_hook_isolation.jsonl",
    "mine_agent_hook_nested_deny.jsonl",
    "mine_agent_hook_leader.jsonl",
    "mine_plugin_agent.jsonl",
    "mine_bg_env_user_wins.jsonl",
    "mine_bg_env_settings_wins.jsonl",
    "mine_sandbox_domains_bypass.jsonl",
    "mine_worker_subagent_foreground.jsonl",
];

fn configs(events: &[AgentEvent]) -> Vec<&LoadedConfig> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ConfigLoaded { config } => Some(config),
            _ => None,
        })
        .collect()
}

fn subagents(events: &[AgentEvent]) -> Vec<(&str, SubagentStatus)> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Subagent {
                call_id, status, ..
            } => Some((call_id.as_str(), *status)),
            _ => None,
        })
        .collect()
}

#[test]
fn every_mine_recording_parses_and_each_init_is_followed_by_its_config_report() {
    // Every `mine_*` fixture on disk is covered, listed or not.
    let on_disk: Vec<String> = fs::read_dir(fixture_path(""))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("mine_") && name.ends_with(".jsonl"))
        .collect();
    for name in MINE_FIXTURES {
        assert!(on_disk.iter().any(|disk| disk == name), "{name} missing");
    }

    for name in &on_disk {
        let events = replay(name);

        let inits = events
            .iter()
            .filter(|event| matches!(event, AgentEvent::SessionStarted { .. }))
            .count();
        assert!(inits >= 1, "{name}");
        assert_eq!(configs(&events).len(), inits, "{name}");
        for (index, event) in events.iter().enumerate() {
            if matches!(event, AgentEvent::SessionStarted { .. }) {
                assert!(
                    matches!(events[index + 1], AgentEvent::ConfigLoaded { .. }),
                    "{name}: ConfigLoaded right after SessionStarted"
                );
            }
        }
        assert!(!completions(&events).is_empty(), "{name}");
    }
}

/// Claude Code 2.1.327: 200 MCP tools of one user server pushed the tool descriptions past the
/// auto tool-search threshold (the run cost a seventh of the control with deferral off), and the
/// `init` line still listed every MCP tool, Briareu's included. The hidden-tools check
/// (`briareu_tools_hidden`) reads `init.tools`, so deferral cannot make it fire.
#[test]
fn a_session_with_many_mcp_tools_still_lists_briareus_in_init() {
    let events = replay("mine_tool_search_deferred_init.jsonl");

    let Some(AgentEvent::SessionStarted { tools, .. }) = events.first() else {
        panic!("expected SessionStarted first");
    };
    assert!(tools.contains(&"mcp__briareu__get_status".to_owned()));
    assert!(tools.contains(&"mcp__briareu__propose_plan".to_owned()));
    assert!(tools.contains(&"ToolSearch".to_owned()));
    assert_eq!(
        tools
            .iter()
            .filter(|tool| tool.starts_with("mcp__bulk__"))
            .count(),
        200
    );
}

#[test]
fn the_mine_worker_init_reports_each_server_with_its_origin_and_state() {
    let events = replay("mine_worker_init.jsonl");

    let Some(AgentEvent::SessionStarted { tools, .. }) = events.first() else {
        panic!("expected SessionStarted first");
    };
    // `init` lists the subagent tool as `Task`; user MCP tools are in, `AskUserQuestion` is not.
    assert!(tools.contains(&"Task".to_owned()));
    assert!(tools.contains(&"Monitor".to_owned()));
    assert!(tools.contains(&"mcp__user-srv__get_status".to_owned()));
    assert!(!tools.contains(&"AskUserQuestion".to_owned()));

    let config = configs(&events)[0];
    let server = |name: &str| {
        config
            .mcp_servers
            .iter()
            .find(|server| server.name == name)
            .unwrap_or_else(|| panic!("server {name}"))
    };
    for (name, origin) in [
        ("briareu", McpOrigin::Launch),
        ("user-srv", McpOrigin::User),
        ("project-srv", McpOrigin::Project),
        ("local-srv", McpOrigin::Local),
    ] {
        assert_eq!(server(name).origin, origin, "{name}");
        assert_eq!(server(name).state, McpState::Connected, "{name}");
    }
    let plugin_servers: Vec<_> = config
        .mcp_servers
        .iter()
        .filter(|server| server.origin == McpOrigin::Plugin)
        .collect();
    assert!(!plugin_servers.is_empty());
    assert!(
        plugin_servers
            .iter()
            .all(|server| server.name.starts_with("plugin:"))
    );
    assert!(
        plugin_servers
            .iter()
            .any(|server| server.state == McpState::NeedsAuth)
    );
    assert_eq!(config.mcp_servers.len(), 19);
}

#[test]
fn the_mine_worker_init_reports_skills_agents_and_plugins() {
    let events = replay("mine_worker_init.jsonl");

    let config = configs(&events)[0];
    assert!(config.skills.contains(&"user-skill".to_owned()));
    assert!(config.skills.contains(&"plug-u:plug-u-skill".to_owned()));
    assert!(config.agents.contains(&"user-agent".to_owned()));
    let plugin = |name: &str| {
        config
            .plugins
            .iter()
            .find(|plugin| plugin.name == name)
            .unwrap_or_else(|| panic!("plugin {name}"))
    };
    // A marketplace plugin and an account-synced one are not built in and keep their path.
    for name in ["plug-u", "acct-plugin-a"] {
        assert!(!plugin(name).builtin, "{name}");
        assert!(plugin(name).path.is_some(), "{name}");
    }
    let builtin: Vec<_> = config
        .plugins
        .iter()
        .filter(|plugin| plugin.builtin)
        .collect();
    assert_eq!(builtin.len(), 4);
    assert!(builtin.iter().all(|plugin| plugin.path.is_none()));
}

#[test]
fn a_user_server_named_briareu_does_not_duplicate_the_launch_server() {
    let events = replay("mine_mcp_clash.jsonl");

    let config = configs(&events)[0];
    let briareu: Vec<_> = config
        .mcp_servers
        .iter()
        .filter(|server| server.name == "briareu")
        .collect();
    assert_eq!(briareu.len(), 1, "one `briareu` server, no duplicate");
    assert_eq!(briareu[0].origin, McpOrigin::Launch);
}

#[test]
fn the_second_config_report_of_a_session_settles_the_connector_states() {
    let events = replay("mine_config_refreshed.jsonl");

    let reports = configs(&events);
    assert_eq!(reports.len(), 2);
    let connectors = |config: &LoadedConfig| {
        config
            .mcp_servers
            .iter()
            .filter(|server| server.origin == McpOrigin::Account)
            .map(|server| server.state)
            .collect::<Vec<_>>()
    };
    let (first, second) = (connectors(reports[0]), connectors(reports[1]));
    assert_eq!(first.len(), second.len());
    assert!(first.contains(&McpState::Pending));
    assert!(!second.contains(&McpState::Pending));
    assert!(second.contains(&McpState::Connected));
    assert!(second.contains(&McpState::NeedsAuth));
}

#[test]
fn a_plugin_agent_is_listed_under_its_plugin_and_the_plugin_keeps_its_path() {
    let events = replay("mine_plugin_agent.jsonl");

    let config = configs(&events)[0];
    assert!(
        config
            .agents
            .contains(&"probe-plug:renamed-agent".to_owned())
    );
    assert!(config.agents.contains(&"probe-plug:noname".to_owned()));
    let plugin = config
        .plugins
        .iter()
        .find(|plugin| plugin.name == "probe-plug")
        .expect("the plugin");
    assert!(!plugin.builtin);
    assert!(plugin.path.is_some());
    assert_eq!(
        subagents(&events)
            .iter()
            .map(|(_, status)| *status)
            .collect::<Vec<_>>(),
        [SubagentStatus::Started, SubagentStatus::Finished]
    );
}

#[test]
fn a_worker_subagent_tags_its_events_with_the_agent_call_and_the_cost_covers_it() {
    let events = replay("mine_worker_subagent_foreground.jsonl");

    let agent_call = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::ToolCall {
                call_id,
                tool,
                parent_call_id: None,
                ..
            } if tool == "Agent" => Some(call_id.as_str()),
            _ => None,
        })
        .expect("the Agent call, named Agent in the tool_use block");
    assert_eq!(
        subagents(&events),
        [
            (agent_call, SubagentStatus::Started),
            (agent_call, SubagentStatus::Finished)
        ]
    );
    let Some(AgentEvent::Subagent {
        agent, description, ..
    }) = events
        .iter()
        .find(|event| matches!(event, AgentEvent::Subagent { .. }))
    else {
        panic!("a Subagent event");
    };
    assert_eq!(agent.as_deref(), Some("user-agent"));
    assert_eq!(description.as_deref(), Some("Run ordered probe checks"));

    let children: Vec<&AgentEvent> = events
        .iter()
        .filter(|event| match event {
            AgentEvent::Command { parent_call_id, .. }
            | AgentEvent::ToolCall { parent_call_id, .. }
            | AgentEvent::ToolResult { parent_call_id, .. } => {
                parent_call_id.as_deref() == Some(agent_call)
            }
            _ => false,
        })
        .collect();
    let commands: Vec<&str> = children
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Command { command, .. } => Some(command.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(commands, ["echo SUB-HOOK-TEST", "printenv HOME"]);
    let writes = children
        .iter()
        .filter(|event| matches!(event, AgentEvent::ToolCall { tool, .. } if tool == "Write"))
        .count();
    assert_eq!(writes, 2);
    // The subagent's denied calls are attributed like the agent's own, and the final result
    // line's `total_cost_usd` is the cost of the whole run, subagent included.
    assert_eq!(live_denials(&events).len(), 2);
    assert_eq!(completed(&events).cost_usd, Some(0.00616313));
    // The Agent call and the hand-back result are the agent's own events.
    assert!(events.iter().any(|event| matches!(event,
        AgentEvent::ToolResult { call_id, parent_call_id: None, .. } if call_id == agent_call)));
}

#[test]
fn a_leader_subagent_is_tagged_and_the_leaders_own_calls_are_not() {
    let events = replay("mine_leader_subagent.jsonl");

    let subs = subagents(&events);
    assert_eq!(subs.len(), 2);
    let agent_call = subs[0].0;
    assert!(events.iter().any(|event| matches!(event,
        AgentEvent::ToolCall { tool, parent_call_id: Some(parent), .. }
            if tool == "Read" && parent == agent_call)));
    assert!(events.iter().any(|event| matches!(event,
        AgentEvent::ToolCall { tool, parent_call_id: None, .. }
            if tool == "mcp__briareu__get_status")));
}

#[test]
fn a_subagent_refused_for_having_no_tools_fails_with_the_reason_and_an_error_result() {
    let events = replay("mine_subagent_no_overlap.jsonl");

    let Some(AgentEvent::Subagent {
        call_id, message, ..
    }) = events.iter().find(|event| {
        matches!(
            event,
            AgentEvent::Subagent {
                status: SubagentStatus::Failed,
                ..
            }
        )
    })
    else {
        panic!("a failed subagent: {events:?}");
    };
    assert!(message.as_deref().is_some_and(|m| m.contains("zero tools")));
    assert!(events.iter().any(|event| matches!(event,
        AgentEvent::ToolResult { call_id: id, is_error: true, output, .. }
            if id == call_id && output.contains("zero tools"))));
}

#[test]
fn a_background_subagent_run_has_two_results_and_the_last_one_decides() {
    let events = replay("mine_subagent_background.jsonl");

    let results = completions(&events);
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|result| !result.is_error));
    assert_eq!(completed(&events).cost_usd, results[1].cost_usd);
    // The subagent's work arrives after the first result line, still tagged with its call.
    let first_result = events
        .iter()
        .position(|event| matches!(event, AgentEvent::Completed(_)))
        .unwrap();
    assert!(events[first_result..].iter().any(|event| matches!(
        event,
        AgentEvent::Command {
            parent_call_id: Some(_),
            ..
        }
    )));
    assert_eq!(
        subagents(&events)
            .iter()
            .map(|(_, status)| *status)
            .collect::<Vec<_>>(),
        [SubagentStatus::Started, SubagentStatus::Finished]
    );
}

#[test]
fn a_subagent_with_forwarded_text_yields_its_messages_tagged_with_the_call() {
    let events = replay("mine_subagent_forward_text.jsonl");

    let tagged: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Message {
                text,
                parent_call_id: Some(_),
            } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        tagged,
        ["I will run the echo command as requested.", "DONE"]
    );
}

#[test]
fn a_subagent_with_its_own_worktree_is_tagged_like_any_other() {
    let events = replay("mine_subagent_worktree.jsonl");

    assert_eq!(subagents(&events).len(), 2);
    let commands: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Command {
                command,
                parent_call_id: Some(_),
                ..
            } => Some(command.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(commands, ["pwd", "echo ISO-BASH > iso-bash.txt"]);
}

#[test]
fn a_monitor_call_is_a_command_and_its_two_results_make_the_second_one_decide() {
    let events = replay("mine_monitor.jsonl");

    assert!(events.iter().any(|event| matches!(event,
        AgentEvent::Command { command, parent_call_id: None, .. }
            if command == "echo MON-LINE-1; echo MON-LINE-2")));
    // A `local_bash` task is not a subagent.
    assert!(subagents(&events).is_empty());
    let results = completions(&events);
    assert_eq!(results.len(), 2);
    assert!(
        results[1].cost_usd > results[0].cost_usd,
        "the last cost is cumulative"
    );
    assert_eq!(completed(&events).cost_usd, results[1].cost_usd);
}

#[test]
fn a_command_rewritten_by_a_user_hook_is_reported_as_the_agent_asked_for_it() {
    let events = replay("mine_hook_rewrite.jsonl");

    assert!(events.iter().any(|event| matches!(event,
        AgentEvent::Command { command, .. } if command == "git log --oneline -1 .")));
}

#[test]
fn a_session_without_ask_user_question_lists_no_such_tool() {
    let events = replay("mine_ask_user_question_absent.jsonl");

    let Some(AgentEvent::SessionStarted { tools, .. }) = events.first() else {
        panic!("expected SessionStarted first");
    };
    assert!(!tools.iter().any(|tool| tool == "AskUserQuestion"));
}

#[test]
fn a_subagent_call_denied_by_the_hook_yields_the_denial_and_no_subagent_event() {
    for name in [
        "mine_agent_hook_deny.jsonl",
        "mine_agent_hook_isolation.jsonl",
        "mine_agent_hook_nested_deny.jsonl",
        "mine_agent_hook_leader.jsonl",
    ] {
        let events = replay(name);

        let live = live_denials(&events);
        assert_eq!(live.len(), 1, "{name}: {live:?}");
        assert_eq!(live[0].0, "Agent", "{name}");
        // The result line names the tool `Task`; the denial is the Agent call's own.
        // A multi-turn leader prints one result per turn; the denial is in the turn's own.
        let final_denials: Vec<_> = completions(&events)
            .iter()
            .flat_map(|result| result.permission_denials.clone())
            .collect();
        assert_eq!(final_denials.len(), 1, "{name}");
        let denial = &final_denials[0];
        assert_eq!(denial.tool, "Agent", "{name}");
        let denied_call = events
            .iter()
            .find_map(|event| match event {
                AgentEvent::PermissionDenied {
                    call_id: Some(id), ..
                } => Some(id.as_str()),
                _ => None,
            })
            .unwrap();
        assert_eq!(denial.call_id.as_deref(), Some(denied_call), "{name}");
        assert!(
            events.iter().any(|event| matches!(event,
                AgentEvent::ToolCall { call_id, tool, .. } if call_id == denied_call && tool == "Agent")),
            "{name}: the denied Agent call"
        );
        assert!(
            events.iter().any(|event| matches!(event,
                AgentEvent::ToolResult { call_id, is_error: true, output, .. }
                    if call_id == denied_call && output.contains("PreToolUse:Agent hook error"))),
            "{name}: the hook's reason as an error result"
        );
        // Only the nested case has a started subagent: the outer one, never the denied call.
        assert!(
            subagents(&events)
                .iter()
                .all(|(call, _)| *call != denied_call),
            "{name}: no Subagent event for the denied call"
        );
    }
    let nested = replay("mine_agent_hook_nested_deny.jsonl");
    assert_eq!(subagents(&nested).len(), 2, "the outer subagent only");
    assert!(nested.iter().any(|event| matches!(event,
        AgentEvent::ToolCall { tool, parent_call_id: Some(_), .. } if tool == "Agent")));
}

#[test]
fn the_background_variable_recordings_differ_in_their_result_lines() {
    let user_wins = replay("mine_bg_env_user_wins.jsonl");
    let settings_wins = replay("mine_bg_env_settings_wins.jsonl");

    assert_eq!(completions(&user_wins).len(), 2);
    assert_eq!(completions(&settings_wins).len(), 1);
    assert_eq!(
        completed(&user_wins).cost_usd,
        completions(&user_wins)[1].cost_usd
    );
}

#[test]
fn the_sandbox_domains_recording_parses_with_a_command_and_a_result() {
    let events = replay("mine_sandbox_domains_bypass.jsonl");

    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Command { .. }))
    );
    assert!(!completions(&events).is_empty());
}

#[test]
fn the_old_recordings_serialize_without_a_parent_call_id() {
    for name in [
        "bash_tool.jsonl",
        "write_edit.jsonl",
        "leader_multi_turn.jsonl",
    ] {
        for event in replay(name) {
            let value = serde_json::to_value(&event).unwrap();
            assert!(value.get("parent_call_id").is_none(), "{name}: {value}");
        }
    }
}

/// The 31 tools Claude Code 2.1.326 offers in `-p` when 54 candidates are named
/// (`docs/concepts/agent-cli-contracts.md`, task 1 item 8), with `Agent` for the `Task` of `init`.
const RECORDED_TERMINAL_SET: [&str; 31] = [
    "Agent",
    "Bash",
    "CronCreate",
    "CronDelete",
    "CronList",
    "DesignSync",
    "Edit",
    "EnterWorktree",
    "ExitWorktree",
    "Glob",
    "Grep",
    "ListAgents",
    "Monitor",
    "NotebookEdit",
    "PushNotification",
    "Read",
    "RemoteTrigger",
    "ReportFindings",
    "ScheduleWakeup",
    "SendMessage",
    "Skill",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskStop",
    "TaskUpdate",
    "ToolSearch",
    "WebFetch",
    "WebSearch",
    "Workflow",
    "Write",
];

#[test]
fn every_tool_of_the_recorded_terminal_set_is_in_exactly_one_group() {
    let groups: [(&str, &[&str]); 5] = [
        ("BASE_TOOLS", BASE_TOOLS),
        ("COMMAND_AND_EDIT_TOOLS", COMMAND_AND_EDIT_TOOLS),
        ("MINE_TOOLS", MINE_TOOLS),
        ("ORCHESTRATION_TOOLS", ORCHESTRATION_TOOLS),
        ("NEEDS_A_PERSON_TOOLS", NEEDS_A_PERSON_TOOLS),
    ];
    for tool in RECORDED_TERMINAL_SET {
        let holders: Vec<&str> = groups
            .iter()
            .filter(|(_, tools)| tools.contains(&tool))
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(holders.len(), 1, "{tool} is in {holders:?}");
    }
}

#[test]
fn the_mine_worker_init_tools_equal_what_mine_tools_offers_of_the_recorded_set() {
    let events = replay("mine_worker_init.jsonl");
    let Some(AgentEvent::SessionStarted { tools, .. }) = events.first() else {
        panic!("expected SessionStarted first");
    };
    // `init` lists the subagent tool as `Task`; the MCP tools are not built-ins.
    let mut reported: Vec<&str> = tools
        .iter()
        .filter(|tool| !tool.starts_with("mcp__"))
        .map(|tool| {
            if tool == "Task" {
                "Agent"
            } else {
                tool.as_str()
            }
        })
        .collect();
    reported.sort_unstable();
    let mut offered: Vec<&str> = mine_tools(AgentRole::Worker)
        .into_iter()
        .filter(|tool| RECORDED_TERMINAL_SET.contains(tool))
        .collect();
    offered.sort_unstable();

    assert_eq!(reported, offered);
    // The orchestration tools of the recorded set never reached the worker.
    for tool in ORCHESTRATION_TOOLS {
        assert!(!reported.contains(tool), "{tool}");
    }
}

#[test]
fn the_builtin_agents_are_what_the_mine_worker_init_lists_before_the_users_own() {
    let events = replay("mine_worker_init.jsonl");

    let config = configs(&events)[0];
    let listed: Vec<&str> = config.agents.iter().map(String::as_str).collect();

    assert_eq!(&listed[..BUILTIN_AGENTS.len()], BUILTIN_AGENTS);
}
