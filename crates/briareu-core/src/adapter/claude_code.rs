//! Claude Code adapter: `claude --print` with `--output-format stream-json`.
//!
//! Stream format, as verified against Claude Code 2.1.319 (see
//! `docs/concepts/agent-cli-contracts.md`):
//! - `system` / `init` opens the run with the session id, model, tools and CLI version. Other
//!   `system` subtypes (hooks, status, `permission_denied`) are ignored; denials are read from
//!   `tool_result_meta` and the `result` line instead, so each is counted once.
//! - `assistant` lines carry content blocks (`text`, `tool_use`, `thinking`). Several lines can
//!   belong to one model call: they share `message.id`, and their usage grows as the call
//!   streams, so it is only an estimate until the `result` line. API failures arrive as
//!   synthetic `assistant` lines flagged `is_api_error_message`.
//! - `user` lines carry `tool_result` blocks, plus a top-level `tool_use_result` with structured
//!   details. For `Write` and `Edit` it has `filePath`, and `Write` adds `type`: `create` or
//!   `update`. Their `tool_result_meta` entries carry the permission decision per call; a
//!   `reject` is a denied call.
//! - `result` closes the run. Its `is_error` is authoritative: a failed run can still report
//!   `subtype: "success"`. Its `permission_denials` lists every denied call with its input.
//! - Any other line type (for example `rate_limit_event` or `tool_progress`) is ignored.
//!
//! JSON `null` is treated like a missing field throughout, since the CLI emits it freely.

use std::collections::HashMap;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{
    AgentAdapter, AgentRole, GuardAttachment, LaunchError, LaunchRequest, LaunchSpec,
    McpAttachment, ParseError, PermissionMode, Provider, SandboxSpec, StreamParser,
};
use crate::event::{
    AgentEvent, ErrorCategory, FileChange, PermissionDenial, RunResult, TokenUsage,
};

/// Tools a worker gets. Without an explicit list Claude Code also exposes orchestration tools
/// (subagents, workflows, messaging, worktrees, cron) that would let a worker act outside the
/// orchestrator's control.
pub const WORKER_TOOLS: &[&str] = &["Read", "Edit", "Write", "Glob", "Grep", "Bash"];

/// Tools whose structured result names a file the agent wrote.
const FILE_WRITING_TOOLS: &[&str] = &["Write", "Edit", "MultiEdit", "NotebookEdit"];

/// Built-in tools a leader gets: read-only. It acts only through Briareu's MCP tools.
pub const LEADER_TOOLS: &[&str] = &["Read", "Glob", "Grep"];

const SHELL_TOOL: &str = "Bash";

/// The oldest Claude Code the guard relies on: `permissions.blockWritesOutsideWorkingDirectories`
/// arrived in 2.1.314 (changelog; 2.1.323 and 2.1.325 verified, see
/// `docs/concepts/agent-cli-contracts.md`).
pub const MIN_CLI_VERSION: &str = "2.1.314";

/// The git commands that reach a remote. Denied by rule unless the orchestration allows remotes.
const REMOTE_GIT_COMMANDS: &[&str] = &[
    "push",
    "pull",
    "fetch",
    "clone",
    "remote",
    "ls-remote",
    "submodule",
];

/// The git commands that change refs or worktrees of the shared repository. Always denied by
/// rule. `config`, `checkout`, `branch`, `tag` and `stash` stay with the hook: a text rule
/// cannot tell their read forms from their write forms.
const SHARED_GIT_COMMANDS: &[&str] = &["update-ref", "worktree", "symbolic-ref"];

/// The seconds Claude Code waits for a hook before it gives up (and, for `PreToolUse`, blocks).
const HOOK_TIMEOUT_SECS: u64 = 10;

/// Launches and reads Claude Code workers.
#[derive(Debug, Clone)]
pub struct ClaudeCodeAdapter {
    program: String,
}

impl ClaudeCodeAdapter {
    /// Uses the `claude` binary found on `PATH`.
    pub fn new() -> Self {
        Self::with_program("claude")
    }

    pub fn with_program(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
        }
    }
}

impl Default for ClaudeCodeAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentAdapter for ClaudeCodeAdapter {
    fn provider(&self) -> Provider {
        Provider::ClaudeCode
    }

    fn launch_spec(&self, request: &LaunchRequest) -> Result<LaunchSpec, LaunchError> {
        request.validate_for(self)?;

        let leader = request.role == AgentRole::Leader;
        let tools = if leader { LEADER_TOOLS } else { WORKER_TOOLS };
        // A leader has no edit tool, so the mode grants nothing; it is fixed to `acceptEdits`
        // whatever the orchestration chose (bypass is already rejected by validation).
        let permission_mode = if leader {
            PermissionMode::AcceptEdits
        } else {
            request.permission_mode
        };

        // Values always use the `--flag=value` form, so a value that starts with `-` can never
        // be read as another flag.
        let mut args = vec![
            "--print".to_owned(),
            "--output-format=stream-json".to_owned(),
            "--verbose".to_owned(),
            // Only the repository's own settings: the user's global hooks, plugins and MCP
            // servers must not run inside agents.
            "--setting-sources=project".to_owned(),
            "--strict-mcp-config".to_owned(),
            // Nobody answers permission prompts yet, so anything that would prompt is denied
            // (and reported in the result) instead of blocking the run.
            "--permission-prompts=none".to_owned(),
            format!("--tools={}", tools.join(",")),
            format!("--permission-mode={}", permission_mode_arg(permission_mode)),
        ];
        if request.multi_turn {
            args.push("--input-format=stream-json".to_owned());
        }
        // `Bash(<prefix> *)` matches the bare command and the command with arguments.
        // Validation guarantees no entry contains a parenthesis, so none can close the rule.
        // A leader has no shell, so it gets no command rules.
        if !leader {
            for command in &request.allowed_commands {
                args.push(format!("--allowedTools=Bash({} *)", command.trim()));
            }
        }
        if let Some(mcp) = &request.mcp {
            // A server-wide rule: `--tools` limits built-in tools only, and without this rule
            // `--permission-prompts=none` would deny every MCP call.
            args.push(format!("--allowedTools=mcp__{}", mcp.server_name));
        }
        if let Some(model) = &request.model {
            args.push(format!("--model={model}"));
        }
        if let Some(budget) = request.max_budget_usd {
            args.push(format!("--max-budget-usd={budget}"));
        }
        if let Some(session_id) = &request.resume_session_id {
            args.push(format!("--resume={session_id}"));
        }
        if let Some(mcp) = &request.mcp {
            args.push(format!("--mcp-config={}", mcp.config_path.display()));
        }
        // The command guard: settings file (hooks, write block, sandbox) and deny rules, all on
        // the command line, which ranks above the user's own settings (spec 7.4). A leader has
        // no shell and takes none.
        if !leader && let Some(guard) = &request.guard {
            args.push(format!("--settings={}", guard.settings_path.display()));
            for rule in deny_rules(guard.allow_remotes) {
                args.push(format!("--disallowedTools={rule}"));
            }
        }

        let stdin = if request.multi_turn {
            self.encode_input(&request.brief)
                .map(|line| format!("{line}\n"))
        } else {
            Some(request.brief.clone())
        };

        Ok(LaunchSpec {
            program: self.program.clone(),
            args,
            working_dir: request.working_dir.clone(),
            stdin,
            keep_stdin_open: request.multi_turn,
            env: request.env.clone(),
        })
    }

