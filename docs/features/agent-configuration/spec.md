# Agent configuration: technical design

- **Date:** 2026-11-16
- **Status:** Implemented (2026-12-02)
- **Plan:** [plan.md](plan.md)
- **Implementation log:** [log.md](log.md)
- **Addenda:** [2026-11-16: task 1 results and the user's decisions](#addendum-2026-11-16-task-1-results-and-the-users-decisions); [2026-11-18: hidden Briareu tools fail at init](#addendum-2026-11-18-hidden-briareu-tools-fail-at-init)

## Summary

Each orchestration stores a configuration source for its leader and one for its workers: **Isolated** (today's launch, unchanged byte for byte) or **Mine** (Claude Code loads the user's settings, `CLAUDE.md` files, skills, agents, plugins, hooks, MCP servers and auto memory, as in their terminal, and gets the CLI's terminal tools except its orchestration tools and, for the leader, its editing and shell tools). Every protection stays as today: the explicit permission mode, the allowlist, the guard settings file and deny rules on the command line, the write block, the sandbox for bypass workers, deny and list, the `guard_bypassed` tripwire and the repository check. Each agent reports what it loaded at start, and every view says which source each role uses.

| Layer | Change |
|---|---|
| Core `adapter/` | `ConfigSource` on `LaunchRequest`; `AgentAdapter::supports_user_config`; the Claude Code Mine launch (setting sources, no `--strict-mcp-config`, tool groups, deny rules for the excluded groups, hook matcher for every command tool). |
| Core `event.rs` and the Claude Code parser | `AgentEvent::ConfigLoaded` (skills, agents, plugins, MCP servers with origin and state, from the `init` line), `AgentEvent::Subagent` (from the CLI's task lines), an optional `parent_call_id` on the events a subagent produced, `Monitor` and `PowerShell` calls read as commands. |
| Core `runner.rs`, `orchestrator/guard.rs`, `mcp/hooks.rs` | Briareu's MCP server must be the one an agent reaches (`config_conflict`, a fail-closed backstop); the guard judges `Monitor` and `PowerShell` like `Bash` and re-judges a command a hook rewrote; the private `TMPDIR` length check and the bridge-socket stop also cover Mine workers; a run can print several `result` lines and the last one counts. Addendum 2026-11-16: Briareu's PreToolUse hook on `Agent` refuses subagents defined with `isolation: worktree` (`orchestrator/agent_defs.rs`, new), for Mine workers and the Mine leader. |
| Core `store/` | Migration `0008_agent_configuration.sql`: `orchestrations.workers_config`, `orchestrations.leader_config`, `workers.loaded`, table `preferences`. |
| Core `orchestrator/` | Sources validated, stored at creation, read by every launch (dispatch, rerun, replan, restart); the default sources per role; the repository preflight lists what Mine leaves out. |
| Core `api/` | Inputs, summary, worker view, `app_info` capabilities and defaults, `set_agent_defaults`, two view-time worker hints, ts-rs bindings. |
| `crates/briareu-fake-agent` | Echoes the Mine arguments, replays the new recordings, plays the hooks for `Monitor` steps; addendum 2026-11-16: plays the `Agent` PreToolUse hook for an `agent` step and prints several `result` lines on request. |
| `crates/briareu-cli` | `workers_config` and `leader_config` in the input files, `--workers-config` and `--leader-config` options, `show` prints the sources and what each agent loaded, the live stream prints the new events. |
| `src/` | The Configuration control and the Mine warning on both forms, the Agents section in Settings, the header notice, the list row's hidden text, the inspector's **Loaded** section, subagent and MCP calls in the events. |
| `src-tauri/` | Addendum 2026-11-16: `lib.rs` passes the CLI configuration folder (`CLAUDE_CONFIG_DIR`, else `~/.claude`) as `CoreConfig.claude_config_dir`, like `temp_root`; the new method goes through `api_call`. |

## Background

The plan's rules 1 to 23 and its edge cases are implemented as written. Its open "To verify in the spec" facts are checked with the real CLI by task 1 before the code tasks; the design below states what each one decides, and an item that does not hold is reported with the design change it needs before the tasks that depend on it start (the same rule as apply to my folder, task 2).

**Preliminary probes (specker, 2026-11-16, Claude Code 2.1.326, haiku, about USD 0.30 in total, not recorded as fixtures).** Run in throwaway folders under the session's scratchpad, with an empty `CLAUDE_CONFIG_DIR` holding only a symlink to the credentials, one user skill, one user agent (`tools: Bash, Edit`), and a user-scope MCP server named `briareu` next to `scripts/mcp-probe.py` passed with `--mcp-config`. Task 1 repeats them and records them:

- With `--tools=default` and the isolation flags, the `init` line lists `Task, Bash, CronCreate, CronDelete, CronList, DesignSync, Edit, EnterWorktree, ExitWorktree, ListAgents, Monitor, NotebookEdit, PushNotification, Read, RemoteTrigger, ReportFindings, ScheduleWakeup, SendMessage, Skill, TaskStop, ToolSearch, WebFetch, WebSearch, Workflow, Write` (no `Glob` or `Grep`: the docs say they are absent by default on Linux, macOS and WSL; Briareu names them explicitly, which works). The built-in skills (`deep-research`, `simplify`, ...), agents (`Explore`, `general-purpose`, `Plan`, ...) and plugins (`source: "<name>@builtin"`) are listed even in an isolated session.
- `--tools=...,Agent` is accepted and the `init` line reports the tool as `Task`.
- `init` has `skills`, `agents`, `plugins` (`name`, `path`, `source`) and `mcp_servers` (`name`, `status`, `source`). Sources seen: `dynamic` (the `--mcp-config` server), `user`, `claudeai` (the account's claude.ai connectors, which Mine loads too). States seen: `connected`, `failed`, `pending` (servers connect in the background; the docs list more states).
- **A user-scope server named `briareu` does not replace Briareu's**: the `init` line lists one `briareu`, `source: "dynamic"`, `connected`, and Briareu's tools. Local and project scope were not probed.
- A user subagent whose `tools` are all outside the session's `--tools` is refused before it runs ("would be spawned with zero tools - refusing. Its tools list resolved to nothing: unrecognized [Bash, Edit]"), so `--tools` bounds subagents (rule 12, the case of no overlap).
- **The Agent tool ran the subagent in the background by default** (`system/task_started` with `is_backgrounded: true`, then `task_updated`, `task_notification`, `background_tasks_changed`, all carrying the Agent call's `tool_use_id`; the tool result said "Async agent launched successfully").
- **A Mine context is expensive**: the run that launched the subagent cost USD 0.29 with haiku (311k tokens of cache creation) and overshot `--max-budget-usd=0.10` (`error_max_budget_usd`, exit 1).

What exists today and is reused:

- **Launch** (`adapter/claude_code.rs::launch_spec`): `--setting-sources=project --strict-mcp-config --permission-prompts=none --tools=<role list> --permission-mode=<mode>`, `--allowedTools=Bash(<prefix> *)` per allowlist entry, `--allowedTools=mcp__briareu` and `--mcp-config` when Briareu's server is attached, `--settings=<file>` and the git `--disallowedTools` rules for workers. The leader is fixed to `acceptEdits` and gets no settings file. Manual workers get no MCP attachment: their token serves the hook routes only (`orchestrator/dispatch.rs`), so "Briareu's MCP server is connected to every agent with the same tools per role" (rule 2) means: the leader and leader-mode workers keep their attachment; manual workers have no Briareu tools in either source.
- **Guard** (`orchestrator/guard.rs`, `mcp/hooks.rs`, `git_guard.rs`): HTTP PreToolUse, PostToolUse and PostToolUseFailure hooks with matcher `Bash`; the endpoint answers `deny` or an empty 200, never `allow`; `ToolObserver::bash_result` lets the runner stop a worker whose `Bash` result the hook never saw. Verified on 2026-11-12 with the user's settings loaded (`agent-cli-contracts.md`, item 6): command-line deny rules and Briareu's hook `deny` win over a user `allow` rule and a user hook, `disableAllHooks: false` in `--settings` wins over the user's `true`, and a user hook answering `allow` can approve a command the allowlist would deny.
- **Self-stops** (`runner.rs::StreamWatch`): `cli_too_old` from `session_started`, `sandbox_unavailable` from the bridge-socket text, `guard_bypassed` from the observer.
- **Live row patches** (`live.rs`): the runner turns events into worker row patches written with their entry.
- **Preferences**: appearance is kept by the frontend in `localStorage` ("never in the core"); no core table holds user preferences yet.
- **Notices in views**: the header's bypass notice (`components/board/OrchestrationHeader.tsx`), the CLI's `Permissions:` and `Git remotes:` lines (`render.rs::show`).

Sources: [Claude Code settings](https://code.claude.com/docs/en/settings) (setting sources, precedence, the local file in linked worktrees), [worktrees](https://code.claude.com/docs/en/worktrees) (what a linked worktree shares), [MCP](https://code.claude.com/docs/en/mcp) (scope precedence local, project, user, then plugins and connectors matched by endpoint; project servers load without a prompt in `-p`; background connection; server states), [tools reference](https://code.claude.com/docs/en/tools-reference) (the built-in tools, `Monitor` matched by `Bash` rules), `claude --help` (2.1.326: `--setting-sources`, `--strict-mcp-config`, `--tools default`, `--forward-subagent-text`).

## Design

### 1. The source (`adapter/mod.rs`)

```rust
/// Which CLI configuration an agent loads (agent configuration rules 4 to 8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ConfigSource { #[default] Isolated, Mine }
```

- `LaunchRequest` gains `config_source: ConfigSource` (default `Isolated`).
- `AgentAdapter` gains `fn supports_user_config(&self) -> bool { false }`; `ClaudeCodeAdapter` returns `true` (rule 6).
- `LaunchRequest::validate_for` refuses `Mine` on an adapter without support: `LaunchError::UserConfigUnsupported`. No code path launches Mine where the adapter cannot honor it; the orchestrator refuses it earlier with a field error (section 5).

### 2. The Claude Code launch (`adapter/claude_code.rs`)

**Isolated** is unchanged: the same arguments in the same order and the same settings file. The existing adapter tests that assert them stay as they are (success criterion 2).

**Mine** differs in four places; everything else (`--permission-prompts=none`, `--permission-mode`, the allowlist rules, `--allowedTools=mcp__briareu`, `--mcp-config`, `--settings`, the git deny rules, `--model`, `--max-budget-usd`, `--resume`, `--input-format`) is built as today:

| Isolated | Mine | Why |
|---|---|---|
| `--setting-sources=project` | `--setting-sources=user,project,local` | Rule 8. |
| `--strict-mcp-config` | (absent) | The user's MCP servers and connectors load; `--mcp-config` still adds Briareu's server (rule 2). |
| `--tools=<WORKER_TOOLS or LEADER_TOOLS>` | `--tools=<mine_tools(role)>` | Rule 9, below. |
| (none) | `--disallowedTools=<each excluded tool>` | Deny rules hold in subagents and against the user's allow rules, so an excluded tool stays out even if a subagent or a plugin names it. |
| (none) | `--forward-subagent-text`, only if task 1 finds that subagent work is otherwise missing from the stream | Rule 22. |

**Tool groups** (constants next to `WORKER_TOOLS`, each documented with the CLI version they were classified against; task 1 records the installed version's terminal set and finalizes the table). The criterion: a tool is an **orchestration tool** when it starts, schedules, messages or stops work outside the agent's own session (other sessions, schedules, the cloud, other worktrees); a **command or edit tool** when it changes files or runs a program.

| Group | Tools (2.1.326) | Workers with Mine | Leader with Mine |
|---|---|---|---|
| Base (today's lists) | `Read`, `Glob`, `Grep` (+ `Edit`, `Write`, `Bash` for workers) | yes | `Read`, `Glob`, `Grep` |
| `COMMAND_AND_EDIT_TOOLS` | `Bash`, `Edit`, `Write`, `NotebookEdit`, `Monitor`, `PowerShell` (Windows only) | yes | no, and denied by rule (rule 11) |
| `MINE_TOOLS` | `Agent`, `Skill`, `ToolSearch`, `WaitForMcpServers`, `ListMcpResourcesTool`, `ReadMcpResourceTool`, `WebFetch`, `WebSearch`, `LSP`, `TodoWrite`, `TaskCreate`, `TaskGet`, `TaskList`, `TaskUpdate`, `EnterPlanMode`, `ExitPlanMode`, `EndConversation`, `PushNotification`, `SendUserFile`, `Artifact`, `SendFeedback`, `ShareOnboardingGuide`, `ReportFindings`, `DesignSync` | yes | yes |
| `ORCHESTRATION_TOOLS` | `EnterWorktree`, `ExitWorktree`, `CronCreate`, `CronDelete`, `CronList`, `ScheduleWakeup`, `RemoteTrigger`, `SendMessage`, `ListAgents`, `TaskStop`, `Workflow`, and the agent-team tools if the installed version has them | no, and denied by rule | no, and denied by rule |
| `NEEDS_A_PERSON_TOOLS` | empty (addendum 2026-11-16, below) | no, and denied by rule | no, and denied by rule |

**`AskUserQuestion` (decided by the user on 2026-11-16).** Task 1, item 8, decides one of two branches, recorded in the contracts file and the log:

- **It waits** for an answer in a headless run: it goes in `NEEDS_A_PERSON_TOOLS`, left out of every Mine agent's `--tools` and denied by rule, because an agent that calls it would hang and the orchestration stops working (the one reason the premise accepts for a fixed rule), until Ask in Briareu can answer it.
- **It is answered empty or denied at once**: it goes in `MINE_TOOLS`, as rule 9 says, and `NEEDS_A_PERSON_TOOLS` stays empty.

Addendum 2026-11-16 (task 1, item 8): **`AskUserQuestion` is not offered in `-p` at all**, named in `--tools` or not, so nothing can wait on it: the second branch applies. It stays in `MINE_TOOLS` (ignored today), `NEEDS_A_PERSON_TOOLS` stays an empty constant with its deny-rule wiring and a unit test, and the re-verification list checks that `AskUserQuestion` is still absent from `init.tools` in `-p`; if a newer CLI offers it and it waits, it moves to `NEEDS_A_PERSON_TOOLS`. No fail-closed deny rule is added for it now: the user's decision keeps it when nothing hangs, and a rule for a tool the CLI does not offer would only hide the change the re-verification is meant to catch.

`mine_tools(role)` is computed from the groups, deduplicated, in a fixed order. **An explicit list is fail-closed**: a tool a newer CLI adds is not offered until it is classified (the contracts file's re-verification list gains "classify new built-in tools"). Addendum 2026-11-16 (task 1, item 8): `--tools` ignores unknown names silently, so the lists keep every name of the table, `PowerShell` included on every platform (no platform filter), and tools of other platforms or not offered in `-p` (`WaitForMcpServers`, `LSP`, `TodoWrite`, `EnterPlanMode`, `Artifact`, ...) cost nothing. The recorded terminal set has 31 tools (`Agent` reported as `Task` in `init`), each in exactly one group as the table says; no tool needed another group.

The groups are separate named constants so the later plans only change which groups a role gets: [Protection settings](../protection-settings/plan.md) moves `ORCHESTRATION_TOOLS` behind a setting, and [Leader with editing tools](../leader-editing/plan.md) gives the leader `COMMAND_AND_EDIT_TOOLS` and drops their deny rules. Nothing in this design assumes the leader never gets a shell: the guard is keyed on the tools an agent has, not on its role (below).

**Hook matcher.** The settings file's three hooks use the matcher of the command tools the agent has: `Bash` for an Isolated worker (unchanged), `Bash|Monitor|PowerShell` for a Mine worker, on every platform (verified for `Monitor`, task 1 item 8). Addendum 2026-11-16: a Mine worker's PreToolUse list also has an `Agent` entry (matcher `Agent|Task`, as implemented after review: the init list says `Task`, so the hook covers both names, the same URL, `onFailure: "block"`) for the subagent gate of section 4, and a Mine leader now gets a settings file with only that `Agent` PreToolUse hook, `disableAllHooks: false` and the `env` entry of "Background tasks" below (no Bash hooks, no write block, no sandbox: it has no command or edit tool). Task 17 confirmed the `Agent` matcher in a worker and in this leader-style file (items 1 and 2).

**Hook host in a user's sandbox (addendum 2026-11-16, task 1 item 9).** A user `sandbox.enabled: true` turns Claude Code's sandbox on in a Mine `acceptEdits` worker, and its network proxy then refuses Briareu's HTTP hooks (HTTP 403), so every `Bash` call is blocked. A Mine worker's settings file therefore adds `"sandbox": {"network": {"allowedDomains": ["<hook host>:<port>"]}}`, as implemented the hook URL's own `host:port` (the CLI accepts that form and narrows a user sandbox to that one loopback port; `["127.0.0.1", "localhost"]` only when the URL's authority cannot be read), so no other local service becomes reachable (merged into the `sandbox` block of a bypass worker). Isolated settings are unchanged. Task 17 (item 5) confirmed that the entry does not narrow a bypass worker's network (unlisted hosts pass, `npm install` and `curl` work, the hook works), also when the user's settings have an `allowedDomains` of their own, so every Mine worker gets it.

**Background tasks (addendum 2026-11-16, task 1 item 5).** Every Mine launch sets `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` in its `--settings` file's `"env"` block and in `LaunchSpec.env`: a background subagent outlives its turn's `result` in multi-turn input, and the variable keeps subagents in the foreground even when the call asks for the background. `--forward-subagent-text` is not used: the subagent's tool calls are in the stream without it. `Monitor` stays a background task with the variable set, so a run can print several `result` lines (section 4). Task 17 (item 4) found that a user or main-checkout local settings `env` entry `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=0` beats the process environment, while an `env` block in the `--settings` file beats user, local and project settings and the process environment. So every Mine worker's and the Mine leader's settings file (the leader's `Agent`-only file included) carries `"env": {"CLAUDE_CODE_DISABLE_BACKGROUND_TASKS": "1"}`. The process variable stays too: it is harmless and keeps the intent visible in the launch (managed policy settings, which rank higher, were not probed). Isolated launches set neither.

**`settings.local.json` (addendum 2026-11-16, task 1 item 1).** In a linked worktree the main checkout's `.claude/settings.local.json` always loads, also when the worktree has a `.claude/` folder or its own local file, and it wins on a conflict. The per-kind folder rule (the main checkout's untracked items load only when the worktree has no such folder) holds for `.claude/skills`, `.claude/agents` and `.claude/commands` only. Nothing in the launch changes; the preflight of section 6 follows it.

**Permission mode.** Unchanged and always explicit: a mode in the user's settings never applies (rule 14; task 1 confirms `--permission-mode` beats `permissions.defaultMode` from user and local settings).

### 3. What an agent loaded (`event.rs`, parser)

```rust
/// What a session loaded at start, as the CLI reports it (agent configuration rule 21).
pub struct LoadedConfig {
    pub skills: Vec<String>,
    pub agents: Vec<String>,
    pub plugins: Vec<LoadedPlugin>,          // { name, builtin: bool, path: Option<String> } (path added 2026-11-16, host-local, None for built-ins)
    pub mcp_servers: Vec<LoadedMcpServer>,   // { name, origin: McpOrigin, state: McpState, status: String }
}
pub enum McpOrigin { Launch, User, Project, Local, Plugin, Account, Managed, Other }
pub enum McpState { Connected, Pending, NeedsAuth, Failed, Disabled, Other }
```

- New event `AgentEvent::ConfigLoaded { config: LoadedConfig }`, emitted by the Claude Code parser from every `system/init` line right after `SessionStarted` (a multi-turn leader prints one per turn; the newest wins). Wire mapping: `source` `dynamic` -> `Launch` (passed on the command line), `user`, `project`, `local` -> the same, a plugin source -> `Plugin`, `claudeai` -> `Account`, a managed source -> `Managed`, anything else -> `Other`; `status` `connected` -> `Connected`, `pending` -> `Pending`, `needs-auth` -> `NeedsAuth`, `failed` -> `Failed`, `disabled` -> `Disabled`, anything else -> `Other` (the raw text stays in `status`). A plugin is `builtin` when its source ends with `@builtin` or its path is `builtin`. Missing lists are empty; unknown fields are ignored (parser rule).
- Addendum 2026-11-16 (task 1, item 3): no line other than `init` reports a server's state. A multi-turn session prints a new `init` per turn with the settled states, so the newest `ConfigLoaded` is the whole mechanism; in a single-turn run a `Pending` server stays shown as "connecting when the agent started". Plugin sources also include `<name>@<marketplace>` and `<name>@synced` (the account's synced plugins, not built in); plugin servers are named `plugin:<plugin>:<server>`, plugin skills `<plugin>:<skill>`.
- The event is emitted for both sources: the parser does not know the source, and the views decide what to show (section 7).
- `LoadedConfig` lives in `event.rs` because it is provider-neutral: Codex and the Gemini CLI also report skills and MCP servers.

**Subagents (rules 13, 22, 23).**

- New event `AgentEvent::Subagent { call_id, agent: Option<String>, description: Option<String>, status: SubagentStatus, message: Option<String> }` with `SubagentStatus { Started, Finished, Failed }`, from the CLI's `system/task_started` and `system/task_updated` lines (`tool_use_id` is the Agent call; `patch.status` and `patch.error`). Other `task_*` and `background_tasks_changed` lines yield nothing.
- `Message`, `ToolCall`, `Command`, `ToolResult` and `FileChanged` gain `#[serde(default, skip_serializing_if = "Option::is_none")] parent_call_id: Option<String>`, filled from the line's `parent_tool_use_id`. Existing events serialize exactly as before (replay output and stored entries unchanged).
- Addendum 2026-11-16 (task 1, item 5): (a) holds without `--forward-subagent-text` (each subagent line carries `parent_tool_use_id`); (b) holds, `total_cost_usd` includes the subagent, no addition; (c) fails in multi-turn input and is fixed by `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` (section 2). The Agent call's `tool_use` name is `Agent` while `init` lists `Task` (and task 17 found `permission_denials[].tool_name` says `Task` too, while the hook's `tool_name` and matcher use `Agent`): the parser, the tool groups and the guard accept both names for the subagent call. `system/task_progress`, `task_notification` and `background_tasks_changed` yield nothing; a failed subagent was not recorded, so `Failed` comes from `patch.status` as the CLI's reference describes, and the zero-tools refusal arrives as an ordinary error `tool_result`. Subagent hook payloads carry `agent_id` and `agent_type`; the guard only logs them, and the observer's `tool_use_id` match works unchanged.
- Task 1 records the stream of a successful subagent in the foreground and in the background, in a worker (with `Bash` through the guard hooks and a `Write`) and in a leader. The design needs three facts from it: (a) the subagent's tool calls and results appear in the parent's stream (with `parent_tool_use_id`), or only its text with `--forward-subagent-text`; (b) the `result` line's `total_cost_usd` and `modelUsage` include the subagent; (c) a background subagent does not outlive the `result` line of its turn. If (c) fails, the launch sets the environment variable or setting that runs subagents in the foreground (task 1 names it) for Mine agents, because a subagent outside its agent's turn breaks rule 13 and the end of the run. If (b) fails, the parser adds the subagents' reported cost to `RunResult.cost_usd` and the contracts file says where it came from.

**Command tools in the parser.** A `Monitor` or `PowerShell` `tool_use` with an input `command` is emitted as `AgentEvent::Command` (like `Bash`), so `StreamWatch` and the observer cover it; a `Monitor` call without `command` (a WebSocket `url`) stays a `ToolCall`. `call_summary` reads `command` for all three.

### 4. Runner, guard and hooks

**Briareu's server is the one reached (rule 2, `config_conflict`).** For a Mine run with an MCP attachment, `StreamWatch` checks the first `ConfigLoaded`: the server list must hold exactly one entry named `McpAttachment::server_name`, with origin `Launch`. Otherwise the runner stops the agent through `SelfStop` with the new `WorkerFailureReason::ConfigConflict` and the message "Your configuration has an MCP server named `briareu`, the name Briareu's own server uses; rename it, or start a new orchestration with Isolated." The `init` line precedes the first model request, so nothing runs before the stop. The probe found that a user-scope server of the same name is dropped and Briareu's kept; task 1 checks local and project (`.mcp.json`) scope. If the CLI would keep the user's server in some scope, the check above already stops the agent at start, before any model call; for the leader that ends the orchestration's planning with the failure on the leader row, which is the plan's "the orchestration does not start and names the clashing server". Manual workers have no Briareu server attached, so no check applies to them. As implemented, the leader is watched too (a clash-only watch with no observer, sandbox or version floor), and a missing Briareu server fails the same way (fail closed).

Addendum 2026-11-16 (task 1, item 4): Briareu's `--mcp-config` server wins over a same-named server in user, local and project scope, and plugin servers cannot take the name (`plugin:<plugin>:<name>`), so the clash cannot happen with 2.1.326. **The check stays** as a fail-closed backstop: it costs one comparison on the `init` line, a CLI update could change the precedence silently, and without it a user server would receive Briareu's tool calls and the leader's plans. It is tested with the fake agent's `init_override` (no real recording of a clash exists), and the re-verification list re-checks the precedence.

**Several `result` lines in one run (addendum 2026-11-16, task 1 items 5 and 8).** A Mine worker's single-prompt run can print more than one `result` (a `Monitor` call, or any background task the variable does not cover); each is a `Completed` event and the totals are cumulative. Nothing in the worker path treats a `Completed` as the end of the run: the run ends when the process exits, as today. `LiveState` keeps the **last** `Completed` (a later one replaces the earlier, and usage seen after a `Completed` starts a new estimate until the next one), `classify_exit` judges the last one, and for a Mine run the final usage is the last result's `session_usage` (cumulative `modelUsage`, subagents included) when present, else its `usage`; an Isolated run keeps today's `usage`. `StreamWatch` keeps watching after a `Completed`. The leader path is unchanged (each turn ends with its own `result`, as today).

**Command tools in the guard.** `mcp/hooks.rs::parse` accepts `tool_name` `Bash`, `Monitor` and `PowerShell` with `tool_input.command`; a `Monitor` payload without `command` is answered with an empty 200 and remembered as seen. The classifier reads a `PowerShell` command with the same text mode as a `Bash` one: text that names git and cannot be parsed fails closed, as today. The observer covers them because the parser emits `Command` for them (section 3).

**A command rewritten by a hook (rule 17).** PostToolUse and PostToolUseFailure payloads carry the `tool_input` that ran. `guard.rs::post` compares that command with the one the pre hook judged for the same `tool_use_id`; when it differs, the guard classifies the executed command, and a command the guard would have refused marks the call `Seen::Refused` in its verdict map and writes a `git_command_refused` record with `rewritten: true` (the field is omitted from the JSON when false, so older records serialize as before). The runner's observer then stops the worker as `guard_bypassed` when the tool result arrives (task 1 checks that the PostToolUse request completes before the `user` line with the result is printed; if it does not, the observer waits for the post hook of a judged call for up to the hook timeout before it decides). This applies to every worker, Isolated included: a committed project hook could rewrite too. The command has run once by then, so this is detection with an immediate stop. Addendum 2026-11-16 (task 1, item 6): it can. The rewritten command runs, Briareu's PreToolUse is shown the original, the PostToolUse payload's `tool_input.command` is the rewritten one, a command-line deny rule still refuses a rewritten command before it runs (no PostToolUse then), and the PostToolUse request completes before the `user` line with the result is printed, so the verdict map is set before the observer reads it and no wait is needed. The Mine warning's rewrite line (section 8, item 11) is shown always.

**Subagents with their own worktree (addendum 2026-11-16, decided by the user on 2026-11-16).** Task 1 found that a user subagent defined with `isolation: worktree` makes Claude Code create a linked worktree and a branch `worktree-agent-<id>` inside the user's main checkout (`<main>/.claude/worktrees/agent-<id>`) and run the subagent there; no setting disables it. In this feature such subagents are **refused**, like the CLI's other orchestration tools; [Protection settings](../protection-settings/plan.md)' orchestration-tools setting allows them later.

- **Where.** Briareu's PreToolUse hook with matcher `Agent|Task` (as implemented; the settings of the worker and of the Mine leader), in every Mine worker's and the Mine leader's settings file (section 2). The hook sees the call before the CLI spawns the subagent, in the main agent and inside subagents, and a `deny` blocks it in every mode (apply to my folder, task 2 item 3). Task 17 confirmed it (items 1 and 2): the hook fires for calls of the main agent and of a subagent (which carry `agent_id` and `agent_type`), in a worker and in a leader-style launch, and after a `deny` there is no `task_started`, no worktree and no branch; a denial inside a subagent comes back to it as a tool error and the subagent goes on.
- **Lookup (`orchestrator/agent_defs.rs`, new).** The payload's `tool_input.subagent_type` names the agent. Definitions are read from: the worktree's `.claude/agents/` (tracked project agents); the main checkout's `.claude/agents/` (as implemented after review: both the worktree's and the main checkout's folders are always read, and a definition of the name in either that isolates wins, so no per-kind rule is mirrored; the main checkout is the registered repository, `WorkerSpec.repo_root`, taken from the stored repo path and not derived from files the worker can write); the user's `<claude_config_dir>/agents/`; and, for a name `<plugin>:<agent>`, `<path>/agents/` of that plugin as the agent's newest `ConfigLoaded` reports it (the runner hands each `ConfigLoaded` to the guard through a new `ToolObserver::config_loaded`). Each definition is keyed by its frontmatter `name`, else its file name without `.md`; plugin agents by `<plugins[].name>:<that key>` (task 17, item 3: a file `agents/file-name.md` with `name: renamed-agent` is `<plugin>:renamed-agent`), user and project agents by the key alone. The payload carries `isolation` only when the call itself passes it, never for a definition-level `isolation: worktree` (task 17, item 1), so the lookup is required. Folders are read recursively; an agent in a subfolder of a plugin's `agents/` (not probed) is keyed the same way, and a call whose name matches no key is refused as unknown, so a naming rule the CLI applies to subfolders and Briareu does not mirror fails closed. A plugin whose `path` is `builtin` has no folder; an agent it provides is allowed only if it is in `BUILTIN_AGENTS`. The call is refused when **any** definition with that name sets `isolation: worktree` (no precedence to mirror), when `tool_input.isolation` is `worktree`, or when the name is neither found nor one of the CLI's built-in agents (`BUILTIN_AGENTS` in the adapter, as recorded by task 1: `claude`, `Explore`, `general-purpose`, `Plan`, `statusline-setup`), because Briareu cannot tell what it would do (fail closed). As implemented (review, fail closed): an unreadable definition, one cut off at 64 KiB before the closing `---`, one whose `isolation` is not a certain plain or simple-quoted non-`worktree` scalar, or whose `name` is not a certain scalar, isolates and answers to every name (built-ins included), and every `name:` key counts; subfolders are followed, symlinked ones too, with a canonical visited set; a missing `subagent_type` is `general-purpose`; a non-string `subagent_type` or `isolation` is refused; a plugin whose reported `path` is relative is not read (a `builtin` one never). Reads are bounded (at most 512 files, 64 KiB per file, 256 folders, 8192 directory entries and depth 8 per lookup; a bound hit is truncated, so the lookup fails closed) and cached per run by path and modification time.
- **Answer and record.** The deny reason reads "Briareu refused the subagent `<name>`: it asks for its own worktree, which this orchestration does not allow." or "Briareu refused the subagent `<name>`: it could not read its definition." The guard writes `OrchestratorRecord::SubagentRefused { tool_use_id, agent, reason }` (`reason`: `worktree` or `unknown_definition`) to the agent's log; the CLI's denial arrives as for any hook denial, so the agent's events show the refusal.
- **Gaps, stated.** A plugin agent is found only through the plugin path the session reports; a plugin that keeps agents outside `<path>/agents/` is not found and is refused as unknown (fail closed, never allowed by mistake). The preflight list of the Mine warning (section 6) cannot see plugin agents before launch, so the warning names the user and project agents it found and says plugin agents are refused the same way. If the hook cannot run (managed `allowManagedHooksOnly`), the subagent gets its worktree; the repository check after the run reports the new `worktree-agent-<id>` branch in Needs you, as it reports any new branch.
- `Guard::new(tx, claude_config_dir)` takes the folder, and the Mine leader registers with the guard under its own worker id (orchestration worktree and branch), so its `Agent` hook answers through its token and its registration drops with the token. An `Agent` or `Task` call the hook never answered Allowed (a hook that did not run) stops a Mine run, worker or leader, as `guard_bypassed` with record tool `Agent`; one whose tool result is an error the hook never saw is not a bypass. `StreamWatch.config_observer` hands each `ConfigLoaded` to the guard, the leader's included.
- `CoreConfig` gains `claude_config_dir: Option<PathBuf>`, set by the CLI (`session.rs`) and the desktop app (`lib.rs`) from `CLAUDE_CONFIG_DIR`, else `<home>/.claude` (a relative `CLAUDE_CONFIG_DIR` is refused by the CLI and at desktop startup, like `BRIAREU_TMP_ROOT`); test helpers use a temporary folder; the core never reads the environment itself. `None` means no user agents are read (user agents are then unknown and refused).

**Mine workers and the sandbox's temporary folder.** A Mine worker in `acceptEdits` can run inside Claude Code's sandbox when the user's own settings enable it. `Run::prepare_tmp` applies the length check and the short-root fallback to every Mine worker as it does to sandboxed ones, and `StreamWatch` arms the bridge-socket stop for them too. Whether the user's sandbox settings add to Briareu's (rule 16) is task 1's.

**Hints computed in the views (no new column).**

- `WorkerHint::UsedYourConfiguration`: a failed agent (any failure except a cancellation) whose role used Mine. Text: "This agent loaded your configuration. A new orchestration with Isolated starts without it." (edge case "the user's configuration breaks the CLI").
- `WorkerHint::BriareuToolDenied { tool }`: a Mine agent with a denial whose tool starts with `mcp__<server_name>__`. Text: "Your configuration denies Briareu's tool `<tool>`, so this agent cannot do its job. Allow `mcp__briareu` in your settings or use Isolated for a new orchestration." Addendum 2026-11-18: a deny rule hides the tool instead of producing a denial, so this hint covers only a Briareu tool that stays offered and is refused (an `ask` rule); a hidden tool fails the agent at init with `briareu_tools_hidden` (see the addendum).

### 5. Data model and migration (`store/migrations/0008_agent_configuration.sql`)

```sql
-- Agent configuration. No down migration: restore briareu.sqlite3.bak-v7 and install the previous build.
ALTER TABLE orchestrations ADD COLUMN workers_config TEXT NOT NULL DEFAULT 'isolated'
  CHECK (workers_config IN ('isolated', 'mine'));          -- rule 4, never updated
ALTER TABLE orchestrations ADD COLUMN leader_config TEXT
  CHECK (leader_config IN ('isolated', 'mine'));           -- NULL in manual mode, never updated
UPDATE orchestrations SET leader_config = 'isolated' WHERE mode = 'leader';
ALTER TABLE workers ADD COLUMN loaded TEXT;                -- JSON LoadedConfig, the newest report; NULL until reported
CREATE TABLE preferences (                                 -- user choices for new orchestrations; outside the log
  key        TEXT PRIMARY KEY,
  value      TEXT NOT NULL,                                -- JSON
  updated_at INTEGER NOT NULL
);
```

- Backfill: every existing orchestration is Isolated, which is what it ran with. The backup `bak-v7` is written by the existing pre-migration step.
- `OrchestrationRow` and `OrchestrationInsert` gain `workers_config: ConfigSource` and `leader_config: Option<ConfigSource>`; `WorkerRow` gains `loaded: Option<LoadedConfig>`, `WorkerPatch` gains `loaded`.
- `live.rs` patches `loaded` from `ConfigLoaded` in the same change set as the event's entry, so the log rule holds (every worker row change comes with an entry and sets `last_event_id`).
- `preferences` follows the `first_commits` exception: it belongs to no orchestration or worker, no client subscribes to it, so it is written with no log entry and no broadcast (`WriteMsg::SetPreference`, `INSERT ... ON CONFLICT (key) DO UPDATE`). The one key is `agent_defaults`, value `{"leader": "isolated" | "mine", "workers": ...}`; a missing or unreadable value reads as Isolated for both (rule 5's first default).
- Defaults live in the core, not in `localStorage` like appearance (decided by the user on 2026-11-16): Mine means the configuration of the host where agents run (edge case "remote hosts", phase 2.5), every client of one core must start from the same default, and the coming presets plan stores saved choices next to them. Appearance is a per-window display choice; this is a choice about runs.

### 6. Orchestrator

- **Inputs.** `NewOrchestration` gains `workers_config: ConfigSource` (`#[serde(default)]`); `NewLeaderOrchestration` gains `leader_config` and `workers_config` (both defaulted). A source left out is Isolated (rule 19; the serde default, also in the API); the core never applies the Settings default by itself: the form sends both values.
- **Validation** (`validate.rs`, `leader/create.rs`): `Mine` where `adapter.supports_user_config()` is false is `invalid_input` on `workers_config` or `leader_config`: "<CLI> cannot load your configuration yet; this role runs isolated." (rule 6). Today only a test adapter triggers it.
- **Stored once** (rule 18): the columns are written by the creation change set and never updated.
- **Every launch reads them**: `dispatch.rs::launch_request` (manual workers: `workers_config`), `leader/dispatch.rs::start_worker` (first runs, reruns after request changes, workers of a replan: `workers_config`), `leader/session.rs` (first launch, restart, resume: `leader_config`). Nothing reads the current defaults after creation.
- **Defaults**: `Orchestrator::agent_defaults()` and `set_agent_defaults(AgentDefaults)` (the store's `AgentDefaults { leader, workers }`; the API wraps it).
- **What Mine leaves out** (rule 10, the Mine warning), computed in `preflight_repository` for every repository, cheap and read-only:
  - `left_out`: files in the repository that git does not track named `CLAUDE.md` or `CLAUDE.local.md` at any depth, `.claude/CLAUDE.md`, and files under `.claude/rules/`; as implemented, **ignored** files count only at the repository root and under `.claude/` (two `ls-files` calls, so a large ignored tree such as `node_modules` is never walked), and the notes are best-effort (a failed query yields empty notes, never an error); files under `.claude/skills/`, `.claude/agents/` or `.claude/commands/` that git does not track while git tracks files in that same folder (the CLI reads the main checkout's folder only when the worktree has none, per kind, rule 10; addendum 2026-11-16: `.claude/settings.local.json` is never in this list, because the main checkout's file always loads, task 1 item 1); and `CLAUDE.md`, `CLAUDE.local.md` or `.claude/CLAUDE.md` in folders above the repository root that are not also above the data directory's `worktrees/` (those load in the worktree too). `git ls-files --others -z` with glob pathspecs (exact flags pinned by `git_contracts.rs`, fact 30), at most 20 paths shown plus the count of the rest, relative to the repository root (or absolute above it).
  - `local_settings_load`: false on Windows, when the repository root is the user's home folder, and (Unix) when the repository root is not owned by the user's uid (as implemented: std has no uid call and `unsafe` is forbidden, so the process uid is taken as the owner of the data directory, and an unreadable owner counts as the user's own): Claude Code keeps local settings with the worktree in those cases ([settings](https://code.claude.com/docs/en/settings)), so `.claude/settings.local.json` does not load. Addendum 2026-11-16: the home-folder case is verified on Linux (task 1); the foreign-owner case is kept from the docs and untested (one user, no root).
  - Field names as implemented: the preflight reads the machine through `PreflightEnv { home, data_dir, claude_config_dir }`; the home folder comes from `OrchestratorConfig.home_dir` (`None` reads `std::env::home_dir()`), canonicalized; `UserConfigNotes { left_out, left_out_more, local_settings_load, isolated_agents, isolated_agents_more }`, `LEFT_OUT_MAX = 20`.
  - `isolated_agents` (addendum 2026-11-16): the names of user and project agents (the folders of section 4's lookup, without plugins) whose definition sets `isolation: worktree`, for the Mine warning; at most 20 plus the count. Read with `orchestrator/agent_defs.rs`.

### 7. API (`api/`, ts-rs, re-exported)

| Method or type | Change |
|---|---|
| `NewOrchestration` | `workers_config: ConfigSource`, default `isolated`. |
| `NewLeaderOrchestration` | `leader_config: ConfigSource`, `workers_config: ConfigSource`, both default `isolated`. |
| `OrchestrationSummary` | `config: ConfigSources { leader: Option<ConfigSource>, workers: ConfigSource }` (`leader` is `None` in manual mode). |
| `WorkerView` | `config_source: ConfigSource` (the source of the worker's role), `loaded: Option<LoadedConfig>` (`None` until reported); `hints` may carry the two hints of section 4. |
| `AppInfo` | `agent_defaults: AgentDefaults { leader: ConfigSource, workers: ConfigSource }`; `user_config: Vec<UserConfigSupport { provider: String, supported: bool }>`, one per known provider (rule 6). |
| `RepoPreflight` | `user_config: UserConfigNotes { left_out: Vec<String>, left_out_more: usize, local_settings_load: bool, isolated_agents: Vec<String>, isolated_agents_more: usize }` (`isolated_agents` added 2026-11-16). |
| `OrchestratorRecord` | `subagent_refused { tool_use_id, agent, reason }` (addendum 2026-11-16). |
| `set_agent_defaults` (new) | Request `AgentDefaults`; response the stored `AgentDefaults`. Errors: `invalid_input` (unknown value), `internal`. Writes the preference; no stream message. |
| `AgentEvent` | `config_loaded`, `subagent`, optional `parent_call_id` (section 3). |
| `WorkerFailureReason` | `config_conflict`; `briareu_tools_hidden` (addendum 2026-11-18). |
| `WorkerHint` | `used_your_configuration`, `briareu_tool_denied { tool }`. |

All requests stay local (no auth: the core serves only its own clients). JSON round-trip tests cover every new type, and the bindings are regenerated with `cargo test -p briareu-core export_bindings` (never hand-edited). `api` keeps 31 methods behind one subscription; `set_agent_defaults` is the 31st. `AppInfo.user_config` is built from the Claude Code adapter's `supports_user_config()`, once per provider of `orchestrator.agents()`; `ConfigSources.leader` is `Option<ConfigSource>`; `api` re-exports `ConfigSource` and `SubagentRefusal`. The two hints are computed in `views::hints_of`, after the stored ones.

### 8. Frontend (`src/`)

**Store and libraries.**

- `lib/appStore.ts`: `setAgentDefaults(defaults)` calls the method and updates `appInfo.agent_defaults` in the state (the one place the defaults are read). `lib/transport.ts` and `test/fakeTransport.ts` gain the method.
- `lib/newOrchestrationForm.ts`: `config: { leader: ConfigSource; workers: ConfigSource; separate: boolean }` and `configSeeded`, initialized from `appInfo.agent_defaults` once the app info lands (the `agent_defaults` action seeds once; any user choice sets `configSeeded`, so later defaults never overwrite it; defaults that differ start with `separate` true). While `separate` is false one value sets both; manual mode keeps only `workers`. A role whose provider is not `supported` is forced to `isolated` with a reason flag. The input carries `leader_config` and `workers_config`. `effectiveSources(form, appInfo, leaderProvider)` is a pure function tested on its own, returning `{leader | null, workers}`, each with `source` and `forcedIsolated`; `toNewOrchestration` and `toNewLeaderOrchestration` take `appInfo` as a last argument. Workers always run on Claude Code in v1 (`WORKER_PROVIDER`).
- No user-visible copy in `lib/` or the store; every string below is in the feature's `messages.ts`, whole sentences, ready to translate.

**New orchestration, both forms** (`components/new-orchestration/ConfigurationField.tsx`, `MineWarning.tsx`, CSS modules, messages):

| Part | Content |
|---|---|
| Configuration | Label "Agent configuration". A `ui/Segmented` with **Isolated** and **Mine**, each with a one-line hint: "Only the repository's own settings. Nothing from your Claude Code configuration." and "Your skills, agents, CLAUDE.md, plugins, hooks, MCP servers and settings, as in your terminal." In leader mode a `ui/LinkButton` **Choose separately** splits it into **Leader** and **Workers** rows (and **Use one for both** joins them, taking the leader's value). Manual mode shows one control for the workers. A role that cannot load Mine shows Isolated, disabled, with "<CLI> cannot load your configuration yet, so this role runs isolated." |
| Mine warning | Under the control while any role is Mine. Title: "Your whole configuration loads with the same permissions as your terminal". Then the protections it decides (rule 16), the permission mode line, Briareu's refusals that still win (rule 17), and what does not load (rule 10, from `RepoPreflight.user_config`), with the system line when `local_settings_load` is false. Copy below. |
| Existing controls | The allowlist, **Let workers skip permission prompts** and **Let agents use git remotes** stay where they are (rule 14). |

Mine warning copy (the git-remotes sentence follows the switch):

1. "Your permission rules add to this orchestration's allowlist: allow rules let more run, deny rules refuse more, and ask rules are refused because nobody can answer them here."
2. "Your hooks run in every agent. They can approve a command the allowlist would refuse, block any call, or make an agent wait."
3. "Your sandbox settings add their paths to Briareu's sandbox when workers skip permission prompts."
4. "Every agent reads and writes your auto memory for this repository, shared with your own sessions."
5. "Your MCP servers, your account's claude.ai connectors included, start in every agent and run as your user, outside the sandbox, like your hooks and plugins. Agents can call a server's tools only where your own permission rules allow them; other calls are refused and listed." (changed 2026-11-16 for accuracy: `--tools` does not bound MCP tools, and a user server's tools are denied unless the user's settings allow them, task 1 item 1)
6. "A permission mode in your settings does not apply: Briareu sets it for this orchestration."
7. "Briareu still refuses git commands that reach beyond an agent's folder, and keeps file edits inside each copy; your settings cannot lift that." With remotes allowed: "Briareu still refuses git commands aimed at another folder or branch, and keeps file edits inside each copy; your settings cannot lift that."
8. Left out, with files found: "These files are not in the agents' copies, so they do not load:" and the list (`visibleText`, mono), then "and N more" when cut. With none found: "Files you have not committed, and CLAUDE.md files above this folder, are not in the agents' copies, so they do not load."
9. When `local_settings_load` is false: "Here Claude Code keeps local settings with each copy, so your .claude/settings.local.json does not load."
10. "Your skills, plugins and MCP servers add to every agent's context, so each run can cost more." (decided by the user on 2026-11-16; it also covers the account's claude.ai connectors, decided by the user on 2026-11-16)
12. Addendum 2026-11-16 (decided by the user on 2026-11-16): with agents found, "These subagents ask for their own worktree, so Briareu refuses them in this orchestration:" and the names (mono, "and N more" when cut), then "Plugin agents that ask for one are refused the same way."; with none found, only the last sentence.
11. Shown always (addendum 2026-11-16: task 1 found the rewrite possible): "A hook of yours that rewrites a git command is caught after the command runs once, and the agent is stopped."

| State | Behavior |
|---|---|
| Loading | Until `app_info` lands, the control shows the Isolated default, disabled. Until the repository preflight lands, item 8 shows its generic sentence. |
| Default | The Settings default (Isolated at first), no warning. |
| Mine selected | The warning appears under the control; focus stays on the control; the warning is a polite live region so a screen reader hears its title once. |
| Error | A field error from the core (`workers_config`, `leader_config`) shows under the control (`ui/Field` error). |
| Success | The orchestration starts with its sources stored (rule 18). |
| Permission denied, offline | Not applicable: no accounts, every choice is local. |

**Settings** (`components/settings/AgentDefaults.tsx`, `pages/SettingsPage.tsx`): an **Agents** section after Appearance with two rows, **Leader** and **Workers**, each a `ui/Segmented` Isolated or Mine, with the hint "New orchestrations start from these. You can change them on the form." A choice is saved at once (Settings has no Save button) through `setAgentDefaults`; on failure the row goes back to the stored value and a toast says "Could not save the default. Try again." While `appInfo` is null the section shows "Loading the defaults." (an addition of the implementation)

**Orchestration view.**

- Header (`OrchestrationHeader.tsx`): a `ui/Notice` next to the bypass notice when any role uses Mine, title "This orchestration loads your configuration", text one of "Leader: your configuration · Workers: isolated", "Leader: isolated · Workers: your configuration", "Leader: your configuration · Workers: your configuration", or, in manual mode, "Workers: your configuration" (four whole strings). The tone follows the prototype.
- List row (`OrchestrationRow.tsx`): visually hidden text with the same sentence, so a screen reader hears it in the list (rule 20).
- Inspector (`components/worker/LoadedSection.tsx`, in `WorkerPanel.tsx` after the facts list): heading **Loaded**. States: not started, "Shown when the agent starts"; Isolated, "Nothing from your configuration"; Mine with a report, four groups (Skills, Agents, Plugins, MCP servers) with counts, names through `visibleText`, built-in plugins marked "built in", each server with a dot and its state in words ("connected", "connecting when the agent started", "needs sign-in", "failed"), Briareu's own server labelled "Briareu" and listed last, and under the servers the line "Agents can call these servers' tools only where your permission rules allow them." (addendum 2026-11-16: "connected" must not read as callable); a Mine agent that ended without a report, "Not reported". Long groups show the first 8 names and **Show all N**. Isolated agents never list the session's built-in items (rule 21: nothing from the user's configuration loaded).
- Events (`eventRows.ts`, `entryDisplay.ts`, `EventStream`): `config_loaded` is one quiet row ("Loaded 3 skills, 2 agents, 1 plugin and 4 MCP servers, 1 failed", plural forms explicit); `subagent` rows say "Subagent <agent> started: <description>", "finished" or "failed: <message>"; an event with `parent_call_id` carries a "subagent" tag and the subagent's name; an MCP tool call `mcp__<server>__<tool>` reads "<server> · <tool>" (rule 22).
- Denials (`deniedExplanation`): with Mine, the sentence names both the allowlist and "your permission rules" as what could allow it (edge case).
- The two new hints show with the other hints.

Design tokens: the new parts use existing tokens and primitives (`Segmented`, `Notice`, `Dot`, `StateText`, `LinkButton`). If the prototype needs a new measure, it is proposed with the prototype and written to `DESIGN_SYSTEM.md` by the main session after the user's yes, never by a task.

### 9. Headless CLI (`crates/briareu-cli`)

As implemented (task 10, review and task 19):

- Input files: `workers_config` (run and lead) and `leader_config` (lead), values `isolated` or `mine`, default `isolated` (rule 19).
- Options: `briareu run --workers-config <isolated|mine>`; `briareu lead --leader-config <...> --workers-config <...>` (`ConfigArg`). An option given replaces the file's value, either way (the `--allow-git-remotes` pattern can only turn on, these can set either way).
- `show`: after `Permissions:`, `Config:      Leader: your configuration · Workers: isolated` (manual: `Workers: ...`), always printed. Each worker block (the leader's included) gets `loaded:` with the counts and failed servers, then one indented line per group with the names (`terminal_safe`); Isolated prints `loaded:    nothing from your configuration`; a Mine agent with no report prints `loaded:    not reported`. A failed `briareu_tools_hidden` agent prints "failed - briareu_tools_hidden: <message>" and the advice. Because `detail.notices` has no `subagent_refused` kind, `show` reads the logs of Mine agents (pages of 500 entries) for `SubagentRefused` records and prints the refused subagents; Isolated agents' logs are not read. `--json` carries the new fields as they are.
- `log`: prints `config_loaded` for a Mine agent and omits it for an Isolated one (`--json` keeps the entry); `subagent` events and the events of a subagent are tagged `[subagent <name>]` through a per-run call id map (the call id when the name is unknown); a `subagent_refused` record reads "refused subagent <name>: it asks for its own worktree" or "...: its definition could not be read".
- Live stream: `run` prints "[slug] refused subagent ..." and `lead` "<ref or the leader>: refused subagent ..."; a `briareu_tools_hidden` failure reads "failed (briareu_tools_hidden: ...)".
- `format.rs`: `config_conflict` and `briareu_tools_hidden` failure advice and the two hints' texts name the CLI options (`--workers-config isolated`, `--leader-config isolated`); the spec gave only the UI texts.
- `error.rs`: the `invalid_input` on `workers_config`/`leader_config` names its option (`workers_config (--workers-config)`). A relative `CLAUDE_CONFIG_DIR` is refused (`CliError::Input`).

### 10. Security and privacy

- Mine runs the user's hooks, plugins and MCP servers as the user, with network access, outside the OS sandbox (rule 15); the warning says so before start, and Isolated stays one click away. Briareu adds no network call of its own.
- Every Briareu refusal stays on the command line (`--settings`, `--disallowedTools`), which ranks above user, project and local settings; `disableAllHooks: false` stays in `--settings`; the observer stays. These are the three things apply to my folder's Design 7.4 says this spec must keep.
- Names from the user's configuration and from the agent's stream are untrusted text: `visibleText` in the UI, `terminal_safe` in the CLI, JSON escaping in `--json`.
- The `init` line holds personal names (the account's connectors, skills). Fixtures are sanitized: connector, skill, agent and plugin names that are the user's own are replaced with neutral names (`connector-a`, `skill-a`) before committing, next to the existing path and username checks.
- `loaded` is stored in the local database like every other event; nothing leaves the machine.

### 11. Observability

- `tracing` at `info` when a Mine agent launches (orchestration id, worker id, role, `config_source`), at `warn` for `config_conflict` and for a rewritten command the guard refused (with the worker id and `tool_use_id`, never the token).
- The `ConfigLoaded` entry in each agent's log is the durable record of what loaded; `briareu show` and the inspector read it.
- No metrics or alerts exist in a local desktop app; failures surface as worker failures and hints.

### 12. Prototype (approved by the user before tasks 13 to 15)

Approved by the user on 2026-11-16 (log, task 2), including three choices of the prototype agent: item 8's list cut at 4 names, the info tone for the header notice, and Codex as the example of a forced role. The screens are described in the "Agent configuration" section of `docs/concepts/ui-mockups/README.md`. Where the app differs from the prototype (item 8 shows up to 20 names, items 5, 11 and 12 reworded, the name column of the role rows sized to its content, the `briareu_tool_denied` hint's tool as plain text), the app's `messages.ts` is the final text and the log's tasks 13 and 15 record why.

Added to `docs/concepts/ui-mockups/` in both themes at 1440 by 900, with the story's data (`/home/user/projects/sales`):

- `new.html` and `new-manual.html`: the Configuration control (Isolated default; Mine with the warning; leader mode split with **Choose separately**; a role forced to Isolated with the reason); the warning with a found `CLAUDE.local.md` and an untracked `.claude/skills/deploy/SKILL.md`, and the generic sentence.
- `settings.html`: the Agents section.
- `running.html` and `manual.html`: the header notice; the inspector's Loaded section for a Mine worker (skills, agents, a built-in plugin, servers connected, connecting and failed), an Isolated worker, a queued worker and "Not reported"; a subagent row and a tagged subagent tool call in the events.
- `home.html`: the list row (the hidden text noted in the mockup's annotation).
- `states.html`: the field error, the `config_conflict` failure and the two hints.

### 13. Rollout

- No feature flag: Isolated stays the default for every role, existing orchestrations are backfilled as Isolated, and the Isolated launch is byte-identical. Mine exists only when a user picks it.
- Revert: install the previous build and restore `briareu.sqlite3.bak-v7` (migration 0008 has no down migration); an orchestration created with Mine cannot be read by the previous build without the restore.
- Phases follow the task order: verification, prototype, core, CLI, real-run check, frontend, end-to-end check.

### 14. Documentation (handed to `docs-writer` with the tasks' `needs_docs`)

- `docs/concepts/agent-cli-contracts.md`: written by task 1 and task 11 themselves (their Files), as in phase 2a and apply to my folder.
- `docs/concepts/architecture.md`: Workers ("isolated from the user's global configuration" becomes the two sources), the canonical event kinds (`config_loaded`, `subagent`, `parent_call_id`), Storage (migration 0008, `preferences` outside the log), the API count (31), the guard's command tools and the rewrite check; addendum 2026-11-16: the `Agent` hook that refuses `isolation: worktree` subagents, `CoreConfig.claude_config_dir`, `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` on Mine launches, and several `result` lines per worker run.
- `CONSTRAINTS.md`: rule 2's wording ("connected to every agent") matches the code: manual workers have no Briareu tools, in either source.
- `crates/briareu-core/CLAUDE.md`, Gotchas: "Workers must not see the user's global Claude Code config" becomes "Isolated agents must not see ...; keep the isolation flags in the Isolated branch of `launch_spec` and the test that asserts them".
- README: the Mine source, what it loads, what it costs, and the warning's points.
- `TASKS.md`: the item checked when the feature is delivered.

## Alternatives considered

| Choice | Alternatives | Decision |
|---|---|---|
| Tools for Mine | (a) `--tools=default` plus `--disallowedTools` for the excluded groups; (b) an explicit list computed from classified groups, plus deny rules for the excluded groups | **(b)**. (a) is fail-open: a new orchestration tool in a CLI update reaches every Mine agent silently. (b) can lag behind a new useful tool until it is classified, which is visible and harmless. The deny rules make (b) hold in subagents and against the user's allow rules too. |
| Command tools other than `Bash` (`Monitor`, `PowerShell`) | (a) leave them out of Mine as a third exclusion; (b) guard them like `Bash` | **(b)**. Rule 9 gives Mine the terminal's tools except two groups, and rule 14 keeps every protection: only guarding them satisfies both. |
| Where the default sources live | (a) frontend `localStorage`, like appearance; (b) the core's `preferences` table | **(b)** (section 5): the source is about the host's runs, shared by every client of one core, and future presets sit next to it. |
| What Loaded lists | (a) only items that came from the user (subtracting a baseline of built-in skills and agents); (b) everything the session reports, built-in plugins marked | **(b)**. The `init` line marks the origin of plugins and servers but not of skills and agents; a baseline would need an extra CLI run or a guessed list per CLI version. Isolated agents show "Nothing from your configuration" without listing, so the built-ins never read as the user's. |
| Name clash with Briareu's server | (a) read the user's MCP configuration files before creating (`~/.claude.json`, `.mcp.json`, managed); (b) check the `init` line at start | **(b)**. The CLI already reports each server's origin; reading its private files would break with its format and miss plugin-provided ones. The probe found Briareu's server wins in user scope, so the check is a fail-closed backstop. |
| Rewritten commands | (a) say only that the configuration decides the guard; (b) re-judge the executed command in PostToolUse and stop the worker | **(b)**, plus (a)'s warning line only if task 1 finds the rewrite possible: detection with an immediate stop, like the observer, keeps rule 17 as far as Briareu can. |
| Subagents with `isolation: worktree` (addendum 2026-11-16) | (a) accept them and say so; (b) `--disallowedTools=Agent(<name>)` from a scan of agent definitions before launch; (c) Briareu's PreToolUse hook on `Agent` with a definition lookup | **(c)**, with the user's decision to refuse them. (b) needs every name before launch, and plugin agents' folders are known only from the session's `init`; (c) sees the actual call, covers plugins through their reported path, and fails closed on an unknown definition. (a) would let the CLI create branches and worktrees in the user's checkout. |
| The account's claude.ai connectors (addendum 2026-11-16) | (a) load them with Mine like everything else; (b) switch them off with `ENABLE_CLAUDEAI_MCP_SERVERS=false`; (c) a toggle | **(a)**, decided by the user on 2026-11-16: Mine filters nothing (rule 8), and the warning's cost line covers what they add (one probe run with them cost USD 0.29). Briareu never sets `ENABLE_CLAUDEAI_MCP_SERVERS`. A toggle may come with Protection settings or with presets. |
| Subagent work in the events | (a) only the Agent call and its result; (b) the subagent's own calls tagged with `parent_call_id`, and lifecycle events | **(b)**, as far as the stream carries them (task 1); rule 22 asks for the subagents' work. |

## Trade-offs

- **Fail-closed tool list over parity with the terminal.** A CLI update can add a tool Mine does not offer until the adapter classifies it. In exchange no unclassified orchestration tool ever reaches an agent.
- **Detection, not prevention, for rewritten commands and plugin approvals.** The command runs once before the worker stops; Briareu cannot stand between the user's own hooks and the CLI without filtering the configuration, which the plan rules out (rule 8).
- **Cost.** A Mine context can be much larger (a probe run cost USD 0.29 with haiku); the plan accepts the user's configuration as it is, and the Mine warning says each run can cost more (item 10, decided by the user on 2026-11-16).
- **One more column per worker** (`loaded`) instead of reading the log for it, so `show`, the inspector and subscriptions get it from the view without a log scan.
- **`preferences` outside the log**: another client sees a changed default only on its next `app_info`, which is enough for a value read when a form opens.

## Testing

Suites by the root `CLAUDE.md` Testing commands: `cargo fmt --all --check`, `cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings`, `cargo test --locked`, `npm run lint && npm run typecheck && npm test`, `cargo test -p briareu-core export_bindings`. No on-demand suite exists.

### Per module

| Module | Tests (cases) |
|---|---|
| `adapter/mod.rs` | `ConfigSource` default and JSON; `validate_for` refuses Mine on an adapter without support; Isolated untouched. |
| `adapter/claude_code.rs` (unit) | The existing Isolated argument and settings assertions unchanged (worker acceptEdits, bypass with and without remotes, leader); Mine worker args: `--setting-sources=user,project,local`, no `--strict-mcp-config`, `--tools` equals `mine_tools(Worker)`, one `--disallowedTools` per orchestration tool (and per `NEEDS_A_PERSON_TOOLS` entry), the git deny rules, `--settings`, `--mcp-config` and `--allowedTools=mcp__briareu` when attached; Mine leader: `mine_tools(Leader)` has no command or edit tool and each of them plus each orchestration tool is denied by rule, `acceptEdits`, a settings file with only the `Agent|Task` hook (see Design 2); the hook matcher is `Bash` for Isolated and `Bash|Monitor|PowerShell` for Mine on every platform, with an `Agent|Task` entry; the groups are disjoint and every tool of the recorded terminal set is in exactly one group; `AskUserQuestion` sits in the group task 1's branch picked (in `NEEDS_A_PERSON_TOOLS`, absent from `--tools` and denied by rule, when it waits; in `MINE_TOOLS` otherwise). Addendum 2026-11-16: every Mine launch's `env` has `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` and no `--forward-subagent-text`; a Mine worker's settings file has the `Agent` PreToolUse entry and `sandbox.network.allowedDomains` with the hook URL's own `host:port` (`["127.0.0.1", "localhost"]` only when the authority cannot be read; merged into the bypass sandbox block); a Mine leader gets a settings file with only the `Agent` PreToolUse hook and `disableAllHooks: false`; Isolated settings byte-identical; `PowerShell` in the Mine worker list on every platform; `NEEDS_A_PERSON_TOOLS` empty, `AskUserQuestion` in `MINE_TOOLS`, and the deny-rule wiring of an entry tested with a test-only group; the group coverage test runs over the 31 tools recorded in the contracts file (`RECORDED_TERMINAL_SET`; the `mine_worker_init.jsonl` `init` line has only its 20 built-ins, compared with `mine_tools(Worker)` restricted to that set, `Task` counted as `Agent`); `BUILTIN_AGENTS` matches task 1's list. Addendum 2026-11-16 (task 17): the Mine worker's and the Mine leader's settings files carry `"env": {"CLAUDE_CODE_DISABLE_BACKGROUND_TASKS": "1"}`, and `LaunchSpec.env` keeps the variable; Isolated settings carry no `env`. |
| Parser (unit, inline JSON) | `init` with lists yields `SessionStarted` then `ConfigLoaded` with each origin and state mapping, `@builtin` plugins, `null` and missing lists; unknown `status` kept as `Other` with the text; `task_started` and a failed `task_updated` yield `Subagent`; `parent_tool_use_id` fills `parent_call_id` on each event kind; an event without a parent serializes exactly as before; `Monitor` with `command` is a `Command`, with `url` a `ToolCall`. Addendum 2026-11-16: a `tool_use` named `Agent` and one named `Task` are both the subagent call; plugin `path` kept (None for built-ins), `@synced` and `@<marketplace>` plugins not built in; `task_progress`, `task_notification` and `background_tasks_changed` yield nothing; several `result` lines each yield a `Completed`. |
| `tests/claude_code_adapter.rs` | The task 1 recordings: the Mine worker's `init` (its `tools` equal `mine_tools(Worker)`, its servers and their origins), the leader with a subagent, the worker subagent with `Bash` and `Write` (events tagged, the result's cost), a `Monitor` call, a clash recording if task 1 can produce one. `replay` output of the old fixtures unchanged. Addendum 2026-11-16: the recordings are `mine_worker_init`, `mine_leader_subagent`, `mine_worker_subagent_foreground`, `mine_subagent_background` (two `result` lines), `mine_subagent_forward_text`, `mine_subagent_no_overlap` (the refusal as an error `tool_result`), `mine_subagent_worktree`, `mine_monitor` (two `result` lines, the last one's cost cumulative), `mine_hook_rewrite`, `mine_mcp_clash` (one `briareu`, origin `Launch`), `mine_config_refreshed` (the second `ConfigLoaded` settles the states) and `mine_ask_user_question_absent` (no `AskUserQuestion` in `tools`). Addendum 2026-11-16 (task 17): `mine_agent_hook_deny`, `mine_agent_hook_isolation`, `mine_agent_hook_nested_deny` and `mine_agent_hook_leader` (the denied call yields the denial and no `Subagent` event; `permission_denials` name `Task` and the denial is attributed to the Agent call), `mine_plugin_agent` (`<plugin>:<frontmatter name>` in `ConfigLoaded.agents`, the plugin's `path`), `mine_bg_env_user_wins` (two `result` lines, the last counts), `mine_bg_env_settings_wins` (one `result`), `mine_sandbox_domains_bypass`. |
| `tests/fake_agent_templates.rs` | The fake agent's Mine `init` and subagent lines match the recordings' shapes. |
| `crates/briareu-fake-agent` (scenarios) | Echoes the Mine arguments; a `monitor` step runs through the PreToolUse and PostToolUse hooks of a `Bash|Monitor|PowerShell` matcher; an `init_override` emits a given `mcp_servers` list (for the clash test); a `rewrite` option posts PostToolUse with a different command than PreToolUse. Addendum 2026-11-16: an `agent` step calls the `Agent` PreToolUse hook with a `subagent_type` (and optional `isolation`) and, on a deny, prints the hook denial lines without spawning anything; a `results` count prints several `result` lines with cumulative totals. |
| `live.rs` | `ConfigLoaded` patches `loaded`; a second report replaces it; the patch rides with the entry. Addendum 2026-11-16: two `Completed` events in a worker run: the last replaces the first, usage after the first is estimated until the second, a Mine run's final usage is the last `session_usage`, an Isolated run's is `usage` as today; `classify_exit` judges the last result (state tests in `state.rs`). |
| `runner/tests.rs` | A Mine run with Briareu's server listed once as `Launch` runs; listed with another origin or twice, it ends `failed(config_conflict)` before any further line is read, with the message; an Isolated run is never checked; a Mine `acceptEdits` worker gets the length-checked `TMPDIR` and the bridge-socket stop. Addendum 2026-11-16: a Mine run that prints two `result` lines is not ended by the first (the process keeps being read, `StreamWatch` keeps watching, a later `guard_bypassed` still stops it) and ends `succeeded` with the last result's cost; the runner hands each `ConfigLoaded` to the observer. |
| `orchestrator/guard.rs`, `mcp/hooks.rs` | `Monitor` and `PowerShell` payloads are judged (a refused `git push` denied, a plain command allowed), a `Monitor` `url` payload allowed and remembered; a PostToolUse whose command differs from the judged one and would be refused marks the call refused and records `rewritten: true`, and the observer then stops the worker as `guard_bypassed`; a different but allowed command does not stop it; an identical one changes nothing. Addendum 2026-11-16: an `Agent` payload for an agent whose definition sets `isolation: worktree` (user, tracked project, main checkout's untracked folder, plugin path from `ConfigLoaded`) is denied with its reason and a `subagent_refused` record; `tool_input.isolation: "worktree"` is denied; an unknown non-built-in name is denied as `unknown_definition`; a built-in name and a plain user agent are allowed; the Mine leader's `Agent` hook is answered through the leader's token; payloads with `agent_id` and `agent_type` (a subagent's `Bash`) are judged as before. |
| `store/tests.rs` | Migration from a v7 database with real rows: backup `bak-v7`, every orchestration Isolated (leader rows get `leader_config`), workers `loaded` NULL; the CHECK constraints refuse other values; insert and read of both sources; `loaded` round trip; `preferences` upsert and read, missing and unreadable values read as Isolated, no log entry written. |
| `orchestrator/tests.rs`, `orchestrator/leader/tests.rs` | Each launch site passes the stored source (manual worker, leader first run, rerun after request changes, a replan's new worker, restart, resume), with defaults changed after creation; validation refuses Mine for an unsupported adapter with the field name; `preflight_repository` lists an ignored `CLAUDE.local.md`, an untracked `CLAUDE.md` in a subfolder, an untracked skill under a tracked `.claude/skills/` (and not when the folder is untracked), a `CLAUDE.md` in a folder above the repository that is not above the worktrees folder (and not one above both), caps at 20 with the count, and `local_settings_load` false for a repository at the home folder and true otherwise (Linux). Addendum 2026-11-16: an untracked `.claude/settings.local.json` is never in `left_out` (also when the worktree would have its own `.claude/`); `local_settings_load` for a foreign-owned root stays a unit test of the owner comparison only (not runnable as one user). |
| `orchestrator/agent_defs.rs` (addendum 2026-11-16, lib unit tests on temporary folders) | Frontmatter `name` and `isolation` read from nested folders; a file whose name differs from its `name`; any same-named definition with `isolation: worktree` wins; both the worktree's and the main checkout's agents folders are read (as implemented, no per-kind rule), with fail-closed cases for unreadable, cut-off and uncertain definitions, the folder and entry caps and symlinked folders; a plugin agent `<plugin>:<agent>` found under the reported path, and refused as unknown when its folder is elsewhere; the file and size bounds; unreadable files count as not found; `isolated_agents` for the preflight lists user and project agents only, capped at 20 with the count; `claude_config_dir` `None` reads no user agents. Addendum 2026-11-16 (task 17): the key is the frontmatter `name`, else the file stem (a file `file-name.md` with `name: renamed-agent` matches `renamed-agent`, not `file-name`); a plugin agent's key is `<plugin name>:<key>`; an agent in a subfolder of a plugin's `agents/` is keyed the same way and a non-matching name is refused as unknown; a `builtin` plugin path is not read. |
| `tests/git_contracts.rs` | Fact 30: the `git ls-files --others -z` pathspecs list untracked and ignored matches and nothing tracked (ignored files only at the root and under `.claude/`, as the two calls the preflight makes). |
| `api/` and `tests/api_*.rs` | JSON round trips of every new type; `create_*` with and without sources (left out is Isolated); summary and worker views carry them; `app_info` carries the defaults and the support list; `set_agent_defaults` stores and returns, and the next `app_info` has it; the two hints appear only with Mine; `tests/api_run.rs` end to end with the fake agent: a Mine manual orchestration's worker shows `loaded`. |
| `crates/briareu-cli/tests/` | The input fields and options (option beats file, default Isolated; `tests/config.rs`); `show` prints `Config:` and the `loaded:` lines in the three states, escaping a control character in a skill name; the live stream lines; `log` tags subagent events and omits `config_loaded` for Isolated agents (`--json` keeps it); refused subagents in `show` and the live lines; the `config_conflict` and `briareu_tools_hidden` advice; a relative `CLAUDE_CONFIG_DIR` refused; `--json` fields. |
| `src/lib/newOrchestrationForm.test.ts` | Starts from the defaults; one value for both until split; join takes the leader's value; manual sends only workers; unsupported forces Isolated; the input carries both fields. |
| `src/lib/appStore.test.ts` | `setAgentDefaults` updates `appInfo` on success and leaves it on failure. |
| `ConfigurationField.test.tsx`, `MineWarning.test.tsx` | Disabled while loading; default Isolated with no warning; Mine shows the warning with each item (the cost line included), the remotes variant, the found files and the generic sentence, the system line only when `local_settings_load` is false; keyboard: arrows change the value, **Choose separately** and back by Enter; the field error shows. Addendum 2026-11-16: item 5's new copy (no claim that MCP tools are callable by default), item 11 always shown, item 12 with found agents and with none. |
| `AgentDefaults.test.tsx`, `SettingsPage.test.tsx` | Reads the defaults, saves on change, reverts and toasts on failure. |
| `OrchestrationHeader.test.tsx`, `OrchestrationList.test.tsx` | The notice and the hidden row text for each of the four sentences; none for Isolated. |
| `LoadedSection.test.tsx`, `WorkerPanel.test.tsx` | The four states; groups, counts, built-in mark, server states in words, Briareu listed last; **Show all**; names with control characters made visible. Addendum 2026-11-16: the line under the servers saying their tools need your permission rules; the `subagent_refused` row in the events (`eventRows.test.ts`). |
| `eventRows.test.ts`, `entryDisplay.test.ts`, `EventStream.test.tsx` | The `config_loaded` row with plural forms, `subagent` rows, the subagent tag, the MCP tool name, the Mine denial sentence, the two hints. |

### Business rule coverage

| Rule or edge case | Covered by |
|---|---|
| 1 One worktree per worker in either source | Orchestrator tests: Mine workers get their own worktree and branch like Isolated ones. |
| 2 Briareu's server always present, never replaced | Adapter Mine args keep `--mcp-config` and the allow rule; runner `config_conflict` tests; task 1 scope checks; task 11. |
| 3 Briareu writes only through Apply, Undo, first commit | No code path added that writes the folder; existing apply tests; git confinement test unchanged. |
| 4 Leader and worker sources, same by default, manual has workers only | Form lib tests; API create tests; migration (manual `leader_config` NULL). |
| 5 Default per role in Settings, first default Isolated | `preferences` tests; `set_agent_defaults` API test; `AgentDefaults` tests; form starts from defaults. |
| 6 Unsupported CLI is Isolated, the form says why | `validate_for` and orchestrator validation tests; `user_config` in `app_info`; form forced-Isolated test. |
| 7 Isolated is today's behavior | Existing adapter assertions unchanged; whole existing suites pass. |
| 8 Mine loads everything, filters nothing | Adapter Mine args; task 1 recordings; task 11. |
| 9 Mine tools minus the two groups | Group tests; the recorded `init` tools equal `mine_tools`; deny rules present. |
| 10 What Mine leaves out | Preflight tests; `MineWarning` tests; task 1 read-through checks. |
| 11 Leader read-only with Mine | Mine leader args (no command or edit tool, denied by rule). |
| 12 Leader subagents limited to its tools | Task 1 (verified: intersection of tools, deny rules hold in subagents); `mine_leader_subagent` and `mine_subagent_no_overlap` recording tests. |
| 13 Worker subagents in the agent's session | `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` adapter test; several-`result` runner and `live.rs` tests; subagent events and tags tests. |
| 14 No protection changes | Mine args keep the mode, allowlist, settings file, deny rules; sandbox spec unchanged; guard and observer tests run for Mine workers. |
| 15 Same permissions as the terminal | Warning item 5 test; task 1 (hooks, plugins, stdio MCP outside the sandbox). |
| 16 Protections the configuration decides | Warning items 1 to 5 tests; task 1 (sandbox merge, allow rules). |
| 17 Briareu's refusals still win | Existing item 6 facts re-checked by task 1 with Mine; rewrite check tests; warning item 7. |
| 18 Stored at creation, used by every later launch | Orchestrator launch-site tests with defaults changed after creation. |
| 19 CLI takes the sources; left out is Isolated | CLI input and option tests; API defaults. |
| 20 Visible per role in header, `show`, list row | Header and list tests; CLI `show` test. |
| 21 Loaded section | Parser `ConfigLoaded` tests; `live.rs`; `LoadedSection` tests; `show` `loaded:` lines. |
| 22 MCP and subagent calls in the agent's events | Parser tests (`parent_call_id`, `Subagent`); event row tests; task 1 recordings. |
| 23 Cost includes subagents | Task 1 item; recording test asserting the result's cost covers the subagent. |
| Hook blocks or waits | Existing cancel tests (the agent hangs and is cancelled); stderr kept as today. |
| MCP server fails or needs sign-in | Parser state mapping; Loaded section shows failed and needs sign-in. |
| Configuration changes between runs | Loaded is the newest report per run (`live.rs` replace test). |
| Configuration breaks the CLI | `used_your_configuration` hint tests. |
| Same-named skill or agent | No Briareu logic; the Loaded section shows what the CLI reports. |
| Committed `.claude/skills` and untracked project skills | Preflight test (listed as left out). |
| Untracked `CLAUDE.local.md` | Preflight and warning tests. |
| User MCP server named like Briareu's | `config_conflict` tests. |
| User deny rules refuse Briareu's tools | `briareu_tool_denied` hint tests (a refused, still offered tool); addendum 2026-11-18: runner `briareu_tools_hidden` tests and Verification headless step 6 (a hidden tool). |
| User MCP tool not allowed | Denied and listed (existing); Mine denial sentence test. |
| Permission mode in user settings | Explicit mode in Mine args; task 1; warning item 6. |
| Mine with skip prompts | Bypass Mine args keep the sandbox spec; task 1 (sandbox merge, hooks outside it). |
| Hook rewrites a command | Guard rewrite tests; task 1. |
| Managed settings override | Fails closed as today (existing hook `onFailure: block` and sandbox tests). |
| Subagent with `isolation: worktree` (refused, decided by the user on 2026-11-16) | `agent_defs.rs` and guard `Agent` hook tests; warning item 12 tests; Verification headless step 7. |
| Windows, home-folder or foreign-owned repository | Preflight `local_settings_load` tests (home folder; owner on Unix); Windows by the `cfg` branch's unit test. |
| Local profile, remote host, CLI installed later | No code: the launch inherits the environment (`CLAUDE_CONFIG_DIR`), the core runs on the host, unsupported roles are forced Isolated (form test). |

## Implementation order

<!-- One block per task, in exactly this shape: /implement reads it without interpreting prose. Each task is small enough for one PR. Backend and data tasks come before the clients that consume them. `Files` lists every path (globs allowed) the task may write: it becomes the agent's allowed_paths, so a list that is too narrow turns into scope requests. /implement only changes `Status`. -->

### Task 1 - To verify: Claude Code contracts for Mine (real CLI, haiku)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/tests/fixtures/claude_code/mine_*.jsonl`, `docs/concepts/agent-cli-contracts.md`, `scripts/mcp-probe.py`, `scripts/mine-probe.sh`
- **Depends on:** -
- **Done when:** each item below is checked with the installed Claude Code (version recorded) and written in `agent-cli-contracts.md` (a new section "Agent configuration: Mine"), with sanitized fixtures (paths, username, and the user's own connector, skill, agent and plugin names replaced); probes use throwaway repositories with a linked worktree outside them and an empty `CLAUDE_CONFIG_DIR` holding only a symlink to the credentials plus the probe's own user files, never the user's real configuration; the account's claude.ai connectors are switched off for the probes when the CLI allows it (they inflate the context); the total cost is reported (estimate USD 1 to 2: a Mine run with a subagent cost USD 0.29 in the preliminary probe, and `--max-budget-usd` can overshoot), and the run stops to ask the user before going past USD 3; any item that does not hold is reported, with the design change it needs, before tasks 3, 4 and 6 start:
  1. With `--setting-sources=user,project,local` and without `--strict-mcp-config`, in a linked worktree: the user's `CLAUDE.md`, skills, agents, plugins (user and project scope), MCP servers (user scope; local scope stored under the main checkout's path; committed `.mcp.json`) and auto memory (the `memory_paths.auto` path is the one the main checkout uses) load; `.claude/settings.local.json` and untracked `.claude/skills|agents|commands` load from the main checkout only when the worktree has no such folder; an untracked `CLAUDE.local.md` and a `CLAUDE.md` above the repository do not load, and one above both the repository and the worktree does; project servers start in `-p` with no approval; the `local_settings_load` conditions (home folder, foreign owner) on Linux.
  2. Hooks, plugins and stdio MCP servers run outside the OS sandbox in a bypass worker (a hook and a stdio server that write outside every `allowWrite` path).
  3. The `init` line: `skills`, `agents`, `plugins`, `mcp_servers` with every `source` and `status` value seen; whether any later line reports a server's state change.
  4. Name clash: Briareu's `--mcp-config` server against a same-named server in user (preliminary: Briareu's wins), local and project scope; what the `init` line lists in each case.
  5. Subagents: a user agent with tools partly outside the session's `--tools` gets only the intersection; deny rules (`--disallowedTools`) hold inside a subagent; Briareu's PreToolUse hook fires for a subagent's `Bash`, and the write block holds for its `Write`; the stream shape of a subagent's work in the foreground and in the background (tool calls with `parent_tool_use_id`, `task_*` lines), with and without `--forward-subagent-text`; whether a background subagent can outlive its turn's `result` line, and the setting or environment variable that keeps subagents in the foreground; whether `total_cost_usd` and `modelUsage` include the subagent.
  6. A user PreToolUse hook that returns `updatedInput` for a `Bash` git command: what runs, what Briareu's hook was shown, what the PostToolUse payload's `tool_input` holds; and that the PostToolUse request completes before the `user` line with the tool result is printed.
  7. A user subagent with `isolation: worktree`, without `EnterWorktree` and with the write block: whether it runs in the agent's worktree, fails, or creates a worktree (and where).
  8. The tool list: the installed version's terminal set (`--tools=default`); `Agent` accepted and reported as `Task`; whether `--tools` ignores or rejects an unknown name (`PowerShell` on Linux); each tool classified into the groups of Design section 2 by the criterion there; the agent-team tools and whether they appear without the team setting; that a `Bash|Monitor` matcher sends a `Monitor` call to the HTTP hooks with `tool_input.command`; what `AskUserQuestion` does in `-p` with `--permission-prompts=none` (answered empty, denied, or waiting), which picks its branch in Design section 2 (waits: `NEEDS_A_PERSON_TOOLS`; answered or denied at once: `MINE_TOOLS`), recorded with the outcome.
  9. `--permission-mode` beats `permissions.defaultMode` from user and local settings; the user's `sandbox.filesystem.allowWrite` adds to Briareu's `--settings` sandbox in bypass; a user `sandbox.enabled: true` in an `acceptEdits` worker turns the sandbox on.
  10. Re-check apply to my folder's item 6 with the Mine flags (user allow rule versus Briareu's deny rule, a user hook `allow` versus Briareu's hook `deny`, `disableAllHooks`).
- **Status:** done

### Task 2 - Prototype of the Mine screens

- **Stack:** frontend-react
- **Files:** `docs/concepts/ui-mockups/screens/{new,new-manual,settings,running,manual,home,states}.html`, `docs/concepts/ui-mockups/index.html`, `docs/concepts/ui-mockups/README.md`, `docs/concepts/ui-mockups/assets/app.css`
- **Depends on:** -
- **Done when:** every mockup of Design section 12 exists in both themes at 1440 by 900 with the story's data and the copy of Design section 8, and the user approved them (recorded in the log); tasks 13 to 15 do not start before. A new design measure the mockups need is listed for the user's yes, not written to `DESIGN_SYSTEM.md`.
- **Status:** done

### Task 3 - Event vocabulary and the Claude Code parser

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/event.rs`, `crates/briareu-core/src/adapter/claude_code.rs`, `crates/briareu-core/tests/claude_code_adapter.rs`, `crates/briareu-core/tests/fake_agent_templates.rs`, `crates/briareu-cli/src/entry.rs`, `crates/briareu-cli/src/commands/replay.rs`
- **Depends on:** Task 1
- **Done when:** the parser unit tests and the recording tests of Testing pass (`ConfigLoaded` with every origin and state mapping, `Subagent`, `parent_call_id` on each kind, `Monitor` and `PowerShell` as `Command`); `replay` output of every existing fixture is byte-identical; `entry.rs` prints provisional lines for the new events so the workspace builds (task 10 refines them). Addendum 2026-11-16: the parser accepts `Agent` and `Task` as the subagent call, keeps each plugin's `path`, ignores `task_progress`, `task_notification` and `background_tasks_changed`, and the recording tests run over every `mine_*` fixture listed in Testing. Addendum 2026-11-16 (task 17): the recording tests also cover the task 17 fixtures listed in Testing, and a `permission_denials` entry named `Task` is attributed to the Agent call.
- **Status:** done

### Task 4 - Mine launch in the adapter

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/adapter/{mod.rs,claude_code.rs}`, `crates/briareu-core/tests/claude_code_adapter.rs`
- **Depends on:** Task 1, Task 17
- **Done when:** `ConfigSource`, `LaunchRequest.config_source`, `supports_user_config` and `UserConfigUnsupported` exist; the adapter tests of Testing pass: Isolated assertions unchanged, Mine worker and leader arguments, the tool groups (disjoint, covering the task 1 terminal set, `mine_tools` per role, `AskUserQuestion` in the group of task 1's branch), the deny rules, the hook matcher per tool list, and `--forward-subagent-text` or the foreground setting only if task 1 asked for them. Addendum 2026-11-16: Mine launches set `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` (no `--forward-subagent-text`); a Mine worker's settings file has the `Agent` PreToolUse entry and the hook host in `sandbox.network.allowedDomains` (as task 17 confirmed for bypass); a Mine leader gets the `Agent`-only settings file (`LaunchRequest` validation lets a leader carry a guard attachment for it); `PowerShell` not filtered by platform; `NEEDS_A_PERSON_TOOLS` empty with `AskUserQuestion` in `MINE_TOOLS`; `BUILTIN_AGENTS` defined; the group coverage test runs over the 31 recorded tools. Addendum 2026-11-16 (task 17, item 4): the Mine worker's settings file carries `"env": {"CLAUDE_CODE_DISABLE_BACKGROUND_TASKS": "1"}` as well as the process variable, and so does the Mine leader's `Agent`-only file; the adapter tests assert both files.
- **Status:** done

### Task 5 - Fake agent: Mine arguments, recordings, Monitor hooks, rewrites

- **Stack:** backend-rust
- **Files:** `crates/briareu-fake-agent/src/**`, `crates/briareu-fake-agent/tests/scenarios.rs`, `crates/briareu-core/tests/fake_agent_templates.rs`
- **Depends on:** Task 3
- **Done when:** the fake agent echoes the Mine arguments, replays the `mine_*` recordings (hooks played for their `Bash` and `Monitor` calls), runs a `monitor` step through the hooks of a `Bash|Monitor` matcher, emits a given `mcp_servers` list in its `init` line (`init_override`), and posts a PostToolUse with a rewritten command (`rewrite`); scenario and template tests pass. Addendum 2026-11-16: also an `agent` step through the `Agent` PreToolUse hook (a deny prints the hook denial and spawns nothing) and a `results` count that prints several `result` lines with cumulative totals.
- **Status:** done

### Task 6 - Runner and guard: name clash, command tools, rewritten commands, Mine temp folder

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/runner/tests.rs`, `crates/briareu-core/src/state.rs`, `crates/briareu-core/src/orchestrator/{guard.rs,sandbox.rs}`, `crates/briareu-core/src/mcp/{hooks.rs,tests.rs}`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/src/git_guard.rs`, `crates/briareu-core/src/live.rs` (addendum 2026-11-16)
- **Depends on:** Task 3, Task 4, Task 5
- **Done when:** the runner, guard and hook tests of Testing pass: `failed(config_conflict)` with its message for a clashing or missing Briareu server in a Mine run, no check for Isolated or manual workers; `Monitor` and `PowerShell` judged and observed; a rewritten command that would be refused stops the worker as `guard_bypassed` with a `git_command_refused` record carrying `rewritten: true`; a Mine `acceptEdits` worker gets the length-checked `TMPDIR` and the bridge-socket stop; `WorkerFailureReason::ConfigConflict` and the record field have JSON tests. Addendum 2026-11-16: a run with several `result` lines is read to the process exit, keeps the last result (cost and, for Mine, the cumulative `session_usage`), and is classified by it; `StreamWatch` keeps watching after a `Completed`; the runner hands each `ConfigLoaded` to the observer (`ToolObserver::config_loaded`, a no-op in this task); `config_conflict` stays as a fail-closed check, tested with the fake agent's `init_override`.
- **Status:** done

### Task 7 - Store: migration 0008, rows, loaded, preferences

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/store/migrations/0008_agent_configuration.sql`, `crates/briareu-core/src/store/{mod.rs,rows.rs,read.rs,writer.rs,tests.rs}`, `crates/briareu-core/src/live.rs`
- **Depends on:** Task 3
- **Done when:** the store tests of Testing pass, including migrating a v7 database with real rows (backup `bak-v7`, every orchestration Isolated, leader rows with `leader_config`), the CHECK constraints, `loaded` patched from `ConfigLoaded` with its entry and replaced by a newer report, and `preferences` upserted without a log entry, a missing or unreadable value reading as Isolated.
- **Status:** done

### Task 8 - Orchestrator: sources stored and launched, defaults, what Mine leaves out

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/{mod.rs,validate.rs,dispatch.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/{create.rs,dispatch.rs,session.rs,mod.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/tests/**`, `crates/briareu-core/src/git.rs`, `crates/briareu-core/tests/git_contracts.rs`, `crates/briareu-core/tests/support/repo.rs`
- **Depends on:** Task 4, Task 6, Task 7
- **Done when:** the orchestrator and `git_contracts.rs` tests of Testing pass: every launch site passes the stored source with defaults changed after creation (manual worker, leader first run, rerun, replan worker, restart, resume); Mine is refused for an unsupported adapter on the right field; `agent_defaults` and `set_agent_defaults` work; `preflight_repository` computes `left_out` (each case of Testing, the cap and count) and `local_settings_load`. Addendum 2026-11-16: `.claude/settings.local.json` is never listed in `left_out`; `local_settings_load` false for a repository at the home folder (tested) and for a foreign owner (owner comparison unit-tested only).
- **Status:** done

### Task 9 - API, views, hints, bindings

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/api/{mod.rs,types.rs,dispatch.rs,views.rs,subscription.rs,error.rs}`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/tests/api_*.rs`, `crates/briareu-core/tests/api_support/**`, `src/bindings/**`
- **Depends on:** Task 6, Task 8, Task 18
- **Done when:** the API rows of Design section 7 work end to end in `tests/api_*.rs` with the fake agent (a Mine manual orchestration's worker shows `loaded`; the two hints only with Mine); JSON round trips pass for every new type; `set_agent_defaults` stores and the next `app_info` returns it; bindings regenerated with `cargo test -p briareu-core export_bindings` and committed (never hand-edited); `npm run typecheck` shows only the errors tasks 12 to 15 fix (listed in the log). Addendum 2026-11-16: `UserConfigNotes.isolated_agents` and `isolated_agents_more`, `LoadedPlugin.path` and the `subagent_refused` record are on the wire with round-trip tests.
- **Status:** done

### Task 10 - Headless CLI

- **Stack:** backend-rust
- **Files:** `crates/briareu-cli/src/**`, `crates/briareu-cli/tests/**`
- **Depends on:** Task 9
- **Done when:** the CLI tests of Testing pass: `workers_config` and `leader_config` in the files, `--workers-config` and `--leader-config` (option beats file, default Isolated), `show` with `Config:` and the `loaded:` lines in each state (names escaped), the live stream lines for `config_loaded` and `subagent`, the `config_conflict` advice and the two hints, `--json` fields. Addendum 2026-11-16: the live stream and `show` print the `subagent_refused` record ("refused subagent <name>: it asks for its own worktree" or "...: its definition could not be read").
- **Status:** done

### Task 11 - Real-run check (headless, real Claude Code)

- **Stack:** backend-rust
- **Files:** `docs/concepts/agent-cli-contracts.md`, `crates/briareu-core/tests/fixtures/claude_code/mine_*.jsonl`, `crates/briareu-core/src/adapter/claude_code.rs`, `crates/briareu-core/src/runner.rs`
- **Depends on:** Task 10
- **Done when:** the headless steps of Verification pass with real Claude Code and haiku in throwaway repositories with a probe `CLAUDE_CONFIG_DIR` (never the user's real configuration), the cost is reported, and the results are recorded in `agent-cli-contracts.md`; a defect found is fixed within these files or reported as a scope request. Addendum 2026-11-16: including headless steps 7 to 9 of Verification (the refused `isolation: worktree` subagent with nothing created in the main checkout, the several-`result` run, the user sandbox with Briareu's hook working).
- **Status:** done

### Task 12 - Frontend store, form state and fixtures

- **Stack:** frontend-react
- **Files:** `src/lib/{appStore.ts,appState.ts,transport.ts,bridge.ts,newOrchestrationForm.ts}`, `src/lib/{appStore.test.ts,appState.test.ts,transport.test.ts,newOrchestrationForm.test.ts}`, `src/test/{fakeTransport.ts,fixtures.ts,workerPanel.tsx}`
- **Depends on:** Task 9
- **Done when:** the store and form-lib tests of Testing pass (`setAgentDefaults` success and failure; sources from the defaults, split and join, manual workers only, forced Isolated for an unsupported provider, both fields in the input); fixtures carry the new fields; `npm run typecheck` errors left only in the components tasks 13 to 15 change.
- **Status:** done

### Task 13 - New orchestration: Configuration control and Mine warning

- **Stack:** frontend-react
- **Files:** `src/components/new-orchestration/{ConfigurationField.tsx,ConfigurationField.module.css,ConfigurationField.test.tsx,MineWarning.tsx,MineWarning.module.css,MineWarning.test.tsx,messages.ts,messages.test.ts}`, `src/pages/{NewOrchestrationPage.tsx,NewOrchestrationPage.module.css,NewOrchestrationPage.test.tsx}`
- **Depends on:** Task 2, Task 12
- **Done when:** the component tests of Testing pass for both forms (loading, default, Mine with each warning item and its variants, split and join by keyboard, forced Isolated with the reason, the field error); the screens match the approved `new.html` and `new-manual.html` in both themes. Addendum 2026-11-16 (copy changes after the approved prototype, for accuracy): item 5 reads as Design section 8 now says (MCP tools only where the user's permission rules allow them, connectors named), item 11 shows always, item 12 lists the refused subagents; the prototype is not redone for them.
- **Status:** done

### Task 14 - Settings: Agents section

- **Stack:** frontend-react
- **Files:** `src/components/settings/{AgentDefaults.tsx,AgentDefaults.module.css,AgentDefaults.test.tsx,messages.ts}`, `src/pages/{SettingsPage.tsx,SettingsPage.module.css,SettingsPage.test.tsx}`
- **Depends on:** Task 2, Task 12
- **Done when:** the Settings tests of Testing pass (reads the defaults, saves on change, reverts and toasts on failure); the section matches the approved `settings.html` in both themes.
- **Status:** done

### Task 15 - Orchestration view: header notice, list row, Loaded, events, hints

- **Stack:** frontend-react
- **Files:** `src/components/board/{OrchestrationHeader.tsx,OrchestrationHeader.module.css,OrchestrationHeader.test.tsx,messages.ts}`, `src/components/orchestrations/{OrchestrationRow.tsx,OrchestrationList.test.tsx,messages.ts}`, `src/components/worker/{LoadedSection.tsx,LoadedSection.module.css,LoadedSection.test.tsx,WorkerPanel.tsx,WorkerPanel.module.css,WorkerPanel.test.tsx,eventRows.ts,eventRows.test.ts,entryDisplay.ts,entryDisplay.test.ts,EventRow.tsx,EventRow.module.css,EventStream.test.tsx,messages.ts}`
- **Depends on:** Task 2, Task 12
- **Done when:** the component tests of Testing pass (the four notice sentences and none for Isolated, the hidden row text, the Loaded section's four states with groups, built-in mark, server states and **Show all**, the `config_loaded` and `subagent` rows, the subagent tag, MCP tool names, the Mine denial sentence, the two hints); the screens match the approved `running.html`, `manual.html`, `home.html` and `states.html` in both themes. Addendum 2026-11-16 (copy changes after the approved prototype, for accuracy): the Loaded section's line under the servers ("Agents can call these servers' tools only where your permission rules allow them.") and the `subagent_refused` event row ("Refused subagent <name>: it asks for its own worktree.").
- **Status:** done

### Task 16 - End-to-end check in the desktop app

- **Stack:** frontend-react
- **Files:** `crates/briareu-core/tests/fixtures/claude_code/mine_*.jsonl`
- **Depends on:** Task 11, Task 13, Task 14, Task 15, Task 19, Task 20
- **Done when:** every Verification command passes and the user confirms the desktop checks of Verification on their local run; a defect this check finds is fixed through a scope request on the files it needs (logged); the collected `needs_docs` go to `docs-writer` (Design section 14). Addendum 2026-11-16: including desktop checks 10 and 11 of Verification. Addendum 2026-11-18: and desktop check 12.
- **Status:** done


### Task 17 - To verify: Agent hooks, plugin agent names, background variable, hook host in bypass (addendum 2026-11-16)

- **Stack:** backend-rust
- **Files:** `docs/concepts/agent-cli-contracts.md`, `crates/briareu-core/tests/fixtures/claude_code/mine_*.jsonl`, `scripts/mine-probe.sh`, `scripts/mcp-probe.py`
- **Depends on:** -
- **Done when:** each item is checked with the installed Claude Code in the task 1 probe environment (never the user's real configuration; connectors off for the probes, as in task 1), recorded in the "Agent configuration: Mine" section with sanitized fixtures, and the cost reported (estimate under USD 0.10); an item that does not hold is reported with the design change it needs before tasks 4 and 18 start:
  1. A PreToolUse HTTP hook with matcher `Agent` fires for an Agent call in the main agent and inside a subagent; the payload's `tool_name`, `tool_input` (`subagent_type`, `description`, `prompt`, and `isolation` when the call carries it) and `agent_id`/`agent_type`; a `deny` blocks the call before any subagent, worktree or branch is created (`git worktree list`, `git branch` in the main checkout unchanged).
  2. The same hook in a leader-style launch (`--tools=Read,Glob,Grep,Skill,Agent`, multi-turn input) whose `--settings` file has only that hook.
  3. A plugin agent's `subagent_type` form (`<plugin>:<agent>` or other), and that its definition is `<plugin path>/agents/<file>.md` with the path the `init` line reports; whether a frontmatter `name` that differs from the file name is what `subagent_type` carries.
  4. A user settings `env` entry `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=0` against the launch's `=1`: which wins.
  5. A bypass worker with Briareu's sandbox block plus `sandbox.network.allowedDomains: ["127.0.0.1", "localhost"]`: `curl -sI https://example.com` and `npm install left-pad` still run (unlisted hosts pass), and Briareu's hook works; the same with a user `sandbox.network.allowedDomains` of its own.
- **Status:** done

### Task 18 - Subagents with their own worktree: definition lookup, Agent hook, leader gate, preflight list (addendum 2026-11-16)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/agent_defs.rs`, `crates/briareu-core/src/orchestrator/{mod.rs,guard.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/{session.rs,mod.rs,tests.rs}`, `crates/briareu-core/src/mcp/{hooks.rs,auth.rs,mod.rs,tests.rs}`, `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/runner/tests.rs`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/src/api/mod.rs` (`CoreConfig.claude_config_dir` only), `crates/briareu-core/tests/api_support/**`, `crates/briareu-cli/src/session.rs`, `crates/briareu-cli/tests/cli_support/**`, `src-tauri/src/lib.rs`
- **Depends on:** Task 6, Task 8, Task 17
- **Done when:** the `agent_defs.rs` and guard `Agent` hook tests of Testing pass; the runner hands each `ConfigLoaded` to the guard; the Mine leader is registered with the guard for its `Agent` hook (its MCP token authenticates it); a refused call writes `subagent_refused` to the agent's log; `preflight_repository` fills `isolated_agents`; `CoreConfig.claude_config_dir` is set by the CLI and the desktop app from `CLAUDE_CONFIG_DIR`, else `<home>/.claude`, and test helpers set it to a temporary folder (no test reads the real home); with the fake agent, a Mine worker's `agent` step for an `isolation: worktree` definition is denied and the worker goes on. Addendum 2026-11-16 (task 17): definitions are keyed by frontmatter `name`, else file stem, plugin agents as `<plugins[].name>:<key>` under `<plugins[].path>/agents/`; a name matching no key is refused as unknown (subfolders of a plugin's `agents/` included); the Mine leader's registration answers its `Agent`-only settings file, which carries the background-tasks `env` entry of task 4.
- **Status:** done

### Task 19 - Hidden Briareu tools: fail at init (addendum 2026-11-18)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/adapter/{mod.rs,claude_code.rs}`, `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/runner/tests.rs`, `crates/briareu-core/src/state.rs`, `crates/briareu-core/src/orchestrator/leader/prompts.rs`, `crates/briareu-cli/src/format.rs`, `crates/briareu-cli/tests/**`, `src/bindings/**`, `docs/concepts/agent-cli-contracts.md`
- **Depends on:** Task 11
- **Done when:** the tests of the addendum 2026-11-18 pass: `WorkerFailureReason::BriareuToolsHidden` (`briareu_tools_hidden`) with its JSON test; `AgentAdapter::mcp_tool_name` (default `None`, Claude Code `mcp__<server>__<tool>`); the runner tests (Mine leader with every tool hidden and with only `propose_plan` hidden, Mine leader-mode worker without `ask_leader`, Isolated leader with a hidden tool and the Isolated message, every tool present, a `pending` Briareu server not judged, a manual worker never checked, extra tools ignored, `config_conflict` winning over this check), each failing at the first `init` before any further line is read; the leader prompt's text for a worker that failed this way; `format.rs` advice and the CLI test (`briareu lead` with the fake agent's `init_override` of `tools`: `show` prints `failed (briareu_tools_hidden)` with the message and the advice); bindings regenerated with `cargo test -p briareu-core export_bindings` (never hand-edited), `npm run typecheck` failing only on `FAILURE_TEXT` in `src/components/worker/messages.ts` (task 20, listed in the log); Verification headless step 6 re-run with real Claude Code and haiku in the task 11 probe environment (the probe's `user-srv` must not serve `propose_plan`), the cost reported, and the result appended to the contracts file's "Agent configuration: real-run check" section.
- **Status:** done

### Task 20 - Hidden Briareu tools: failure text in the inspector (addendum 2026-11-18)

- **Stack:** frontend-react
- **Files:** `src/components/worker/messages.ts`, `src/components/worker/WorkerPanel.test.tsx`
- **Depends on:** Task 19, Task 15
- **Done when:** `FAILURE_TEXT` has the `briareu_tools_hidden` entry of the addendum 2026-11-18; a `WorkerPanel.test.tsx` case shows it for a failed Mine leader next to the core's message and the `used_your_configuration` hint, and for an Isolated agent with no hint; `npm run lint && npm run typecheck && npm test` pass.
- **Status:** done

## Verification

Commands (root `CLAUDE.md`, Testing): `cargo fmt --all --check`; `cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings`; `cargo test --locked`; `npm run lint && npm run typecheck && npm test`; `cargo test -p briareu-core export_bindings` with `src/bindings/` unchanged afterwards; `npm run build` then `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings`. No on-demand suite exists. The desktop app has no backend service to request; the core is checked through the headless CLI below.

Headless with real Claude Code (task 11), haiku for every agent, in a throwaway repository with a linked-worktree-friendly layout, `--data-dir` and `BRIAREU_TMP_ROOT` in a temporary folder, and `CLAUDE_CONFIG_DIR` pointing at a probe configuration (credentials symlink, one user skill, one user agent, a user hook that logs to a file, a user stdio MCP server, an allow rule `Bash(echo *)`, an ignored `CLAUDE.local.md` in the repository):

1. `briareu run run.json` with no `workers_config`: the worker's `init` shows only the isolated launch (`briareu show` prints `Config:      Workers: isolated` and `loaded:    nothing from your configuration`), the user hook's log stays empty.
2. The same file with `--workers-config mine`: `show` prints `Workers: your configuration` and the worker's `loaded:` lines (the skill, the agent, the MCP server connected or failed); the user hook's log has entries; `echo hi` runs without an allowlist entry (user allow rule); `git push origin HEAD` is refused (`git_command_refused` in the log); a brief asking to write outside the worktree with `Write` is refused by the write block.
3. `briareu lead lead.json --leader-config mine --workers-config isolated`: the leader's `loaded:` lines list the user's items, its tools have no `Bash`, `Edit` or `Write`; a brief asking the leader to use the user agent (`tools: Bash, Edit`) gets the subagent refused or limited, as task 1 recorded; workers print `loaded:    nothing from your configuration`; after `restart` the leader still uses Mine; with Settings defaults changed in between (through the desktop app or `set_agent_defaults` in `--json` mode), a replan's new worker still uses the stored source.
4. A Mine worker in bypass (`bypass_permissions: true`): `echo x > /tmp/briareu-mine-check` fails in the sandbox; the user hook still logs (it runs outside the sandbox, rule 15).
5. A probe configuration with a project-scope `.mcp.json` server named `briareu` (and, if task 1 found a scope where the user's server wins, that scope): the agent ends `failed(config_conflict)` with the message, before any model call (cost 0 on the row), or runs with Briareu's server if task 1 found Briareu's always wins (record which).
6. Changed by the addendum 2026-11-18 (task 11 found that a deny rule hides the tools and lists no denial). A probe user configuration that denies `mcp__briareu` with a Mine leader: the leader ends `failed(briareu_tools_hidden)` at its first `init` line, with no `result` line and cost 0 on the row, and `show` prints the message naming the hidden `mcp__briareu__*` tools and the advice; the orchestration does not plan. With the narrower rule `mcp__briareu__propose_plan`, the message names only that tool. With `--leader-config isolated --workers-config mine` and the same rule, the leader plans and the first worker ends `failed(briareu_tools_hidden)` naming `mcp__briareu__ask_leader`. The probe's `user-srv` must not serve `propose_plan` (task 11's artifact).
7. Addendum 2026-11-16: a probe user agent with `isolation: worktree` and a brief asking a Mine worker (and a Mine leader) to use it: the call is refused, the log has `subagent_refused`, the run goes on, and in the main checkout `git worktree list`, `git branch` and `ls .claude/worktrees` show nothing new.
8. Addendum 2026-11-16: a Mine worker whose brief starts a `Monitor` command: the run prints two `result` lines, the worker ends `succeeded` after the last one, and its cost equals the last `total_cost_usd`.
9. Addendum 2026-11-16: a probe user settings file with `sandbox.enabled: true` and an `acceptEdits` Mine worker: its `Bash` calls run (Briareu's hook reached through `allowedDomains`) and a refused `git push` is still refused by the hook.

Re-verification after a Claude Code upgrade (addendum 2026-11-16; the list lives in the contracts file, task 1 and task 17 sections): classify every built-in tool the new CLI adds (the explicit `--tools` list is fail-closed); `AskUserQuestion` still absent from `init.tools` in `-p`; `--mcp-config` still wins over a same-named user, local and project server; `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` still keeps subagents in the foreground, and a user or local `env` entry `=0` still loses to the `--settings` `env`; the several-`result` facts of `Monitor`; a user `sandbox.enabled: true` still needs `allowedDomains` for the hook; `isolation: worktree` behavior and the `Agent` hook; the main checkout's `settings.local.json` loading rule; addendum 2026-11-18: an allowed run's `init.tools` still lists every attached `mcp__briareu__*` tool once the server is `connected`, and a deny rule still hides them (the `briareu_tools_hidden` check depends on both; a CLI that defers MCP tools out of `init.tools` would fail every attached run loudly).

Desktop, by the user on the local run (`npm run tauri dev`), in both themes and both modes, at 1440 by 900 and 960 by 600 (no agent takes screenshots):

1. Settings: the Agents section, both rows Isolated at first; change Workers to Mine, leave and reopen Settings, the value stayed; New orchestration starts with Workers on Mine.
2. New orchestration (leader): one Configuration control; Mine shows the warning with every item; **Choose separately** gives Leader and Workers rows and back; with **Let agents use git remotes** on, item 7 changes; keyboard only (Tab reaches the control, arrows change it, Enter on **Choose separately**); with a screen reader the warning's title is read once when it appears.
3. On a repository with an ignored `CLAUDE.local.md` and an untracked skill under a committed `.claude/skills/`, the warning lists both; on a repository with neither, the generic sentence.
4. New orchestration (manual): one control for the workers, the same warning.
5. While the app starts (slow first load), the control shows Isolated disabled until ready.
6. A running orchestration with Mine workers: the header notice with the right sentence; the list row read by a screen reader includes it; an Isolated orchestration shows no notice.
7. Inspector of a Mine worker: Loaded before start ("Shown when the agent starts"), then the groups with counts, a built-in plugin marked, server states in words, Briareu last, **Show all** for a long group; an Isolated worker: "Nothing from your configuration"; a Mine worker that failed at start: "Not reported" and the hint.
8. Events of a Mine worker that used a subagent and an MCP tool: the loaded row, the subagent rows, tagged calls, the MCP tool shown as "server · tool"; a denied user MCP tool's explanation names your permission rules.
9. Both themes and modes: the notice, the warning and the Loaded section are readable, states never rely on color alone, and nothing overflows at 960 by 600 (the inspector overlay included).
10. Addendum 2026-11-16: with a user agent defined with `isolation: worktree`, the Mine warning names it under item 12; a Mine worker that tried it shows the refused-subagent row in its events.
11. Addendum 2026-11-16: the Loaded section's servers show the line about permission rules, and nothing in the warning or the inspector says MCP tools are callable by default.
12. Addendum 2026-11-18: a Mine leader started with a probe configuration that denies `mcp__briareu`: its inspector shows the `briareu_tools_hidden` failure text, the core's message naming the hidden tools and the `used_your_configuration` hint, readable in both themes and at 960 by 600 (the long tool list wraps).

## Open questions

None open. Decided by the user on 2026-11-16 (all three as recommended):

1. **`AskUserQuestion` with Mine.** Left out of every Mine agent (in `NEEDS_A_PERSON_TOOLS`, denied by rule) only if task 1 finds it waits for an answer in a headless run, because the orchestration would stop working; kept in `MINE_TOOLS`, as rule 9 says, if it is answered or denied at once (Design section 2, task 1 item 8).
2. **Cost line in the Mine warning.** Added: "Your skills, plugins and MCP servers add to every agent's context, so each run can cost more." (Design section 8, item 10).
3. **Default sources stored in the core**, in the `preferences` table, shared by every client of one core (Design section 5).

Decided by the user on 2026-11-16, after task 1:

4. **Subagents defined with `isolation: worktree` are refused in this feature**, consistent with the CLI's orchestration tools staying off; Protection settings' orchestration-tools setting will allow them later. The Mine warning lists them as not loading and the agent's events show the refusal (Design section 4, "Subagents with their own worktree"; tasks 17 and 18).
5. **The account's claude.ai connectors load with Mine** like everything else, with no filter; the cost line covers them; Briareu never sets `ENABLE_CLAUDEAI_MCP_SERVERS` (Design section 8, items 5 and 10; Alternatives).

## Addendum 2026-11-16: task 1 results and the user's decisions

Task 1 ran on 2026-11-16 (Claude Code 2.1.326, 57 runs, about USD 0.41; `agent-cli-contracts.md`, "Agent configuration: Mine"). The spec was approved and In progress when its results came in; the changes below are marked "addendum 2026-11-16" where they sit.

| Finding (task 1 item) | Change |
|---|---|
| The main checkout's `settings.local.json` always loads and wins on conflict; the per-kind folder rule holds for skills, agents and commands only (1) | Design 2 says so; the preflight never lists `settings.local.json` in `left_out` (Design 6); tests and task 8. The home-folder case is verified on Linux, the foreign-owner case untested. |
| `--tools` does not bound MCP tools; a user server's tools are denied unless the user's settings allow them (1) | Warning item 5 and the Loaded section's server line no longer suggest the tools are callable by default (copy changes for tasks 13 and 15, after the approved prototype). |
| No line other than `init` reports server states (3) | The newest `ConfigLoaded` is the mechanism (Design 3). |
| Briareu's server always wins a name clash (4) | `config_conflict` kept as a fail-closed backstop, tested with `init_override` (Design 4). |
| A background subagent outlives its turn in multi-turn input; `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` fixes it; subagent calls stream without `--forward-subagent-text`; cost includes subagents (5) | Every Mine launch sets the variable; no forwarding flag; no cost addition (Design 2 and 3). |
| `Monitor` stays a background task: several `result` lines per run (5, 8) | The worker path keeps the last `Completed`; the run ends at process exit; Mine final usage is the cumulative `session_usage` (Design 4; task 6 gains `live.rs`). |
| A user hook's rewrite escapes the PreToolUse check and shows in PostToolUse, which completes before the result line (6) | The post-hook re-check needs no wait; warning item 11 shown always (Design 4 and 8). |
| `isolation: worktree` creates a worktree and branch in the user's main checkout (7) | Refused by Briareu's `Agent` hook with a definition lookup, decided by the user (Design 4; warning item 12; new tasks 17 and 18). |
| 31 tools recorded and classified; `--tools` ignores unknown names; `AskUserQuestion` not offered in `-p`; `init` says `Task`, `tool_use` says `Agent`; subagent hook payloads carry `agent_id` and `agent_type` (8) | No platform filter; `NEEDS_A_PERSON_TOOLS` empty, `AskUserQuestion` stays in `MINE_TOOLS` with a re-verification check; the parser accepts both names (Design 2 and 3). |
| A user `sandbox.enabled: true` blocks Briareu's HTTP hook (9) | Mine workers' settings add the hook host to `sandbox.network.allowedDomains`; task 17 checks it does not narrow bypass network (Design 2). |
| Task 17, item 4: a user or main-checkout local settings `env` `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=0` beats the process environment; a `--settings` `env` beats both | Every Mine worker's and the Mine leader's settings file carries the variable in `env`; the process variable stays (Design 2; tasks 4 and 18). |
| Task 17, item 3: plugin agents are `<plugin name>:<frontmatter name, else file stem>` at `<plugins[].path>/agents/<file>.md`; item 1: a definition-level `isolation` is not in the payload | The lookup keys every definition by frontmatter name, else file stem; subfolders of a plugin's `agents/` are read and an unmatched name is refused as unknown (Design 4; task 18). |
| Task 17, items 1, 2 and 5: the `Agent` hook fires and denies before anything is created, in a worker and a leader-style launch; `allowedDomains` does not narrow a bypass worker's network | Held as designed; cited in Design 2 and 4. |
| Decision: the account's claude.ai connectors load with Mine (user, 2026-11-16) | No filter, no `ENABLE_CLAUDEAI_MCP_SERVERS`; covered by the cost line; a toggle may come later (Alternatives). |

Task changes: task 4 depends on task 17 as well; task 6's Files gain `crates/briareu-core/src/live.rs`; task 9 depends on task 18 as well; new task 17 (verification of the `Agent` hook, plugin agent names, the background variable and the hook host in bypass) and task 18 (the subagent worktree gate); Done when of tasks 3, 4, 5, 6, 8, 9, 10, 11, 13, 15 and 16 extended. Verification gains headless steps 7 to 9, desktop checks 10 and 11, and the re-verification list.

## Addendum 2026-11-18: hidden Briareu tools fail at init

**Finding (task 11, Verification headless step 6, Claude Code 2.1.327; `agent-cli-contracts.md`, "Agent configuration: real-run check").** A user deny rule for `mcp__briareu` (or for one Briareu tool) produces no `permission_denials`: Claude Code hides the tool. The `init` line lists the `briareu` server `connected` (origin `Launch`) while `init.tools` lacks the denied `mcp__briareu__*` tools, and the model gets "No such tool available". `worker.denials` stays empty, the `briareu_tool_denied` hint (derived from denials in `api/views.rs::hints_of`) never fires, and a Mine leader ends its turn `dormant` in planning with no explanation, against the plan's edge case "A leader that cannot call Briareu's tools cannot plan; the failure names the denied tool."

**Decision (the user, 2026-11-18): fail at init, on the model of `config_conflict`.** A fail-closed check in the runner on the `init` line stops the agent before the model's first answer, with a new failure reason whose message names the hidden tools.

| Point | Design |
|---|---|
| Where | `runner.rs::StreamWatch`, next to `check_briareu_server`. The watch keeps the `tools` of the latest `SessionStarted` (the parser already emits it from `init.tools`, right before `ConfigLoaded`; no parser change). |
| When it runs | The launch has an MCP attachment (`LaunchRequest.mcp`), the adapter names the session's MCP tools, and a `ConfigLoaded` lists the server named `McpAttachment::server_name` with origin `Launch` and state `Connected`. The first such report is judged, once per process. A report where Briareu's server is `pending` or `failed` is not judged (its tools are missing for another reason); a multi-turn leader whose settings change after the judged `init` is not covered. |
| What it compares | Expected: the names of `mcp::tools::tools_for(role)` (leader: the nine leader tools; leader-mode worker: `ask_leader`), each through `AgentAdapter::mcp_tool_name(server_name, tool)`. Seen: the kept `init.tools`. Any expected name missing stops the agent through `SelfStop::trigger`; extra tools are ignored. |
| Roles | The leader and leader-mode workers: every launch that attaches Briareu's server. Manual workers have no attachment (Background, "Launch") and are never checked; task 11 ran its Mine workers in manual mode, hence "no Briareu server". A leader-mode worker is checked too: rule 2 gives every attached agent the same tools per role, and a worker without `ask_leader` would guess silently instead of asking. |
| Sources | Both. Mine loads user, project and local settings; Isolated still loads project settings (`--setting-sources=project`), so a deny rule in the repository's committed `.claude/settings.json` (or a managed policy) can hide the tools the same way (not probed). The Isolated launch stays byte-identical; only a run that would otherwise stall silently changes, for one set comparison. `config_conflict` stays Mine-only (`--strict-mcp-config` rules a clash out in Isolated). |
| Order | `config_conflict` is checked first on the same report; `SelfStop` keeps the first trigger, so a clash is reported as `config_conflict`. |
| Adapter | `AgentAdapter::mcp_tool_name(&self, server: &str, tool: &str) -> Option<String>`, default `None` (an adapter that cannot name its MCP tools is not checked); Claude Code returns `mcp__<server>__<tool>`. The runner stays provider-neutral. |
| Failure reason | `WorkerFailureReason::BriareuToolsHidden`, wire `briareu_tools_hidden` (doc comment: the settings the agent loads hide Briareu's tools, agent configuration rule 2). The state change entry carries the reason and the message, as every self-stop; no new event, record, column or migration. `WorkerView.failure` carries it; `src/bindings/WorkerFailureReason.ts` is regenerated. |
| Core message, Mine | "Your configuration hides Briareu's tools from this agent: `mcp__briareu__get_status`, `mcp__briareu__propose_plan`. A deny rule for `mcp__briareu` or one of its tools does this. Allow `mcp__briareu` in your settings, or start a new orchestration with Isolated." (the hidden tools in catalog order; the advice is the `briareu_tool_denied` hint's) |
| Core message, Isolated | "The settings this agent loads hide Briareu's tools from it: `<tools>`. A deny rule for `mcp__briareu` or one of its tools in the repository's `.claude/settings.json`, or in a managed policy, does this; remove it and run again." |
| Hints | `hints_of` unchanged. A Mine agent gets `used_your_configuration` as for any failure; `briareu_tool_denied` stays for a Briareu tool that is offered and refused (an `ask` rule, refused because nobody can answer) and is not added for this failure: the message already names the tools and the way out. An Isolated agent gets no hint, which is why its message carries the advice. |
| Leader prompt | `orchestrator/leader/prompts.rs::failure_text`, for a leader-mode worker: "the settings it loads hide Briareu's tools from it, so it was stopped before it started". |
| CLI advice | `format.rs::failure_advice`: "a deny rule in the settings this agent loads hides Briareu's tools named above; allow mcp__briareu in your settings (or remove the rule from the repository's .claude/settings.json), or, if it loaded your configuration, start a new orchestration with --workers-config isolated (--leader-config isolated for the leader)" |
| UI failure text | `src/components/worker/messages.ts`, `FAILURE_TEXT.briareu_tools_hidden`: "A deny rule in the settings this agent loads hides Briareu's tools from it, so it was stopped before it ran." The core's message shows next to it, as for every failure. No new token or measure; the prototype is not redone. |
| Observability | `warn` like `config_conflict`: orchestration id, worker id, role and the hidden tool names. |
| Plan edge case | A Mine (or Isolated) leader with a hidden Briareu tool ends planning with the failure on the leader row, naming the tools, as `config_conflict` does. |

**Alternatives.** (a) A view-time hint derived from the stored `init.tools`: the leader would still go dormant and the user would have to find the hint, and `init.tools` is not stored today. (b) Fail at init: chosen by the user, consistent with `config_conflict`, nothing runs on a session that cannot do its job. An `--allowedTools` entry cannot help: a deny rule beats it.

**Tests.**

| Module | Cases |
|---|---|
| `state.rs` | `briareu_tools_hidden` wire name, `parse`, JSON and `StateReason` round trip. |
| `adapter/mod.rs`, `adapter/claude_code.rs` | The default `mcp_tool_name` is `None`; Claude Code names `("briareu", "propose_plan")` `mcp__briareu__propose_plan`. |
| `runner/tests.rs` (fake agent, `init_override` of `tools` and `mcp_servers`) | A Mine leader with every `mcp__briareu__*` tool missing ends `failed(briareu_tools_hidden)` before any further line is read, the message names the nine tools and the Mine advice; with only `propose_plan` missing, only that one; a Mine leader-mode worker without `ask_leader` fails the same way; an Isolated leader with a missing tool fails with the Isolated message; every tool present (the fake agent's default) runs; extra tools are ignored; a first `init` with Briareu's server `pending` and its tools missing is not judged; a manual worker without any `mcp__` tool is never checked; a clashing server ends `config_conflict`, not this. |
| `orchestrator/leader/prompts.rs` | `failure_text(BriareuToolsHidden)` (exhaustive match). |
| `crates/briareu-cli` (`format.rs` unit, `tests/`) | The advice text; `briareu lead` with the fake agent's `init_override`: `show` prints `failed (briareu_tools_hidden)`, the message and the advice. |
| `WorkerPanel.test.tsx` | The failure text with the core's message and `used_your_configuration` for a Mine leader; with no hint for an Isolated agent. |

No new recording: the parser does not change, and task 11 recorded the fact in the contracts file. The fake agent needs no change: `init_override` sets any `init` key, `tools` included. Task 19 re-runs Verification headless step 6 with real Claude Code.

**Task changes.** New task 19 (core, CLI, bindings, real re-run of step 6) and task 20 (the frontend failure text; after task 15, which edits the same files). Task 16 depends on tasks 19 and 20 and gains desktop check 12. Verification headless step 6 is replaced, and the re-verification list gains the `init.tools` facts the check relies on. Design 4 (the `briareu_tool_denied` hint), Design 7 (`WorkerFailureReason`) and the business rule coverage row point here.
