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
//! - `init` also lists what the session loaded (`skills`, `agents`, `plugins`, `mcp_servers`);
//!   it becomes `ConfigLoaded` right after `SessionStarted`. A multi-turn session prints one
//!   `init` per turn, so the newest report holds the settled MCP states.
//! - Lines of a subagent carry `parent_tool_use_id`, the id of the `Agent` call that spawned
//!   it (`init` lists that tool as `Task`, the `tool_use` block names it `Agent`).
//!   `system/task_started` and `system/task_updated` for a `local_agent` task become
//!   `Subagent`; `task_progress`, `task_notification` and `background_tasks_changed` are ignored.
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
    AgentAdapter, AgentRole, ConfigSource, GuardAttachment, LaunchError, LaunchRequest, LaunchSpec,
    McpAttachment, ParseError, PermissionMode, Provider, SandboxSpec, StreamParser,
};
use crate::event::{
    AgentEvent, ErrorCategory, FileChange, LoadedConfig, LoadedMcpServer, LoadedPlugin, McpOrigin,
    McpState, PermissionDenial, RunResult, SubagentStatus, TokenUsage,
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

/// The tool groups of a Mine launch, classified against Claude Code 2.1.326 (the 31 tools its
/// `-p` mode offers, see `docs/concepts/agent-cli-contracts.md`). A tool is an orchestration tool
/// when it starts, schedules, messages or stops work outside the agent's own session; a command
/// or edit tool when it changes files or runs a program. `--tools` ignores unknown names, so the
/// groups keep names this CLI or platform does not offer, and a tool a newer CLI adds is not
/// offered until it is classified here (fail closed).
///
/// Read-only base of every Mine agent.
pub const BASE_TOOLS: &[&str] = &["Read", "Glob", "Grep"];

/// Tools that change files or run a program. Workers get them; the leader never does and they are
/// denied by rule for it. `PowerShell` is listed on every platform (an unknown name is ignored).
pub const COMMAND_AND_EDIT_TOOLS: &[&str] = &[
    "Bash",
    "Edit",
    "Write",
    "NotebookEdit",
    "Monitor",
    "PowerShell",
];

/// Tools every Mine agent gets: skills, web, task lists, notifications, the subagent tool.
pub const MINE_TOOLS: &[&str] = &[
    "Agent",
    "Skill",
    "ToolSearch",
    "WaitForMcpServers",
    "ListMcpResourcesTool",
    "ReadMcpResourceTool",
    "WebFetch",
    "WebSearch",
    "LSP",
    "TodoWrite",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskUpdate",
    "EnterPlanMode",
    "ExitPlanMode",
    "EndConversation",
    "PushNotification",
    "SendUserFile",
    "Artifact",
    "SendFeedback",
    "ShareOnboardingGuide",
    "ReportFindings",
    "DesignSync",
    // `AskUserQuestion` is not offered in `-p` (task 1, item 8): it stays here, ignored, and the
    // re-verification list checks it is still absent.
    "AskUserQuestion",
];

/// Tools that start, schedule, message or stop work outside the agent's own session. Never
/// offered and denied by rule, for workers and the leader.
pub const ORCHESTRATION_TOOLS: &[&str] = &[
    "EnterWorktree",
    "ExitWorktree",
    "CronCreate",
    "CronDelete",
    "CronList",
    "ScheduleWakeup",
    "RemoteTrigger",
    "SendMessage",
    "ListAgents",
    "TaskStop",
    "Workflow",
];

/// Tools that wait for a person's answer in a headless run. Empty: `AskUserQuestion` is not
/// offered in `-p`. If a newer CLI offers it and it waits, it moves here (never offered, denied).
pub const NEEDS_A_PERSON_TOOLS: &[&str] = &[];

/// The CLI's built-in agents (`init` lists them even in an isolated session), as recorded in
/// Claude Code 2.1.326. The subagent gate allows these names without a definition file.
pub const BUILTIN_AGENTS: &[&str] = &[
    "claude",
    "Explore",
    "general-purpose",
    "Plan",
    "statusline-setup",
];

/// The hook matcher of a Mine worker's command tools.
const MINE_COMMAND_MATCHER: &str = "Bash|Monitor|PowerShell";

/// The hook matcher of the subagent tool (the subagent gate).
const SUBAGENT_MATCHER: &str = "Agent|Task";

/// Set on every Mine launch, in the process environment and the settings file's `env` block: a
/// background subagent would outlive its turn's `result` in multi-turn input.
const BACKGROUND_TASKS_ENV: (&str, &str) = ("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1");

/// The loopback hosts kept reachable when the hook endpoint cannot be read from its URL.
const LOOPBACK_HOSTS: &[&str] = &["127.0.0.1", "localhost"];

/// The `sandbox.network.allowedDomains` entries that keep Briareu's hook server reachable when a
/// user's sandbox is on: only its `host:port` (the CLI narrows a user sandbox to that one
/// loopback port, probed on 2.1.327), so no other local service becomes reachable from the
/// worker's commands. A URL whose authority cannot be read falls back to the two loopback hosts.
fn hook_domains(hook_url: &str) -> Vec<String> {
    let authority = hook_url
        .split_once("://")
        .map(|(_, rest)| rest)
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .filter(|authority| {
            !authority.is_empty() && !authority.contains('@') && !authority.contains(' ')
        });
    match authority {
        Some(authority) => vec![authority.to_owned()],
        None => LOOPBACK_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect(),
    }
}

/// The `--tools` list of a Mine agent: the groups it gets, deduplicated, in a fixed order.
pub fn mine_tools(role: AgentRole) -> Vec<&'static str> {
    let mut groups: Vec<&[&str]> = vec![BASE_TOOLS];
    if role == AgentRole::Worker {
        groups.push(COMMAND_AND_EDIT_TOOLS);
    }
    groups.push(MINE_TOOLS);
    dedup_groups(&groups)
}

/// The tools a Mine agent is denied by rule: the groups it does not get.
pub fn mine_disallowed_tools(role: AgentRole) -> Vec<&'static str> {
    disallowed_from(role, NEEDS_A_PERSON_TOOLS)
}