    fn settings_file(&self, request: &LaunchRequest) -> Option<String> {
        if request.role == AgentRole::Leader {
            return None;
        }
        let guard = request.guard.as_ref()?;
        let sandbox = (request.permission_mode == PermissionMode::BypassPermissions)
            .then_some(request.sandbox.as_ref())
            .flatten();
        // A serialized `Value` always succeeds.
        serde_json::to_string(&settings(guard, sandbox)).ok()
    }

    fn minimum_version(&self) -> Option<&'static str> {
        Some(MIN_CLI_VERSION)
    }

    fn encode_input(&self, text: &str) -> Option<String> {
        let message = serde_json::json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": [{ "type": "text", "text": text }],
            },
        });
        // A `Value` always serializes.
        serde_json::to_string(&message).ok()
    }

    fn mcp_config_file(&self, mcp: &McpAttachment) -> Option<String> {
        // No `"timeout"`: the server's progress notifications keep a long call alive.
        let config = serde_json::json!({
            "mcpServers": {
                mcp.server_name.as_str(): {
                    "type": "http",
                    "url": mcp.url,
                    "headers": { "Authorization": format!("Bearer {}", mcp.bearer_token) },
                },
            },
        });
        serde_json::to_string(&config).ok()
    }

    fn supports_leader(&self) -> bool {
        true
    }

    fn parser(&self) -> Box<dyn StreamParser> {
        Box::new(ClaudeCodeParser::default())
    }
}

/// The permission rules that deny git commands, one per `--disallowedTools` argument. The remote
/// set only when the orchestration does not allow remotes.
fn deny_rules(allow_remotes: bool) -> Vec<String> {
    let remote = REMOTE_GIT_COMMANDS.iter().filter(|_| !allow_remotes);
    remote
        .chain(SHARED_GIT_COMMANDS)
        .map(|command| format!("{SHELL_TOOL}(git {command} *)"))
        .collect()
}

/// The settings file of a guarded worker: the hooks, the write block and, with `sandbox`, the
/// OS sandbox of a worker that skips permission prompts.
///
/// No `allowedDomains`, `strictAllowlist` or `allowManagedDomainsOnly`: in bypass the sandbox's
/// proxy lets unlisted hosts through without asking, so installs and `curl` work (spec 8.1).
fn settings(guard: &GuardAttachment, sandbox: Option<&SandboxSpec>) -> Value {
    let base = guard.hook_url.trim_end_matches('/');
    let hook = |route: &str, on_failure: &str| {
        serde_json::json!([{
            "matcher": SHELL_TOOL,
            "hooks": [{
                "type": "http",
                "url": format!("{base}/{route}"),
                "headers": { "Authorization": format!("Bearer {}", guard.bearer_token) },
                "timeout": HOOK_TIMEOUT_SECS,
                "onFailure": on_failure,
            }],
        }])
    };
    let mut settings = serde_json::json!({
        "disableAllHooks": false,
        "hooks": {
            // The only hook that can refuse: it fails closed.
            "PreToolUse": hook("pre-tool-use", "block"),
            // A failing command fires PostToolUseFailure instead of PostToolUse, so both go to
            // the same route and a failed remote command is recorded too.
            "PostToolUse": hook("post-tool-use", "continue"),
            "PostToolUseFailure": hook("post-tool-use", "continue"),
        },
        "permissions": { "blockWritesOutsideWorkingDirectories": true },
    });
    if let Some(sandbox) = sandbox {
        let paths = |paths: &[std::path::PathBuf]| {
            paths
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
        };
        let mut block = serde_json::json!({
            "enabled": true,
            // Without it a missing bubblewrap would run the worker unsandboxed with a warning.
            "failIfUnavailable": true,
            // Claude retries a failed command with `dangerouslyDisableSandbox`; this keeps it
            // inside the boundary and never asks.
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": true,
            "filesystem": {
                "allowWrite": paths(&sandbox.allow_write),
                "denyWrite": paths(&sandbox.deny_write),
            },
        });
        if sandbox.exclude_remote_commands {
            // `git remote` only edits configuration; it needs no network, so it stays inside.
            let excluded: Vec<String> = REMOTE_GIT_COMMANDS
                .iter()
                .filter(|command| **command != "remote")
                .map(|command| format!("git {command} *"))
                .collect();
            block["excludedCommands"] = serde_json::json!(excluded);
        }
        settings["sandbox"] = block;
    }
    settings
}

fn permission_mode_arg(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::AcceptEdits => "acceptEdits",
        PermissionMode::Plan => "plan",
        PermissionMode::BypassPermissions => "bypassPermissions",
    }
}

/// Parses one Claude Code run. Remembers the session's working directory and which tool each
/// call id belongs to, so results and denials can be attributed.
#[derive(Debug, Default)]
pub struct ClaudeCodeParser {
    cwd: Option<String>,
    calls: HashMap<String, CallInfo>,
    /// Call ids the last parsed line reported as rejected before running.
    pre_execution_blocks: Vec<String>,
}

#[derive(Debug)]
struct CallInfo {
    tool: String,
    summary: String,
}

/// What a call targets, for people: the command for the shell tool, the path for file tools,
/// otherwise the tool name.
fn call_summary(tool: &str, input: &Value) -> String {
    let field = if tool == SHELL_TOOL {
        input.get("command")
    } else {
        ["file_path", "notebook_path", "path"]
            .iter()
            .find_map(|key| input.get(*key))
    };
    field
        .and_then(Value::as_str)
        .map_or_else(|| tool.to_owned(), str::to_owned)
}

impl StreamParser for ClaudeCodeParser {
    fn pre_execution_blocks(&self) -> &[String] {
        &self.pre_execution_blocks
    }

    fn parse_line(&mut self, line: &str) -> Result<Vec<AgentEvent>, ParseError> {
        self.pre_execution_blocks.clear();
        if line.trim().is_empty() {
            return Ok(Vec::new());
        }
        let value: Value = serde_json::from_str(line).map_err(ParseError::InvalidJson)?;
        let object = value.as_object().ok_or(ParseError::NotAnObject)?;
        let line_type = object.get("type").and_then(Value::as_str).unwrap_or("");
        let subtype = object.get("subtype").and_then(Value::as_str).unwrap_or("");

        match (line_type, subtype) {
            ("system", "init") => {
                let init: InitLine = decode("system/init", value)?;
                Ok(self.on_init(init))
            }
            ("assistant", _) => {
                let assistant: AssistantLine = decode("assistant", value)?;
                Ok(self.on_assistant(assistant))
            }
            ("user", _) => {
                let user: UserLine = decode("user", value)?;
                Ok(self.on_user(user))
            }
            ("result", _) => {
                let result: ResultLine = decode("result", value)?;
                Ok(vec![AgentEvent::Completed(result.into())])
            }
            _ => Ok(Vec::new()),
        }
    }
}

impl ClaudeCodeParser {
    fn on_init(&mut self, init: InitLine) -> Vec<AgentEvent> {
        self.cwd = init.cwd;
        vec![AgentEvent::SessionStarted {
            session_id: init.session_id,
            model: init.model,
            tools: init.tools,
            cli_version: init.claude_code_version,
        }]
    }

