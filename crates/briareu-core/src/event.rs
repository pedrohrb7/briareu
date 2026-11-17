//! Canonical agent events: the provider-neutral vocabulary every adapter translates into.
//!
//! Adapters emit [`AgentEvent`]s from the lines a CLI prints. Process lifecycle (spawn, exit,
//! stderr, lines that fail to parse) is recorded by the runner, not by adapters, and the raw line
//! is always stored next to the events it produced so a run can be re-parsed later.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

/// One thing a worker did, as reported by its CLI stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentEvent {
    /// The CLI started a session.
    SessionStarted {
        session_id: String,
        model: Option<String>,
        tools: Vec<String>,
        cli_version: Option<String>,
    },
    /// Text the agent wrote for humans.
    Message {
        text: String,
        /// The `Agent` call of the subagent that produced this, when it came from a subagent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        parent_call_id: Option<String>,
    },
    /// The agent invoked a tool that is not a shell command.
    ToolCall {
        call_id: String,
        tool: String,
        input: Value,
        /// The `Agent` call of the subagent that produced this, when it came from a subagent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        parent_call_id: Option<String>,
    },
    /// The agent ran a shell command.
    Command {
        call_id: String,
        command: String,
        /// The `Agent` call of the subagent that produced this, when it came from a subagent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        parent_call_id: Option<String>,
    },
    /// A tool call or command finished.
    ToolResult {
        call_id: String,
        is_error: bool,
        output: String,
        /// The `Agent` call of the subagent that produced this, when it came from a subagent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        parent_call_id: Option<String>,
    },
    /// The agent reported creating or modifying a file, with `path` relative to the session's
    /// working directory when it is inside it.
    ///
    /// A live hint only: shell commands can change files without reporting them, so the
    /// worktree's git status is the source of truth for what changed.
    FileChanged {
        path: String,
        change: FileChange,
        /// The `Agent` call of the subagent that produced this, when it came from a subagent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        parent_call_id: Option<String>,
    },
    /// Token usage of one model call, as known so far. Several events can share a `message_id`
    /// while the call streams; each one replaces the previous one for that id. Live estimate
    /// only: the authoritative totals are in [`AgentEvent::Completed`].
    Usage {
        message_id: Option<String>,
        usage: TokenUsage,
    },
    /// The provider refused a tool call or command that needed approval nobody could give. The
    /// run goes on. Live signal only: the authoritative list is
    /// [`RunResult::permission_denials`].
    PermissionDenied {
        call_id: Option<String>,
        tool: String,
        summary: String,
    },
    /// The provider reported an error (for example the model API failed). The run may go on,
    /// for instance after a retry, or end with a failed [`AgentEvent::Completed`].
    Error {
        message: String,
        /// What kind of error, when the adapter recognizes the provider's code. Defaults to
        /// `other` so events stored before this field existed still load.
        #[serde(default)]
        category: ErrorCategory,
    },
    /// What the session loaded at start, as the CLI reports it. Emitted by the parser after
    /// every `SessionStarted`; a later report of the same run replaces the earlier one.
    ConfigLoaded { config: LoadedConfig },
    /// A subagent of the agent started, finished or failed. `call_id` is the id of the `Agent`
    /// call that spawned it, the same id the events it produced carry as `parent_call_id`.
    Subagent {
        call_id: String,
        /// The subagent definition's name, when the CLI reports one.
        agent: Option<String>,
        description: Option<String>,
        status: SubagentStatus,
        /// The failure description, for [`SubagentStatus::Failed`].
        message: Option<String>,
    },
    /// The run ended, successfully or not.
    Completed(RunResult),
}

/// What a session loaded at start (agent configuration rule 21). Provider-neutral: other CLIs
/// also report skills and MCP servers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LoadedConfig {
    pub skills: Vec<String>,
    pub agents: Vec<String>,
    pub plugins: Vec<LoadedPlugin>,
    pub mcp_servers: Vec<LoadedMcpServer>,
}

/// A plugin the session loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LoadedPlugin {
    pub name: String,
    /// Shipped with the CLI itself rather than installed by the user or their account.
    pub builtin: bool,
    /// Where the plugin lives on the host running the agent; `None` for built-in plugins.
    pub path: Option<String>,
}

/// An MCP server the session knew about, with the state it had when the CLI reported it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LoadedMcpServer {
    pub name: String,
    pub origin: McpOrigin,
    pub state: McpState,
    /// The CLI's own status text, kept for display when `state` is [`McpState::Other`].
    pub status: String,
}

/// Where an MCP server's definition came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum McpOrigin {
    /// Passed on the command line (Briareu's own server).
    Launch,
    User,
    Project,
    Local,
    Plugin,
    /// A connector of the user's account.
    Account,
    Managed,
    Other,
}

