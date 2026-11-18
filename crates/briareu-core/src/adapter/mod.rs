//! Agent adapters: how to launch each CLI and how to read what it prints.
//!
//! Adding a CLI means implementing [`AgentAdapter`] and [`StreamParser`]; the orchestrator and
//! the UI only ever see [`crate::event::AgentEvent`]s.

pub mod claude_code;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::event::AgentEvent;

/// The agent CLIs Briareu can run as workers.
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

/// What an agent process is for. The adapter picks the tool list and the permission mode from it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    /// Edits code in its own worktree.
    #[default]
    Worker,
    /// Plans and coordinates through Briareu's MCP tools; it cannot edit files or run commands.
    Leader,
}

/// Which CLI configuration an agent loads: only what Briareu passes it (`Isolated`), or also the
/// user's own skills, agents, MCP servers, plugins and settings (`Mine`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ConfigSource {
    /// The repository's own settings only; the user's configuration never loads.
    #[default]
    Isolated,
    /// The user's configuration loads too. Only for adapters where
    /// [`AgentAdapter::supports_user_config`] is true.
    Mine,
}

/// How an agent process reaches Briareu's MCP server.
#[derive(Clone, PartialEq, Eq)]
pub struct McpAttachment {
    /// The name the server is registered under, which also names its tools (`mcp__<name>__*`).
    pub server_name: String,
    /// The server's full endpoint, for example `http://127.0.0.1:4711/mcp`.
    pub url: String,
    /// The per-run bearer token. Never logged.
    pub bearer_token: String,
    /// Where the runner writes [`AgentAdapter::mcp_config_file`] before spawning.
    pub config_path: PathBuf,
}

/// How a worker's launch reaches Briareu's command guard: the HTTP hooks of the settings file.
#[derive(Clone, PartialEq, Eq)]
pub struct GuardAttachment {
    /// The base URL of the hook routes on Briareu's local server, for example
    /// `http://127.0.0.1:4711/hooks`. The adapter appends the route of each event.
    pub hook_url: String,
    /// The per-run bearer token the hooks send. Never logged.
    pub bearer_token: String,
    /// Where the runner writes [`AgentAdapter::settings_file`] (mode 0600) before spawning and
    /// deletes it when the run ends.
    pub settings_path: PathBuf,
    /// The orchestration lets agents use git remotes: the remote commands are not denied by rule
    /// and, in a sandbox, bypass the proxy.
    pub allow_remotes: bool,
}

impl std::fmt::Debug for GuardAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuardAttachment")
            .field("hook_url", &self.hook_url)
            .field("bearer_token", &"<redacted>")
            .field("settings_path", &self.settings_path)
            .field("allow_remotes", &self.allow_remotes)
            .finish()
    }
}

impl GuardAttachment {
    fn validate(&self) -> Result<(), LaunchError> {
        if self.hook_url.trim().is_empty() {
            return Err(LaunchError::Empty {
                field: "guard.hook_url",
            });
        }
        if self.bearer_token.trim().is_empty() {
            return Err(LaunchError::Empty {
                field: "guard.bearer_token",
            });
        }
        if self.settings_path.as_os_str().is_empty() {
            return Err(LaunchError::Empty {
                field: "guard.settings_path",
            });
        }
        Ok(())
    }
}

/// The OS sandbox of a worker that skips permission prompts (`bypass_permissions`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxSpec {
    /// Folders outside the worktree the sandbox lets the worker write to (package caches).
    pub allow_write: Vec<PathBuf>,
    /// Paths of the shared repository the sandbox makes read-only. Filled by the runner at
    /// launch, from what exists then.
    pub deny_write: Vec<PathBuf>,
    /// Let the git remote commands leave the sandbox (SSH remotes cannot pass its proxy). Only
    /// set when the orchestration allows git remotes.
    pub exclude_remote_commands: bool,
}