    fn on_assistant(&mut self, line: AssistantLine) -> Vec<AgentEvent> {
        let message = line.message;
        if line.is_api_error_message {
            // Written by the CLI, not the model: report it as an error, and skip its usage,
            // which is zero under a made-up message id.
            let category = error_category(line.error.as_deref());
            let text = text_of(&message.content);
            let message = if text.is_empty() {
                line.error
                    .unwrap_or_else(|| "the provider API returned an error".to_owned())
            } else {
                text
            };
            return vec![AgentEvent::Error { message, category }];
        }

        let mut events = Vec::new();
        for block in message.content {
            match block {
                AssistantBlock::Text { text } if !text.trim().is_empty() => {
                    events.push(AgentEvent::Message { text });
                }
                AssistantBlock::ToolUse { id, name, input } => {
                    let summary = call_summary(&name, &input);
                    if name == SHELL_TOOL {
                        let command = input
                            .get("command")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        events.push(AgentEvent::Command {
                            call_id: id.clone(),
                            command,
                        });
                    } else {
                        events.push(AgentEvent::ToolCall {
                            call_id: id.clone(),
                            tool: name.clone(),
                            input,
                        });
                    }
                    self.calls.insert(
                        id,
                        CallInfo {
                            tool: name,
                            summary,
                        },
                    );
                }
                AssistantBlock::Text { .. } | AssistantBlock::Other => {}
            }
        }
        if let Some(usage) = message.usage {
            events.push(AgentEvent::Usage {
                message_id: message.id,
                usage: usage.into(),
            });
        }
        events
    }

    fn on_user(&mut self, line: UserLine) -> Vec<AgentEvent> {
        let Some(UserContent::Blocks(blocks)) = line.message.content else {
            return Vec::new();
        };
        let results: Vec<(String, bool, Value)> = blocks
            .into_iter()
            .filter_map(|block| match block {
                UserBlock::ToolResult {
                    tool_use_id,
                    is_error,
                    content,
                } => Some((tool_use_id, is_error, content)),
                UserBlock::Other => None,
            })
            .collect();

        // `tool_use_result` belongs to the whole line, so it can only be attributed when the
        // line holds exactly one tool result.
        let file_change = match (results.as_slice(), &line.tool_use_result) {
            ([(call_id, false, _)], Some(details)) => self.file_change(call_id, details),
            _ => None,
        };
        let rejected: Vec<&str> = line
            .tool_result_meta
            .iter()
            .filter(|meta| meta.is_rejection())
            .filter_map(|meta| meta.id.as_deref())
            .collect();

        // Same attribution rule as above: the line-level value is only trusted for a single result.
        if let [(call_id, is_error, content)] = results.as_slice()
            && is_pre_execution_block(
                *is_error,
                &flatten_text(content),
                line.tool_use_result.as_ref(),
            )
        {
            self.pre_execution_blocks.push(call_id.clone());
        }

        let mut events = Vec::new();
        for (call_id, is_error, content) in results {
            let denial = rejected
                .contains(&call_id.as_str())
                .then(|| self.denial_event(&call_id));
            events.push(AgentEvent::ToolResult {
                call_id,
                is_error,
                output: flatten_text(&content),
            });
            events.extend(denial);
        }
        events.extend(file_change);
        events
    }

    fn denial_event(&self, call_id: &str) -> AgentEvent {
        let (tool, summary) = self.calls.get(call_id).map_or_else(
            || ("unknown".to_owned(), "unknown".to_owned()),
            |call| (call.tool.clone(), call.summary.clone()),
        );
        AgentEvent::PermissionDenied {
            call_id: Some(call_id.to_owned()),
            tool,
            summary,
        }
    }

    fn file_change(&self, call_id: &str, details: &Value) -> Option<AgentEvent> {
        let tool = &self.calls.get(call_id)?.tool;
        if !FILE_WRITING_TOOLS.contains(&tool.as_str()) {
            return None;
        }
        let path = details.get("filePath")?.as_str()?;
        let change = match details.get("type").and_then(Value::as_str) {
            Some("create") => FileChange::Created,
            _ => FileChange::Modified,
        };
        Some(AgentEvent::FileChanged {
            path: self.relative_to_cwd(path),
            change,
        })
    }

    fn relative_to_cwd(&self, path: &str) -> String {
        self.cwd
            .as_deref()
            .and_then(|cwd| Path::new(path).strip_prefix(cwd).ok())
            .map(|relative| relative.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_owned())
    }
}

fn decode<T: DeserializeOwned>(line_type: &str, value: Value) -> Result<T, ParseError> {
    serde_json::from_value(value).map_err(|source| ParseError::UnexpectedShape {
        line_type: line_type.to_owned(),
        source,
    })
}

/// Deserializes `null` like a missing field.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Tool result content is either a string or a list of content blocks.
fn flatten_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Whether a `tool_result` is Claude Code's own pre-execution rejection of a call (for example a
/// standalone `sleep N`): the command never ran, so its `PreToolUse` hook never fired.
///
/// Fail-closed: true only for `Blocked:` rejections, and only when all of these hold, which a
/// worker cannot forge through what a command prints:
/// - `is_error` is set;
/// - the content is exactly one `<tool_use_error>` envelope whose body starts with `Blocked:`;
/// - the line's top-level `tool_use_result` is the JSON string `"Error: "` followed by that body.
///
/// An executed command carries `Error: Exit code N...` or an object `{stdout, stderr, ...}` there,
/// and any other rejection kind (such as `InputValidationError`) is not exempt.
fn is_pre_execution_block(is_error: bool, output: &str, tool_use_result: Option<&Value>) -> bool {
    const OPEN: &str = "<tool_use_error>";
    const CLOSE: &str = "</tool_use_error>";
    if !is_error {
        return false;
    }
    let Some(body) = output
        .trim()
        .strip_prefix(OPEN)
        .and_then(|rest| rest.strip_suffix(CLOSE))
    else {
        return false;
    };
    body.starts_with("Blocked:")
        && tool_use_result
            .and_then(Value::as_str)
            .and_then(|text| text.strip_prefix("Error: "))
            == Some(body)
}

/// The `error` codes Claude Code puts on its synthetic error messages, as seen in recorded
/// output: `authentication_failed` (not logged in) and `model_not_found` (unknown model).
fn error_category(code: Option<&str>) -> ErrorCategory {
    match code {
        Some("authentication_failed") => ErrorCategory::Authentication,
        Some("model_not_found") => ErrorCategory::ModelUnavailable,
        _ => ErrorCategory::Other,
    }
}

fn text_of(blocks: &[AssistantBlock]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            AssistantBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Deserialize)]
struct InitLine {
    session_id: String,
    model: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    tools: Vec<String>,
    claude_code_version: Option<String>,
    cwd: Option<String>,
}

#[derive(Deserialize)]
struct AssistantLine {
    message: AssistantMessage,
    #[serde(default, deserialize_with = "null_as_default")]
    is_api_error_message: bool,
    error: Option<String>,
}