/// The connection state of an MCP server when the CLI reported it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum McpState {
    Connected,
    Pending,
    NeedsAuth,
    Failed,
    Disabled,
    Other,
}

/// How a subagent's run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SubagentStatus {
    Started,
    Finished,
    Failed,
}

/// Provider-neutral kinds of provider errors, for hints and filtering. Adapters map only the
/// codes they have seen in real output; anything else is `other`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    /// The CLI is not logged in, or its credentials were rejected.
    Authentication,
    /// The requested model does not exist or the account cannot use it.
    ModelUnavailable,
    #[default]
    Other,
}

/// How a reported file change affected the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FileChange {
    Created,
    Modified,
}

/// Token counts normalized across providers.
///
/// `input` excludes cached tokens: a provider that reports cached tokens as a subset of its
/// input count must subtract them, so that the four fields never overlap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TokenUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

/// Final outcome of a run, with the provider's own totals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RunResult {
    pub is_error: bool,
    /// The agent's final message, or the error description when `is_error` is true.
    pub text: Option<String>,
    pub session_id: Option<String>,
    /// `None` when the provider does not report cost; it is then priced from `usage`.
    pub cost_usd: Option<f64>,
    pub usage: TokenUsage,
    pub num_turns: Option<u32>,
    pub duration_ms: Option<u64>,
    /// Tool calls and commands the provider denied during the run. Defaults to empty so that
    /// results stored before this field existed still load.
    #[serde(default)]
    pub permission_denials: Vec<PermissionDenial>,
    /// Session-cumulative tokens when the provider reports them (a resumed or multi-turn
    /// session). Defaults to `None` so results stored before this field existed still load.
    #[serde(default)]
    pub session_usage: Option<TokenUsage>,
}