impl std::fmt::Debug for McpAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpAttachment")
            .field("server_name", &self.server_name)
            .field("url", &self.url)
            .field("bearer_token", &"<redacted>")
            .field("config_path", &self.config_path)
            .finish()
    }
}

/// Everything needed to start one agent run.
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
    /// Briareu's MCP server, replacing any the user configured globally.
    pub mcp: Option<McpAttachment>,
    /// Whether the agent is a worker or the orchestration's leader.
    pub role: AgentRole,
    /// Keep stdin open after the brief, which is then the first encoded message, so the runner
    /// can send further turns with [`AgentAdapter::encode_input`].
    pub multi_turn: bool,
    /// The orchestration's command allowlist: provider-neutral command prefixes (for example
    /// `npm test`) the worker may run without approval. Each adapter renders them in its own
    /// syntax; anything else that needs approval is denied.
    pub allowed_commands: Vec<String>,
    /// The command guard of a worker (hooks, deny rules, write block). A worker without it is
    /// refused ([`LaunchError::WorkerWithoutGuard`]); the leader has no shell and takes none.
    pub guard: Option<GuardAttachment>,
    /// The sandbox of a worker with bypassed permissions. Required in that mode.
    pub sandbox: Option<SandboxSpec>,
    /// Environment variables for the process, on top of the inherited ones (`TMPDIR`, ...).
    pub env: Vec<(String, String)>,
    /// Which CLI configuration the agent loads.
    pub config_source: ConfigSource,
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
            mcp: None,
            role: AgentRole::Worker,
            multi_turn: false,
            allowed_commands: Vec::new(),
            guard: None,
            sandbox: None,
            env: Vec::new(),
            config_source: ConfigSource::default(),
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
        if self.role == AgentRole::Leader
            && self.permission_mode == PermissionMode::BypassPermissions
        {
            return Err(LaunchError::LeaderBypass);
        }
        if let Some(mcp) = &self.mcp {
            mcp.validate()?;
        }
        if self.role == AgentRole::Leader && self.mcp.is_none() {
            return Err(LaunchError::LeaderWithoutMcp);
        }
        self.validate_allowed_commands()
    }

    /// [`Self::validate`] plus what depends on the adapter: multi-turn input and the leader role.
    pub fn validate_for(&self, adapter: &dyn AgentAdapter) -> Result<(), LaunchError> {
        self.validate()?;
        if self.multi_turn && adapter.encode_input("probe").is_none() {
            return Err(LaunchError::MultiTurnUnsupported);
        }
        if self.role == AgentRole::Leader && !adapter.supports_leader() {
            return Err(LaunchError::LeaderUnsupported);
        }
        if self.config_source == ConfigSource::Mine && !adapter.supports_user_config() {
            return Err(LaunchError::UserConfigUnsupported);
        }
        self.validate_guard()?;
        self.validate_mine_leader_guard()?;
        self.validate_env()
    }

    /// A Mine leader carries the guard for its subagent gate (the `Agent` hook); an Isolated
    /// leader has no use for one and is not checked.
    fn validate_mine_leader_guard(&self) -> Result<(), LaunchError> {
        if self.role != AgentRole::Leader || self.config_source != ConfigSource::Mine {
            return Ok(());
        }
        match &self.guard {
            Some(guard) => guard.validate(),
            None => Err(LaunchError::LeaderWithoutGuard),
        }
    }

    /// No code path launches a worker without the guard, or a bypass worker without the sandbox.
    fn validate_guard(&self) -> Result<(), LaunchError> {
        if self.role != AgentRole::Worker {
            return Ok(());
        }
        let Some(guard) = &self.guard else {
            return Err(LaunchError::WorkerWithoutGuard);
        };
        guard.validate()?;
        if self.permission_mode == PermissionMode::BypassPermissions && self.sandbox.is_none() {
            return Err(LaunchError::BypassWithoutSandbox);
        }
        Ok(())
    }

    fn validate_env(&self) -> Result<(), LaunchError> {
        for (name, _) in &self.env {
            if name.is_empty() || name.contains(['=', '\0']) {
                return Err(LaunchError::InvalidEnv { name: name.clone() });
            }
        }
        Ok(())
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

impl McpAttachment {
    fn validate(&self) -> Result<(), LaunchError> {
        let name_ok = !self.server_name.is_empty()
            && self
                .server_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !name_ok {
            return Err(LaunchError::InvalidMcp {
                field: "server_name",
            });
        }
        if self.url.trim().is_empty() {
            return Err(LaunchError::Empty { field: "mcp.url" });
        }
        if self.bearer_token.trim().is_empty() {
            return Err(LaunchError::Empty {
                field: "mcp.bearer_token",
            });
        }
        if self.config_path.as_os_str().is_empty() {
            return Err(LaunchError::Empty {
                field: "mcp.config_path",
            });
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
    #[error("the leader must not run with bypassed permissions")]
    LeaderBypass,
    #[error("the leader needs the MCP server")]
    LeaderWithoutMcp,
    #[error("the adapter has no multi-turn input")]
    MultiTurnUnsupported,
    #[error("the adapter cannot run a leader")]
    LeaderUnsupported,
    #[error("the adapter cannot load the user's configuration")]
    UserConfigUnsupported,
    #[error("a leader that loads the user's configuration needs the guard for its subagent gate")]
    LeaderWithoutGuard,
    #[error("a worker needs the command guard to be launched")]
    WorkerWithoutGuard,
    #[error("a worker with bypassed permissions needs the sandbox to be launched")]
    BypassWithoutSandbox,
    #[error("`{name}` cannot be an environment variable name")]
    InvalidEnv { name: String },
    #[error("`mcp.{field}` is not valid: use letters, digits and `-` only")]
    InvalidMcp { field: &'static str },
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
    ///
    /// With [`Self::keep_stdin_open`] it is the first line of a multi-turn session
    /// (newline-terminated) and stdin stays open.
    pub stdin: Option<String>,
    /// The runner keeps stdin open and forwards [`AgentAdapter::encode_input`] lines instead of
    /// closing it after `stdin`.
    pub keep_stdin_open: bool,
    /// Environment variables set on top of the inherited ones.
    pub env: Vec<(String, String)>,
}

/// Whether `version` (dotted numbers, an optional suffix after `-` or `+` ignored) is older than
/// `floor`. A version that cannot be read is never "older": the runner cannot tell, so it goes on.
pub fn version_is_older(version: &str, floor: &str) -> bool {
    fn parts(text: &str) -> Option<Vec<u64>> {
        let core = text.trim().split(['-', '+']).next()?;
        core.split('.').map(|part| part.parse().ok()).collect()
    }
    let (Some(version), Some(floor)) = (parts(version), parts(floor)) else {
        return false;
    };
    for index in 0..version.len().max(floor.len()) {
        let have = version.get(index).copied().unwrap_or(0);
        let need = floor.get(index).copied().unwrap_or(0);
        if have != need {
            return have < need;
        }
    }
    false
}

/// Knows how to launch one CLI and how to read its output.
pub trait AgentAdapter: Send + Sync {
    fn provider(&self) -> Provider;
    /// Builds the process invocation. Fails when the request breaks [`LaunchRequest::validate`].
    fn launch_spec(&self, request: &LaunchRequest) -> Result<LaunchSpec, LaunchError>;
    /// A fresh parser for one run. Parsers keep per-run state, so never share one across runs.
    fn parser(&self) -> Box<dyn StreamParser>;
    /// One stdin message for a multi-turn session, without the line terminator. `None` when the
    /// CLI has no multi-turn input.
    fn encode_input(&self, _text: &str) -> Option<String> {
        None
    }
    /// The contents the runner writes at [`McpAttachment::config_path`] (mode 0600) before
    /// spawning. `None` when the CLI cannot connect to an HTTP MCP server.
    fn mcp_config_file(&self, _mcp: &McpAttachment) -> Option<String> {
        None
    }
    /// The contents the runner writes at [`GuardAttachment::settings_path`] (mode 0600) before
    /// spawning: the hooks, the write block and, with a sandbox, its settings. `None` when the
    /// request has no guard (a leader) or the CLI has no settings file.
    fn settings_file(&self, _request: &LaunchRequest) -> Option<String> {
        None
    }
    /// The oldest CLI version the guard relies on, as dotted numbers. A run that reports an
    /// older one is stopped. `None` when the adapter sets no floor.
    fn minimum_version(&self) -> Option<&'static str> {
        None
    }
    /// The name under which the CLI lists an MCP server's tool in its session's tool list, or
    /// `None` when the adapter cannot tell (the runner then does not check that Briareu's tools
    /// are present).
    fn mcp_tool_name(&self, _server: &str, _tool: &str) -> Option<String> {
        None
    }
    /// Whether the CLI can load the user's own configuration ([`ConfigSource::Mine`]).
    fn supports_user_config(&self) -> bool {
        false
    }
    /// Whether the CLI can be a leader: MCP tools plus multi-turn input.
    fn supports_leader(&self) -> bool {
        false
    }
}

/// Turns the lines of one run's stdout into canonical events.
pub trait StreamParser: Send {
    /// Parses one line. Lines the adapter does not care about yield no events; unknown fields
    /// are ignored. An error means the line is not what the adapter expects, which usually
    /// signals a CLI format change, and is recorded with the raw line by the runner.
    fn parse_line(&mut self, line: &str) -> Result<Vec<AgentEvent>, ParseError>;

    /// The call ids whose result, on the line [`parse_line`](Self::parse_line) just parsed, the
    /// CLI itself rejected before running the command (so no hook fired for it).
    ///
    /// Reset by every `parse_line`. Providers that cannot tell keep the default, an empty list,
    /// which is the fail-closed answer.
    fn pre_execution_blocks(&self) -> &[String] {
        &[]
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    struct Plain;

    impl AgentAdapter for Plain {
        fn provider(&self) -> Provider {
            Provider::ClaudeCode
        }
        fn launch_spec(&self, _request: &LaunchRequest) -> Result<LaunchSpec, LaunchError> {
            unreachable!("not launched in these tests")
        }
        fn parser(&self) -> Box<dyn StreamParser> {
            unreachable!("not parsed in these tests")
        }
    }

    fn guarded_worker() -> LaunchRequest {
        let mut request = LaunchRequest::new("brief", "/tmp/wt");
        request.guard = Some(GuardAttachment {
            hook_url: "http://127.0.0.1:1/hooks".into(),
            bearer_token: "tok".into(),
            settings_path: PathBuf::from("/tmp/s.json"),
            allow_remotes: false,
        });
        request
    }

    #[test]
    fn the_config_source_defaults_to_isolated_and_serializes_in_snake_case() {
        assert_eq!(ConfigSource::default(), ConfigSource::Isolated);
        assert_eq!(
            LaunchRequest::new("b", "/w").config_source,
            ConfigSource::Isolated
        );
        assert_eq!(
            serde_json::to_string(&ConfigSource::Mine).unwrap(),
            "\"mine\""
        );
        assert_eq!(
            serde_json::from_str::<ConfigSource>("\"isolated\"").unwrap(),
            ConfigSource::Isolated
        );
    }

    #[test]
    fn mine_is_refused_on_an_adapter_without_user_config_support() {
        let mut request = guarded_worker();
        request.config_source = ConfigSource::Mine;

        assert_eq!(
            request.validate_for(&Plain),
            Err(LaunchError::UserConfigUnsupported)
        );
    }

    #[test]
    fn an_adapter_names_no_mcp_tools_by_default() {
        assert_eq!(Plain.mcp_tool_name("briareu", "propose_plan"), None);
    }

    #[test]
    fn isolated_is_untouched_by_the_support_flag() {
        assert!(!Plain.supports_user_config());
        assert_eq!(guarded_worker().validate_for(&Plain), Ok(()));
    }
}