#[derive(Deserialize)]
struct AssistantMessage {
    id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    content: Vec<AssistantBlock>,
    usage: Option<WireUsage>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AssistantBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct UserLine {
    message: UserMessage,
    tool_use_result: Option<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    tool_result_meta: Vec<ToolResultMeta>,
}

/// Per-call metadata on `user` lines, including the permission decision for that call.
#[derive(Deserialize)]
struct ToolResultMeta {
    id: Option<String>,
    permission_decision: Option<PermissionDecision>,
}

impl ToolResultMeta {
    fn is_rejection(&self) -> bool {
        self.permission_decision
            .as_ref()
            .and_then(|decision| decision.decision.as_deref())
            == Some("reject")
    }
}

#[derive(Deserialize)]
struct PermissionDecision {
    decision: Option<String>,
}

#[derive(Deserialize)]
struct UserMessage {
    content: Option<UserContent>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum UserContent {
    Blocks(Vec<UserBlock>),
    Text(#[allow(dead_code)] String),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum UserBlock {
    ToolResult {
        tool_use_id: String,
        #[serde(default, deserialize_with = "null_as_default")]
        is_error: bool,
        #[serde(default)]
        content: Value,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct ResultLine {
    subtype: Option<String>,
    is_error: Option<bool>,
    result: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    errors: Vec<Value>,
    session_id: Option<String>,
    total_cost_usd: Option<f64>,
    #[serde(default, deserialize_with = "null_as_default")]
    usage: WireUsage,
    num_turns: Option<u32>,
    duration_ms: Option<u64>,
    #[serde(default, deserialize_with = "null_as_default")]
    permission_denials: Vec<WireDenial>,
    /// Session-cumulative totals per model.
    #[serde(default, rename = "modelUsage", deserialize_with = "null_as_default")]
    model_usage: HashMap<String, WireModelUsage>,
}

/// One model's entry in `modelUsage`; token fields use the same convention as `usage`.
#[derive(Deserialize)]
struct WireModelUsage {
    #[serde(default, rename = "inputTokens", deserialize_with = "null_as_default")]
    input: u64,
    #[serde(default, rename = "outputTokens", deserialize_with = "null_as_default")]
    output: u64,
    #[serde(
        default,
        rename = "cacheReadInputTokens",
        deserialize_with = "null_as_default"
    )]
    cache_read: u64,
    #[serde(
        default,
        rename = "cacheCreationInputTokens",
        deserialize_with = "null_as_default"
    )]
    cache_write: u64,
}

/// Sums `modelUsage` over models; `None` when the line has none.
fn session_usage(models: HashMap<String, WireModelUsage>) -> Option<TokenUsage> {
    if models.is_empty() {
        return None;
    }
    Some(
        models
            .into_values()
            .fold(TokenUsage::default(), |total, model| TokenUsage {
                input: total.input.saturating_add(model.input),
                output: total.output.saturating_add(model.output),
                cache_read: total.cache_read.saturating_add(model.cache_read),
                cache_write: total.cache_write.saturating_add(model.cache_write),
            }),
    )
}

#[derive(Deserialize)]
struct WireDenial {
    tool_name: Option<String>,
    tool_use_id: Option<String>,
    #[serde(default)]
    tool_input: Value,
}

impl From<WireDenial> for PermissionDenial {
    fn from(wire: WireDenial) -> Self {
        let tool = wire.tool_name.unwrap_or_else(|| "unknown".to_owned());
        Self {
            summary: call_summary(&tool, &wire.tool_input),
            call_id: wire.tool_use_id,
            tool,
            input: wire.tool_input,
        }
    }
}

impl From<ResultLine> for RunResult {
    fn from(line: ResultLine) -> Self {
        let is_error = line
            .is_error
            .unwrap_or_else(|| line.subtype.as_deref() != Some("success"));
        let text = line.result.or_else(|| {
            let errors: Vec<String> = line.errors.iter().map(flatten_text).collect();
            (!errors.is_empty()).then(|| errors.join("\n"))
        });
        Self {
            is_error,
            text,
            session_id: line.session_id,
            cost_usd: line.total_cost_usd,
            usage: line.usage.into(),
            num_turns: line.num_turns,
            duration_ms: line.duration_ms,
            permission_denials: line
                .permission_denials
                .into_iter()
                .map(PermissionDenial::from)
                .collect(),
            session_usage: session_usage(line.model_usage),
        }
    }
}

#[derive(Deserialize, Default)]
struct WireUsage {
    #[serde(default, deserialize_with = "null_as_default")]
    input_tokens: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    output_tokens: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    cache_read_input_tokens: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    cache_creation_input_tokens: u64,
}

impl From<WireUsage> for TokenUsage {
    fn from(wire: WireUsage) -> Self {
        Self {
            input: wire.input_tokens,
            output: wire.output_tokens,
            cache_read: wire.cache_read_input_tokens,
            cache_write: wire.cache_creation_input_tokens,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn parse(parser: &mut ClaudeCodeParser, line: &str) -> Vec<AgentEvent> {
        parser.parse_line(line).expect("line parses")
    }

    fn mcp() -> McpAttachment {
        McpAttachment {
            server_name: "briareu".into(),
            url: "http://127.0.0.1:4711/mcp".into(),
            bearer_token: "tok-secret".into(),
            config_path: PathBuf::from("/tmp/mcp.json"),
        }
    }

    fn leader_request() -> LaunchRequest {
        let mut request = LaunchRequest::new("Plan this", "/tmp/leader");
        request.role = AgentRole::Leader;
        request.multi_turn = true;
        request.mcp = Some(mcp());
        request
    }

    fn guard() -> GuardAttachment {
        GuardAttachment {
            hook_url: "http://127.0.0.1:4711/hooks".into(),
            bearer_token: "hook-secret".into(),
            settings_path: PathBuf::from("/data/run/w-1.settings.json"),
            allow_remotes: false,
        }
    }

    /// A worker request with the guard every worker needs.
    fn worker(brief: &str, dir: &str) -> LaunchRequest {
        let mut request = LaunchRequest::new(brief, dir);
        request.guard = Some(guard());
        request
    }

    fn bypass_request() -> LaunchRequest {
        let mut request = worker("brief", "/tmp/wt-b");
        request.permission_mode = PermissionMode::BypassPermissions;
        request.sandbox = Some(SandboxSpec {
            allow_write: vec![PathBuf::from("/home/u/.npm")],
            deny_write: vec![
                PathBuf::from("/repo/.git/HEAD"),
                PathBuf::from("/repo/.git/packed-refs"),
            ],
            exclude_remote_commands: false,
        });
        request
    }

    fn settings_of(request: &LaunchRequest) -> Value {
        let text = ClaudeCodeAdapter::new()
            .settings_file(request)
            .expect("a settings file");
        serde_json::from_str(&text).expect("JSON")
    }

    fn launch(request: &LaunchRequest) -> LaunchSpec {
        ClaudeCodeAdapter::new()
            .launch_spec(request)
            .expect("valid request")
    }

    #[test]
    fn launch_spec_isolates_the_worker_and_sends_the_brief_on_stdin() {
        let request = worker("Add a test", "/tmp/wt-1");

        let spec = launch(&request);

        assert_eq!(spec.program, "claude");
        assert_eq!(spec.working_dir, PathBuf::from("/tmp/wt-1"));
        assert_eq!(spec.stdin.as_deref(), Some("Add a test"));
        assert_eq!(
            spec.args,
            [
                "--print",
                "--output-format=stream-json",
                "--verbose",
                "--setting-sources=project",
                "--strict-mcp-config",
                "--permission-prompts=none",
                "--tools=Read,Edit,Write,Glob,Grep,Bash",
                "--permission-mode=acceptEdits",
                "--settings=/data/run/w-1.settings.json",
                "--disallowedTools=Bash(git push *)",
                "--disallowedTools=Bash(git pull *)",
                "--disallowedTools=Bash(git fetch *)",
                "--disallowedTools=Bash(git clone *)",
                "--disallowedTools=Bash(git remote *)",
                "--disallowedTools=Bash(git ls-remote *)",
                "--disallowedTools=Bash(git submodule *)",
                "--disallowedTools=Bash(git update-ref *)",
                "--disallowedTools=Bash(git worktree *)",
                "--disallowedTools=Bash(git symbolic-ref *)",
            ]
        );
    }

    #[test]
    fn launch_spec_passes_optional_settings() {
        let mut request = worker("brief", "/tmp/wt-2");
        request.model = Some("haiku".into());
        request.permission_mode = PermissionMode::Plan;
        request.max_budget_usd = Some(0.5);
        request.resume_session_id = Some("abc".into());
        request.mcp = Some(mcp());

        let spec = ClaudeCodeAdapter::with_program("/opt/claude")
            .launch_spec(&request)
            .expect("valid request");

        assert_eq!(spec.program, "/opt/claude");
        let tail: Vec<&str> = spec.args[7..]
            .iter()
            .map(String::as_str)
            .filter(|arg| !arg.starts_with("--settings=") && !arg.starts_with("--disallowedTools="))
            .collect();
        assert_eq!(
            tail,
            [
                "--permission-mode=plan",
                "--allowedTools=mcp__briareu",
                "--model=haiku",
                "--max-budget-usd=0.5",
                "--resume=abc",
                "--mcp-config=/tmp/mcp.json",
            ]
        );
    }

    #[test]
    fn values_that_look_like_flags_stay_values() {
        let mut request = worker("brief", "/tmp/wt-3");
        request.model = Some("--dangerously-skip-permissions".into());

        let spec = launch(&request);

        assert!(
            spec.args
                .contains(&"--model=--dangerously-skip-permissions".to_owned())
        );
        assert!(
            !spec
                .args
                .contains(&"--dangerously-skip-permissions".to_owned())
        );
    }

    #[test]
    fn launch_spec_rejects_invalid_requests() {
        let adapter = ClaudeCodeAdapter::new();
        let mut request = worker("brief", "/tmp/wt-4");
        request.max_budget_usd = Some(f64::NAN);
        assert!(matches!(
            adapter.launch_spec(&request),
            Err(LaunchError::InvalidBudget(_))
        ));

        let request = worker("  ", "/tmp/wt-4");
        assert_eq!(
            adapter.launch_spec(&request),
            Err(LaunchError::Empty { field: "brief" })
        );
    }

    #[test]
    fn blank_lines_and_unknown_types_yield_nothing() {
        let mut parser = ClaudeCodeParser::default();

        assert!(parse(&mut parser, "   ").is_empty());
        assert!(parse(&mut parser, r#"{"type":"rate_limit_event","x":1}"#).is_empty());
        assert!(parse(&mut parser, r#"{"type":"system","subtype":"hook_started"}"#).is_empty());
        assert!(parse(&mut parser, r#"{"no_type":true}"#).is_empty());
    }

    #[test]
    fn rejects_lines_that_are_not_json_objects() {
        let mut parser = ClaudeCodeParser::default();

        assert!(matches!(
            parser.parse_line("Error: something went wrong"),
            Err(ParseError::InvalidJson(_))
        ));
        assert!(matches!(
            parser.parse_line("[1,2]"),
            Err(ParseError::NotAnObject)
        ));
    }

    #[test]
    fn reports_known_lines_with_an_unexpected_shape() {
        let mut parser = ClaudeCodeParser::default();

        let error = parser
            .parse_line(r#"{"type":"assistant","message":"not an object"}"#)
            .unwrap_err();

        assert!(
            matches!(error, ParseError::UnexpectedShape { ref line_type, .. } if line_type == "assistant")
        );
    }

    #[test]
    fn null_fields_are_treated_as_missing() {
        let mut parser = ClaudeCodeParser::default();

        let events = parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"m1","content":null,"usage":{"input_tokens":3,"output_tokens":null}},"is_api_error_message":null}"#,
        );
        assert_eq!(
            events,
            [AgentEvent::Usage {
                message_id: Some("m1".into()),
                usage: TokenUsage {
                    input: 3,
                    ..TokenUsage::default()
                },
            }]
        );

        let events = parse(
            &mut parser,
            r#"{"type":"result","is_error":false,"usage":null,"errors":null}"#,
        );
        assert!(matches!(events.as_slice(), [AgentEvent::Completed(result)] if !result.is_error));
    }

    const BLOCKED_BODY: &str = "Blocked: standalone sleep 30. Use run_in_background.";

    /// Parses a Bash call and its result line, and returns the call ids flagged as blocked.
    fn blocked_calls(is_error: bool, content: &str, tool_use_result: &str) -> Vec<String> {
        let mut parser = ClaudeCodeParser::default();
        parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 30"}}]}}"#,
        );
        let line = serde_json::json!({
            "type": "user",
            "message": {"content": [{
                "type": "tool_result", "tool_use_id": "t1",
                "is_error": is_error, "content": content,
            }]},
            "tool_use_result": serde_json::from_str::<Value>(tool_use_result).expect("json"),
        });
        parse(&mut parser, &line.to_string());
        parser.pre_execution_blocks().to_vec()
    }

    fn envelope(body: &str) -> String {
        format!("<tool_use_error>{body}</tool_use_error>")
    }

    #[test]
    fn a_blocked_envelope_with_the_matching_tool_use_result_is_flagged() {
        let result = serde_json::to_string(&format!("Error: {BLOCKED_BODY}")).expect("json");

        assert_eq!(
            blocked_calls(true, &envelope(BLOCKED_BODY), &result),
            ["t1"]
        );
        assert_eq!(
            blocked_calls(true, &format!("  {}\n", envelope(BLOCKED_BODY)), &result),
            ["t1"]
        );
    }

    #[test]
    fn a_blocked_envelope_without_a_matching_tool_use_result_is_not_flagged() {
        let content = envelope(BLOCKED_BODY);
        // A forged envelope on an executed command: the line-level value is an exit report,
        // an object, or a different message.
        for result in [
            r#""Error: Exit code 1\nsomething""#,
            r#"{"stdout":"","stderr":"","interrupted":false}"#,
            r#""Blocked: standalone sleep 30. Use run_in_background.""#,
            r#""Error: Blocked: another message""#,
            "null",
        ] {
            assert!(blocked_calls(true, &content, result).is_empty(), "{result}");
        }
    }

    #[test]
    fn only_a_blocked_error_envelope_is_flagged() {
        let matching = |body: &str| serde_json::to_string(&format!("Error: {body}")).expect("json");
        let validation = "InputValidationError: bad input";

        assert!(blocked_calls(true, &envelope(validation), &matching(validation)).is_empty());
        // not an error result
        assert!(blocked_calls(false, &envelope(BLOCKED_BODY), &matching(BLOCKED_BODY)).is_empty());
        // text around the envelope
        assert!(
            blocked_calls(
                true,
                &format!("Exit code 1\n{}", envelope(BLOCKED_BODY)),
                &matching(&format!("Exit code 1\n{}", envelope(BLOCKED_BODY)))
            )
            .is_empty()
        );
        // unterminated envelope
        assert!(
            blocked_calls(
                true,
                &format!("<tool_use_error>{BLOCKED_BODY}"),
                &matching(BLOCKED_BODY)
            )
            .is_empty()
        );
    }

    #[test]
    fn the_block_list_is_reset_by_every_line_and_ignores_multi_result_lines() {
        let mut parser = ClaudeCodeParser::default();
        let result = serde_json::to_string(&format!("Error: {BLOCKED_BODY}")).expect("json");
        let content = envelope(BLOCKED_BODY);
        let line = format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":{content:?}}}]}},"tool_use_result":{result}}}"#
        );
        parse(&mut parser, &line);
        assert_eq!(parser.pre_execution_blocks(), ["t1"]);

        parse(&mut parser, r#"{"type":"system","subtype":"other"}"#);
        assert!(parser.pre_execution_blocks().is_empty());

        let two = format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":{content:?}}},{{"type":"tool_result","tool_use_id":"t2","content":"ok"}}]}},"tool_use_result":{result}}}"#
        );
        parse(&mut parser, &two);
        assert!(parser.pre_execution_blocks().is_empty());
    }

    #[test]
    fn failed_edits_report_no_file_change() {
        let mut parser = ClaudeCodeParser::default();
        parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"/w/a.rs"}}]}}"#,
        );