/// One tool call or command the provider refused because it needed approval.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PermissionDenial {
    pub call_id: Option<String>,
    pub tool: String,
    /// Human-readable target: the command for shell tools, the path for file tools, otherwise
    /// the tool name.
    pub summary: String,
    /// The tool input exactly as the provider reported it.
    pub input: Value,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn round_trip(event: &AgentEvent) -> AgentEvent {
        let text = serde_json::to_string(event).expect("serializes");
        serde_json::from_str(&text).expect("deserializes")
    }

    #[test]
    fn every_variant_survives_a_serde_round_trip() {
        let result = RunResult {
            is_error: false,
            text: Some("done".into()),
            session_id: Some("s1".into()),
            cost_usd: Some(0.0018191000000000001),
            usage: TokenUsage {
                input: 4,
                output: 218,
                cache_read: 29590,
                cache_write: 7069,
            },
            num_turns: Some(2),
            duration_ms: Some(4790),
            permission_denials: vec![PermissionDenial {
                call_id: Some("t2".into()),
                tool: "Bash".into(),
                summary: "perl -e 1".into(),
                input: json!({ "command": "perl -e 1" }),
            }],
            session_usage: Some(TokenUsage {
                input: 8,
                output: 801,
                cache_read: 25381,
                cache_write: 4351,
            }),
        };
        let events = [
            AgentEvent::SessionStarted {
                session_id: "s1".into(),
                model: Some("claude-haiku-5-5".into()),
                tools: vec!["Bash".into()],
                cli_version: Some("2.1.319".into()),
            },
            AgentEvent::Message {
                text: "hi".into(),
                parent_call_id: None,
            },
            AgentEvent::Message {
                text: "from a subagent".into(),
                parent_call_id: Some("t9".into()),
            },
            AgentEvent::ToolCall {
                call_id: "t1".into(),
                tool: "Write".into(),
                input: json!({ "file_path": "a.md" }),
                parent_call_id: Some("t9".into()),
            },
            AgentEvent::Command {
                call_id: "t2".into(),
                command: "ls".into(),
                parent_call_id: None,
            },
            AgentEvent::ToolResult {
                call_id: "t2".into(),
                is_error: false,
                output: "a.md".into(),
                parent_call_id: Some("t9".into()),
            },
            AgentEvent::FileChanged {
                path: "a.md".into(),
                change: FileChange::Created,
                parent_call_id: Some("t9".into()),
            },
            AgentEvent::ConfigLoaded {
                config: LoadedConfig {
                    skills: vec!["review".into()],
                    agents: vec!["Explore".into()],
                    plugins: vec![
                        LoadedPlugin {
                            name: "mine".into(),
                            builtin: false,
                            path: Some("/p/mine".into()),
                        },
                        LoadedPlugin {
                            name: "cc-plugin-privacy".into(),
                            builtin: true,
                            path: None,
                        },
                    ],
                    mcp_servers: vec![LoadedMcpServer {
                        name: "briareu".into(),
                        origin: McpOrigin::Launch,
                        state: McpState::NeedsAuth,
                        status: "needs-auth".into(),
                    }],
                },
            },
            AgentEvent::Subagent {
                call_id: "t9".into(),
                agent: Some("user-agent".into()),
                description: None,
                status: SubagentStatus::Failed,
                message: Some("refused".into()),
            },
            AgentEvent::Usage {
                message_id: Some("m1".into()),
                usage: TokenUsage::default(),
            },
            AgentEvent::PermissionDenied {
                call_id: Some("t3".into()),
                tool: "Bash".into(),
                summary: "perl -e 1".into(),
            },
            AgentEvent::Error {
                message: "overloaded".into(),
                category: ErrorCategory::Other,
            },
            AgentEvent::Error {
                message: "Not logged in".into(),
                category: ErrorCategory::Authentication,
            },
            AgentEvent::Completed(result),
        ];

        for event in &events {
            assert_eq!(&round_trip(event), event);
        }
    }

    #[test]
    fn events_without_a_parent_serialize_exactly_as_before() {
        let message = AgentEvent::Message {
            text: "hi".into(),
            parent_call_id: None,
        };
        let result = AgentEvent::ToolResult {
            call_id: "t1".into(),
            is_error: false,
            output: "ok".into(),
            parent_call_id: None,
        };

        assert_eq!(
            serde_json::to_value(&message).unwrap(),
            json!({ "kind": "message", "text": "hi" })
        );
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            json!({ "kind": "tool_result", "call_id": "t1", "is_error": false, "output": "ok" })
        );
    }

    #[test]
    fn entries_stored_before_parent_call_id_existed_still_load() {
        let stored = json!({ "kind": "command", "call_id": "t1", "command": "ls" });

        let event: AgentEvent = serde_json::from_value(stored).expect("old JSON loads");

        assert_eq!(
            event,
            AgentEvent::Command {
                call_id: "t1".into(),
                command: "ls".into(),
                parent_call_id: None,
            }
        );
    }

    #[test]
    fn a_parent_call_id_is_written_when_present() {
        let event = AgentEvent::FileChanged {
            path: "a.md".into(),
            change: FileChange::Modified,
            parent_call_id: Some("t9".into()),
        };

        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            json!({ "kind": "file_changed", "path": "a.md", "change": "modified", "parent_call_id": "t9" })
        );
    }

    #[test]
    fn the_loaded_config_vocabulary_is_snake_case() {
        let event = AgentEvent::ConfigLoaded {
            config: LoadedConfig {
                mcp_servers: vec![LoadedMcpServer {
                    name: "s".into(),
                    origin: McpOrigin::Account,
                    state: McpState::NeedsAuth,
                    status: "needs-auth".into(),
                }],
                ..LoadedConfig::default()
            },
        };

        let value = serde_json::to_value(&event).unwrap();

        assert_eq!(value["kind"], "config_loaded");
        assert_eq!(value["config"]["mcp_servers"][0]["origin"], "account");
        assert_eq!(value["config"]["mcp_servers"][0]["state"], "needs_auth");
    }

    #[test]
    fn permission_denied_is_tagged_by_kind() {
        let event = AgentEvent::PermissionDenied {
            call_id: None,
            tool: "Bash".into(),
            summary: "perl -e 1".into(),
        };

        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            json!({ "kind": "permission_denied", "call_id": null, "tool": "Bash", "summary": "perl -e 1" })
        );
    }

    #[test]
    fn results_stored_before_permission_denials_existed_still_load() {
        let stored = json!({
            "kind": "completed",
            "is_error": false,
            "text": "ok",
            "session_id": "s1",
            "cost_usd": 0.01,
            "usage": { "input": 1, "output": 2, "cache_read": 3, "cache_write": 4 },
            "num_turns": 1,
            "duration_ms": 10
        });

        let event: AgentEvent = serde_json::from_value(stored).expect("old JSON loads");

        let AgentEvent::Completed(result) = event else {
            panic!("expected Completed");
        };
        assert!(result.permission_denials.is_empty());
    }

    #[test]
    fn results_stored_before_session_usage_existed_still_load() {
        let stored = json!({
            "kind": "completed",
            "is_error": false,
            "text": "ok",
            "session_id": "s1",
            "cost_usd": 0.01,
            "usage": { "input": 1, "output": 2, "cache_read": 3, "cache_write": 4 },
            "num_turns": 1,
            "duration_ms": 10,
            "permission_denials": []
        });

        let event: AgentEvent = serde_json::from_value(stored).expect("old JSON loads");

        let AgentEvent::Completed(result) = event else {
            panic!("expected Completed");
        };
        assert_eq!(result.session_usage, None);
    }
}