fn disallowed_from(role: AgentRole, needs_a_person: &'static [&'static str]) -> Vec<&'static str> {
    let mut groups: Vec<&[&str]> = Vec::new();
    if role == AgentRole::Leader {
        groups.push(COMMAND_AND_EDIT_TOOLS);
    }
    groups.push(ORCHESTRATION_TOOLS);
    groups.push(needs_a_person);
    dedup_groups(&groups)
}

fn dedup_groups(groups: &[&[&'static str]]) -> Vec<&'static str> {
    let mut tools: Vec<&'static str> = Vec::new();
    for tool in groups.iter().flat_map(|group| group.iter().copied()) {
        if !tools.contains(&tool) {
            tools.push(tool);
        }
    }
    tools
}

/// Other tools that run a command line. A call to one of them with a `command` input is a
/// [`AgentEvent::Command`], so the stream watch and the observer cover it like `Bash`.
const COMMAND_TOOLS: &[&str] = &["Monitor", "PowerShell"];

/// Names the subagent call goes by: `init` lists `Task`, the `tool_use` block says `Agent`.
pub const SUBAGENT_TOOLS: &[&str] = &["Agent", "Task"];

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
        let mine = request.config_source == ConfigSource::Mine;
        let tools = if mine {
            mine_tools(request.role).join(",")
        } else if leader {
            LEADER_TOOLS.join(",")
        } else {
            WORKER_TOOLS.join(",")
        };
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
        ];
        if mine {
            // The user's own settings, skills, agents, plugins and MCP servers load too; the
            // main checkout's `settings.local.json` loads whatever this says.
            args.push("--setting-sources=user,project,local".to_owned());
        } else {
            // Only the repository's own settings: the user's global hooks, plugins and MCP
            // servers must not run inside agents.
            args.push("--setting-sources=project".to_owned());
            args.push("--strict-mcp-config".to_owned());
        }
        args.extend([
            // Nobody answers permission prompts yet, so anything that would prompt is denied
            // (and reported in the result) instead of blocking the run.
            "--permission-prompts=none".to_owned(),
            format!("--tools={tools}"),
            format!("--permission-mode={}", permission_mode_arg(permission_mode)),
        ]);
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
        // A tool outside the agent's groups stays out even when a subagent or a plugin names it.
        if mine {
            for tool in mine_disallowed_tools(request.role) {
                args.push(format!("--disallowedTools={tool}"));
            }
        }
        // The command guard: settings file (hooks, write block, sandbox) and deny rules, all on
        // the command line, which ranks above the user's own settings (spec 7.4). An Isolated
        // leader has no shell and takes none; a Mine leader takes the settings file for its
        // `Agent` hook, with no git rules (it has no shell).
        if let Some(guard) = &request.guard
            && (!leader || mine)
        {
            args.push(format!("--settings={}", guard.settings_path.display()));
            if !leader {
                for rule in deny_rules(guard.allow_remotes) {
                    args.push(format!("--disallowedTools={rule}"));
                }
            }
        }

        let mut env = request.env.clone();
        if mine {
            let (name, value) = BACKGROUND_TASKS_ENV;
            env.retain(|(key, _)| key != name);
            env.push((name.to_owned(), value.to_owned()));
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
            env,
        })
    }

    fn settings_file(&self, request: &LaunchRequest) -> Option<String> {
        let mine = request.config_source == ConfigSource::Mine;
        let guard = request.guard.as_ref()?;
        let value = if request.role == AgentRole::Leader {
            if !mine {
                return None;
            }
            leader_settings(guard)
        } else {
            let sandbox = (request.permission_mode == PermissionMode::BypassPermissions)
                .then_some(request.sandbox.as_ref())
                .flatten();
            settings(guard, sandbox, mine)
        };
        // A serialized `Value` always succeeds.
        serde_json::to_string(&value).ok()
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

    fn mcp_tool_name(&self, server: &str, tool: &str) -> Option<String> {
        Some(format!("mcp__{server}__{tool}"))
    }

    fn supports_leader(&self) -> bool {
        true
    }

    fn supports_user_config(&self) -> bool {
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
/// No `strictAllowlist` or `allowManagedDomainsOnly`: in bypass the sandbox's proxy lets unlisted
/// hosts through without asking, so installs and `curl` work (spec 8.1). A `mine` worker (it loads
/// the user's configuration) also gets the matcher of every command tool, the `Agent` gate, the
/// background-task variable in `env` (it beats the user's own settings) and the hook host in
/// `sandbox.network.allowedDomains`, so a user's `sandbox.enabled: true` cannot block the hooks.
fn settings(guard: &GuardAttachment, sandbox: Option<&SandboxSpec>, mine: bool) -> Value {
    let base = guard.hook_url.trim_end_matches('/');
    let entry = |matcher: &str, route: &str, on_failure: &str| {
        serde_json::json!({
            "matcher": matcher,
            "hooks": [{
                "type": "http",
                "url": format!("{base}/{route}"),
                "headers": { "Authorization": format!("Bearer {}", guard.bearer_token) },
                "timeout": HOOK_TIMEOUT_SECS,
                "onFailure": on_failure,
            }],
        })
    };
    let command_matcher = if mine {
        MINE_COMMAND_MATCHER
    } else {
        SHELL_TOOL
    };
    let hook = |route: &str, on_failure: &str| {
        serde_json::json!([entry(command_matcher, route, on_failure)])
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
    if mine {
        settings["hooks"]["PreToolUse"]
            .as_array_mut()
            .expect("PreToolUse is an array")
            .push(entry(SUBAGENT_MATCHER, "pre-tool-use", "block"));
        settings["env"] = background_env();
    }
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
    if mine {
        // Only the hook endpoint's `host:port`: a user's sandbox then reaches nothing else on
        // loopback. It does not narrow Briareu's own bypass sandbox, where the proxy lets unlisted
        // hosts through (task 17, item 5; the round-two probe, item 5).
        settings["sandbox"]["network"] =
            serde_json::json!({ "allowedDomains": hook_domains(&guard.hook_url) });
    }
    settings
}

/// The settings file of a Mine leader: only the `Agent` gate, the background-task variable and
/// no other hook, write block or sandbox (it has no command or edit tool).
fn leader_settings(guard: &GuardAttachment) -> Value {
    let base = guard.hook_url.trim_end_matches('/');
    serde_json::json!({
        "disableAllHooks": false,
        "hooks": {
            "PreToolUse": [{
                "matcher": SUBAGENT_MATCHER,
                "hooks": [{
                    "type": "http",
                    "url": format!("{base}/pre-tool-use"),
                    "headers": { "Authorization": format!("Bearer {}", guard.bearer_token) },
                    "timeout": HOOK_TIMEOUT_SECS,
                    "onFailure": "block",
                }],
            }],
        },
        "env": background_env(),
    })
}

fn background_env() -> Value {
    let (name, value) = BACKGROUND_TASKS_ENV;
    serde_json::json!({ name: value })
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
    /// Subagent task id to the id of the `Agent` call that spawned it.
    subagent_tasks: HashMap<String, String>,
}

#[derive(Debug)]
struct CallInfo {
    tool: String,
    summary: String,
    /// The call's input, kept for subagent calls so `task_started` can fall back on it.
    input: Option<Value>,
}

/// What a call targets, for people: the command for the shell tool, the path for file tools,
/// otherwise the tool name.
fn call_summary(tool: &str, input: &Value) -> String {
    let field = if tool == SHELL_TOOL || COMMAND_TOOLS.contains(&tool) {
        input.get("command")
    } else if SUBAGENT_TOOLS.contains(&tool) {
        input.get("description")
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
            ("system", "task_started") => {
                let task: TaskStartedLine = decode("system/task_started", value)?;
                Ok(self.on_task_started(task))
            }
            ("system", "task_updated") => {
                let task: TaskUpdatedLine = decode("system/task_updated", value)?;
                Ok(self.on_task_updated(task))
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
        let config = LoadedConfig {
            skills: init.skills,
            agents: init.agents,
            plugins: init.plugins.into_iter().map(LoadedPlugin::from).collect(),
            mcp_servers: init
                .mcp_servers
                .into_iter()
                .map(LoadedMcpServer::from)
                .collect(),
        };
        vec![
            AgentEvent::SessionStarted {
                session_id: init.session_id,
                model: init.model,
                tools: init.tools,
                cli_version: init.claude_code_version,
            },
            AgentEvent::ConfigLoaded { config },
        ]
    }

    fn on_task_started(&mut self, task: TaskStartedLine) -> Vec<AgentEvent> {
        let Some(call_id) = task.tool_use_id else {
            return Vec::new();
        };
        let is_subagent = match task.task_type.as_deref() {
            Some(kind) => kind == "local_agent",
            None => {
                task.subagent_type.is_some()
                    || self
                        .calls
                        .get(&call_id)
                        .is_some_and(|call| SUBAGENT_TOOLS.contains(&call.tool.as_str()))
            }
        };
        if !is_subagent {
            return Vec::new();
        }
        let recorded = self
            .calls
            .get(&call_id)
            .and_then(|call| call.input.as_ref());
        let from_call = |key: &str| {
            recorded
                .and_then(|input| input.get(key))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let agent = task.subagent_type.or_else(|| from_call("subagent_type"));
        let description = task.description.or_else(|| from_call("description"));
        self.subagent_tasks.insert(task.task_id, call_id.clone());
        vec![AgentEvent::Subagent {
            call_id,
            agent,
            description,
            status: SubagentStatus::Started,
            message: None,
        }]
    }

    fn on_task_updated(&mut self, task: TaskUpdatedLine) -> Vec<AgentEvent> {
        let Some(call_id) = self.subagent_tasks.get(&task.task_id).cloned().or_else(|| {
            task.tool_use_id.filter(|id| {
                self.calls
                    .get(id)
                    .is_some_and(|call| SUBAGENT_TOOLS.contains(&call.tool.as_str()))
            })
        }) else {
            return Vec::new();
        };
        let status = match task.patch.status.as_deref() {
            Some("completed") => SubagentStatus::Finished,
            Some("failed" | "killed" | "cancelled") => SubagentStatus::Failed,
            _ => return Vec::new(),
        };
        vec![AgentEvent::Subagent {
            call_id,
            agent: None,
            description: None,
            status,
            message: task.patch.error,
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

        let parent_call_id = line.parent_tool_use_id;
        let mut events = Vec::new();
        for block in message.content {
            match block {
                AssistantBlock::Text { text } if !text.trim().is_empty() => {
                    events.push(AgentEvent::Message {
                        text,
                        parent_call_id: parent_call_id.clone(),
                    });
                }
                AssistantBlock::ToolUse { id, name, input } => {
                    let summary = call_summary(&name, &input);
                    let command = input.get("command").and_then(Value::as_str);
                    let is_command = name == SHELL_TOOL
                        || (COMMAND_TOOLS.contains(&name.as_str()) && command.is_some());
                    let kept_input = SUBAGENT_TOOLS
                        .contains(&name.as_str())
                        .then(|| input.clone());
                    if is_command {
                        events.push(AgentEvent::Command {
                            call_id: id.clone(),
                            command: command.unwrap_or_default().to_owned(),
                            parent_call_id: parent_call_id.clone(),
                        });
                    } else {
                        events.push(AgentEvent::ToolCall {
                            call_id: id.clone(),
                            tool: name.clone(),
                            input,
                            parent_call_id: parent_call_id.clone(),
                        });
                    }
                    self.calls.insert(
                        id,
                        CallInfo {
                            tool: name,
                            summary,
                            input: kept_input,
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
        let parent_call_id = line.parent_tool_use_id;
        let file_change = match (results.as_slice(), &line.tool_use_result) {
            ([(call_id, false, _)], Some(details)) => {
                self.file_change(call_id, details, parent_call_id.clone())
            }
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
                parent_call_id: parent_call_id.clone(),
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

    fn file_change(
        &self,
        call_id: &str,
        details: &Value,
        parent_call_id: Option<String>,
    ) -> Option<AgentEvent> {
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
            parent_call_id,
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
    #[serde(default, deserialize_with = "null_as_default")]
    skills: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    agents: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    plugins: Vec<WirePlugin>,
    #[serde(default, deserialize_with = "null_as_default")]
    mcp_servers: Vec<WireMcpServer>,
}

#[derive(Deserialize)]
struct WirePlugin {
    #[serde(default, deserialize_with = "null_as_default")]
    name: String,
    path: Option<String>,
    source: Option<String>,
}

impl From<WirePlugin> for LoadedPlugin {
    fn from(wire: WirePlugin) -> Self {
        let builtin = wire
            .source
            .as_deref()
            .is_some_and(|source| source.ends_with("@builtin"))
            || wire.path.as_deref() == Some("builtin");
        Self {
            name: wire.name,
            builtin,
            path: wire.path.filter(|_| !builtin),
        }
    }
}

#[derive(Deserialize)]
struct WireMcpServer {
    #[serde(default, deserialize_with = "null_as_default")]
    name: String,
    source: Option<String>,
    status: Option<String>,
}

impl From<WireMcpServer> for LoadedMcpServer {
    fn from(wire: WireMcpServer) -> Self {
        let origin = match wire.source.as_deref().unwrap_or_default() {
            "dynamic" => McpOrigin::Launch,
            "user" => McpOrigin::User,
            "project" => McpOrigin::Project,
            "local" => McpOrigin::Local,
            "claudeai" => McpOrigin::Account,
            source if source == "plugin" || source.starts_with("plugin:") => McpOrigin::Plugin,
            source if source.starts_with("managed") || source.starts_with("enterprise") => {
                McpOrigin::Managed
            }
            _ => McpOrigin::Other,
        };
        let status = wire.status.unwrap_or_default();
        let state = match status.as_str() {
            "connected" => McpState::Connected,
            "pending" => McpState::Pending,
            "needs-auth" => McpState::NeedsAuth,
            "failed" => McpState::Failed,
            "disabled" => McpState::Disabled,
            _ => McpState::Other,
        };
        Self {
            name: wire.name,
            origin,
            state,
            status,
        }
    }
}

#[derive(Deserialize)]
struct TaskStartedLine {
    task_id: String,
    tool_use_id: Option<String>,
    task_type: Option<String>,
    subagent_type: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize)]
struct TaskUpdatedLine {
    task_id: String,
    tool_use_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    patch: TaskPatch,
}

#[derive(Deserialize, Default)]
struct TaskPatch {
    status: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct AssistantLine {
    message: AssistantMessage,
    #[serde(default, deserialize_with = "null_as_default")]
    is_api_error_message: bool,
    error: Option<String>,
    parent_tool_use_id: Option<String>,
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
    parent_tool_use_id: Option<String>,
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
        // `permission_denials` names the subagent call `Task` (the `init` name) while its
        // `tool_use` block, the hook and the live denial say `Agent`; `tool_use_id` is the
        // Agent call's id either way. One name keeps the live and the final lists equal.
        let tool = if SUBAGENT_TOOLS.contains(&tool.as_str()) {
            SUBAGENT_TOOLS[0].to_owned()
        } else {
            tool
        };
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

    #[test]
    fn claude_code_names_mcp_tools_by_server_and_tool() {
        assert_eq!(
            ClaudeCodeAdapter::default().mcp_tool_name("briareu", "propose_plan"),
            Some("mcp__briareu__propose_plan".to_owned())
        );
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
                parent_call_id: None,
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

    const INIT: &str = r#"{"type":"system","subtype":"init","session_id":"s1","model":"m","tools":["Task","Bash"],"claude_code_version":"2.1.326","cwd":"/w","skills":["a","p:b"],"agents":["Explore"],"plugins":[{"name":"mkt","path":"/m/mkt","source":"mkt@probe-mkt"},{"name":"acct","path":"/m/acct","source":"acct@synced"},{"name":"cc-plugin-x","path":"builtin","source":"cc-plugin-x@builtin"},{"name":"odd","path":"/m/odd","source":"odd@builtin"}],"mcp_servers":[{"name":"briareu","status":"connected","source":"dynamic"},{"name":"u","status":"needs-auth","source":"user"},{"name":"p","status":"pending","source":"project"},{"name":"l","status":"failed","source":"local"},{"name":"plugin:mkt:s","status":"disabled","source":"plugin"},{"name":"claude.ai C","status":"connected","source":"claudeai"},{"name":"m","status":"connected","source":"managed"},{"name":"o","status":"reauthorizing","source":"somewhere"}]}"#;

    fn loaded(events: &[AgentEvent]) -> &LoadedConfig {
        let Some(AgentEvent::ConfigLoaded { config }) = events.get(1) else {
            panic!("ConfigLoaded right after SessionStarted: {events:?}");
        };
        config
    }

    #[test]
    fn init_yields_the_session_then_what_it_loaded() {
        let events = parse(&mut ClaudeCodeParser::default(), INIT);

        assert_eq!(events.len(), 2);
        assert!(
            matches!(&events[0], AgentEvent::SessionStarted { session_id, .. } if session_id == "s1")
        );
        let config = loaded(&events);
        assert_eq!(config.skills, ["a", "p:b"]);
        assert_eq!(config.agents, ["Explore"]);
        let origins: Vec<_> = config
            .mcp_servers
            .iter()
            .map(|s| (s.origin, s.state))
            .collect();
        assert_eq!(
            origins,
            [
                (McpOrigin::Launch, McpState::Connected),
                (McpOrigin::User, McpState::NeedsAuth),
                (McpOrigin::Project, McpState::Pending),
                (McpOrigin::Local, McpState::Failed),
                (McpOrigin::Plugin, McpState::Disabled),
                (McpOrigin::Account, McpState::Connected),
                (McpOrigin::Managed, McpState::Connected),
                (McpOrigin::Other, McpState::Other),
            ]
        );
        assert_eq!(config.mcp_servers[7].status, "reauthorizing");
        assert_eq!(config.mcp_servers[1].status, "needs-auth");
    }

    #[test]
    fn plugins_are_builtin_by_source_or_path_and_keep_their_path_otherwise() {
        let events = parse(&mut ClaudeCodeParser::default(), INIT);

        let plugins: Vec<_> = loaded(&events)
            .plugins
            .iter()
            .map(|p| (p.name.as_str(), p.builtin, p.path.as_deref()))
            .collect();
        assert_eq!(
            plugins,
            [
                ("mkt", false, Some("/m/mkt")),
                ("acct", false, Some("/m/acct")),
                ("cc-plugin-x", true, None),
                ("odd", true, None),
            ]
        );
    }

    #[test]
    fn missing_and_null_lists_are_empty_in_the_loaded_config() {
        let mut parser = ClaudeCodeParser::default();
        let bare = parse(
            &mut parser,
            r#"{"type":"system","subtype":"init","session_id":"s1"}"#,
        );
        let nulls = parse(
            &mut parser,
            r#"{"type":"system","subtype":"init","session_id":"s1","skills":null,"agents":null,"plugins":null,"mcp_servers":null}"#,
        );

        assert_eq!(loaded(&bare), &LoadedConfig::default());
        assert_eq!(loaded(&nulls), &LoadedConfig::default());
    }

    #[test]
    fn every_init_of_a_multi_turn_session_reports_its_own_config() {
        let mut parser = ClaudeCodeParser::default();
        let first = parse(
            &mut parser,
            r#"{"type":"system","subtype":"init","session_id":"s1","mcp_servers":[{"name":"c","status":"pending","source":"claudeai"}]}"#,
        );
        let second = parse(
            &mut parser,
            r#"{"type":"system","subtype":"init","session_id":"s1","mcp_servers":[{"name":"c","status":"connected","source":"claudeai"}]}"#,
        );

        assert_eq!(loaded(&first).mcp_servers[0].state, McpState::Pending);
        assert_eq!(loaded(&second).mcp_servers[0].state, McpState::Connected);
    }

    const STARTED: &str = r#"{"type":"system","subtype":"task_started","task_id":"k1","tool_use_id":"t1","description":"Look around","subagent_type":"user-agent","task_type":"local_agent"}"#;

    #[test]
    fn a_started_subagent_task_yields_subagent_started() {
        let events = parse(&mut ClaudeCodeParser::default(), STARTED);

        assert_eq!(
            events,
            [AgentEvent::Subagent {
                call_id: "t1".into(),
                agent: Some("user-agent".into()),
                description: Some("Look around".into()),
                status: SubagentStatus::Started,
                message: None,
            }]
        );
    }

    #[test]
    fn task_updated_maps_the_patch_status_through_the_task_id() {
        let mut parser = ClaudeCodeParser::default();
        parse(&mut parser, STARTED);

        let finished = parse(
            &mut parser,
            r#"{"type":"system","subtype":"task_updated","task_id":"k1","patch":{"status":"completed","end_time":1}}"#,
        );
        let failed = parse(
            &mut parser,
            r#"{"type":"system","subtype":"task_updated","task_id":"k1","patch":{"status":"failed","error":"boom"}}"#,
        );
        let other = parse(
            &mut parser,
            r#"{"type":"system","subtype":"task_updated","task_id":"k1","patch":{"is_backgrounded":false}}"#,
        );

        assert!(matches!(
            finished.as_slice(),
            [AgentEvent::Subagent { call_id, status: SubagentStatus::Finished, message: None, .. }]
                if call_id == "t1"
        ));
        assert!(matches!(
            failed.as_slice(),
            [AgentEvent::Subagent { status: SubagentStatus::Failed, message: Some(m), .. }]
                if m == "boom"
        ));
        assert!(other.is_empty());
    }

    #[test]
    fn a_subagent_start_falls_back_on_the_agent_call_input() {
        let mut parser = ClaudeCodeParser::default();
        parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Task","input":{"subagent_type":"explorer","description":"d"}}]}}"#,
        );

        let events = parse(
            &mut parser,
            r#"{"type":"system","subtype":"task_started","task_id":"k1","tool_use_id":"t1"}"#,
        );

        assert!(matches!(
            events.as_slice(),
            [AgentEvent::Subagent { agent: Some(a), description: Some(d), .. }]
                if a == "explorer" && d == "d"
        ));
    }

    #[test]
    fn tasks_that_are_not_subagents_and_the_other_task_lines_yield_nothing() {
        let mut parser = ClaudeCodeParser::default();
        let lines = [
            r#"{"type":"system","subtype":"task_started","task_id":"b1","tool_use_id":"t2","task_type":"local_bash","description":"x"}"#,
            r#"{"type":"system","subtype":"task_updated","task_id":"b1","patch":{"status":"completed"}}"#,
            r#"{"type":"system","subtype":"task_progress","task_id":"k1","tool_use_id":"t1","description":"x"}"#,
            r#"{"type":"system","subtype":"task_notification","task_id":"k1","status":"completed","summary":"s"}"#,
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#,
        ];

        for line in lines {
            assert!(parse(&mut parser, line).is_empty(), "{line}");
        }
    }

    #[test]
    fn parent_tool_use_id_becomes_parent_call_id_on_each_event_kind() {
        let mut parser = ClaudeCodeParser::default();
        parse(
            &mut parser,
            r#"{"type":"system","subtype":"init","session_id":"s1","cwd":"/w"}"#,
        );

        let assistant = parse(
            &mut parser,
            r#"{"type":"assistant","parent_tool_use_id":"p1","message":{"id":"m1","content":[{"type":"text","text":"hi"},{"type":"tool_use","id":"c1","name":"Bash","input":{"command":"ls"}},{"type":"tool_use","id":"c2","name":"Write","input":{"file_path":"/w/a"}}]}}"#,
        );
        let user = parse(
            &mut parser,
            r#"{"type":"user","parent_tool_use_id":"p1","message":{"content":[{"type":"tool_result","tool_use_id":"c2","content":"ok"}]},"tool_use_result":{"filePath":"/w/a","type":"create"}}"#,
        );

        let parents: Vec<_> = assistant
            .iter()
            .chain(&user)
            .map(|event| match event {
                AgentEvent::Message { parent_call_id, .. }
                | AgentEvent::Command { parent_call_id, .. }
                | AgentEvent::ToolCall { parent_call_id, .. }
                | AgentEvent::ToolResult { parent_call_id, .. }
                | AgentEvent::FileChanged { parent_call_id, .. } => parent_call_id.as_deref(),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(parents, [Some("p1"); 5]);
    }

    #[test]
    fn events_of_the_agent_itself_have_no_parent() {
        let mut parser = ClaudeCodeParser::default();

        let events = parse(
            &mut parser,
            r#"{"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"text","text":"hi"},{"type":"tool_use","id":"c1","name":"Read","input":{}}]}}"#,
        );

        assert!(events.iter().all(|event| {
            serde_json::to_value(event)
                .unwrap()
                .get("parent_call_id")
                .is_none()
        }));
    }

    #[test]
    fn the_subagent_call_is_a_tool_call_under_either_name() {
        for name in SUBAGENT_TOOLS {
            let events = parse(
                &mut ClaudeCodeParser::default(),
                &format!(
                    r#"{{"type":"assistant","message":{{"id":"m","content":[{{"type":"tool_use","id":"t1","name":"{name}","input":{{"prompt":"p"}}}}]}}}}"#
                ),
            );

            assert!(
                matches!(&events[0], AgentEvent::ToolCall { tool, .. } if tool == name),
                "{events:?}"
            );
        }
        assert_eq!(SUBAGENT_TOOLS, ["Agent", "Task"]);
    }

    #[test]
    fn monitor_and_powershell_with_a_command_are_commands_and_otherwise_tool_calls() {
        let mut parser = ClaudeCodeParser::default();
        let calls = parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"m1","name":"Monitor","input":{"command":"tail -f x","description":"d"}},{"type":"tool_use","id":"m2","name":"Monitor","input":{"url":"ws://x"}},{"type":"tool_use","id":"p1","name":"PowerShell","input":{"command":"Get-Date"}},{"type":"tool_use","id":"p2","name":"PowerShell","input":{}}]}}"#,
        );

        assert!(
            matches!(&calls[0], AgentEvent::Command { call_id, command, .. } if call_id == "m1" && command == "tail -f x")
        );
        assert!(matches!(&calls[1], AgentEvent::ToolCall { tool, .. } if tool == "Monitor"));
        assert!(matches!(&calls[2], AgentEvent::Command { command, .. } if command == "Get-Date"));
        assert!(matches!(&calls[3], AgentEvent::ToolCall { tool, .. } if tool == "PowerShell"));
    }

    #[test]
    fn call_summary_reads_the_command_of_the_three_command_tools() {
        let input = serde_json::json!({ "command": "x --y" });

        for tool in ["Bash", "Monitor", "PowerShell"] {
            assert_eq!(call_summary(tool, &input), "x --y");
        }
        assert_eq!(call_summary("Read", &input), "Read");
        let agent = serde_json::json!({ "description": "probe", "prompt": "p" });
        assert_eq!(call_summary("Agent", &agent), "probe");
        assert_eq!(call_summary("Task", &agent), "probe");
    }

    #[test]
    fn every_result_line_yields_a_completed() {
        let mut parser = ClaudeCodeParser::default();
        let line = |cost: f64| {
            format!(
                r#"{{"type":"result","subtype":"success","is_error":false,"result":"r","session_id":"s1","total_cost_usd":{cost},"usage":{{}}}}"#
            )
        };

        let first = parse(&mut parser, &line(0.1));
        let second = parse(&mut parser, &line(0.3));

        let cost = |events: &[AgentEvent]| match events {
            [AgentEvent::Completed(result)] => result.cost_usd,
            other => panic!("one Completed: {other:?}"),
        };
        assert_eq!(cost(&first), Some(0.1));
        assert_eq!(cost(&second), Some(0.3));
    }

    #[test]
    fn a_task_denial_is_attributed_to_the_agent_call_like_the_live_one() {
        let mut parser = ClaudeCodeParser::default();
        parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"t1","name":"Agent","input":{"description":"probe","subagent_type":"x"}}]}}"#,
        );
        let live = parse(
            &mut parser,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"refused"}]},"tool_result_meta":[{"id":"t1","permission_decision":{"decision":"reject"}}]}"#,
        );
        let end = parse(
            &mut parser,
            r#"{"type":"result","subtype":"success","is_error":false,"permission_denials":[{"tool_name":"Task","tool_use_id":"t1","tool_input":{"description":"probe","subagent_type":"x"}}]}"#,
        );

        let AgentEvent::PermissionDenied {
            call_id,
            tool,
            summary,
        } = &live[1]
        else {
            panic!("{live:?}");
        };
        let AgentEvent::Completed(result) = &end[0] else {
            panic!("{end:?}");
        };
        let denial = &result.permission_denials[0];
        assert_eq!(denial.call_id.as_deref(), Some("t1"));
        assert_eq!(call_id.as_deref(), denial.call_id.as_deref());
        assert_eq!(
            (tool.as_str(), summary.as_str()),
            (denial.tool.as_str(), denial.summary.as_str())
        );
        assert_eq!(denial.tool, "Agent");
        assert!(
            !live
                .iter()
                .any(|event| matches!(event, AgentEvent::Subagent { .. }))
        );
    }

    // ---- Mine launch -------------------------------------------------------------------------

    fn mine(mut request: LaunchRequest) -> LaunchRequest {
        request.config_source = ConfigSource::Mine;
        request
    }

    fn mine_leader() -> LaunchRequest {
        let mut request = mine(leader_request());
        request.guard = Some(guard());
        request
    }

    fn denied_tools(spec: &LaunchSpec) -> Vec<&str> {
        spec.args
            .iter()
            .filter_map(|arg| arg.strip_prefix("--disallowedTools="))
            .collect()
    }

    fn tools_arg(spec: &LaunchSpec) -> Vec<&str> {
        spec.args
            .iter()
            .find_map(|arg| arg.strip_prefix("--tools="))
            .expect("a --tools argument")
            .split(',')
            .collect()
    }

    #[test]
    fn a_mine_worker_loads_user_project_and_local_settings_and_the_users_mcp_servers() {
        let mut request = mine(worker("Add a test", "/tmp/wt-m"));
        request.mcp = Some(mcp());

        let spec = launch(&request);

        assert!(
            spec.args
                .contains(&"--setting-sources=user,project,local".to_owned())
        );
        assert!(!spec.args.contains(&"--setting-sources=project".to_owned()));
        assert!(!spec.args.contains(&"--strict-mcp-config".to_owned()));
        assert!(!spec.args.iter().any(|arg| arg == "--forward-subagent-text"));
        // Briareu's server is still attached and allowed.
        assert!(spec.args.contains(&"--mcp-config=/tmp/mcp.json".to_owned()));
        assert!(
            spec.args
                .contains(&"--allowedTools=mcp__briareu".to_owned())
        );
        assert!(spec.args.contains(&"--permission-prompts=none".to_owned()));
        assert!(
            spec.args
                .contains(&"--permission-mode=acceptEdits".to_owned())
        );
        assert!(
            spec.args
                .contains(&"--settings=/data/run/w-1.settings.json".to_owned())
        );
        assert_eq!(spec.stdin.as_deref(), Some("Add a test"));
    }

    #[test]
    fn a_mine_worker_gets_mine_tools_and_denies_each_orchestration_tool_and_the_git_rules() {
        let spec = launch(&mine(worker("brief", "/tmp/wt-m")));

        assert_eq!(tools_arg(&spec), mine_tools(AgentRole::Worker));
        let denied = denied_tools(&spec);
        let expected: Vec<String> = ORCHESTRATION_TOOLS
            .iter()
            .map(|tool| (*tool).to_owned())
            .chain(deny_rules(false))
            .collect();
        assert_eq!(denied, expected);
        for tool in ["Bash", "Edit", "Write", "Monitor", "Agent", "Skill"] {
            assert!(tools_arg(&spec).contains(&tool), "{tool}");
        }
        for tool in ORCHESTRATION_TOOLS {
            assert!(!tools_arg(&spec).contains(tool), "{tool}");
        }
        // `PowerShell` is listed on every platform.
        assert!(tools_arg(&spec).contains(&"PowerShell"));
    }

    #[test]
    fn a_mine_worker_with_remotes_allowed_drops_only_the_remote_git_rules() {
        let mut request = mine(worker("brief", "/tmp/wt-m"));
        request.guard.as_mut().unwrap().allow_remotes = true;

        let denied = denied_tools(&launch(&request)).join("|");

        assert!(!denied.contains("git push"));
        assert!(denied.contains("git worktree"));
        assert!(denied.contains("Workflow"));
    }

    #[test]
    fn a_mine_leader_has_no_command_or_edit_tool_and_each_is_denied_with_the_orchestration_tools() {
        let spec = launch(&mine_leader());

        let tools = tools_arg(&spec);
        assert_eq!(tools, mine_tools(AgentRole::Leader));
        for tool in COMMAND_AND_EDIT_TOOLS {
            assert!(!tools.contains(tool), "{tool} offered");
        }
        assert!(tools.contains(&"Agent"));
        let expected: Vec<&str> = COMMAND_AND_EDIT_TOOLS
            .iter()
            .chain(ORCHESTRATION_TOOLS)
            .copied()
            .collect();
        assert_eq!(
            denied_tools(&spec),
            expected,
            "no git rules: it has no shell"
        );
        assert!(
            spec.args
                .contains(&"--permission-mode=acceptEdits".to_owned())
        );
        assert!(
            spec.args
                .contains(&"--settings=/data/run/w-1.settings.json".to_owned())
        );
        assert!(
            spec.args
                .contains(&"--setting-sources=user,project,local".to_owned())
        );
        assert!(!spec.args.contains(&"--strict-mcp-config".to_owned()));
        assert!(
            spec.args
                .contains(&"--allowedTools=mcp__briareu".to_owned())
        );
        assert!(spec.args.contains(&"--input-format=stream-json".to_owned()));
        assert!(
            !spec
                .args
                .iter()
                .any(|a| a.starts_with("--allowedTools=Bash"))
        );
    }

    #[test]
    fn a_mine_leader_without_the_guard_is_refused_and_an_isolated_one_never_needs_it() {
        let adapter = ClaudeCodeAdapter::new();

        assert_eq!(
            adapter.launch_spec(&mine(leader_request())),
            Err(LaunchError::LeaderWithoutGuard)
        );
        let mut broken = mine_leader();
        broken.guard.as_mut().unwrap().bearer_token = " ".into();
        assert_eq!(
            adapter.launch_spec(&broken),
            Err(LaunchError::Empty {
                field: "guard.bearer_token"
            })
        );
        assert!(adapter.launch_spec(&leader_request()).is_ok());
    }

    #[test]
    fn every_mine_launch_sets_the_background_variable_and_keeps_the_callers_env() {
        let mut request = mine(worker("brief", "/tmp/wt-m"));
        request.env = vec![
            ("TMPDIR".into(), "/tmp/x".into()),
            ("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS".into(), "0".into()),
        ];
        let want = (
            "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS".to_owned(),
            "1".to_owned(),
        );

        let worker_env = launch(&request).env;
        let leader_env = launch(&mine_leader()).env;

        assert_eq!(
            worker_env,
            [("TMPDIR".to_owned(), "/tmp/x".to_owned()), want.clone()]
        );
        assert_eq!(leader_env, [want]);
        assert!(launch(&worker("b", "/tmp/w")).env.is_empty());
        assert!(launch(&leader_request()).env.is_empty());
    }

    #[test]
    fn a_mine_worker_settings_file_adds_the_agent_gate_the_env_and_the_hook_host() {
        let value = settings_of(&mine(worker("brief", "/tmp/wt-m")));

        let url = "http://127.0.0.1:4711/hooks/pre-tool-use";
        let pre = value["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(pre.len(), 2);
        assert_eq!(pre[0]["matcher"], "Bash|Monitor|PowerShell");
        assert_eq!(pre[1]["matcher"], "Agent|Task");
        assert_eq!(pre[1]["hooks"][0]["url"], url);
        assert_eq!(pre[1]["hooks"][0]["onFailure"], "block");
        assert_eq!(
            pre[1]["hooks"][0]["headers"]["Authorization"],
            "Bearer hook-secret"
        );
        for event in ["PostToolUse", "PostToolUseFailure"] {
            let entries = value["hooks"][event].as_array().unwrap();
            assert_eq!(entries.len(), 1, "{event}");
            assert_eq!(entries[0]["matcher"], "Bash|Monitor|PowerShell", "{event}");
        }
        assert_eq!(
            value["env"],
            serde_json::json!({"CLAUDE_CODE_DISABLE_BACKGROUND_TASKS": "1"})
        );
        // An acceptEdits worker has no sandbox of its own: only the network block is added.
        assert_eq!(
            value["sandbox"],
            serde_json::json!({"network": {"allowedDomains": ["127.0.0.1:4711"]}})
        );
        assert_eq!(
            value["permissions"]["blockWritesOutsideWorkingDirectories"],
            true
        );
        assert_eq!(value["disableAllHooks"], false);
    }

    #[test]
    fn only_the_hook_endpoint_is_listed_and_an_unreadable_url_falls_back_to_loopback() {
        assert_eq!(
            hook_domains("http://127.0.0.1:4711/hooks"),
            ["127.0.0.1:4711"]
        );
        assert_eq!(hook_domains("http://localhost:9/"), ["localhost:9"]);
        assert_eq!(hook_domains("http://[::1]:80/h"), ["[::1]:80"]);
        for bad in ["", "no-scheme", "http:///x", "http://u:p@h:1/x"] {
            assert_eq!(hook_domains(bad), ["127.0.0.1", "localhost"], "{bad}");
        }
    }

    #[test]
    fn a_mine_bypass_worker_merges_the_hook_host_into_its_sandbox_block() {
        let value = settings_of(&mine(bypass_request()));

        assert_eq!(value["sandbox"]["enabled"], true);
        assert_eq!(value["sandbox"]["failIfUnavailable"], true);
        assert_eq!(
            value["sandbox"]["network"]["allowedDomains"],
            serde_json::json!(["127.0.0.1:4711"])
        );
        assert_eq!(
            value["sandbox"]["filesystem"]["allowWrite"],
            serde_json::json!(["/home/u/.npm"])
        );
    }

    #[test]
    fn a_mine_leader_settings_file_has_only_the_agent_gate_and_the_env() {
        let value = settings_of(&mine_leader());

        assert_eq!(
            value,
            serde_json::json!({
                "disableAllHooks": false,
                "hooks": {
                    "PreToolUse": [{
                        "matcher": "Agent|Task",
                        "hooks": [{
                            "type": "http",
                            "url": "http://127.0.0.1:4711/hooks/pre-tool-use",
                            "headers": { "Authorization": "Bearer hook-secret" },
                            "timeout": 10,
                            "onFailure": "block",
                        }],
                    }],
                },
                "env": { "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS": "1" },
            })
        );
    }

    #[test]
    fn isolated_settings_have_no_env_network_block_or_agent_entry() {
        for request in [worker("b", "/tmp/w"), bypass_request()] {
            let value = settings_of(&request);

            assert!(value.get("env").is_none());
            assert!(value["sandbox"].get("network").is_none());
            let pre = value["hooks"]["PreToolUse"].as_array().unwrap();
            assert_eq!(pre.len(), 1);
            assert_eq!(pre[0]["matcher"], "Bash");
        }
        assert!(
            ClaudeCodeAdapter::new()
                .settings_file(&leader_request())
                .is_none()
        );
    }

    #[test]
    fn the_tool_groups_are_disjoint() {
        let groups: [(&str, &[&str]); 5] = [
            ("BASE_TOOLS", BASE_TOOLS),
            ("COMMAND_AND_EDIT_TOOLS", COMMAND_AND_EDIT_TOOLS),
            ("MINE_TOOLS", MINE_TOOLS),
            ("ORCHESTRATION_TOOLS", ORCHESTRATION_TOOLS),
            ("NEEDS_A_PERSON_TOOLS", NEEDS_A_PERSON_TOOLS),
        ];
        let mut seen: HashMap<&str, &str> = HashMap::new();
        for (group, tools) in groups {
            for tool in tools {
                if let Some(other) = seen.insert(tool, group) {
                    panic!("{tool} is in {other} and {group}");
                }
            }
        }
    }

    #[test]
    fn the_subagent_tool_is_in_mine_tools_and_ask_user_question_waits_for_nobody() {
        assert!(MINE_TOOLS.contains(&"Agent"));
        assert!(MINE_TOOLS.contains(&"AskUserQuestion"));
        assert!(NEEDS_A_PERSON_TOOLS.is_empty());
        for role in [AgentRole::Worker, AgentRole::Leader] {
            assert!(!mine_disallowed_tools(role).contains(&"AskUserQuestion"));
        }
    }

    #[test]
    fn a_needs_a_person_tool_is_left_out_of_the_lists_and_denied_for_both_roles() {
        // The shipped group is empty: the wiring is exercised with a test-only one.
        for role in [AgentRole::Worker, AgentRole::Leader] {
            let denied = disallowed_from(role, &["WaitingTool"]);

            assert!(denied.contains(&"WaitingTool"), "{role:?}");
            assert!(!mine_tools(role).contains(&"WaitingTool"));
        }
    }

    #[test]
    fn mine_tools_are_deduplicated_in_a_fixed_order_per_role() {
        let worker = mine_tools(AgentRole::Worker);
        let leader = mine_tools(AgentRole::Leader);

        assert_eq!(&worker[..3], ["Read", "Glob", "Grep"]);
        assert_eq!(&worker[3..9], COMMAND_AND_EDIT_TOOLS);
        assert_eq!(&leader[..3], BASE_TOOLS);
        assert_eq!(&leader[3..], MINE_TOOLS);
        let mut unique = worker.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), worker.len());
    }

    #[test]
    fn the_isolated_launch_never_names_a_mine_tool_or_a_tool_deny_rule() {
        let worker_spec = launch(&worker("b", "/tmp/w"));
        let leader_spec = launch(&leader_request());

        assert_eq!(tools_arg(&worker_spec), WORKER_TOOLS);
        assert_eq!(tools_arg(&leader_spec), LEADER_TOOLS);
        assert!(
            denied_tools(&worker_spec)
                .iter()
                .all(|rule| rule.starts_with("Bash(git "))
        );
        assert!(denied_tools(&leader_spec).is_empty());
    }

    #[test]
    fn the_builtin_agents_are_the_five_recorded_ones() {
        assert_eq!(
            BUILTIN_AGENTS,
            [
                "claude",
                "Explore",
                "general-purpose",
                "Plan",
                "statusline-setup"
            ]
        );
    }
}