        let events = parse(
            &mut parser,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"String not found"}]},"tool_use_result":"Error: String not found"}"#,
        );

        assert_eq!(
            events,
            [AgentEvent::ToolResult {
                call_id: "t1".into(),
                is_error: true,
                output: "String not found".into(),
            }]
        );
    }

    #[test]
    fn line_level_details_are_not_attributed_when_a_line_has_several_results() {
        let mut parser = ClaudeCodeParser::default();
        parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}},{"type":"tool_use","id":"t2","name":"Write","input":{"file_path":"/w/a.rs"}}]}}"#,
        );

        let events = parse(
            &mut parser,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"a.rs"},{"type":"tool_result","tool_use_id":"t2","content":"ok"}]},"tool_use_result":{"type":"create","filePath":"/w/a.rs"}}"#,
        );

        assert_eq!(events.len(), 2);
        assert!(
            events
                .iter()
                .all(|event| matches!(event, AgentEvent::ToolResult { .. }))
        );
    }

    #[test]
    fn synthetic_api_error_without_text_falls_back_to_the_error_code() {
        let mut parser = ClaudeCodeParser::default();

        let events = parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"x","content":[],"usage":{"input_tokens":0}},"is_api_error_message":true,"error":"overloaded"}"#,
        );

        assert_eq!(
            events,
            [AgentEvent::Error {
                message: "overloaded".into(),
                category: ErrorCategory::Other,
            }]
        );
    }

    #[test]
    fn result_without_is_error_falls_back_to_subtype_and_errors() {
        let mut parser = ClaudeCodeParser::default();

        let events = parse(
            &mut parser,
            r#"{"type":"result","subtype":"error_max_turns","errors":["Reached max turns"]}"#,
        );

        let [AgentEvent::Completed(result)] = events.as_slice() else {
            panic!("expected one Completed event, got {events:?}");
        };
        assert!(result.is_error);
        assert_eq!(result.text.as_deref(), Some("Reached max turns"));
        assert_eq!(result.cost_usd, None);
    }

    #[test]
    fn allowlist_becomes_one_rule_per_command_after_the_permission_mode() {
        let mut request = worker("brief", "/tmp/wt-5");
        request.model = Some("haiku".into());
        request.allowed_commands = vec!["npm test".into(), "  cargo test  ".into()];

        let spec = launch(&request);

        let tail: Vec<&str> = spec.args[7..]
            .iter()
            .map(String::as_str)
            .filter(|arg| !arg.starts_with("--settings=") && !arg.starts_with("--disallowedTools="))
            .collect();
        assert_eq!(
            tail,
            [
                "--permission-mode=acceptEdits",
                "--allowedTools=Bash(npm test *)",
                "--allowedTools=Bash(cargo test *)",
                "--model=haiku",
            ]
        );
    }

    #[test]
    fn allowlist_entries_that_could_break_a_rule_are_rejected() {
        let adapter = ClaudeCodeAdapter::new();
        let cases = [
            (vec!["  "], "is empty"),
            (vec!["npm test) Bash(rm"], "contains a parenthesis"),
            (vec!["npm\ntest"], "contains a control character"),
            (vec!["npm test", " npm test "], "is listed more than once"),
        ];

        for (commands, expected_reason) in cases {
            let mut request = worker("brief", "/tmp/wt-6");
            request.allowed_commands = commands.iter().map(|c| (*c).to_owned()).collect();

            let error = adapter.launch_spec(&request).unwrap_err();

            assert!(
                matches!(&error, LaunchError::InvalidAllowedCommand { reason, .. } if *reason == expected_reason),
                "{commands:?}: {error}"
            );
        }
    }

    #[test]
    fn call_summary_names_the_command_the_path_or_the_tool() {
        assert_eq!(
            call_summary("Bash", &serde_json::json!({ "command": "ls -la" })),
            "ls -la"
        );
        assert_eq!(
            call_summary("Write", &serde_json::json!({ "file_path": "/w/a.md" })),
            "/w/a.md"
        );
        assert_eq!(
            call_summary(
                "Grep",
                &serde_json::json!({ "pattern": "x", "path": "src" })
            ),
            "src"
        );
        assert_eq!(
            call_summary("WebSearch", &serde_json::json!({ "query": "x" })),
            "WebSearch"
        );
    }

    #[test]
    fn leader_launch_is_read_only_multi_turn_and_attached_to_mcp() {
        let mut request = leader_request();
        request.model = Some("haiku".into());
        request.resume_session_id = Some("abc".into());
        request.allowed_commands = vec!["npm test".into()];

        let spec = launch(&request);

        assert_eq!(
            spec.args,
            [
                "--print",
                "--output-format=stream-json",
                "--verbose",
                "--setting-sources=project",
                "--strict-mcp-config",
                "--permission-prompts=none",
                "--tools=Read,Glob,Grep",
                "--permission-mode=acceptEdits",
                "--input-format=stream-json",
                "--allowedTools=mcp__briareu",
                "--model=haiku",
                "--resume=abc",
                "--mcp-config=/tmp/mcp.json",
            ]
        );
        assert!(spec.keep_stdin_open);
        assert!(
            !spec.args.iter().any(|arg| arg.contains("Bash")),
            "a leader has no shell rules"
        );
    }

    #[test]
    fn leader_first_message_is_the_encoded_brief_ending_in_a_newline() {
        let spec = launch(&leader_request());

        let stdin = spec.stdin.expect("brief on stdin");
        assert!(stdin.ends_with('\n'));
        assert_eq!(stdin.matches('\n').count(), 1);
        let value: Value = serde_json::from_str(stdin.trim_end()).unwrap();
        assert_eq!(value["message"]["content"][0]["text"], "Plan this");
    }

    #[test]
    fn leader_mode_workers_get_the_mcp_flags_and_keep_a_closed_stdin() {
        let mut request = worker("brief", "/tmp/wt-7");
        request.mcp = Some(mcp());
        request.allowed_commands = vec!["npm test".into()];

        let spec = launch(&request);

        assert!(
            spec.args
                .contains(&"--tools=Read,Edit,Write,Glob,Grep,Bash".to_owned())
        );
        let tail: Vec<&str> = spec.args[7..]
            .iter()
            .map(String::as_str)
            .filter(|arg| !arg.starts_with("--settings=") && !arg.starts_with("--disallowedTools="))
            .collect();
        assert_eq!(
            tail,
            [
                "--permission-mode=acceptEdits",
                "--allowedTools=Bash(npm test *)",
                "--allowedTools=mcp__briareu",
                "--mcp-config=/tmp/mcp.json",
            ]
        );
        assert!(!spec.keep_stdin_open);
        assert_eq!(spec.stdin.as_deref(), Some("brief"));
    }

    #[test]
    fn a_leader_with_bypass_permissions_is_rejected() {
        let mut request = leader_request();
        request.permission_mode = PermissionMode::BypassPermissions;

        assert_eq!(
            ClaudeCodeAdapter::new().launch_spec(&request),
            Err(LaunchError::LeaderBypass)
        );
    }

    #[test]
    fn a_leader_runs_in_accept_edits_whatever_else_was_chosen() {
        let mut request = leader_request();
        request.permission_mode = PermissionMode::Plan;

        let spec = launch(&request);

        assert!(
            spec.args
                .contains(&"--permission-mode=acceptEdits".to_owned())
        );
    }

    #[test]
    fn isolation_flags_are_present_for_both_roles() {
        for request in [leader_request(), worker("b", "/tmp/w")] {
            let spec = launch(&request);
            for flag in [
                "--setting-sources=project",
                "--strict-mcp-config",
                "--permission-prompts=none",
            ] {
                assert!(spec.args.contains(&flag.to_owned()), "{flag}");
            }
        }
    }

    #[test]
    fn launch_requests_with_a_broken_mcp_attachment_or_role_are_rejected() {
        let adapter = ClaudeCodeAdapter::new();

        let mut request = leader_request();
        request.mcp.as_mut().unwrap().bearer_token = "  ".into();
        assert_eq!(
            adapter.launch_spec(&request),
            Err(LaunchError::Empty {
                field: "mcp.bearer_token"
            })
        );

        let mut request = leader_request();
        request.mcp.as_mut().unwrap().url = String::new();
        assert_eq!(
            adapter.launch_spec(&request),
            Err(LaunchError::Empty { field: "mcp.url" })
        );

        let mut request = leader_request();
        request.mcp.as_mut().unwrap().server_name = "a__b c".into();
        assert!(matches!(
            adapter.launch_spec(&request),
            Err(LaunchError::InvalidMcp { .. })
        ));

        let mut request = leader_request();
        request.mcp = None;
        assert_eq!(
            adapter.launch_spec(&request),
            Err(LaunchError::LeaderWithoutMcp)
        );
    }

    #[test]
    fn multi_turn_is_rejected_for_an_adapter_without_input_encoding() {
        struct NoInput;
        impl AgentAdapter for NoInput {
            fn provider(&self) -> Provider {
                Provider::ClaudeCode
            }
            fn launch_spec(&self, _: &LaunchRequest) -> Result<LaunchSpec, LaunchError> {
                unreachable!("only validation is exercised")
            }
            fn parser(&self) -> Box<dyn StreamParser> {
                unreachable!("only validation is exercised")
            }
        }

        let mut request = worker("brief", "/tmp/w");
        request.multi_turn = true;
        assert_eq!(
            request.validate_for(&NoInput),
            Err(LaunchError::MultiTurnUnsupported)
        );
        request.multi_turn = false;
        assert_eq!(request.validate_for(&NoInput), Ok(()));
        assert_eq!(
            leader_request().validate_for(&NoInput),
            Err(LaunchError::MultiTurnUnsupported)
        );
    }

    #[test]
    fn encode_input_is_one_user_message_line() {
        let line = ClaudeCodeAdapter::new()
            .encode_input("say \"hi\"\nnow")
            .expect("claude has multi-turn input");

        assert!(!line.contains('\n'), "newlines are escaped: {line}");
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "type": "user",
                "message": {
                    "role": "user",
                    "content": [{ "type": "text", "text": "say \"hi\"\nnow" }],
                },
            })
        );
    }

    #[test]
    fn mcp_config_file_has_the_verified_http_shape_without_a_timeout() {
        let contents = ClaudeCodeAdapter::new()
            .mcp_config_file(&mcp())
            .expect("claude supports MCP");

        let value: Value = serde_json::from_str(&contents).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "mcpServers": {
                    "briareu": {
                        "type": "http",
                        "url": "http://127.0.0.1:4711/mcp",
                        "headers": { "Authorization": "Bearer tok-secret" },
                    }
                }
            })
        );
        assert!(ClaudeCodeAdapter::new().supports_leader());
    }

    #[test]
    fn the_attachment_debug_output_hides_the_token() {
        assert!(!format!("{:?}", mcp()).contains("tok-secret"));
    }

    #[test]
    fn session_usage_sums_model_usage_over_models() {
        let mut parser = ClaudeCodeParser::default();

        let events = parse(
            &mut parser,
            r#"{"type":"result","is_error":false,"usage":{"input_tokens":1},"modelUsage":{"a":{"inputTokens":10,"outputTokens":20,"cacheReadInputTokens":30,"cacheCreationInputTokens":40,"costUSD":0.1},"b":{"inputTokens":1,"outputTokens":2,"cacheReadInputTokens":null}}}"#,
        );

        let [AgentEvent::Completed(result)] = events.as_slice() else {
            panic!("expected Completed, got {events:?}");
        };
        assert_eq!(
            result.session_usage,
            Some(TokenUsage {
                input: 11,
                output: 22,
                cache_read: 30,
                cache_write: 40,
            })
        );
        assert_eq!(result.usage.input, 1, "per-run usage is untouched");
    }

    #[test]
    fn a_result_without_model_usage_has_no_session_usage() {
        let mut parser = ClaudeCodeParser::default();

        for line in [
            r#"{"type":"result","is_error":false}"#,
            r#"{"type":"result","is_error":false,"modelUsage":null}"#,
            r#"{"type":"result","is_error":false,"modelUsage":{}}"#,
        ] {
            let events = parse(&mut parser, line);
            assert!(
                matches!(events.as_slice(), [AgentEvent::Completed(r)] if r.session_usage.is_none()),
                "{line}"
            );
        }
    }

    #[test]
    fn tool_progress_lines_yield_nothing() {
        let mut parser = ClaudeCodeParser::default();

        let events = parse(
            &mut parser,
            r#"{"type":"tool_progress","tool_use_id":"t1-heartbeat-1","tool_name":"mcp__briareu__ask_leader","elapsed_time_seconds":30}"#,
        );

        assert!(events.is_empty());
    }

    #[test]
    fn a_rejection_for_an_unknown_call_is_still_reported() {
        let mut parser = ClaudeCodeParser::default();

        let events = parse(
            &mut parser,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t9","is_error":true,"content":"denied"}]},"tool_result_meta":[{"id":"t9","permission_decision":{"decision":"reject"}}]}"#,
        );

        assert_eq!(
            events[1],
            AgentEvent::PermissionDenied {
                call_id: Some("t9".into()),
                tool: "unknown".into(),
                summary: "unknown".into(),
            }
        );
    }

    // ---- the guard (spec 7.2, 7.3, 8) -----------------------------------------------------

    fn disallowed(spec: &LaunchSpec) -> Vec<&str> {
        spec.args
            .iter()
            .filter_map(|arg| arg.strip_prefix("--disallowedTools="))
            .collect()
    }

    #[test]
    fn the_remote_deny_rules_go_away_with_the_opt_in_and_the_shared_ones_stay() {
        let mut request = worker("brief", "/tmp/wt-r");
        request.guard.as_mut().unwrap().allow_remotes = true;

        let spec = launch(&request);

        assert_eq!(
            disallowed(&spec),
            [
                "Bash(git update-ref *)",
                "Bash(git worktree *)",
                "Bash(git symbolic-ref *)"
            ]
        );
    }

    #[test]
    fn a_leader_gets_no_guard_settings_or_rules() {
        let mut request = leader_request();
        request.guard = Some(guard());

        let spec = launch(&request);

        assert!(disallowed(&spec).is_empty());
        assert!(!spec.args.iter().any(|arg| arg.starts_with("--settings")));
        assert!(ClaudeCodeAdapter::new().settings_file(&request).is_none());
    }

    #[test]
    fn a_worker_without_a_guard_is_refused() {
        let request = LaunchRequest::new("brief", "/tmp/wt-n");

        assert_eq!(
            ClaudeCodeAdapter::new().launch_spec(&request),
            Err(LaunchError::WorkerWithoutGuard)
        );
    }

    #[test]
    fn a_guard_with_an_empty_field_is_refused() {
        let adapter = ClaudeCodeAdapter::new();
        for (field, edit) in [
            (
                "guard.hook_url",
                (|g: &mut GuardAttachment| g.hook_url.clear()) as fn(&mut _),
            ),
            ("guard.bearer_token", |g| g.bearer_token = " ".into()),
            ("guard.settings_path", |g| g.settings_path = PathBuf::new()),
        ] {
            let mut request = worker("brief", "/tmp/wt-g");
            edit(request.guard.as_mut().unwrap());
            assert_eq!(
                adapter.launch_spec(&request),
                Err(LaunchError::Empty { field })
            );
        }
    }

    #[test]
    fn bypass_without_a_sandbox_is_refused() {
        let mut request = bypass_request();
        request.sandbox = None;

        assert_eq!(
            ClaudeCodeAdapter::new().launch_spec(&request),
            Err(LaunchError::BypassWithoutSandbox)
        );
    }

    #[test]
    fn invalid_environment_names_are_refused_and_valid_ones_reach_the_spec() {
        let adapter = ClaudeCodeAdapter::new();
        for name in ["", "A=B", "A\0B"] {
            let mut request = worker("brief", "/tmp/wt-e");
            request.env = vec![(name.to_owned(), "v".into())];
            assert_eq!(
                adapter.launch_spec(&request),
                Err(LaunchError::InvalidEnv { name: name.into() })
            );
        }
        let mut request = worker("brief", "/tmp/wt-e");
        request.env = vec![("TMPDIR".into(), "/t/a/b".into())];
        assert_eq!(
            launch(&request).env,
            [("TMPDIR".to_owned(), "/t/a/b".to_owned())]
        );
    }

    #[test]
    fn accept_edits_settings_have_the_hooks_and_the_write_block_but_no_sandbox() {
        let settings = settings_of(&worker("brief", "/tmp/wt-s"));

        assert_eq!(settings["disableAllHooks"], false);
        assert_eq!(
            settings["permissions"]["blockWritesOutsideWorkingDirectories"],
            true
        );
        assert!(settings.get("sandbox").is_none());
        let hooks = &settings["hooks"];
        for (event, route, on_failure) in [
            ("PreToolUse", "pre-tool-use", "block"),
            ("PostToolUse", "post-tool-use", "continue"),
            ("PostToolUseFailure", "post-tool-use", "continue"),
        ] {
            let entry = &hooks[event][0];
            assert_eq!(entry["matcher"], "Bash", "{event}");
            let hook = &entry["hooks"][0];
            assert_eq!(hook["type"], "http");
            assert_eq!(hook["url"], format!("http://127.0.0.1:4711/hooks/{route}"));
            assert_eq!(hook["headers"]["Authorization"], "Bearer hook-secret");
            assert_eq!(hook["timeout"], 10);
            assert_eq!(hook["onFailure"], on_failure);
        }
    }

    #[test]
    fn a_trailing_slash_on_the_hook_url_does_not_double() {
        let mut request = worker("brief", "/tmp/wt-t");
        request.guard.as_mut().unwrap().hook_url = "http://127.0.0.1:4711/hooks/".into();

        let settings = settings_of(&request);

        assert_eq!(
            settings["hooks"]["PreToolUse"][0]["hooks"][0]["url"],
            "http://127.0.0.1:4711/hooks/pre-tool-use"
        );
    }

    #[test]
    fn bypass_settings_carry_the_sandbox_with_the_deny_list_and_no_domain_rules() {
        let settings = settings_of(&bypass_request());

        let sandbox = &settings["sandbox"];
        assert_eq!(sandbox["enabled"], true);
        assert_eq!(sandbox["failIfUnavailable"], true);
        assert_eq!(sandbox["allowUnsandboxedCommands"], false);
        assert_eq!(sandbox["autoAllowBashIfSandboxed"], true);
        assert_eq!(
            sandbox["filesystem"]["allowWrite"],
            serde_json::json!(["/home/u/.npm"])
        );
        assert_eq!(
            sandbox["filesystem"]["denyWrite"],
            serde_json::json!(["/repo/.git/HEAD", "/repo/.git/packed-refs"])
        );
        // Decision 2: in bypass the proxy lets unlisted hosts through, so nothing narrows them.
        let text = settings.to_string();
        for forbidden in [
            "allowedDomains",
            "strictAllowlist",
            "allowManagedDomainsOnly",
        ] {
            assert!(!text.contains(forbidden), "{forbidden}");
        }
        assert!(sandbox.get("excludedCommands").is_none());
        assert_eq!(
            settings["permissions"]["blockWritesOutsideWorkingDirectories"],
            true
        );
    }

    #[test]
    fn the_remote_commands_leave_the_sandbox_only_with_the_opt_in() {
        let mut request = bypass_request();
        request.guard.as_mut().unwrap().allow_remotes = true;
        request.sandbox.as_mut().unwrap().exclude_remote_commands = true;

        let settings = settings_of(&request);

        assert_eq!(
            settings["sandbox"]["excludedCommands"],
            serde_json::json!([
                "git push *",
                "git pull *",
                "git fetch *",
                "git clone *",
                "git ls-remote *",
                "git submodule *"
            ])
        );
    }

    #[test]
    fn a_sandbox_on_an_accept_edits_request_is_not_written() {
        let mut request = worker("brief", "/tmp/wt-x");
        request.sandbox = Some(SandboxSpec::default());

        assert!(settings_of(&request).get("sandbox").is_none());
    }

    #[test]
    fn the_isolation_flags_stay_with_a_guard() {
        for request in [worker("b", "/tmp/w"), bypass_request()] {
            let spec = launch(&request);
            for flag in [
                "--setting-sources=project",
                "--strict-mcp-config",
                "--permission-prompts=none",
            ] {
                assert!(spec.args.contains(&flag.to_owned()), "{flag}");
            }
        }
    }

    #[test]
    fn the_bypass_launch_names_its_settings_file_and_the_mode() {
        let spec = launch(&bypass_request());

        assert!(
            spec.args
                .contains(&"--permission-mode=bypassPermissions".to_owned())
        );
        assert!(
            spec.args
                .contains(&"--settings=/data/run/w-1.settings.json".to_owned())
        );
    }

    #[test]
    fn the_version_floor_is_the_one_of_the_write_block() {
        assert_eq!(ClaudeCodeAdapter::new().minimum_version(), Some("2.1.314"));
        assert!(!crate::adapter::version_is_older(
            "2.1.314",
            MIN_CLI_VERSION
        ));
        assert!(crate::adapter::version_is_older("2.1.313", MIN_CLI_VERSION));
        assert!(crate::adapter::version_is_older("2.0.999", MIN_CLI_VERSION));
        assert!(!crate::adapter::version_is_older(
            "2.1.325",
            MIN_CLI_VERSION
        ));
        assert!(!crate::adapter::version_is_older("3.0.0", MIN_CLI_VERSION));
        assert!(!crate::adapter::version_is_older(
            "2.1.314-beta.1",
            MIN_CLI_VERSION
        ));
        // A version nobody can read is not "older": the runner cannot tell.
        assert!(!crate::adapter::version_is_older(
            "unknown",
            MIN_CLI_VERSION
        ));
        assert!(!crate::adapter::version_is_older("", MIN_CLI_VERSION));
    }

    #[test]
    fn the_guard_debug_output_hides_the_token() {
        assert!(!format!("{:?}", guard()).contains("hook-secret"));
    }
}
