//! Agent adapters: how to launch each CLI and how to read what it prints.
//!
//! Adding a CLI means implementing [`AgentAdapter`] and [`StreamParser`]; the orchestrator and
//! the UI only ever see [`crate::event::AgentEvent`]s.

pub mod claude_code;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::event::AgentEvent;

/// The agent CLIs Orquestra can run as workers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    ClaudeCode,
}

/// What may a worker do without asking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// File edits inside the worktree are allowed; anything else that would prompt is denied.
    #[default]
    AcceptEdits,
    /// Read-only planning.
    Plan,
    /// Skips every permission check. Only allowed when the user opted in for the orchestration.
    BypassPermissions,
}

/// Everything needed to start one worker run.
#[derive(Debug, Clone, PartialEq)]
pub struct LaunchRequest {
    /// The subtask brief, sent as the prompt.
    pub brief: String,
    /// The worker's git worktree.
    pub working_dir: PathBuf,
    pub model: Option<String>,
    pub permission_mode: PermissionMode,
    /// Provider-side spend cap for this run, when the CLI supports one.
    pub max_budget_usd: Option<f64>,
    /// Continue an earlier session instead of starting a new one.
    pub resume_session_id: Option<String>,
    /// MCP servers to connect, replacing any the user configured globally.
    pub mcp_config: Option<PathBuf>,
    /// The orchestration's command allowlist: provider-neutral command prefixes (for example
    /// `npm test`) the worker may run without approval. Each adapter renders them in its own
    /// syntax; anything else that needs approval is denied.
    pub allowed_commands: Vec<String>,
}

impl LaunchRequest {
    pub fn new(brief: impl Into<String>, working_dir: impl Into<PathBuf>) -> Self {
        Self {
            brief: brief.into(),
            working_dir: working_dir.into(),
            model: None,
            permission_mode: PermissionMode::default(),
            max_budget_usd: None,
            resume_session_id: None,
            mcp_config: None,
            allowed_commands: Vec::new(),
        }
    }

    /// Checks the provider-neutral rules every adapter relies on.
    pub fn validate(&self) -> Result<(), LaunchError> {
        if self.brief.trim().is_empty() {
            return Err(LaunchError::Empty { field: "brief" });
        }
        if self
            .model
            .as_deref()
            .is_some_and(|model| model.trim().is_empty())
        {
            return Err(LaunchError::Empty { field: "model" });
        }
        if self
            .resume_session_id
            .as_deref()
            .is_some_and(|session_id| session_id.trim().is_empty())
        {
            return Err(LaunchError::Empty {
                field: "resume_session_id",
            });
        }
        if let Some(budget) = self.max_budget_usd
            && !(budget.is_finite() && budget > 0.0)
        {
            return Err(LaunchError::InvalidBudget(budget));
        }
        self.validate_allowed_commands()
    }

    /// Allowlist entries become permission rules, so they must not be able to break out of
    /// one: no parentheses, no control characters, and no empty or repeated entries.
    fn validate_allowed_commands(&self) -> Result<(), LaunchError> {
        let mut seen = std::collections::HashSet::new();
        for command in &self.allowed_commands {
            let invalid = |reason| LaunchError::InvalidAllowedCommand {
                command: command.clone(),
                reason,
            };
            let trimmed = command.trim();
            if trimmed.is_empty() {
                return Err(invalid("is empty"));
            }
            if trimmed.chars().any(char::is_control) {
                return Err(invalid("contains a control character"));
            }
            if trimmed.contains(['(', ')']) {
                return Err(invalid("contains a parenthesis"));
            }
            if !seen.insert(trimmed) {
                return Err(invalid("is listed more than once"));
            }
        }
        Ok(())
    }
}

/// A launch request that no adapter should turn into a process.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LaunchError {
    #[error("`{field}` must not be empty")]
    Empty { field: &'static str },
    #[error("the budget must be a positive number of USD, got {0}")]
    InvalidBudget(f64),
    #[error("allowed command `{command}` {reason}")]
    InvalidAllowedCommand {
        command: String,
        reason: &'static str,
    },
}

/// A concrete process invocation, built by an adapter and spawned by the runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub working_dir: PathBuf,
    /// Written to the process's stdin, then stdin is closed. Keeps long briefs off the command
    /// line, which is length-limited on Windows.
    pub stdin: Option<String>,
}

/// Knows how to launch one CLI and how to read its output.
pub trait AgentAdapter: Send + Sync {
    fn provider(&self) -> Provider;
    /// Builds the process invocation. Fails when the request breaks [`LaunchRequest::validate`].
    fn launch_spec(&self, request: &LaunchRequest) -> Result<LaunchSpec, LaunchError>;
    /// A fresh parser for one run. Parsers keep per-run state, so never share one across runs.
    fn parser(&self) -> Box<dyn StreamParser>;
}

/// Turns the lines of one run's stdout into canonical events.
pub trait StreamParser: Send {
    /// Parses one line. Lines the adapter does not care about yield no events; unknown fields
    /// are ignored. An error means the line is not what the adapter expects, which usually
    /// signals a CLI format change, and is recorded with the raw line by the runner.
    fn parse_line(&mut self, line: &str) -> Result<Vec<AgentEvent>, ParseError>;
}

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("line is not valid JSON: {0}")]
    InvalidJson(#[source] serde_json::Error),
    #[error("line is not a JSON object")]
    NotAnObject,
    #[error("`{line_type}` line has an unexpected shape: {source}")]
    UnexpectedShape {
        line_type: String,
        #[source]
        source: serde_json::Error,
    },
}
