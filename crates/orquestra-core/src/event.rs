//! Canonical agent events: the provider-neutral vocabulary every adapter translates into.
//!
//! Adapters emit [`AgentEvent`]s from the lines a CLI prints. Process lifecycle (spawn, exit,
//! stderr, lines that fail to parse) is recorded by the runner, not by adapters, and the raw line
//! is always stored next to the events it produced so a run can be re-parsed later.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One thing a worker did, as reported by its CLI stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    Message { text: String },
    /// The agent invoked a tool that is not a shell command.
    ToolCall {
        call_id: String,
        tool: String,
        input: Value,
    },
    /// The agent ran a shell command.
    Command { call_id: String, command: String },
    /// A tool call or command finished.
    ToolResult {
        call_id: String,
        is_error: bool,
        output: String,
    },
    /// The agent reported creating or modifying a file, with `path` relative to the session's
    /// working directory when it is inside it.
    ///
    /// A live hint only: shell commands can change files without reporting them, so the
    /// worktree's git status is the source of truth for what changed.
    FileChanged { path: String, change: FileChange },
    /// Token usage of one model call, as known so far. Several events can share a `message_id`
    /// while the call streams; each one replaces the previous one for that id. Live estimate
    /// only: the authoritative totals are in [`AgentEvent::Completed`].
    Usage {
        message_id: Option<String>,
        usage: TokenUsage,
    },
    /// The provider reported an error (for example the model API failed). The run may go on,
    /// for instance after a retry, or end with a failed [`AgentEvent::Completed`].
    Error { message: String },
    /// The run ended, successfully or not.
    Completed(RunResult),
}

/// How a reported file change affected the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChange {
    Created,
    Modified,
}

/// Token counts normalized across providers.
///
/// `input` excludes cached tokens: a provider that reports cached tokens as a subset of its
/// input count must subtract them, so that the four fields never overlap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

/// Final outcome of a run, with the provider's own totals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
}
