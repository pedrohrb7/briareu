# Protection settings: technical design

- **Date:** 2026-12-10
- **Status:** In progress (approved by the user 2026-12-10)
- **Plan:** [plan.md](plan.md)
- **Implementation log:** [log.md](log.md)

## Summary

Every orchestration stores five protection settings at creation, each with a Briareu default equal to today's behavior: **git guard** (`on`, `remotes_allowed`, `off`; it replaces `allow_git_remotes`), **Briareu's sandbox** (`on`, `off`), **permission mode** (`allowlist`, `from_settings`, `skip_prompts`; it replaces the `accept_edits`/`bypass_permissions` pair), **the CLI's orchestration tools** (`off`, `on`) and **permission prompts** (`deny_and_list`, read-only). Every launch reads the stored settings. An orchestration created with no change launches byte for byte as today. The repository check also covers Briareu's own branches, and an accept or an Apply that finds the orchestration branch moved stops before writing. The New orchestration form gets a collapsed **Advanced** section with a summary line. The header, the list row and `briareu show` name each difference from the defaults.

| Layer | Change |
|---|---|
| Core `adapter/` | The setting enums and `ProtectionSettings` (with `differences()`); `LaunchRequest` gets `git_guard`, `confine`, `orchestration_tools` and `PermissionMode::UserSettings`; the Claude Code launch and settings file follow the settings matrix (Design 2). |
| Core `event.rs` and parser | `SessionStarted.permission_mode` (the mode the session reports, with whether it runs commands without asking), `ToolCall.external` (the call starts work outside the agent's session) and `Subagent.background`. |
| Core `runner.rs`, `orchestrator/guard.rs`, `git_guard.rs` | The observer and the tripwire follow the git guard (rule 4). The guard classifies by the three values. A new self-stop, `unsandboxed_mode`, stops an agent whose own settings skip prompts when the sandbox was due but not launched. Refusal texts name the git guard setting. |
| Core `git.rs`, runner, `apply/` | A nested worktree or repository inside an agent's worktree (made by the CLI's orchestration tools) is never taken as the agent's changes (edge case). Addendum 2026-12-10 (after task 1): the CLI's worktrees land in the user's main checkout instead (the repository check reports them); this layer leaves out repositories inside the worktree from any cause and the sandbox's placeholder files, listed in `left_out` (Addendum, sections A and D). |
| Core `store/` | Migration `0009_protection_settings.sql`: rebuilds `orchestrations` with the five settings (the `permission_mode` CHECK cannot be widened in place), backfills from today's columns and drops `allow_git_remotes`. Adds `workers.session_mode`. |
| Core `orchestrator/` | Validation (rule 8, **From your settings** only with Mine workers), the settings stored and read by every launch site, the predicted user mode (`user_mode.rs`), briefs, `run_checks`, the repository check over Briareu's branches (rule 5), and the stop of accept and Apply on a moved orchestration branch (rule 6). |
| Core `api/` | Inputs, summary and worker view, `app_info.protection_defaults`, `ProtectionDifference`, the new failure reason and apply blocker, ts-rs bindings. |
| `crates/briareu-fake-agent` | Reports the permission mode in `init` (from the flag, or a scenario value), and plays a `tool` step and a nested worktree. |
| `crates/briareu-cli` | `protections` in the input files (legacy keys mapped), `--git-guard`, `--sandbox`, `--permission-mode`, `--orchestration-tools`, `show` prints `Protections:` with the differences, the new texts. |
| `src/` | The Advanced section and its summary (replacing `PermissionSettings`), the Mine warning reflecting the settings (rule 12), one header notice for the sources and the differences, the list row's hidden text, the marks on cards and in events, the new failure and blocker texts. |
| `src-tauri/` | No change: everything goes through `api_call`. |

## Background

The plan's rules 1 to 16 and its edge cases are implemented as written. The four "To verify in the spec" items, plus the facts the design below relies on, are checked with the real CLI by task 1 before the code tasks. Where an item decides between two designs, both are written below with the one the finding picks (the same rule as agent configuration, task 1).

**Precondition done.** `CONSTRAINTS.md` carries the four lines of the plan's precedence table (uncommitted on 2026-12-10).

**What exists today and is reused** (`docs/concepts/architecture.md`, "Guard, sandbox and the repository check"; agent configuration spec, Design 2 and 4):

- **Launch** (`adapter/claude_code.rs::launch_spec`, `settings_file`): `--permission-mode` is always explicit (the leader is fixed to `acceptEdits`). Each allowlist entry becomes a `--allowedTools=Bash(<prefix> *)` rule. Workers get git deny rules (`deny_rules(allow_remotes)`: the remote set unless remotes are allowed, plus `update-ref`, `worktree` and `symbolic-ref` always). The settings file holds the command hooks, `permissions.blockWritesOutsideWorkingDirectories` (the **write block**) and, for bypass workers, the `sandbox` block (`failIfUnavailable`, `allowUnsandboxedCommands: false`, `autoAllowBashIfSandboxed: true`, `allowWrite`, `denyWrite`, `excludedCommands` with remotes allowed). Mine adds the `Agent|Task` gate, the background-tasks `env` and `allowedDomains`. Mine tools are `mine_tools(role)`, and `ORCHESTRATION_TOOLS` is denied by rule.
- **Validation** (`LaunchRequest::validate_for`): `WorkerWithoutGuard`, `BypassWithoutSandbox`, `LeaderBypass`, `LeaderWithoutGuard` (Mine leader).
- **Guard** (`orchestrator/guard.rs`): `WorkerSpec.allow_remotes` drives `git_guard::classify`. A `cwd` outside the worktree is refused. PostToolUse re-judges rewritten commands and records `git_remote_command` notices under the opt-in. The `Observer` lets the runner stop a worker as `guard_bypassed`.
- **Sandbox** (`orchestrator/sandbox.rs`): `SandboxSupport::detect` (Linux needs `bwrap` and `socat`), `sandbox_spec` only for bypass, `launch_deny_list` (existing paths of the common `.git`: `HEAD`, `packed-refs`, tags, other worktrees, branches outside the orchestration's namespace). `Inner::check_bypass` refuses `bypass_permissions` as `bypass_unavailable`.
- **Repository check** (`orchestrator/repo_check.rs`): snapshot before the run, comparison after. `Ignore` leaves out `refs/heads/briareu/<short id>/**`, every recorded branch and, with remotes allowed, `refs/remotes/**`. So today a change to Briareu's own branches is never reported.
- **Accept** (`leader/accept.rs`) already refuses when `orchestration_branch_intact()` is false. **Apply** (`orchestrator/apply.rs`) checks only that the orchestration branch exists, then applies the stored `orchestration_tip`.
- **Storage**: `orchestrations.permission_mode` (`accept_edits` | `bypass_permissions`, CHECK, 0001), `orchestrations.allow_git_remotes` (0004), `workers_config` and `leader_config` (0008). The schema is at version 8.
- **Views**: `OrchestrationSummary.permission_mode` and `allow_git_remotes`, `WorkerView.bypass_permissions`, the header's bypass notice and source notice, the list row's hidden source sentence, `briareu show`'s `Permissions:` and `Git remotes:` lines.

**Facts from the docs that shape the design** ([Claude Code settings](https://code.claude.com/docs/en/settings), read 2026-12-10):

- Settings precedence is managed, then command line (`--settings`), project local, shared project, user.
- **`permissions.defaultMode` values `auto` and `bypassPermissions` do not take effect from project or local settings** (since 2.1.257): only from user or managed settings, or `--permission-mode`. Managed settings can also come from MDM or from the claude.ai console, which Briareu cannot read. So Briareu can predict an unprompted mode only from the user's file. The mode the session reports in its `init` line (`permissionMode`, recorded in every fixture) is the authority (Design 4, "From your settings and the sandbox").
- `permissions.blockWritesOutsideWorkingDirectories: true` is honored from any scope, even against a managed `false`.

## Design

### 1. The settings (`adapter/mod.rs`, re-exported by `api`)

The enums live next to `ConfigSource` because they describe a launch and must be provider-neutral. All derive `Serialize`, `Deserialize`, `TS` (`#[ts(export)]`), `snake_case`, and `Default` on the Briareu default.

```rust
pub enum GitGuard { #[default] On, RemotesAllowed, Off }                       // rule 3
pub enum SandboxSetting { #[default] On, Off }                                 // rule 7
pub enum PermissionModeSetting { #[default] Allowlist, FromSettings, SkipPrompts } // rule 9
pub enum OrchestrationTools { #[default] Off, On }                             // rule 10
pub enum PermissionPrompts { #[default] DenyAndList }                          // rule 11

/// The protections of one orchestration (protection settings rule 2). Stored at creation, never
/// updated (rule 13). A field left out of the JSON takes its Briareu default (rule 14).
#[serde(default)]
pub struct ProtectionSettings {
    pub git_guard: GitGuard,
    pub sandbox: SandboxSetting,
    pub permission_mode: PermissionModeSetting,
    pub orchestration_tools: OrchestrationTools,
    pub permission_prompts: PermissionPrompts,
}

/// One way an orchestration differs from the Briareu defaults, in display order (rule 16).
pub enum ProtectionDifference {
    GitRemotesAllowed, GitGuardOff, SandboxOff,
    PermissionModeFromSettings, PermissionPromptsSkipped, OrchestrationToolsOn,
}
impl ProtectionSettings { pub fn differences(&self) -> Vec<ProtectionDifference> }
```

- `ProtectionSettings::default()` is the **Briareu defaults**. Clients never hard-code them: `app_info.protection_defaults` carries them (Design 7).
- Words belong to each client (the UI's `messages.ts`, the CLI's `format.rs`), so the core sends `ProtectionDifference` values, not sentences.
- `PermissionPrompts` has one value. It is stored anyway, so Ask in Briareu adds a value without guessing what older rows meant.
- **Scope of each setting (rule 2).** The git guard, the sandbox and the permission mode apply to agents that can edit files or run commands. Today those are the workers, and the leader's `run_checks` follow the git guard. The leader keeps its fixed `acceptEdits` and no shell until [Leader with editing tools](../leader-editing/plan.md). The orchestration-tools setting applies to every agent, the leader included (decided by the user on 2026-12-10, Decisions 1; the fallback to workers only depends on task 1, item 7). Addendum 2026-12-10 (after task 1): item 7 held, so the fallback does not apply; the leader never gets `ScheduleWakeup` (Addendum, section B).

### 2. The Claude Code launch (`adapter/mod.rs`, `adapter/claude_code.rs`)

**`LaunchRequest` changes (provider-neutral).**

| Field | Change |
|---|---|
| `permission_mode: PermissionMode` | New variant `UserSettings`: the CLI's own settings decide; no mode flag. Valid only for a `Worker` with `ConfigSource::Mine` (`LaunchError::UserSettingsModeNeedsMine`). `BypassPermissions` keeps meaning **Skip permission prompts**. |
| `git_guard: GitGuard` (new) | Replaces `GuardAttachment.allow_remotes`. |
| `confine: bool` (new, default `true`) | Briareu's sandbox setting is on: the write block, and the OS sandbox when the agent runs commands without asking. |
| `sandbox: Option<SandboxSpec>` | Unchanged meaning: the OS sandbox block. `SandboxSpec` gains `auto_allow: bool` (`true` for bypass, `false` for `UserSettings`; see Design 4) and keeps `exclude_remote_commands`, now set when `git_guard != On`. |
| `orchestration_tools: bool` (new, default `false`) | The CLI's orchestration tools are offered. |
| `guard: Option<GuardAttachment>` | Required for a worker only when the settings file has a Briareu hook: `git_guard != Off`, or Mine with `!orchestration_tools` (the `Agent` gate). `WorkerWithoutGuard` follows that. |

Validation: `BypassWithoutSandbox` applies only when `confine` is true. `LeaderBypass` is unchanged. `UserSettings` on a leader or with Isolated is refused.

**The matrix.** A launch with every setting at its default produces the same arguments, settings JSON and environment as today, for both sources and both roles (success criterion 1). The existing adapter assertions stay unchanged.

| Part of the launch | Default (today) | Changed by |
|---|---|---|
| `--permission-mode` | `acceptEdits`, or `bypassPermissions` with **Skip permission prompts** | `from_settings`: no `--permission-mode` argument at all. The leader always keeps `acceptEdits`. |
| `--permission-prompts=none` | always | never (rule 11) |
| `--allowedTools=Bash(...)` (allowlist) | always for workers | never. With `from_settings` the orchestration's allowlist still adds to the user's rules. |
| Git deny rules | `deny_rules(On)`: remote set plus shared set | `remotes_allowed`: shared set only (as today's opt-in); `off`: none |
| Command hooks (`Bash` or `Bash\|Monitor\|PowerShell`), `disableAllHooks: false` | every worker | `git_guard = off`: no command hooks. `disableAllHooks: false` stays whenever any Briareu hook is in the file. |
| `Agent\|Task` gate, Mine | every Mine worker and Mine leader | `orchestration_tools = on`: no gate (subagents with `isolation: worktree` allowed, rule 10) |
| Write block | every worker | `sandbox = off`: absent |
| OS sandbox block | bypass workers (`autoAllowBashIfSandboxed: true`) | `sandbox = off`: absent; `from_settings` with the sandbox on: present with `autoAllowBashIfSandboxed: false` when Design 4 predicts an unprompted mode; `git_guard != on`: `excludedCommands` with the remote commands |
| `sandbox.network.allowedDomains` (hook host), Mine | every Mine worker | only while the file has a Briareu hook (nothing to keep reachable otherwise) |
| `--tools` | `WORKER_TOOLS`, `LEADER_TOOLS`, or `mine_tools(role)` | `orchestration_tools = on`: the role's list plus `ORCHESTRATION_TOOLS` |
| `--disallowedTools=<tool>`, Mine | `mine_disallowed_tools(role)` (orchestration tools included) | `orchestration_tools = on`: `ORCHESTRATION_TOOLS` left out of the deny rules |
| `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` (process and `--settings` `env`), Mine | every Mine launch | `orchestration_tools = on`: not set for workers (background agents are orchestration tools, rule 10). The leader keeps it if task 1, item 6 finds that a background subagent breaks the conductor (the orchestration would stop working, the plan's premise for a fixed rule); otherwise not set for the leader either. |
| `--settings=<file>` | when the file has content | omitted when the matrix leaves the file empty (an Isolated worker with the guard off, the sandbox off and no Mine gate) |

- `settings(guard, sandbox, mine)` becomes `settings(&SettingsPlan)`, with `SettingsPlan { command_hooks: Option<&str matcher>, agent_gate: bool, write_block: bool, sandbox: Option<&SandboxSpec>, background_env: bool, hook_domains: bool }`, built from the request in one place (`settings_plan(request)`). A unit test walks all combinations of the five settings, for both sources and both roles, and checks each row of the matrix.
- `deny_rules(allow_remotes: bool)` becomes `deny_rules(GitGuard)`.
- Hook text: the settings file and the deny rules never name `allow` (unchanged).
- Addendum 2026-12-10 (after task 1): `excludedCommands` is only `git push *` and `git ls-remote *` (section C). The leader's `--tools` never has `ScheduleWakeup`, and a Mine leader keeps it in its deny rules (section B). The leader keeps the background variable with the setting on or off (item 6). Decided by the user on 2026-12-10: with the guard off and a sandbox block, the settings file gets a PreToolUse-only command hook for the sandbox's exclusion check (A1). The leader never gets `CronCreate`, `CronDelete` or `CronList` either (A2).

### 3. Event vocabulary (`event.rs`, Claude Code parser)

| Change | Wire | Source line |
|---|---|---|
| `SessionStarted.permission_mode: Option<SessionMode>`, `SessionMode { name: String, unprompted: bool }` | `#[serde(default, skip_serializing_if = "Option::is_none")]`: old entries serialize as before | `init.permissionMode`. `unprompted` is true for `bypassPermissions` and `auto`, false for `default`, `acceptEdits`, `plan` and `dontAsk`, and **true for an unknown name** (fail closed: the runner then expects the sandbox). |
| `ToolCall.external: Option<ExternalWork>`, `ExternalWork { Worktree, Schedule, Remote, Message, Workflow }` | same rule | A `tool_use` named `EnterWorktree` (`Worktree`), `CronCreate` or `ScheduleWakeup` (`Schedule`), `RemoteTrigger` (`Remote`), `SendMessage` (`Message`), `Workflow` (`Workflow`), and an `Agent`/`Task` call whose input has `isolation: "worktree"` (`Worktree`). Tools that only read or stop work (`ExitWorktree`, `CronDelete`, `CronList`, `ListAgents`, `TaskStop`) are not marked. The mapping lives in the adapter (`external_work(tool, input)`), next to `ORCHESTRATION_TOOLS`. |
| `Subagent.background: bool` | `#[serde(default, skip_serializing_if = "std::ops::Not::not")]` | `task_started.is_backgrounded`. A background subagent is marked like `external` in the views (rule 10: "background agents"). |

- The parser does not know the settings: it marks the calls whatever the setting. With the setting off, such a call is denied and shows as a denial, so a mark on an attempt does no harm.
- `RunnerRecord::ChangedFiles` gains `nested_worktrees: Vec<String>` (skip when empty, Design 5).
- Addendum 2026-12-10 (after task 1): `nested_worktrees` becomes `left_out: Vec<LeftOut>` with a reason (section A). `SessionStarted` gains `sandboxed: Option<bool>` from `init.sandbox_enabled` (section E). `command_lifecycle` becomes `AgentEvent::ScheduledTurn`, and `Schedule` calls are tagged "scheduled", not "outside the board" (section B).

### 4. Runner, guard and hooks

**Guard registration (`orchestrator/guard.rs`).** `WorkerSpec.allow_remotes` becomes `git_guard: GitGuard`. `classify` receives `allow_remotes = git_guard == RemotesAllowed`. A worker with the guard off is registered only for its `Agent` gate (Mine with the orchestration tools off). If a command payload still arrives, `pre` answers empty and remembers the call as `Allowed`: nothing is classified, nothing is recorded. `post` records `git_remote_command` notices only for `RemotesAllowed` (rule 3, middle value).

**The tripwire follows the guard (rule 4).**

- `git_guard != Off`: unchanged. The observer stops a worker as `guard_bypassed` for a command result the hook never saw or had refused, with the exemption for calls the CLI blocks before running (`pre_execution_blocks`).
- `git_guard == Off`: the runner gets no command observer (`StreamWatch.observer: None` for commands), and **no worker is ever stopped as `guard_bypassed`**, the `Agent` gate's tripwire included. With the orchestration tools off, the gate still answers `deny` for a subagent that asks for its own worktree. If the gate cannot run (managed `allowManagedHooksOnly`), the subagent gets its worktree and the repository check reports its `worktree-agent-<id>` branch (rule 5), as agent configuration Design 4 already states for that case (decided by the user on 2026-12-10, Decisions 3).

**Refusals name the setting.** `git_guard::refusal_reason` ends with the setting: "...is refused by this orchestration's git guard." The edge case "the user allowlists `git *` with the guard on" is covered: the deny rule or the hook refuses, and the reason the model and the log get names the git guard.

**`run_checks` follow the guard** (`leader/checks.rs`): `GuardContext` takes `allow_remotes` from `RemotesAllowed`. With `Off`, `validate_commands` checks the allowlist only and skips the classifier. The worktree checks (missing or relative worktree refused) stay.

**From your settings and the sandbox (rule 7, the plan's first "To verify" item).** Briareu cannot read every source of the user's mode (managed settings can come from MDM or the console). So it predicts the mode before launch and checks it at the first `init`:

1. **Prediction** (`orchestrator/user_mode.rs`, new). The function `predict(claude_config_dir) -> Predicted { Unprompted, Asks, Unknown }` reads `permissions.defaultMode` from `<claude_config_dir>/settings.json` only, because project and local files cannot set an unprompted mode (Background). It returns `bypassPermissions` or `auto` as `Unprompted`, another known mode or no key as `Asks`, and an unreadable file, invalid JSON or an unknown mode as `Unknown`. The read is bounded (64 KiB) and runs on the blocking pool.
2. **Launch.** A worker with `from_settings` and the sandbox on gets the OS sandbox block when the prediction is `Unprompted` or `Unknown`, with `autoAllowBashIfSandboxed: false`. The permission flow still decides what runs (an allowlisted command in an asking mode keeps running, inside the sandbox), and everything that runs is confined. With `Asks` it gets no sandbox block, as **The orchestration's allowlist** does (rule 7: "commands granted by the allowlist run as the user granted them").
3. **Check at init** (`runner.rs::StreamWatch`, next to `check_briareu_server`). The launch has `PermissionMode::UserSettings`, `confine` and no sandbox block, and the first `SessionStarted` reports `permission_mode.unprompted == true`. Then the runner stops the agent through `SelfStop` with the new `WorkerFailureReason::UnsandboxedMode` (`unsandboxed_mode`), before the first model request (the `init` line precedes it, as `config_conflict` relies on). The message: "Your settings make this agent run commands without asking (`<mode>`), and Briareu's sandbox is on for this orchestration, but the agent was started without it because Briareu read another mode from your settings. It was stopped before it ran anything. A managed policy can set the mode; set the mode in your user settings, or start a new orchestration with **Skip permission prompts** or with the sandbox off."
4. **The other direction.** If the prediction says `Unprompted` or `Unknown` and the session asks, the agent runs with the sandbox around commands its rules allow. That is stricter than rule 7 asks, never looser, so no stop is needed.
5. **Sandbox unavailable.** If the prediction calls for the sandbox and `SandboxSupport` refuses, the creation is refused as rule 8 says (Design 6). A later launch where it became unavailable ends `sandbox_unavailable`, as today.

Task 1, items 1 and 2, verify the CLI facts this relies on. If the CLI accepts no unprompted mode from the user's file in `-p`, step 1 always returns `Asks` and step 3 stays as the backstop.

**`TMPDIR` and the bridge-socket stop** apply to every launch with a sandbox block and to every Mine worker, as today.

**Deny-list.** `launch_deny_list` belongs to the sandbox: it is built whenever the launch has a sandbox block, whatever the git guard. With the guard off and the sandbox on, the user's branches, tags and `HEAD` stay read-only to the agent's shell. The orchestration's own namespace stays writable: the orchestration branch and the other workers' branches. This is the "confined to its worktree" of rule 7, and the plan's edge case "guard off, a worker moves the orchestration branch or another worker's branch: nothing refuses it" still holds. With the guard not `on`, `excludedCommands` lets the remote commands leave the sandbox, as today's opt-in does (Alternatives). Addendum 2026-12-10 (after task 1): an excluded command runs outside the sandbox, so the deny-list does not bind it. Only `git push *` and `git ls-remote *` are excluded (the user's decision), the guard reads remote commands' operands under `remotes_allowed`, and with the guard off a narrow hook owned by the sandbox refuses the escaping forms of the two excluded commands (decision A1, section C).

### 5. Nested worktrees are not the agent's changes (edge case, `git.rs`, runner, `apply/`)

Addendum 2026-12-10 (after task 1): task 1 found that `EnterWorktree` and `isolation: worktree` create their worktree in the user's main checkout, not here (section A). This section now covers repositories inside the worktree from any cause, plus the sandbox placeholders (section D), listed in `left_out`.

With the orchestration tools on, the CLI can create a worktree inside the agent's folder (`EnterWorktree`; task 1, item 5 records where). `git status` would list it as an untracked directory, and `git add -A` would stage it as a gitlink.

- `Git::changed_files`, `has_uncommitted` and `commit_leftovers` leave out any untracked directory that holds a `.git` entry (file or folder). Detection uses `git status --porcelain=v2 -z --untracked-files=normal`: an untracked entry ending in `/` is a directory, checked for `.git`. Staging uses `:(exclude)<path>` pathspecs. Pinned by `tests/git_contracts.rs` (fact 31: an embedded repository shows as one `?` entry ending in `/`, and the exclude pathspec keeps it out of `git add -A`).
- The runner's `changed_files` record carries them in `nested_worktrees`. The worker's events show the row "Left out of the changes: `<path>` (a worktree the CLI created)".
- Manual Apply's uncommitted files (`apply/source.rs`) use the same list, so Apply never writes them.
- A worktree the CLI creates in the user's main checkout (where task 1 of agent configuration found `isolation: worktree` subagents go) is the user's folder. The repository check reports its branch (rule 5), and Apply treats the folder as the user's own content, as rule 1 says.

### 6. Orchestrator

**Inputs.** `NewOrchestration` and `NewLeaderOrchestration` (core and API) replace `bypass_permissions` and `allow_git_remotes` with `protections: ProtectionSettings` (`#[serde(default)]`). The API does not keep the old keys. The CLI maps them for old files (Design 8).

**Validation** (`validate.rs`, `leader/create.rs`), each a field error on `protections.<field>`:

| Combination | Answer |
|---|---|
| `permission_mode = from_settings` and `workers_config = isolated` | `invalid_input`, `protections.permission_mode`: "From your settings needs the workers to load your configuration (Mine); with Isolated there are no settings of yours to take the mode from." |
| `permission_mode = skip_prompts`, `sandbox = on`, sandbox unavailable | `bypass_unavailable` (code kept), with `fields: [protections.permission_mode]` and the message "Skipping permission prompts with Briareu's sandbox on needs bubblewrap and socat (missing: socat). Install them, or turn Briareu's sandbox off: agents can then write anywhere your user can." (rule 8) |
| `permission_mode = from_settings`, `sandbox = on`, sandbox unavailable, prediction `Unprompted` | the same `bypass_unavailable`, with the message saying the user's settings skip prompts |
| anything else | accepted, `skip_prompts` with the sandbox off included (edge case) |

`Inner::check_bypass(bypass)` becomes `check_sandbox(&ProtectionSettings, predicted)`.

**Stored once, read by every launch** (rule 13). The creation change set writes the five columns. They are never updated. Every launch site reads them, never a default: `dispatch.rs::launch_request` (manual workers), `leader/dispatch.rs::start_worker` (first runs, reruns, replan workers), `leader/session.rs` (first launch, restart and resume: only the orchestration-tools setting and, for a Mine leader, the gate and `env` that follow from it). `sandbox_spec(orchestration, allow_remotes)` becomes `sandbox_spec(&ProtectionSettings, predicted)`. It returns `Some` for `skip_prompts` with the sandbox on (`auto_allow: true`) and for `from_settings` with the sandbox on and an `Unprompted` or `Unknown` prediction (`auto_allow: false`). The prediction is taken at each launch, so a rerun follows the user's current file.

**Briefs** (`leader/prompts.rs`): `git_guard_line(GitGuard)`:

- `On`: today's line.
- `RemotesAllowed`: today's remotes line.
- `Off`: "- Git runs without Briareu's checks in this orchestration; work only on your own branch and in your worktree."

With the sandbox off, `TMPDIR_LINE` stays (the instruction is still right). Snapshots are added: `worker_footer_guard_off`, `manual_footer_guard_off`.

**Recovery** (`recovery.rs`): the `remotes_allowed` of an interrupted worker's check comes from the stored git guard (`git_guard != On`).

**Repository check (rule 5, `repo_check.rs`).**

- `Ignore.remotes_allowed` becomes true for `RemotesAllowed` and `Off`, so remote-tracking refs move without a notice in both.
- **Briareu's own branches are now checked against what Briareu recorded**, not ignored:
  - **The orchestration branch** (leader mode) must equal the stored `orchestration_tip`. The comparison runs under the repository lock (`repo_lock`), which accept holds through its merge and its store write, so a concurrent accept is never taken for a foreign move.
  - **Another worker's branch** of the same orchestration whose worker is final must equal the tip recorded at its end (`result_commit`, which follows the leftover commit). A branch whose worker is still `starting` or `running` is skipped, because that worker moves it itself. Gap, stated: worker A resetting worker B's branch while B runs is seen only through B's result and the leader's review.
  - The checked worker's own branch stays ignored. A Briareu branch the store records as removed is not reported.
- A difference is one more entry of the same `repository_changed` record and notice ("briareu/ab12cd34/_orchestration moved 1a2b3c4 -> 9f8e7d6"). It reports and never stops (rule 5). `without_reported` still drops repeats.

**Stop before losing accepted work (rule 6).**

- **Accept** (`leader/accept.rs`): the existing `orchestration_branch_intact()` refusal stays. Its text gains the found tip: "the orchestration branch <b> moved from <expected> to <found> outside Briareu; nothing was accepted. Put it back with `git branch -f <b> <expected>`, or start a new orchestration." The `DispatchHalted` record is unchanged.
- **Apply and preview** (`orchestrator/apply.rs::plan_for`, leader mode): after the existence check, the branch tip must equal `orchestration_tip`. Otherwise `apply_blocked` with the new `ApplyBlocker::OrchestrationBranchMoved { branch, expected, found: Option<String> }`, and nothing is written. Manual mode has no orchestration branch and is unchanged.
- "Briareu's own accept steps" are the merges of `accept.rs`, which update `orchestration_tip` in the same locked step. Nothing else moves that branch, so the stored tip is the expected value.

### 7. API (`api/`, ts-rs, re-exported)

| Method or type | Change |
|---|---|
| `NewOrchestration`, `NewLeaderOrchestration` | `protections: ProtectionSettings` (default: Briareu defaults); `bypass_permissions` and `allow_git_remotes` removed. |
| `OrchestrationSummary` | `protections: ProtectionSettings` and `protection_differences: Vec<ProtectionDifference>` (both stored values, never recomputed from current defaults); `permission_mode` and `allow_git_remotes` removed. |
| `WorkerView` | `bypass_permissions` becomes `skips_prompts: bool`: the orchestration's mode is `skip_prompts`, or the session reported an unprompted mode (`workers.session_mode`). `session_mode: Option<SessionMode>`. |
| `AppInfo` | `protection_defaults: ProtectionSettings`. `tools.sandbox` unchanged. |
| `WorkerFailureReason` | `unsandboxed_mode`. |
| `ApplyBlocker` | `orchestration_branch_moved { branch, expected, found }`. |
| `AgentEvent` | `session_started.permission_mode`, `tool_call.external`, `subagent.background` (Design 3). |
| `RunnerRecord::ChangedFiles` | `nested_worktrees`. |
| Errors | `invalid_input` on `protections.permission_mode`; `bypass_unavailable` now carries `fields`. |

No new method: `api` keeps 31 methods. All requests stay local (no auth: the core serves only its own clients). JSON round-trip tests cover every new type. The bindings are regenerated with `cargo test -p briareu-core export_bindings`, never hand-edited.

### 8. Headless CLI (`crates/briareu-cli`)

- **Input files** (`run` and `lead` read the API types): `"protections": {"git_guard": "off", "sandbox": "on", ...}`, every field optional (rule 14).
- **Legacy keys** (`bypass_permissions`, `allow_git_remotes`), read before deserializing: `true` maps to `permission_mode: skip_prompts` or `git_guard: remotes_allowed`, and `false` maps to nothing. A legacy key next to the same setting under `protections` with another value is `CliError::Input` ("bypass_permissions and protections.permission_mode disagree"). Each legacy key prints one stderr notice: "briareu: bypass_permissions in <file> is deprecated; use protections.permission_mode" (decided by the user on 2026-12-10, Decisions 2). `--allow-git-remotes` stays as an alias the same way.
- **Options**, for `run` and `lead`, each replacing the file's value:
  - `--git-guard <on|remotes-allowed|off>`
  - `--sandbox <on|off>`
  - `--permission-mode <allowlist|from-settings|skip-prompts>`
  - `--orchestration-tools <off|on>`

  `--allow-git-remotes` stays as a hidden alias of `--git-guard remotes-allowed` (`conflicts_with = "git_guard"`).
- **`show`**: `Permissions:` and `Git remotes:` become one line after `Config:`, either `Protections: Briareu defaults` or `Protections: Git guard off · Sandbox off · Permission prompts skipped` (labels below, joined with " · "). `--json` carries `protections` and `protection_differences`.
- **Texts** (`format.rs`, `error.rs`, `apply_text.rs`):
  - `unsandboxed_mode` advice: "set the mode in your user settings, or run again with --permission-mode skip-prompts, or with --sandbox off".
  - `bypass_unavailable` advice: "install what is missing, or run again with --sandbox off (agents can then write anywhere your user can), or with --permission-mode allowlist".
  - The `orchestration_branch_moved` blocker: "the orchestration branch <b> moved from <expected> to <found> outside Briareu; put it back with git branch -f <b> <expected>".
  - `guard_bypassed` advice gains "or start a new orchestration with --git-guard off".
- **Live stream and `log`**: a `tool_call` with `external` prints `[outside the board] <tool>`; a background `subagent` prints "started in the background"; `changed_files` with `nested_worktrees` prints the left-out line.

Difference labels, the same in the CLI and the UI:

| Difference | Label |
|---|---|
| `git_remotes_allowed` | Git remotes allowed |
| `git_guard_off` | Git guard off |
| `sandbox_off` | Sandbox off |
| `permission_mode_from_settings` | Permission mode from your settings |
| `permission_prompts_skipped` | Permission prompts skipped |
| `orchestration_tools_on` | CLI orchestration tools on |

### 9. Frontend (`src/`)

**Store and libraries.**

- `lib/newOrchestrationForm.ts`: `bypassPermissions` and `allowGitRemotes` become `protections: ProtectionSettings` (seeded from `appInfo.protection_defaults`, Briareu defaults until it lands), `advancedOpen: boolean`, and `modeReset: boolean`. New actions:
  - `protection { field, value }`;
  - `advanced_toggled`.
  - When the workers' effective source leaves Mine while `permission_mode` is `from_settings`, the reducer sets it back to `allowlist` and sets `modeReset` (edge case). The next `protection` action clears it.
  - `toNewOrchestration` and `toNewLeaderOrchestration` send `protections`.
- `lib/protections.ts` (new, pure): `differencesOf(settings, defaults)` (the same order as the core) and `fromSettingsAvailable(effectiveSources)`. No copy in `lib/`.
- `lib/appStore.ts` and `lib/appState.ts`: no new call. Fixtures in `test/fixtures.ts` gain the new fields.

**New orchestration, both forms** (`components/new-orchestration/AdvancedSettings.tsx`, `ProtectionField.tsx`, CSS modules, `messages.ts`; `PermissionSettings.tsx` and its CSS module are removed):

- **Advanced** sits after the allowlist, as a disclosure (`ui/Disclosure`, new generic primitive: a button with `aria-expanded` and `aria-controls`, the region after it). Collapsed by default. While collapsed, the summary line under the button reads "Briareu defaults", or the difference labels joined with `joinFacts` ("Git guard off · Sandbox off").
- Each setting is a radio group (the `ui/useRovingRadio` keyboard model) with a label. Each value has its one-line consequence as its description (`aria-describedby`), so the consequence is read with the value. The prototype decides whether a group is a `Segmented` with hints, as in `ConfigurationField`, or a vertical list.

| Setting | Value: consequence line |
|---|---|
| Git guard | **On**: "Git commands that reach a remote, another folder or another branch are refused." · **On, remotes allowed**: "Agents can push, pull and fetch with your remotes, and each such command shows in Needs you. Other folders and branches stay refused." · **Off**: "Git runs as in your terminal, with your remotes, credentials and SSH keys. Briareu refuses nothing, its own branches included, and reports what changed after each run." |
| Briareu's sandbox | **On**: "File tools write only inside each agent's copy, and agents that run commands without asking run them inside the OS sandbox." · **Off**: "Agents can write anywhere your user can, your folder included." |
| Permission mode | **The orchestration's allowlist**: "Edits inside each copy are accepted; commands run only when the allowlist grants them." (with Mine workers, a second sentence: "Your permission rules apply too.") · **From your settings**: "Briareu sets no mode: the mode and rules in your Claude Code settings decide, as in your terminal. If your settings set no mode, anything that needs approval is refused and listed." · **Skip permission prompts**: "Every action runs without asking, except what the git guard, the sandbox and deny rules refuse." |
| The CLI's orchestration tools | **Off**: "Agents cannot start worktrees, background agents, scheduled runs, workflows or messages to other sessions." · **On**: "What they start is not on the board, Cancel and quitting Briareu do not stop it, and its cost is not counted. Subagents that ask for their own worktree get one inside your folder, on a branch of their own." |
| Permission prompts | **Deny and list** (read-only text, not a control): "Anything that would ask is refused at once and listed. Ask in Briareu comes later." |

- Addendum 2026-12-10 (after task 1): the orchestration tools' **On** consequence, Mine warning item 12, the header line for `orchestration_tools_on`, the event tags and the `left_out` rows are replaced by the texts of the Addendum, section F. Section F also adds the leader note and the sandboxed-remotes line under Git guard.
- **From your settings** is a disabled option, with the reason "Only when the workers load your configuration (Mine).", while the workers' effective source is Isolated. In leader mode, a note under Permission mode says "The leader never edits or runs commands, so this applies to the workers." (it replaces `SKIP_PROMPTS_NEVER_LEADER`).
- **Sandbox unavailable** (`appInfo.tools.sandbox`): with the sandbox on and **Skip permission prompts** chosen, a warning line under the setting gives the reason ("Needs bubblewrap and socat (missing: socat).") and a `ui/LinkButton` **Turn Briareu's sandbox off**. The core's `bypass_unavailable` field error shows in the same place on submit.
- **Mode reset**: "Permission mode went back to the orchestration's allowlist: Isolated workers have no settings of yours to take it from." This is a polite live region under Permission mode, shown while `modeReset` is set.
- **Warnings for changed values**: **Sandbox off** together with **Skip permission prompts**, or with **From your settings**, adds "Agents can write anywhere your user can, your folder included." under Permission mode (edge case). **Orchestration tools on** shows its consequence as a warning-toned line.

| State | Behavior |
|---|---|
| Loading | Until `app_info` lands, the summary says "Briareu defaults" and every control is disabled with its default value. |
| Default | Advanced is collapsed and the summary says "Briareu defaults". |
| Changed | The summary names each difference. It is a polite live region, read once per change while collapsed. |
| Mine selected | **From your settings** becomes available. |
| Error | Core field errors (`protections.*`) show under their setting. Advanced opens itself when a field error lands inside it, and focus goes to the first erroneous setting. |
| Success | The orchestration starts with its settings stored (rule 13). |
| Permission denied, offline | Not applicable: no accounts, every choice is local. |

**Mine warning (rule 12)** (`MineWarning.tsx` takes `protections` instead of `gitRemotes`). Whole sentences, chosen per setting:

- Item 3: sandbox on, today's text. Off: "Briareu's sandbox is off, so your own sandbox settings apply as in your terminal."
- Item 6: `allowlist` or `skip_prompts`, today's text. `from_settings`: "Your permission mode decides what runs without asking, as in your terminal."
- Item 7 splits into 7a (git) and 7b (files):
  - 7a, `on`: "Briareu still refuses git commands that reach beyond an agent's folder; your settings cannot lift that."
  - 7a, `remotes_allowed`: "Briareu still refuses git commands aimed at another folder or branch; your settings cannot lift that."
  - 7a, `off`: "Briareu's git guard is off, so nothing refuses git commands."
  - 7b, sandbox on: "Briareu keeps file edits inside each copy; your settings cannot lift that."
  - 7b, sandbox off: no item.
- Item 11 (hook rewrite): shown only while the git guard is not `off`.
- Item 12: orchestration tools off, today's text. On: "Subagents that ask for their own worktree get one inside your folder, because the CLI's orchestration tools are on."

**Orchestration view.**

- **Header** (`OrchestrationHeader.tsx`): the source notice and the bypass notice become **one notice** when the orchestration differs in anything.
  - Title: with any protection difference, "This orchestration changes Briareu's protections" (warning tone); with only Mine sources, today's info notice, unchanged.
  - First line: the sources and the differences joined with `joinFacts`, as rule 16 writes it ("Workers: your configuration · Sandbox off · Git guard off"). The source sentences of `configSentence` and the difference labels are whole strings, joined as a list, never built from fragments.
  - Then one consequence line per high-impact difference:
    - `sandbox_off`: "Agents can write anywhere your user can, your folder included.";
    - `permission_prompts_skipped`: today's `BYPASS_NOTICE_TEXT`;
    - `git_guard_off`: "Git runs as in your terminal; changed refs are reported after each run.";
    - `orchestration_tools_on`: "Work started with the CLI's orchestration tools is not on the board, not stopped by Cancel and not counted."
- **List row** (`OrchestrationRow.tsx`): the visually hidden text carries the same first line (rule 16).
- **Cards and inspector** (`cardModel.ts`, `BoardCard.tsx`, `GraphView.tsx`, `OrchestrationPage.tsx`, `WorkerPanel.tsx`): the bypass mark reads `skips_prompts`.
- **Events** (`eventRows.ts`, `entryDisplay.ts`, `EventRow.tsx`): a `tool_call` with `external` carries an "outside the board" tag and the title "Started outside the board: Briareu does not show, stop or count it." A background subagent's start row carries the same tag. The `changed_files` row lists `nested_worktrees` as left out.
- **Failure text** (`worker/messages.ts`): `FAILURE_TEXT.unsandboxed_mode`, "Your settings skip permission prompts, and Briareu's sandbox was not started for this agent, so it was stopped before it ran." The `guard_bypassed` text gains "If a policy on this machine blocks Briareu's hooks, start a new orchestration with the git guard off."
- **Apply blocker** (`apply/messages.ts`): `orchestration_branch_moved`, "The orchestration branch {branch} moved from {expected} to {found} outside Briareu, so nothing was applied. Put it back to {expected} to apply."

Design tokens: the new parts use existing tokens and primitives (`Notice`, `Segmented` or the roving radio, `LinkButton`, `Chip`, `Dot`). `ui/Disclosure` uses existing tokens. If the prototype needs a new measure, it is proposed with the prototype and written to `DESIGN_SYSTEM.md` by the main session after the user's yes, never by a task.

### 10. Data model and migration (`store/migrations/0009_protection_settings.sql`)

SQLite cannot widen the `permission_mode` CHECK in place, so `orchestrations` is rebuilt, as 0002 rebuilt `tasks`. Migrations run with `foreign_keys` off (`prepare_database`), and the entry carries `.foreign_key_check()`.

```sql
-- Protection settings. No down migration: restore briareu.sqlite3.bak-v8 and install the previous build.
CREATE TABLE orchestrations_new (
  -- every column of today's table, in today's order, with the same types and CHECKs, except:
  permission_mode     TEXT NOT NULL DEFAULT 'allowlist'
    CHECK (permission_mode IN ('allowlist', 'from_settings', 'skip_prompts')),   -- rule 9, never updated
  -- allow_git_remotes is dropped; after workers_config and leader_config:
  git_guard           TEXT NOT NULL DEFAULT 'on'
    CHECK (git_guard IN ('on', 'remotes_allowed', 'off')),                       -- rule 3, never updated
  sandbox             TEXT NOT NULL DEFAULT 'on' CHECK (sandbox IN ('on', 'off')),               -- rule 7
  orchestration_tools TEXT NOT NULL DEFAULT 'off' CHECK (orchestration_tools IN ('off', 'on')),  -- rule 10
  permission_prompts  TEXT NOT NULL DEFAULT 'deny_and_list'
    CHECK (permission_prompts IN ('deny_and_list'))                              -- rule 11
);
INSERT INTO orchestrations_new (<every kept column>, permission_mode, git_guard)
  SELECT <every kept column>,
         CASE permission_mode WHEN 'bypass_permissions' THEN 'skip_prompts' ELSE 'allowlist' END,
         CASE allow_git_remotes WHEN 1 THEN 'remotes_allowed' ELSE 'on' END
  FROM orchestrations;
DROP TABLE orchestrations;
ALTER TABLE orchestrations_new RENAME TO orchestrations;
CREATE INDEX orchestrations_by_last_event ON orchestrations (last_event_id);
ALTER TABLE workers ADD COLUMN session_mode TEXT;   -- JSON SessionMode from the newest init; NULL until reported
```

- **Backfill** (edge case "an orchestration made before this plan"): the remotes opt-in maps to the git guard, the bypass opt-in to the permission mode, and everything else takes the Briareu defaults, which is what those orchestrations ran with.
- `store/rows.rs`: the text enum `PermissionMode` is replaced by the adapter's `PermissionModeSetting` (text values above), and `allow_git_remotes` by `protections: ProtectionSettings` on `OrchestrationRow` and `OrchestrationInsert`. `WorkerRow` and `WorkerPatch` gain `session_mode`. `live.rs` patches it from `SessionStarted` in the same change set as the entry (the log rule).
- `MIGRATIONS` gets the comment pattern of the earlier entries. The backup `bak-v8` is written by the existing pre-migration step.

### 11. Security and privacy

- Every relaxation is opt-in per orchestration, shown with its consequence before creation and in the header for the whole run (rules 15, 16). The defaults are byte-identical to today's launch.
- Briareu's own writes are unchanged by any setting: Apply, Undo and the first commit only (rule 1). The git confinement test (`commits_and_ref_moves_are_confined_to_the_allowlist`) is unchanged. No new function commits or moves a ref.
- With the sandbox off, an agent can write in the user's folder. Apply treats that as the user's own edits (combined or reported, never overwritten, apply rules 7 to 9), which the existing three-way preview already does.
- `user_mode.rs` reads one key from the user's settings file, bounded, and never logs or stores the file. Only the mode name the session reports is stored (`session_mode`).
- Text from the agent (tool names, nested worktree paths) is untrusted: `visibleText` in the UI, `terminal_safe` in the CLI.
- Permission prompts are never answered and never wait (rule 11, unchanged).

### 12. Observability

- `tracing` `info` at each worker launch: orchestration id, worker id, role and the five settings as values (never the token or a command).
- `warn` for `unsandboxed_mode` (worker id, the reported mode), for a guard-off orchestration's `repository_changed` on a Briareu branch, and for `orchestration_branch_moved` (branch, expected, found).
- The durable records are the log entries (`session_started` with the mode, `repository_changed`, the `changed_files` record) and the stored settings. No metrics or alerts exist in a local desktop app.

### 13. Prototype (approved by the user before tasks 15 and 16)

The plan's UI is **not yet in `docs/concepts/ui-mockups/`** (checked 2026-12-10: no Advanced section, no differences notice). Task 2 adds it, in both themes at 1440 by 900, with the story's data (`/home/user/projects/sales`):

- `new.html` and `new-manual.html`:
  - Advanced collapsed with "Briareu defaults";
  - collapsed with two differences;
  - expanded at defaults;
  - expanded with Git guard off, Sandbox off and **Skip permission prompts** (the extra warning line);
  - **From your settings** disabled (Isolated) and enabled (Mine);
  - the mode-reset line;
  - orchestration tools on with its warning;
  - the Mine warning with items 3, 6, 7a, 7b and 12 in their changed variants.
- `states.html`: the loading state, the sandbox-unavailable line with **Turn Briareu's sandbox off**, the core's field errors, the `unsandboxed_mode` failure, the `orchestration_branch_moved` blocker, an event row tagged "outside the board", and the left-out nested worktree row.
- `running.html` and `manual.html`: the header notice with several differences (leader with Mine workers, and manual), and the info-only notice for comparison.
- `home.html`: the list row's hidden text with differences (annotation).
- `board.html`: a card with the skips-prompts mark from **From your settings**.

The mockups README gets a "Protection settings" section. Any new measure is listed for the user's yes, not written to `DESIGN_SYSTEM.md`.

### 14. Rollout

- **No feature flag.** Every setting defaults to today's behavior, existing rows are backfilled to what they ran with, and the default launch is byte-identical.
- **Revert**: install the previous build and restore `briareu.sqlite3.bak-v8` (migration 0009 has no down migration and drops `allow_git_remotes`). An orchestration created with this build cannot be read by the previous one without the restore.
- **Phases follow the task order**: verification, prototype, core, CLI, real-run check, frontend, end-to-end check.

### 15. Documentation (handed to `docs-writer` with the tasks' `needs_docs`)

- `docs/concepts/agent-cli-contracts.md`: written by tasks 1 and 13 themselves (their Files).
- `docs/concepts/architecture.md`:
  - Workers: the settings matrix in short;
  - Guard, sandbox and the repository check: the three guard values, the tripwire rule, `unsandboxed_mode`, the deny-list belonging to the sandbox, Briareu's branches checked;
  - Storage: migration 0009, schema version 9;
  - the event fields;
  - the apply blocker.
- `CONSTRAINTS.md`: none from this feature's tasks. The leader line (Decisions 1) is amended by `docs-writer` separately, on 2026-12-10; if task 1, item 7 triggers the fallback, the line is revisited with the user.
- README: the Advanced section, each setting and its consequence, the CLI's `protections` and options, and the legacy keys.
- `crates/briareu-core/CLAUDE.md`, Gotchas: "the default launch of every setting combination's Briareu defaults stays byte-identical; the matrix test guards it".
- `TASKS.md`: the item checked when the feature is delivered.

## Alternatives considered

| Choice | Alternatives | Decision |
|---|---|---|
| Storing the permission mode | (a) keep `permission_mode` (`accept_edits`/`bypass_permissions`) and add a `permission_from_settings` flag; (b) rebuild `orchestrations` with one three-valued column | **(b)**. (a) leaves two columns to read together forever and a fourth meaningless combination. The rebuild follows 0002's tested pattern and also drops `allow_git_remotes`, so one value per setting is the only source of truth. |
| The sandbox for **From your settings** (plan, To verify 1) | (a) always wrap commands in the sandbox; (b) only from the `init` line, relaunching; (c) read every settings source before launch; (d) predict from the user's file, check at `init`, stop on an unprompted mismatch | **(d)**. (a) breaks rule 7's "commands granted by the allowlist run as the user granted them" and needs the sandbox installed for every Mine orchestration. (b) runs the user's `SessionStart` hooks and MCP servers twice. (c) cannot read MDM or console-managed settings. (d) is right for every source the docs allow (user and managed only, Background), fails closed for the rest before anything runs, and never runs looser than rule 7. |
| Deny-list with the guard off and the sandbox on | (a) keep it with the sandbox; (b) drop it with the guard | **(a)**. Rule 7 promises "confined to its worktree", and the deny-list is what narrows the sandbox's writable common `.git` (contracts, "Narrowing the common `.git`"). The orchestration's own branches stay writable, so the plan's guard-off edge cases hold. |
| Briareu's branches in the repository check (rule 5) | (a) per-run before/after comparison, attributing moves; (b) compare with what Briareu recorded (`orchestration_tip` under the lock, `result_commit` of final workers) | **(b)**. With concurrent workers and accepts, a before/after diff cannot tell Briareu's own moves from an agent's. Recorded values can, and they are what accept and Apply rely on. |
| Rule 6 for Apply | (a) keep applying the stored tip; (b) refuse when the branch moved | **(b)**, as the plan decides. (a) would quietly ignore what moved the branch, and a later accept merges onto the moved branch. |
| Marking work started outside the board | (a) a UI-only list of tool names; (b) `ToolCall.external` and `Subagent.background` from the parser | **(b)**. The CLI's `log` and every future client need it, and the provider knowledge stays in the adapter (core convention). |
| Legacy CLI keys | (a) remove them; (b) map them in the CLI with a notice | **(b)**, decided by the user on 2026-12-10 (Decisions 2). Old files keep their meaning: an ignored `bypass_permissions: true` would silently change a run. |

## Trade-offs

- **A one-time table rebuild** of `orchestrations` in exchange for one column per setting with real CHECKs.
- **Prediction plus a stop, not a perfect pre-launch answer**, for **From your settings**: a managed mode Briareu cannot read fails the worker at `init` (cost 0) instead of running it unsandboxed.
- **Guard off has no tripwire at all**, the `Agent` gate's included (rule 4 literally). If a policy disables hooks, a subagent can get its worktree. The repository check then reports it after the run instead of stopping the run.
- **Another worker's branch moved while that worker runs** is not attributed (Design 6). Detection covers the orchestration branch and finished workers. Running ones are covered by their result and the leader's review.
- **The parser marks orchestration-tool calls whatever the setting.** A denied call with the setting off still shows its mark next to the denial.

## Testing

Suites by the root `CLAUDE.md` Testing commands:

- `cargo fmt --all --check`
- `cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings`
- `cargo test --locked`
- `npm run lint && npm run typecheck && npm test`
- `cargo test -p briareu-core export_bindings`

No on-demand suite exists.

### Per module

Addendum 2026-12-10 (after task 1): the Addendum's section G adds cases to these rows, and its business rule note extends the coverage table below.

| Module | Tests (cases) |
|---|---|
| `adapter/mod.rs` | Each enum's default and JSON; `ProtectionSettings` from `{}` and from a partial object (rule 14); `differences()` for each value and the display order; `validate_for`: `UserSettings` refused on a leader and with Isolated, `BypassWithoutSandbox` only with `confine`, `WorkerWithoutGuard` only when a hook is due. |
| `adapter/claude_code.rs` (unit) | Every existing Isolated and Mine assertion unchanged at the defaults (worker, bypass with and without remotes, leader, Mine worker and leader). The **matrix test** over all combinations of the five settings, both sources and both roles checks each row of Design 2: no `--permission-mode` for `from_settings`; deny rules per guard value; no command hooks with the guard off; no gate and no deny rules for orchestration tools with the setting on; `ORCHESTRATION_TOOLS` in `--tools` with it on; no write block or sandbox with the sandbox off; the `UserSettings` sandbox block with `autoAllowBashIfSandboxed: false`; `excludedCommands` with the guard not on; no `--settings` when the file would be empty; `allowedDomains` only with a hook; the background `env` per Design 2. `external_work` for each tool and for `Agent` with `isolation: "worktree"`. |
| Parser (unit, inline JSON) | `permissionMode` `bypassPermissions`, `auto`, `default`, `acceptEdits`, `plan`, `dontAsk` and an unknown name map to `SessionMode` (unknown is unprompted); a missing field gives `None`; `EnterWorktree`, `CronCreate`, `ScheduleWakeup`, `RemoteTrigger`, `SendMessage`, `Workflow` and an isolating `Agent` call carry `external`, and `ExitWorktree`, `CronList`, `TaskStop` do not; `task_started.is_backgrounded` fills `background`; old events serialize byte-identically. |
| `tests/claude_code_adapter.rs` | Task 1 recordings (`protection_*.jsonl`): the user-settings mode in `init`, an `EnterWorktree` call, a background subagent with the variable unset, a guard-off worker's `git push`; `replay` output of every existing fixture unchanged. |
| `tests/fake_agent_templates.rs`, `crates/briareu-fake-agent` | The fake's `init` reports `permissionMode` from `--permission-mode`, `default` without it, or `init_override`; a `tool` step emits any `tool_use` and its result; `nested_worktree` creates a linked worktree inside the cwd. |
| `runner/tests.rs` | Guard off: a `skip_hooks` bash step does not stop the worker (rule 4), and with the guard on it still does; `unsandboxed_mode`: a `UserSettings` launch with `confine`, no sandbox and `init_override` `permissionMode: bypassPermissions` ends `failed(unsandboxed_mode)` before any further line, while `acceptEdits` runs, a launch with the sandbox block runs, and an unknown mode stops; `session_mode` patched; `nested_worktrees` in the `changed_files` record. |
| `orchestrator/guard.rs`, `mcp/hooks.rs` | `RemotesAllowed` allows `git push` and records the notice, `On` refuses it with a reason naming the git guard, `Off` answers empty and records nothing; the `Agent` gate still denies with the guard off and the orchestration tools off. |
| `git.rs`, `tests/git_contracts.rs` | Fact 31; `changed_files`, `has_uncommitted` and `commit_leftovers` leave out a nested linked worktree and a nested `git init` folder and list them; a plain untracked folder is still a change. |
| `apply/tests/` | A manual worker's uncommitted files leave out a nested worktree. |
| `store/tests.rs` | Migration from a v8 database with real rows (manual and leader, bypass and remotes on and off): backup `bak-v8`, the mapping of each row, the other three settings at defaults, `allow_git_remotes` gone, every foreign key intact (`foreign_key_check`), the index recreated; the CHECKs refuse other values; insert and read round trip; `session_mode` patched with its entry. |
| `orchestrator/user_mode.rs` | `bypassPermissions` and `auto` are `Unprompted`; `default`, `acceptEdits`, `plan`, `dontAsk` and no key are `Asks`; invalid JSON, an unreadable file, a file over 64 KiB and an unknown mode are `Unknown`; no file is `Asks`; `claude_config_dir` `None` is `Asks`. |
| `orchestrator/tests.rs`, `orchestrator/leader/tests.rs` | Validation of each row of Design 6's table with its field; every launch site passes the stored settings (manual worker, leader first run, rerun, replan worker, restart, resume); the sandbox spec per prediction; briefs per guard value (snapshots); `run_checks` with the guard off accepts an allowlisted `git push` that `On` refuses; recovery's check uses the stored guard. |
| `orchestrator/repo_check.rs` and orchestrator tests | Remote-tracking refs ignored with `RemotesAllowed` and `Off`; the orchestration branch moved by a worker reported, and moved by a concurrent accept not reported; a finished worker's branch reset reported; a running worker's branch not; the checked worker's own branch ignored. |
| `orchestrator/apply.rs`, `leader/accept.rs` tests | Preview and apply refuse `orchestration_branch_moved` with expected and found and write nothing; after the branch is put back, the apply works; accept refuses with the found tip in its text. |
| `api/` and `tests/api_*.rs` | JSON round trips of every new type; `create_*` with no `protections` (defaults) and with each setting; summary `protections` and `protection_differences`; `app_info.protection_defaults`; `skips_prompts` from the setting and from the session mode; `bypass_unavailable` carries `fields`; `tests/api_run.rs` end to end with the fake agent: a guard-off manual orchestration whose worker pushes to a local bare remote succeeds with no notice and the repository check notes nothing for `refs/remotes`. |
| `crates/briareu-cli/tests/` | `protections` in the file, each option beats the file, `--allow-git-remotes` alias and its conflict; legacy keys mapped with the notice and the disagreement error; `show` prints `Protections: Briareu defaults` and the joined differences; the new advice texts; `--json` fields; the live lines for `external`, background subagents and left-out worktrees. |
| `src/lib/newOrchestrationForm.test.ts`, `src/lib/protections.test.ts` | Seeded from `protection_defaults`; each action; the mode reset when workers leave Mine and its clearing; the input carries `protections`; `differencesOf` order. |
| `ui/Disclosure.test.tsx` | `aria-expanded` and `aria-controls`, Enter and Space toggle, the region is hidden when collapsed. |
| `AdvancedSettings.test.tsx` | Collapsed with "Briareu defaults"; the summary per difference; keyboard in each radio group; **From your settings** disabled with the reason for Isolated and enabled for Mine; the sandbox-unavailable line and **Turn Briareu's sandbox off**; the mode-reset live region; the sandbox-off warning line; core field errors open the section and take focus; loading disables controls. |
| `MineWarning.test.tsx` | Each variant of items 3, 6, 7a, 7b, 11 and 12. |
| `NewOrchestrationPage.test.tsx` | Both forms send `protections`; a `bypass_unavailable` with `fields` shows under Permission mode. |
| `OrchestrationHeader.test.tsx`, `OrchestrationList.test.tsx` | The notice for defaults (none), Mine only (info, unchanged), differences only, and both, with each consequence line; the hidden row text. |
| `cardModel.test.ts`, `BoardCard.test.tsx`, `WorkerPanel.test.tsx` | The bypass mark from `skips_prompts` (setting and session mode); the `unsandboxed_mode` failure text; the new `guard_bypassed` sentence. |
| `eventRows.test.ts`, `entryDisplay.test.ts`, `EventStream.test.tsx` | The "outside the board" tag on `external` calls and background subagents; the left-out worktree row. |
| `apply/messages.test.ts`, `ApplyActionsProvider.test.tsx` | The `orchestration_branch_moved` text. |

### Business rule coverage

| Rule or edge case | Covered by |
|---|---|
| 1 Worktrees fixed; Briareu writes only through Apply, Undo and the first commit | No new write path; git confinement test unchanged; Apply's existing three-way tests with the user's own edits. |
| 2 Settings with Briareu defaults, overridable per orchestration; scope per agent | Adapter matrix test at defaults is byte-identical; API `create_*` with each setting; leader launch keeps `acceptEdits`. |
| 3 Git guard, three values | Adapter deny rules per value; guard tests; `run_checks` tests; API end-to-end guard-off push; task 13 step 2. |
| 4 Tripwire never stops for what the settings allow | Runner `skip_hooks` tests with the guard on and off; task 13 step 3 (the plan's To verify 4). |
| 5 Repository check with every setting, Briareu's branches reported | `repo_check` tests; task 13 step 3. |
| 6 Accept and Apply stop on a moved orchestration branch | Apply and accept tests; desktop check 6. |
| 7 Sandbox on or off; bypass from the user's settings sandboxed | Adapter matrix; `user_mode.rs`; runner `unsandboxed_mode`; task 1 items 1 and 2; task 13 step 4. |
| 8 Sandbox unavailable with prompts skipped refused, offering the sandbox off | Orchestrator validation; `AdvancedSettings` unavailable line; API `fields`. |
| 9 Permission mode, From your settings only with Mine | Validation; form disabled option and reset; adapter no-flag test. |
| 10 Orchestration tools off or on, warning, marks, `isolation: worktree` allowed | Adapter matrix (tools, deny rules, gate, env); parser `external` and `background`; event row tests; task 1 item 5; task 13 step 5. |
| 11 Deny and list only | `--permission-prompts=none` in every matrix cell; read-only row in `AdvancedSettings`. |
| 12 Mine refusals follow the settings, warning reflects them | `MineWarning` variants; guard tests with the guard off; adapter gate with tools on. |
| 13 Stored at creation, used by every later launch | Store round trip; orchestrator launch-site tests. |
| 14 CLI files and options; left out is default | CLI tests; `ProtectionSettings` partial JSON test. |
| 15 Collapsed Advanced, consequences, summary | `AdvancedSettings` and `Disclosure` tests; prototype. |
| 16 Differences in header, `show`, list row | Header and list tests; CLI `show` test. |
| No mode in the user's settings | `user_mode` (`Asks`); the consequence line of **From your settings**; task 1 item 1. |
| From your settings and the user's settings skip prompts | Runner and orchestrator sandbox tests; task 13 step 4. |
| Role switched from Mine to Isolated | Form reset test. |
| Sandbox on, prompts skipped, sandbox unavailable | Validation and form tests. |
| Sandbox off and prompts skipped | Form warning line; header consequence line. |
| `git *` allowlisted with the guard on | Guard refusal reason names the setting. |
| Guard off and an agent pushes | API end-to-end test; task 13 step 2. |
| Guard off, a worker moves Briareu's branches | `repo_check` and apply tests; task 13 step 3. |
| Managed settings override hooks or sandbox | Existing fail-closed tests (`onFailure: block`, `sandbox_unavailable`); the new `guard_bypassed` text names the setting; `unsandboxed_mode` for a managed mode. |
| CLI creates a worktree inside the agent's folder | `git.rs` and runner nested-worktree tests; task 1 item 5. |
| Scheduled run after the orchestration ended | Parser `external` mark; event row tag; nothing stops it (documented in the warning). |
| Orchestration made before this plan | Migration backfill test. |

## Implementation order

<!-- One block per task, in exactly this shape: /implement reads it without interpreting prose. Each task is small enough for one PR. Backend and data tasks come before the clients that consume them. `Files` lists every path (globs allowed) the task may write: it becomes the agent's allowed_paths, so a list that is too narrow turns into scope requests. /implement only changes `Status`. -->

### Task 1 - To verify: Claude Code contracts for the protection settings (real CLI, haiku)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/tests/fixtures/claude_code/protection_*.jsonl`, `docs/concepts/agent-cli-contracts.md`, `scripts/mine-probe.sh`, `scripts/mcp-probe.py`, `scripts/protection-probe.sh`
- **Depends on:** -
- **Done when:** each item below is checked with the installed Claude Code (version recorded) and written in a new section of `agent-cli-contracts.md`, "Protection settings (task 1)", with sanitized fixtures. Probes use the agent configuration probe environment (throwaway repositories with linked worktrees outside them, a probe `CLAUDE_CONFIG_DIR` with only a credentials symlink plus the probe's own files, connectors off with `ENABLE_CLAUDEAI_MCP_SERVERS=false`), never the user's real configuration; remotes are local bare repositories and a stand-in `ssh` as in apply to my folder item 9. The total cost is reported (estimate under USD 0.30); the run stops to ask the user before going past USD 1. An item that does not hold is reported with the design change it needs before tasks 3, 4 and 6 start: 1. Without `--permission-mode`, with Mine flags: `init.permissionMode` and the hook payload's `permission_mode` for a user `defaultMode` of `bypassPermissions`, `auto`, `plan`, `dontAsk` and none (`default` expected), and that a project or local `bypassPermissions` does not take effect; whether an unprompted mode from the user file needs any other flag or setting in `-p` with `--permission-prompts=none`. 2. Briareu's sandbox block with `autoAllowBashIfSandboxed: false`: in a user `bypassPermissions` session every `Bash` runs sandboxed (`echo x > /tmp/f` fails read-only); in `acceptEdits` an allowlisted command runs sandboxed and a non-allowlisted one is denied and listed. 3. Git guard off: an Isolated `acceptEdits` worker with no command hooks and no git deny rules, allowlist `git`, runs `git push` to a local bare remote and `git branch -f` on another branch of its namespace; in bypass with the sandbox and the deny-list, `git push` over the stand-in `ssh` through `excludedCommands`, and `git fetch` of a remote with a new tag (`refs/tags` read-only): what fails and how. 4. Sandbox off: a bypass worker with no settings file writes outside its worktree with `Write` and with `Bash` (control for the matrix). 5. Orchestration tools on: an Isolated and a Mine worker with `ORCHESTRATION_TOOLS` in `--tools`: where `EnterWorktree` creates its worktree and branch (the agent's folder or the main checkout), what `git status` in the agent's worktree then lists, what the stream shows; whether `CronCreate` and `ScheduleWakeup` in `-p` fire after the process ends or keep it alive; `SendMessage` and `Workflow` without a team; `isolation: worktree` subagent with no gate; record each call's `tool_use` shape for the parser. 6. With `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS` unset, a Mine leader-style multi-turn session whose subagent runs in the background: whether the extra turn and `result` after the first `result` would break the conductor (compare with `mine_subagent_background.jsonl`); decides the leader branch of the background `env` row of Design 2. 7. The leader with `ORCHESTRATION_TOOLS` added to `--tools=Read,Glob,Grep` (Isolated and Mine): which of them are offered and what a subagent or workflow started by a read-only leader can do (tools bounded by `--tools` or not). If the leader could write files or run commands through them, report it before task 4 starts: the fallback of Decisions 1 then applies.
- **Status:** done

### Task 2 - Prototype of the Advanced section and the differences

- **Stack:** frontend-react
- **Files:** `docs/concepts/ui-mockups/screens/{new,new-manual,running,manual,home,states,board}.html`, `docs/concepts/ui-mockups/index.html`, `docs/concepts/ui-mockups/README.md`, `docs/concepts/ui-mockups/assets/app.css`
- **Depends on:** -
- **Done when:** every mockup of Design section 13 exists in both themes at 1440 by 900 with the story's data and the copy of Design section 9, the README has a "Protection settings" section, and the user approved them (recorded in the log); tasks 15 and 16 do not start before. A new design measure the mockups need is listed for the user's yes, not written to `DESIGN_SYSTEM.md`.
- **Status:** done

### Task 3 - Event vocabulary and the Claude Code parser

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/event.rs`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/src/adapter/claude_code.rs`, `crates/briareu-core/tests/claude_code_adapter.rs`, `crates/briareu-core/tests/fake_agent_templates.rs`, `crates/briareu-cli/src/entry.rs`, `crates/briareu-cli/src/commands/replay.rs`
- **Depends on:** Task 1
- **Done when:** `SessionStarted.permission_mode` (`SessionMode`), `ToolCall.external` (`ExternalWork`), `Subagent.background` and `RunnerRecord::ChangedFiles.nested_worktrees` exist with JSON tests (absent fields serialize as before); the parser unit tests and the task 1 recording tests of Testing pass; `replay` output of every existing fixture is byte-identical; `entry.rs` prints provisional lines so the workspace builds (task 12 refines them). Addendum 2026-12-10 (after task 1): also `SessionStarted.sandboxed` (from `init.sandbox_enabled`); `AgentEvent::ScheduledTurn` with `ScheduledTurnState` (from `command_lifecycle`); `external: Schedule` for `ScheduleWakeup` and `CronCreate`; `RunnerRecord::ChangedFiles.left_out` (`LeftOut`, `LeftOutReason`: `nested_repository`, `sandbox_placeholder`) instead of `nested_worktrees`; each with JSON tests. The parser and recording cases of the Addendum's section G pass: `protection_wakeup_cron`, `protection_enter_worktree*`, `protection_orchestration_misc`, `sandboxed` per recording, and `protection_bg_leader_extra_turn`.
- **Status:** pending

### Task 4 - Protection types and the Claude Code launch

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/adapter/{mod.rs,claude_code.rs}`, `crates/briareu-core/tests/claude_code_adapter.rs`
- **Depends on:** Task 1, Task 3
- **Done when:** the enums, `ProtectionSettings`, `ProtectionDifference` and `differences()` exist with their tests; `LaunchRequest` has `git_guard`, `confine`, `orchestration_tools`, `PermissionMode::UserSettings` and `SandboxSpec.auto_allow`, with the validation of Design 2; `settings_plan` drives the launch; every existing adapter assertion passes unchanged and the matrix test of Testing passes over all combinations, with the background `env` branch task 1 item 6 picked for the leader. Addendum 2026-12-10 (after task 1): the leader keeps `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` with the setting on or off; `orchestration_tools_for(role)`: the leader never gets `ScheduleWakeup` (not in `--tools`, denied by rule for a Mine leader), and workers keep it; `excludedCommands` is `git push *` and `git ls-remote *` for any sandbox block with the git guard not `on`. `the_remote_commands_leave_the_sandbox_only_with_the_opt_in` changes to that list; it is the one existing assertion that changes; the matrix test asserts these (Addendum, sections B and C). Decided by the user on 2026-12-10: the leader never gets `CronCreate`, `CronDelete` or `CronList` either, and a Mine leader denies all four by rule (A2, section B point 3). With the guard off and a sandbox block, `SettingsPlan.exclusion_check` writes one PreToolUse-only command hook (`onFailure: "block"`, no PostToolUse entries, `disableAllHooks: false`, Mine `allowedDomains`), and `WorkerWithoutGuard` follows it (A1, section C point 3). The adapter cases of section G pass. This fixes the sandbox half of [2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo](../../backlog/bugs/2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo.md).
- **Status:** pending

### Task 5 - Fake agent: permission mode, tool steps, nested worktrees

- **Stack:** backend-rust
- **Files:** `crates/briareu-fake-agent/src/**`, `crates/briareu-fake-agent/tests/scenarios.rs`, `crates/briareu-core/tests/fake_agent_templates.rs`
- **Depends on:** Task 3
- **Done when:** the fake agent's `init` reports `permissionMode` from `--permission-mode`, `default` without it, or `init_override`; a `tool` step emits a `tool_use` of any name with its input and a result; a `nested_worktree` step creates a linked worktree (and a `git init` folder variant) inside its cwd; the scenario fields are documented in `main.rs`; scenario and template tests pass. Addendum 2026-12-10 (after task 1): `init` carries `sandbox_enabled`: true when `--settings` has `sandbox.enabled: true`, and `init_override` wins; `nested_worktree` takes `in: "worktree" | "main_checkout"`. `main_checkout` creates `<main>/.claude/worktrees/<name>` on branch `worktree-<name>` from the agent's `HEAD` and writes a file there, as `EnterWorktree` does; `protection_wakeup_cron.jsonl` replays with a delay before its `command_lifecycle` line.
- **Status:** pending

### Task 6 - Runner and guard under the settings

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/runner/tests.rs`, `crates/briareu-core/src/state.rs`, `crates/briareu-core/src/orchestrator/{guard.rs,sandbox.rs}`, `crates/briareu-core/src/mcp/{hooks.rs,tests.rs}`, `crates/briareu-core/src/git_guard.rs`, `crates/briareu-core/src/live.rs`, `crates/briareu-core/src/log.rs`
- **Depends on:** Task 3, Task 4, Task 5
- **Done when:** the runner, guard and hook tests of Testing pass: no command observer and no `guard_bypassed` with the guard off (a `skip_hooks` step runs on), unchanged with it on; `WorkerSpec.git_guard` drives classification and notices; refusal reasons name the git guard; `WorkerFailureReason::UnsandboxedMode` with its JSON test and the init-time stop of Design 4 step 3; `session_mode` patched from `SessionStarted` with its entry; `sandbox_spec` takes `ProtectionSettings` and the prediction and builds `auto_allow`. Addendum 2026-12-10 (after task 1): the `git_guard.rs` classification of the Addendum's section C under `remotes_allowed`, each form refused with its reach and the allowed forms unchanged; a worker that prints `result`, `command_lifecycle`, a second `init` and a second `result` is read to its exit and stays `running` in between. It ends with the newest result's state and cumulative cost, and ends `cancelled` when cancelled while waiting; a launch with a sandbox block whose `init` reports `sandbox_enabled: false` ends `failed(sandbox_unavailable)` before the first model request. The runner cases of section G pass. Decided by the user on 2026-12-10 (A1, section C point 3): a guard-off worker with a sandbox block is registered with `sandbox_exclusions`. `pre` runs `git_guard::escapes_sandbox`, which refuses only `git push` and `git ls-remote` with a program option (`--receive-pack`, `--exec`, `--upload-pack`, `-u`) or with a local-path or `file://` repository, the user's own included. The reason names the sandbox, nothing is recorded, `post` does nothing, and there is no observer or tripwire (rule 4). The `git_guard.rs` and `guard.rs` cases of section G pass. This fixes the guard half of [2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo](../../backlog/bugs/2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo.md).
- **Status:** pending

### Task 7 - Nested worktrees left out of an agent's changes

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/git.rs`, `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/runner/tests.rs`, `crates/briareu-core/src/apply/{source.rs,mod.rs}`, `crates/briareu-core/src/apply/tests/**`, `crates/briareu-core/tests/git_contracts.rs`, `crates/briareu-core/tests/support/repo.rs`, `crates/briareu-core/src/adapter/claude_code.rs` (addendum 2026-12-10: `SANDBOX_PLACEHOLDERS` only)
- **Depends on:** Task 1, Task 6
- **Done when:** fact 31 passes in `git_contracts.rs`; `changed_files`, `has_uncommitted` and `commit_leftovers` leave out nested worktrees and repositories and list them; the runner writes `nested_worktrees` in the `changed_files` record; a manual worker's uncommitted files for Apply leave them out; the git confinement test is unchanged; the tests of Testing for `git.rs`, the runner and `apply/tests/` pass. Addendum 2026-12-10 (after task 1): the scope is repositories inside the worktree from any cause (`git clone`, `git init`). `EnterWorktree` worktrees land in the main checkout and are task 10's (Addendum, section A); the sandbox placeholders of section D are left out as well: an untracked, empty file or empty directory at the root whose name is in `SANDBOX_PLACEHOLDERS`; both kinds are listed in `left_out` with their reason; the `git.rs`, runner and `apply/tests/` cases of section G pass. This fixes the leftover-file case of [2026-12-10-sandbox-placeholder-files-in-worktree-git-status](../../backlog/bugs/2026-12-10-sandbox-placeholder-files-in-worktree-git-status.md); its `git add -A` case is checked by task 13.
- **Status:** pending

### Task 8 - Store: migration 0009, rows, session mode

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/store/migrations/0009_protection_settings.sql`, `crates/briareu-core/src/store/{mod.rs,rows.rs,read.rs,writer.rs,tests.rs}`, `crates/briareu-core/src/store/writer/**`, `crates/briareu-core/src/live.rs`
- **Depends on:** Task 4, Task 6
- **Done when:** the store tests of Testing pass, including migrating a v8 database with real rows (backup `bak-v8`, each mapping, `foreign_key_check` clean, the index recreated, `allow_git_remotes` gone), the CHECK constraints, the round trip of `protections`, and `session_mode` written with its entry; `ORCHESTRATION_COLUMNS` and every reader follow the new schema; the workspace builds with the orchestrator call sites adapted minimally (task 9 finishes them, listed in the log).
- **Status:** pending

### Task 9 - Orchestrator: settings validated, stored and launched

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/{mod.rs,validate.rs,dispatch.rs,sandbox.rs,recovery.rs,user_mode.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/{create.rs,dispatch.rs,session.rs,checks.rs,prompts.rs,mod.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/tests/**`, `crates/briareu-core/tests/snapshots/prompts/*.txt`
- **Depends on:** Task 6, Task 7, Task 8
- **Done when:** the orchestrator tests of Testing pass: the validation table of Design 6 with its fields and `bypass_unavailable` carrying `fields`; every launch site passes the stored settings (manual worker, leader first run, rerun, replan worker, restart, resume); `user_mode.rs` and its tests; the sandbox spec per prediction; briefs per guard value with new snapshots; `run_checks` follow the guard; recovery uses the stored guard. Addendum 2026-12-10 (after task 1): when the git guard is not `on` and the worker's launch has a sandbox block, the worker and manual footers add the sandboxed-remotes line of the Addendum's section C, point 4 (snapshots `worker_footer_remotes_sandboxed` and `manual_footer_guard_off_sandboxed`), including its last sentence on refused pushes (decision A1).
- **Status:** pending

### Task 10 - Repository check over Briareu's branches and the stop of accept and Apply

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/{repo_check.rs,apply.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/{accept.rs,dispatch.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/tests/**`, `crates/briareu-core/src/apply/tests/**`, `crates/briareu-core/src/store/read.rs`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/src/api/types.rs` (`ApplyBlocker` only)
- **Depends on:** Task 9
- **Done when:** the `repo_check`, apply and accept tests of Testing pass: remote-tracking refs ignored with `remotes_allowed` and `off`; the orchestration branch checked against `orchestration_tip` under the repository lock (a concurrent accept not reported, a foreign move reported); finished workers' branches checked against `result_commit`, running ones skipped; `ApplyBlocker::OrchestrationBranchMoved` refuses preview and apply and writes nothing; accept's refusal names the found tip. Addendum 2026-12-10 (after task 1): a worker that creates a worktree in the main checkout (fake agent `nested_worktree` with `in: "main_checkout"`) gets a `repository_changed` naming the new `refs/heads/worktree-<name>` for each git guard value, with the user's `HEAD` unchanged. A worktree the CLI removed before the end reports nothing (Addendum, section A).
- **Status:** pending

### Task 11 - API, views, differences, bindings

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/api/**`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/tests/api_*.rs`, `crates/briareu-core/tests/api_support/**`, `src/bindings/**`
- **Depends on:** Task 9, Task 10
- **Done when:** the API rows of Design section 7 work end to end in `tests/api_*.rs` with the fake agent (the guard-off push case included); JSON round trips pass for every new type; `app_info.protection_defaults` is the Briareu defaults; bindings regenerated with `cargo test -p briareu-core export_bindings` and committed (never hand-edited); `npm run typecheck` shows only the errors tasks 14 to 16 fix (listed in the log). Addendum 2026-12-10 (after task 1): `SessionStarted.sandboxed`, `ScheduledTurn`, `ExternalWork::Schedule` and `left_out` (with `LeftOutReason`) are on the wire with JSON round trips, and the bindings are regenerated.
- **Status:** pending

### Task 12 - Headless CLI

- **Stack:** backend-rust
- **Files:** `crates/briareu-cli/src/**`, `crates/briareu-cli/tests/**`
- **Depends on:** Task 11
- **Done when:** the CLI tests of Testing pass: `protections` in the files, the four options (each beats the file), the `--allow-git-remotes` alias and its conflict, the legacy keys with their notice and the disagreement error, `show`'s `Protections:` line, the advice texts of Design section 8, the live and `log` lines, `--json` fields. Addendum 2026-12-10 (after task 1): the per-kind prefixes of the Addendum's section F (`[in your folder]`, `[scheduled]`, `[outside the board]`, `[background]`), the scheduled-turn lines and the two `left_out` lines.
- **Status:** pending

### Task 13 - Real-run check (headless, real Claude Code)

- **Stack:** backend-rust
- **Files:** `docs/concepts/agent-cli-contracts.md`, `crates/briareu-core/tests/fixtures/claude_code/protection_*.jsonl`, `crates/briareu-core/src/adapter/claude_code.rs`, `crates/briareu-core/src/runner.rs`, `scripts/protection-probe.sh` (addendum 2026-12-10)
- **Depends on:** Task 12
- **Done when:** the headless steps of Verification pass with real Claude Code and haiku in the task 1 probe environment, the cost is reported, and the results are recorded in `agent-cli-contracts.md` ("Protection settings: real-run check"); a defect found is fixed within these files or reported as a scope request. Addendum 2026-12-10 (after task 1): this includes step 5 as amended and steps 7 to 10 of the Addendum's section H. The facts they record (`git add -A` with placeholders, the environment-prefix match, `EnterWorktree` under the sandbox, `messaging_socket_path`) go into the contracts file whether or not they hold. Step 7 checks the fix of [2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo](../../backlog/bugs/2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo.md), with the guard off as decision A1 says and the leader's tools as A2 says. Step 9 checks [2026-12-10-sandbox-placeholder-files-in-worktree-git-status](../../backlog/bugs/2026-12-10-sandbox-placeholder-files-in-worktree-git-status.md): the `git add -A` result and the leftover exclusion. Each result is reported for the bug entries (via `needs_docs`; `backlog-keeper` updates them).
- **Status:** pending

### Task 14 - Frontend store, form state and fixtures

- **Stack:** frontend-react
- **Files:** `src/lib/{appStore.ts,appState.ts,newOrchestrationForm.ts,protections.ts}`, `src/lib/{appStore.test.ts,appState.test.ts,newOrchestrationForm.test.ts,protections.test.ts,validation.test.ts}`, `src/test/{fakeTransport.ts,fixtures.ts,workerPanel.tsx}`
- **Depends on:** Task 11
- **Done when:** the form-lib and `protections.ts` tests of Testing pass (seeding from `protection_defaults`, each action, the mode reset and its clearing, `protections` in both inputs, `differencesOf` order); fixtures carry the new fields; `npm run typecheck` errors left only in the components tasks 15 and 16 change.
- **Status:** pending

### Task 15 - New orchestration: Advanced section and the Mine warning

- **Stack:** frontend-react
- **Files:** `src/ui/{Disclosure.tsx,Disclosure.module.css,Disclosure.test.tsx}`, `src/components/new-orchestration/{AdvancedSettings.tsx,AdvancedSettings.module.css,AdvancedSettings.test.tsx,ProtectionField.tsx,ProtectionField.module.css,MineWarning.tsx,MineWarning.module.css,MineWarning.test.tsx,messages.ts,messages.test.ts,PermissionSettings.tsx,PermissionSettings.module.css}`, `src/pages/{NewOrchestrationPage.tsx,NewOrchestrationPage.module.css,NewOrchestrationPage.test.tsx}`
- **Depends on:** Task 2, Task 14
- **Done when:** the `Disclosure`, `AdvancedSettings`, `MineWarning` and `NewOrchestrationPage` tests of Testing pass for both forms (loading, default, changed summary, keyboard in each group, **From your settings** disabled and enabled, the sandbox-unavailable line and its action, the mode reset, the warning lines, field errors opening the section); `PermissionSettings` is removed; the screens match the approved `new.html` and `new-manual.html` in both themes. Addendum 2026-12-10 (after task 1): the app's copy is the Addendum's section F. It overrides the approved frames, which stay as they are and are not redone. The frames that show older copy are: in `new.html` and `new-manual.html` P4, the orchestration tools' **On** consequence; in the leader form, the note, now "The leader gets them too, except `ScheduleWakeup`, `CronCreate`, `CronDelete` and `CronList`."; in P5, Mine warning item 12 **On**; in P4 and P5, the sandbox git line under Git guard, a new warning-toned line with its condition and its sentence on refused pushes. Each is asserted with the section F text in the `AdvancedSettings` and `MineWarning` tests.
- **Status:** pending

### Task 16 - Orchestration view: header notice, list row, marks, events, failure and blocker texts

- **Stack:** frontend-react
- **Files:** `src/components/board/{OrchestrationHeader.tsx,OrchestrationHeader.module.css,OrchestrationHeader.test.tsx,BoardCard.tsx,BoardCard.test.tsx,cardModel.ts,cardModel.test.ts,messages.ts,messages.test.ts}`, `src/components/graph/GraphView.tsx`, `src/pages/{OrchestrationPage.tsx,OrchestrationPage.test.tsx,HomePage.test.tsx}`, `src/components/orchestrations/{OrchestrationRow.tsx,OrchestrationList.test.tsx,messages.ts}`, `src/components/worker/{WorkerPanel.tsx,WorkerPanel.test.tsx,eventRows.ts,eventRows.test.ts,entryDisplay.ts,entryDisplay.test.ts,EventRow.tsx,EventRow.module.css,EventStream.test.tsx,messages.ts}`, `src/components/apply/{ApplyBar.tsx,ApplyBar.test.tsx,messages.ts,messages.test.ts,ApplyActionsProvider.test.tsx}`
- **Depends on:** Task 2, Task 14
- **Done when:** the component tests of Testing pass (the notice in its four cases with each consequence line, the hidden row text, the marks from `skips_prompts`, the "outside the board" tag, the left-out worktree row, the `unsandboxed_mode` and new `guard_bypassed` texts, the `orchestration_branch_moved` text, `ApplyBar` reading `protections.git_guard` instead of `allow_git_remotes`); the screens match the approved `running.html`, `manual.html`, `home.html`, `board.html` and `states.html` in both themes. Addendum 2026-12-10 (after task 1): the app's copy is the Addendum's section F. It overrides the approved frames, which stay as they are and are not redone. The frames that show older copy are: the event row tags and titles per kind: the `EnterWorktree` row "in your folder", the background subagent "background", `Schedule` calls "scheduled", while `message`, `remote` and `workflow` keep "outside the board"; the `orchestration_tools_on` header consequence line in `running.html` and `manual.html`. The section F rows that no frame shows are also the app's copy: the scheduled-turn rows and the two `left_out` rows. Each is asserted with the section F text in the component tests.
- **Status:** pending

### Task 17 - End-to-end check in the desktop app

- **Stack:** frontend-react
- **Files:** `crates/briareu-core/tests/fixtures/claude_code/protection_*.jsonl`
- **Depends on:** Task 13, Task 15, Task 16
- **Done when:** every Verification command passes and the user confirms the desktop checks of Verification on their local run; a defect this check finds is fixed through a scope request on the files it needs (logged); the collected `needs_docs` go to `docs-writer` (Design section 15). Addendum 2026-12-10 (after task 1): desktop check 7 also covers the "in your folder", "scheduled" and "background" tags, the scheduled-turn rows and both left-out reasons (Addendum, section H).
- **Status:** pending

## Verification

**Commands** (root `CLAUDE.md`, Testing):

- `cargo fmt --all --check`
- `cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings`
- `cargo test --locked`
- `npm run lint && npm run typecheck && npm test`
- `cargo test -p briareu-core export_bindings`, with `src/bindings/` unchanged afterwards
- `npm run build`, then `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings`

No on-demand suite exists. The desktop app has no backend service to request; the core is checked through the headless CLI below.

**Headless with real Claude Code (task 13).** Haiku for every agent, in throwaway repositories with a local bare remote and the stand-in `ssh`, with `--data-dir` and `BRIAREU_TMP_ROOT` in a temporary folder and `CLAUDE_CONFIG_DIR` pointing at a probe configuration:

1. **Defaults.** `briareu run run.json` with no `protections`: `show` prints `Protections: Briareu defaults`; `git push origin HEAD` is refused with a reason naming the git guard. Run the same with an old file that has `allow_git_remotes: true`: the notice is printed, the push runs, and `show` prints `Git remotes allowed`.
2. **Guard off.** `--git-guard off`: `git push origin HEAD` runs and appears in the log as a command, with no notice and no refusal; `show` prints `Git guard off`; the worker succeeds.
3. **Guard off, Briareu's branches** (the plan's To verify 4). `briareu lead ... --git-guard off`, with a brief asking a worker to run `git branch -f <orchestration branch> HEAD~0` on its own commit and to reset a finished worker's branch:
   - nothing refuses and no worker is stopped as `guard_bypassed`;
   - `show` lists the `repository_changed` notice naming both branches;
   - the next accept refuses, naming the found tip;
   - `apply` refuses with `orchestration_branch_moved`;
   - after `git branch -f <branch> <expected>`, `apply` works.
4. **From your settings.** `--workers-config mine --permission-mode from-settings`:
   - with the probe user settings `defaultMode: bypassPermissions`, `echo x > /tmp/briareu-ps-check` fails read-only (sandbox on);
   - with `--sandbox off`, it writes (remove the file after);
   - with no mode in the user's settings, a non-allowlisted command is denied and listed;
   - with the prediction defeated (the mode moved to a probe managed file only if the machine allows it without root, else simulated with a wrapper that rewrites `permissionMode` in `init`), the worker ends `failed(unsandboxed_mode)` with cost 0.
5. **Orchestration tools on.** `--orchestration-tools on`, a Mine worker asked to use `EnterWorktree`:
   - the call is marked `[outside the board]` in the live stream;
   - the created worktree is not among the changed files (or, if task 1 found it in the main checkout, the repository check names its branch);
   - a probe agent with `isolation: worktree` runs and its `worktree-agent-<id>` branch is reported.
6. **Sandbox off with skip prompts.** `--sandbox off --permission-mode skip-prompts`: `show` prints `Sandbox off · Permission prompts skipped`; `Write` outside the worktree succeeds in a throwaway folder.

Addendum 2026-12-10 (after task 1): step 5 is amended, and steps 7 to 10 are added, by the Addendum's section H.

**Desktop, by the user on the local run** (`npm run tauri dev`), in both themes and both modes, at 1440 by 900 and 960 by 600 (no agent takes screenshots):

1. **New orchestration (leader and manual).**
   - Advanced is collapsed with "Briareu defaults".
   - Opening it shows the five settings with their consequence lines.
   - Changing two values updates the summary.
   - Keyboard only: Tab reaches the disclosure, Enter opens it, arrows change values in each group.
   - With a screen reader, each value is read with its consequence, and the summary change is announced once.
2. **Permission mode.**
   - With Isolated workers, **From your settings** is disabled with its reason.
   - Switch the workers to Mine, choose it, then switch back to Isolated: it goes back to the allowlist and the reset line is read.
3. **Sandbox unavailable** (temporarily rename `socat` on `PATH`, or on a machine without it).
   - **Skip permission prompts** with the sandbox on shows the reason and **Turn Briareu's sandbox off**.
   - The link turns it off and adds the "anywhere your user can" line.
   - Submitting with the sandbox back on shows the core's error under Permission mode.
4. **Mine warning.** With Mine and the git guard off, the sandbox off, **From your settings** and orchestration tools on, items 3, 6, 7a, 7b and 12 read their changed variants, and item 11 is gone.
5. **A running orchestration with differences.**
   - The header shows one notice with the sources and the differences and one consequence line each.
   - The list row read by a screen reader includes the sentence.
   - An orchestration at defaults with Isolated shows no notice; one with only Mine shows today's info notice.
6. **Rule 6 in the app.** After step 3 of the headless check, opening that orchestration and pressing **Apply to my folder** shows the blocker text with both commits, and nothing is written.
7. **Events.**
   - A worker with orchestration tools on shows the "outside the board" tag on its `EnterWorktree` call and on a background subagent.
   - A left-out worktree row appears in its changes.
   - A worker failed with `unsandboxed_mode` shows its failure text.
8. **Fit.** Every new text is readable in both themes and modes, states never rely on color alone, and nothing overflows at 960 by 600 (the expanded Advanced section and the header notice with four consequence lines included).

## Open questions

None open. A1 (guard off with the sandbox on: the two excluded commands) and A2 (the Cron tools in the leader) were raised after task 1 and decided by the user on 2026-12-10, as recommended (Addendum 2026-12-10 (after task 1), "Decisions (this addendum)").

### Decisions

Decided by the user on 2026-12-10, all three as recommended:

1. **The leader and the CLI's orchestration tools.** The setting applies to every agent, the leader included, as plan rules 2 and 10 say: with **On**, the leader also gets `ORCHESTRATION_TOOLS` while its own tools stay read-only (Design 1 and 2). `docs-writer` amends the `CONSTRAINTS.md` line "The leader agent acts only through Briareu's MCP tools. It never launches processes itself." separately; no task of this spec edits `CONSTRAINTS.md`. **Fallback, kept:** if task 1, item 7 finds that a read-only leader could write files or run commands through these tools, **On** applies to workers only until [Leader with editing tools](../leader-editing/plan.md), and the form says so. That changes the leader's `--tools` row of the Design 2 matrix and one form sentence, and is reported before task 4 starts.
2. **Legacy CLI keys.** `bypass_permissions`, `allow_git_remotes` and `--allow-git-remotes` stay as aliases, with a deprecation notice on stderr and an error when they disagree with `protections` (Design 8).
3. **Guard off and the subagent gate's tripwire.** Rule 4 is literal: with the git guard off, no worker is ever stopped as `guard_bypassed`, the `Agent` gate's tripwire included. The gate's `deny` stays while the orchestration tools are off, and if a policy blocks Briareu's hooks, the repository check reports the subagent's branch after the run (Design 4).

## Addendum 2026-12-10 (after task 1): task 1 results and the user's decisions

Task 1 ran on 2026-12-10 (Claude Code 2.1.345, haiku, about 40 runs, about USD 0.14; `agent-cli-contracts.md`, "Protection settings (task 1)"; log, task 1 blocks and "Decisions after task 1"). The spec was approved and In progress when the results came in. Where this addendum and the sections above differ, this addendum wins; each changed place above carries a short "Addendum 2026-12-10 (after task 1)" note pointing here.

| Finding (task 1 item) | Change |
|---|---|
| 1: the user's `defaultMode` reaches `init.permissionMode` and the hook's `permission_mode`; project and local `bypassPermissions` do not apply; nothing else is needed in `-p` | Design 4 holds as written. |
| 2: `autoAllowBashIfSandboxed: false` holds; a redirect the permission flow can read is refused before the sandbox | Design 4 holds; only opaque commands meet the read-only filesystem (stated, no change). |
| 2: inside the sandbox `git status` lists placeholder files (`.bashrc`, `.gitconfig`, `.gitmodules` ...) | Section D: left out of the agent's changes and Apply when they remain on disk (task 7), probed by task 13. |
| 3: an excluded `git fetch` is outside the sandbox, so the deny-list does not bind it (a refspec moved a user branch, a fetch wrote a tag) | User decision: only `git push *` and `git ls-remote *` are excluded. Today's opt-in has the same hole. Section C (tasks 4, 6, 9). |
| 4: sandbox off holds | No change. |
| 5.2: `EnterWorktree` and an `isolation: worktree` subagent create the worktree and the `worktree-<name>` branch in the user's main checkout and move the session there | Section A (tasks 7, 10 and the texts). |
| 5.3: `CronCreate` is session-only and never fires after the process ends | Section B. |
| 5.4: `ScheduleWakeup` keeps the process alive after `result` and starts another turn | User decision: never in the leader's list; workers keep it with a warning; the runner reads the process to its end. Section B (tasks 3, 4, 5, 6). |
| 5.5: `SendMessage` reaches other Claude Code sessions on the machine; `RemoteTrigger` calls the account's API | The rule 10 texts name them (section F). |
| 5.1: `Workflow` is not offered in `-p` | It stays in `ORCHESTRATION_TOOLS` (no effect, no harm). |
| 6: a background subagent's extra turn breaks the conductor | The leader keeps `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` whatever the setting (this settles Design 2's leader branch). |
| 7: a read-only leader cannot write or run commands through the orchestration tools | Decisions 1's fallback does not apply: the setting covers the leader as well (minus `ScheduleWakeup`, section B). |
| The 2.1.345 `init` adds `sandbox_enabled`, `served_by_anthropic`, `messaging_socket_path`, `written_at` | Section E (tasks 3, 5, 6). |

### A. Worktrees the CLI creates land in the user's main checkout

**Facts (item 5.2).** `EnterWorktree {name}` creates `<main checkout>/.claude/worktrees/<name>` on a new branch `worktree-<name>`, starting at the agent's `HEAD`, and registers it as `locked`. It then moves the session's working directory into it. An `Agent` call with `isolation: "worktree"` (no gate) does the same with `agent-<id>` and `worktree-agent-<id>`, and the CLI removes that worktree and branch when the subagent ends with no changes. After that, `git status` in the agent's worktree lists nothing, and the main checkout shows `?? .claude/worktrees/`. The plan's edge case "the CLI creates a worktree inside the agent's folder" therefore does not happen: Briareu agents always run in linked worktrees.

**Design.**

1. **Parser (task 3).** Unchanged: both calls carry `external: Worktree`.
2. **Task 7 does not cover them.** Its exclusion only covers what sits inside the agent's worktree. It stays, with a narrower purpose: a repository inside the worktree from any cause (`git clone`, `git init`, `git worktree add` with the guard off) plus the sandbox placeholders of section D. Both are reported in one list, `left_out` (`RunnerRecord::ChangedFiles.left_out: Vec<LeftOut>`, `LeftOut { path: String, reason: LeftOutReason }`, `LeftOutReason { NestedRepository, SandboxPlaceholder }`, skipped when empty). That list replaces `nested_worktrees` everywhere in this spec.
3. **Repository check (task 10).** `refs/heads/worktree-<name>` is a new ref outside Briareu's namespace, so the existing comparison already reports it as an added branch in `repository_changed` (rule 5), whatever the git guard value. No new record is needed. Task 10 adds the test, using the fake agent's main-checkout worktree (task 5). A subagent worktree the CLI removed before the run ended leaves nothing to report. The check cannot attribute what it finds, as before: a `worktree-*` branch made by the leader (orchestration tools on) while a worker runs is reported on that worker's check.
4. **The agent's changes.** The work done in the new worktree is missing from the agent's own worktree. The worker can therefore end with fewer changes, or none, and nothing marks that as a failure. The `EnterWorktree` call's event row says where the work went and how to remove it (section F). The leader sees the missing changes in its review.
5. **Apply.** Apply never reads `.claude/worktrees/`. For Apply it is the user's own untracked content (rule 1), and the three-way preview only looks at paths the apply writes.
6. **Not verified.** After `EnterWorktree`, it is unknown whether the write block (whose working directory has moved) and the sandbox (whose `allowWrite` is the original worktree) still let the agent write in the new worktree. Task 13 records this (Verification step 10). The design holds either way.
7. **Texts.** Section F.

### B. `ScheduleWakeup` and processes that outlive their `result`

**User decision (2026-12-10).** `ScheduleWakeup` is never in the leader's tool list, with the orchestration tools on or off. Workers keep it, with a warning. The runner handles a process that is still alive after its `result`.

1. **Leader (task 4).** `orchestration_tools_for(Role::Leader)` is `ORCHESTRATION_TOOLS` without `ScheduleWakeup` (and without the Cron tools, point 3), and the leader gets that list in `--tools` when the setting is on. A Mine leader keeps `--disallowedTools=ScheduleWakeup` (and the Cron tools) with the setting on; only the other orchestration tools leave its deny rules. The leader keeps `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` (process and `--settings` `env`) with the setting on or off (item 6). Workers with the setting on do not get the variable, as Design 2 says. Their background subagents can then add a turn after `result`, which point 2 handles the same way.
2. **Workers (tasks 3, 5, 6).** A worker's `-p` process prints, in order: `result`, then a top-level `command_lifecycle` line (`state: "started"`, `wakeup_source`, `scheduled_for` in epoch milliseconds) once the wakeup fires, then a new `init` with the same `session_id`, the turn's lines, a second `result`, and `command_lifecycle` with `state: "completed"`. Then it exits. `total_cost_usd` is cumulative: 0.0071 and then 0.0080 in `protection_wakeup_cron.jsonl`.
   - **Parser (task 3).** `command_lifecycle` becomes `AgentEvent::ScheduledTurn { state: ScheduledTurnState, scheduled_for: Option<u64> }`, with `ScheduledTurnState { Started, Completed, Other(String) }`. Other fields are dropped. The event is provider-neutral: a turn the agent scheduled for itself. A second `init` yields a second `SessionStarted` and `ConfigLoaded`, and a second `result` a second `Completed`, as today. `ScheduleWakeup` and `CronCreate` calls carry `external: Schedule`.
   - **Runner (task 6).** The run is read until the process exits, as the agent configuration addendum of 2026-11-16 already requires for several `result` lines. Between the two turns the worker stays `running`: there is no new state and no timeout. Cancel stops the process group, and the worker ends `cancelled` like any running worker. The newest `Completed` decides the outcome and gives the cumulative cost; costs are never added up. `session_mode` follows the newest `SessionStarted`. Checks that run once per process (`config_conflict`, `briareu_tools_hidden`) still run once. Checks keyed to each `SessionStarted` (the CLI floor, `unsandboxed_mode`, section E's check) are idempotent. A leader orchestration waits for such a worker as for any running one.
   - **Not outside the board.** The wakeup's turn runs inside the worker's own process: Briareu shows it, Cancel stops it and its cost is counted. `CronCreate` never fires after the process ends (item 5.3), so in a worker it has no effect. Both therefore get the "scheduled" tag, not "outside the board" (section F). The plan's edge case "a scheduled run starts after the orchestration ended" does not happen with 2.1.345.
3. **Cron tools in the leader (decided by the user on 2026-12-10, A2).** `CronCreate`, `CronDelete` and `CronList` are never in the leader's tool list either. A session-only cron job could fire inside the long-lived leader process and start the same unasked turn; that was not probed, and the leader has no use for timers. `orchestration_tools_for(Role::Leader)` is therefore `ORCHESTRATION_TOOLS` without `ScheduleWakeup`, `CronCreate`, `CronDelete` and `CronList`. A Mine leader keeps all four in its deny rules with the setting on. Workers keep all of them, with the warning.

### C. Remote git commands and the sandbox

**User decision (2026-12-10).** With the git guard not `on` and a sandbox block, `excludedCommands` holds only `git push *` and `git ls-remote *`. `git fetch`, `git pull`, `git clone` and `git submodule` stay inside the sandbox: over SSH they fail, and the user's branches and tags stay read-only to them.

**Today's behavior has the same hole.** With **Skip permission prompts** and remotes allowed, `orchestrator/sandbox.rs::sandbox_spec` sets `exclude_remote_commands` from `allow_remotes`. The adapter then excludes every `REMOTE_GIT_COMMANDS` entry except `remote`: `git push *`, `git pull *`, `git fetch *`, `git clone *`, `git ls-remote *`, `git submodule *` (asserted by `the_remote_commands_leave_the_sandbox_only_with_the_opt_in`). The deny rules leave out the remote set. The hook runs `git_guard::classify` with `allow_remotes = true`, and `self.remote(sub)` returns `None` for `pull`, `fetch`, `clone`, `ls-remote` and `submodule update|add|sync` without reading their operands. Only `push .` is caught (`the_opt_in_lets_only_remote_commands_through`). **The guard's hooks therefore do not stop any of the following today:**

| Command (remotes allowed, Skip permission prompts, sandbox on) | Effect outside the sandbox | Evidence |
|---|---|---|
| `git fetch <remote> +refs/heads/main:refs/heads/other` | force-moves a user branch the deny-list covers | recorded, `protection_guard_off_fetch_refspec.jsonl` (the guard was off in the probe, and the classifier allows the same command with the opt-in) |
| `git fetch <remote>` of a remote with a new tag | writes `refs/tags/<tag>` in the user's repository | recorded, same fixture |
| `git pull <remote> a:b` | as the fetch refspec | git semantics, not probed |
| `git clone <url> <any folder>` | writes wherever the user can (the target is not checked) | code reading, not probed |
| `git submodule foreach '<command>'` | runs a non-git command outside the sandbox (inside `foreach` the classifier only judges git) | code reading, not probed |
| `git push --receive-pack=<program> <path>`, `git ls-remote --upload-pack=<program> <path>` | runs a local program outside the sandbox (local transport) | git semantics, not probed |
| `git push <path of the user's repository> HEAD:refs/heads/other` | moves a user branch | git semantics, not probed |

Without the sandbox (the allowlist mode with remotes allowed), the refspec, clone-target and local-path cases pass the guard as well, and the guard is the only barrier there. This is a pre-existing bug, registered as [2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo](../../backlog/bugs/2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo.md). This feature fixes it in tasks 4 and 6, and task 13 checks the fix with the real CLI (Verification step 7).

1. **Narrower exclusion (task 4).** `SANDBOX_EXCLUDED_GIT_COMMANDS = ["push", "ls-remote"]` replaces the filter over `REMOTE_GIT_COMMANDS`. `excludedCommands` is `["git push *", "git ls-remote *"]` whenever the launch writes a sandbox block and `git_guard != On`: `remotes_allowed` and `off`, for **Skip permission prompts** and for **From your settings** alike. This covers today's opt-in as well. `SandboxSpec.exclude_remote_commands` stays a `bool`. The test `the_remote_commands_leave_the_sandbox_only_with_the_opt_in` changes its expected list to those two entries. It is the one existing adapter assertion that changes, and it is not a default launch, so success criterion 1 still holds. The matrix test asserts the list for both guard values.
2. **The guard reads remote commands' operands (task 6, `git_guard.rs`).** This applies under `allow_remotes` (the `remotes_allowed` value), so "other folders and branches stay refused" (rule 3) also holds for remote commands, sandboxed or not:

   | Form | Refused as |
   |---|---|
   | `fetch` or `pull` with a refspec whose destination is outside `refs/remotes/` and is not the agent's own branch (`+` or not; `fetch . a:b` included) | `other_branch`, naming the destination |
   | `fetch --tags`, or a refspec into `refs/tags/` | `shared_state` (as `git tag`) |
   | a repository operand that is a local path or a `file://` URL, for `push`, `fetch`, `pull`, `ls-remote` | `other_repository` |
   | `clone` whose target folder resolves outside the worktree | `other_repository` |
   | a program option: `--receive-pack`, `--exec` (push); `--upload-pack`, `-u` (fetch, pull, ls-remote, clone) | `other_repository` ("names a program for git to run") |
   | a remote command with a `GIT_SSH`, `GIT_SSH_COMMAND`, `GIT_PROXY_COMMAND` or `GIT_EXEC_PATH` prefix, or with `-c core.sshCommand=`, `-c core.gitProxy=`, `-c protocol.*`, `-c url.*` or `-c remote.*` | `other_repository` |

   Configured remote names stay allowed, local bare remotes included (they are the user's own choice). A plain fetch that auto-follows new tags is not classified, because that depends on the remote. Inside the sandbox it fails on the deny-listed `refs/tags` (item 3; the brief suggests `--no-tags`). Outside the sandbox, the repository check reports the new tags (rule 5). `git push -u` writes `branch.<own branch>.*` to the common config outside the sandbox. That is accepted, since it only records the agent's own branch's upstream. Refusal texts name the git guard (Design 4). Whether `excludedCommands` matches a command that starts with an environment variable (`GIT_SSH_COMMAND=... git push`) is not known; task 13 records it. With the guard on, the guard refuses it either way.
3. **Guard off with the sandbox on: the sandbox's exclusion check (decided by the user on 2026-12-10, A1).** With the guard off, no git guard hook runs (rule 4). Some forms of the two excluded commands would still run outside the sandbox, so a narrow PreToolUse hook that belongs to the sandbox setting refuses those forms, and nothing else:
   - **Adapter (task 4).** `SettingsPlan` gains `exclusion_check: bool`. It is true when the sandbox block carries `excludedCommands` and `git_guard == Off`. The settings file then gets a single PreToolUse command hook on the `pre-tool-use` route. It uses the guard's matcher (`Bash` for Isolated, `Bash|Monitor|PowerShell` for Mine) and `onFailure: "block"`. There are no `PostToolUse` or `PostToolUseFailure` entries. `disableAllHooks` is `false`, and a Mine launch gets the hook host in `allowedDomains`. A guard attachment is required, so `WorkerWithoutGuard` applies. With `remotes_allowed`, the guard's full hooks already cover these forms (point 2). With the guard off and no sandbox block, there are still no command hooks.
   - **Guard (task 6).** `WorkerSpec` registers a guard-off worker with `sandbox_exclusions: true`. `pre` then runs `git_guard::escapes_sandbox(cmd, ctx)`: the same lexer, `sh -c` and wrappers, but it judges only `git push` and `git ls-remote`. It refuses:
     - a program option: `--receive-pack`, `--exec` (push); `--upload-pack`, `-u` (ls-remote);
     - a repository operand that is a local path or a `file://` URL, the user's own repository included.
     
     Anything else gets an empty answer and is remembered as `Allowed`. The reason names the sandbox: "`<command>` would run outside Briareu's sandbox, so it is refused while the sandbox is on." Nothing is recorded beyond the denial the stream shows. `post` does nothing. There is no observer and no tripwire, so rule 4 holds and the worker is never stopped as `guard_bypassed`. If a policy blocks the hook (managed `allowManagedHooksOnly`), the command runs, and the repository check reports moved refs afterwards (rule 5).
   - The user's decision covers exactly these forms. If task 13 finds that the exclusion pattern matches through an environment prefix (`GIT_SSH_COMMAND=... git push`), it reports that as a finding and does not widen the check on its own.
4. **Brief (task 9).** When the git guard is not `on` and the worker's launch has a sandbox block, `git_guard_line` adds: "- Only `git push` and `git ls-remote` leave the sandbox: `git fetch`, `git pull` and `git clone` over SSH fail here, and a fetch that brings new tags fails unless you pass `--no-tags`. A push or ls-remote that names a program or a local folder is refused." The footer takes the launch's `sandboxed: bool`. New snapshots: `worker_footer_remotes_sandboxed`, `manual_footer_guard_off_sandboxed`.
5. **Behavior change for today's opt-in.** In the Skip-prompts mode with remotes allowed, `fetch`, `pull`, `clone` and `submodule update` over SSH now fail inside the sandbox. HTTPS remotes go through the sandbox's proxy; this is not verified for git, and task 13 records it. Section F's line in the form says so, and the README follows (Design 15).
6. **Design 4's deny-list sentence** ("the user's branches, tags and `HEAD` stay read-only to the agent's shell") holds for every sandboxed command, and `git push` and `git ls-remote` are outside it. The exception is closed for `remotes_allowed` by point 2, and for `off` by point 3.

| Choice (Alternatives) | Options | Decision |
|---|---|---|
| Remote commands outside the sandbox with the guard not `on` | (a) keep `push`, `fetch`, `pull`, `ls-remote` excluded and state that remote git runs unconfined; (b) exclude only `push` and `ls-remote` | **(b)**, by the user on 2026-12-10. (a) lets an excluded fetch move the user's branches and tags (item 3). |

### D. The sandbox's placeholder files

**Facts.** In item 2, `git status --short` run inside the sandbox listed `.bash_profile .bashrc .gitconfig .gitmodules .idea .mcp.json .profile .ripgreprc .vscode .zprofile .zshrc` at the worktree's root. Outside, after the run, the worktree was clean. The sandbox runtime protects these names from writes. For one that does not exist, it creates an empty file on the host as a mount point and binds `/dev/null` over it (a directory gets an empty directory). After each command it removes the mount point, but "only if it's still the empty file/directory bwrap created" ([sandbox-runtime, `linux-sandbox-utils.ts`](https://github.com/anthropic-experimental/sandbox-runtime)).

**Can they reach an agent's changes or Apply?**

- **Through Briareu's own git: no, in a normal run.** `changed_files`, the leftover commit and Apply's sources run outside the sandbox after the process has ended, and item 2 found the worktree clean then.
- **Through the agent's own `git add -A` inside the sandbox: probably not.** git refuses to index a character device ("can only add regular files, symbolic links or git-directories") and never tracks empty directories. The likely effect is the opposite problem: the whole `git add -A` fails while placeholders exist. That was not tested, and it would affect every sandboxed worker since apply to my folder. It is registered as [2026-12-10-sandbox-placeholder-files-in-worktree-git-status](../../backlog/bugs/2026-12-10-sandbox-placeholder-files-in-worktree-git-status.md). Task 7 fixes the leftover case below, and task 13 records what happens with `git add -A` (Verification step 9).
- **Through leftovers on disk: yes.** If the CLI dies during a sandboxed command (Cancel's `SIGKILL` after `kill_grace`, or a crash), the empty mount points can stay on the host as empty regular files. `changed_files` (recorded at every end) would then list them. A manual worker's Apply would write an empty `.bashrc`, `.gitmodules` or `.mcp.json` into the user's folder. A leader worker's leftover commit on a later successful run would commit them.

**So task 7 adds an exclusion.**

- `adapter::claude_code::SANDBOX_PLACEHOLDERS` holds the eleven names above (provider knowledge, documented with the contracts section). `git.rs` takes the list as a parameter, and the runner and `apply/source.rs` pass it in, as the runner already uses `SUBAGENT_TOOLS`.
- `changed_files`, `has_uncommitted`, `commit_leftovers` (an `:(exclude)` pathspec) and Apply's uncommitted files leave out an untracked entry at the worktree's root whose name is in the list and that is an empty regular file or an empty directory. Each one is listed in `left_out` as `sandbox_placeholder`.
- Anything else stays a change: a tracked file, a file with content, or the same name in a subfolder. The rule is unconditional, because a Mine user's own sandbox creates the same files.

### E. The 2.1.345 `init` fields

| Field | Used by | Design |
|---|---|---|
| `permissionMode` | parser (task 3) | `SessionStarted.permission_mode` (Design 3). Recorded in every new fixture. |
| `sandbox_enabled` (bool) | parser (task 3), runner (task 6), fake agent (task 5) | `SessionStarted.sandboxed: Option<bool>`, skipped when `None` (older CLIs). In the recordings it is `true` exactly when Briareu's sandbox block was in the launch. **Runner:** a launch with a sandbox block whose `SessionStarted` reports `sandboxed: Some(false)` stops through `SelfStop` as `sandbox_unavailable` before the first model request, with the message "Claude Code started this agent without the sandbox Briareu's settings asked for, so it was stopped before it ran anything." This is fail closed, next to `failIfUnavailable`. A launch without a block that reports `true` (a Mine user's own sandbox) is not judged. Not stored: no column. |
| `served_by_anthropic`, `messaging_socket_path`, `written_at` | none | Unknown fields yield nothing (core convention); `replay` output unchanged. `messaging_socket_path` is absent or `null` in every recording. Whether a worker session can receive `SendMessage` from other sessions on the machine (an unsolicited turn) is not known; task 13 records the field with the tools on and off (Verification step 10). |

### F. Texts (copy changes after the approved prototype; the prototype is not redone)

| Where | Text |
|---|---|
| Orchestration tools, **On** consequence (Design 9 table; replaces it) | "Agents can open worktrees in your folder (`.claude/worktrees/`, on `worktree-*` branches): their work then lands in your checkout instead of their copy, and Apply does not bring it. A worker can schedule a later turn of itself (`ScheduleWakeup`) and stays running until then. `SendMessage` reaches other Claude Code sessions on this machine and `RemoteTrigger` your account's remote triggers: what they start is not on the board, not stopped by Cancel and not counted." |
| Leader form, under the setting | "The leader gets them too, except `ScheduleWakeup`, `CronCreate`, `CronDelete` and `CronList`." |
| Mine warning item 12, **On** (replaces it) | "Subagents that ask for their own worktree, and agents that call `EnterWorktree`, get a worktree in your folder (`.claude/worktrees/`), because the CLI's orchestration tools are on." |
| Header consequence, `orchestration_tools_on` (replaces it) | "Agents can work in worktrees in your folder (`.claude/worktrees/`) and reach other Claude Code sessions and your account's remote triggers; that work is not on the board." |
| Under Git guard, warning tone, when the guard is not `on` and commands run in Briareu's sandbox (**Skip permission prompts**, or **From your settings** with the sandbox on) | "Inside Briareu's sandbox only git push and git ls-remote reach your remotes; fetch, pull and clone over SSH fail. A push or ls-remote that names a program or a local folder is refused, because it would run outside the sandbox." |
| Event tags and titles (task 16); CLI prefixes (task 12) | `worktree`: tag "in your folder", `[in your folder]`, title "Works in a worktree the CLI made in your folder (`.claude/worktrees/`): its changes are not this agent's, and Apply does not bring them. Remove it with `git worktree remove --force` when you are done." · `schedule`: tag "scheduled", `[scheduled]`, title "Asked for a later turn of this agent: it stays running until then, and Cancel stops it." · `message`, `remote`, `workflow`: unchanged ("outside the board"). · Background subagent: tag "background", `[background]`, title "Runs in the background inside this agent: it can add a turn after the agent's answer." |
| `scheduled_turn` rows | Started: "Scheduled turn started" (the time from `scheduled_for`, in the user's locale); completed: "Scheduled turn ended". CLI: `scheduled turn started (set for HH:MM)`, `scheduled turn ended`. |
| `left_out` rows (UI and CLI) | `nested_repository`: "Left out of the changes: `<path>` (a repository inside the worktree)". `sandbox_placeholder`: "Left out of the changes: `<path>` (an empty file the sandbox left)". |

### G. Tests added by this addendum

| Module | Cases |
|---|---|
| Parser (unit) | `command_lifecycle` `started` with `scheduled_for`, `completed`, an unknown state as `Other`; `sandbox_enabled` true, false and absent; `CronCreate` and `ScheduleWakeup` carry `external: Schedule`, and `CronList` and `CronDelete` carry none. |
| `tests/claude_code_adapter.rs` | `protection_wakeup_cron`: two `SessionStarted`, two `Completed` (the second with the cumulative cost), two `ScheduledTurn`. `protection_enter_worktree` and `protection_enter_worktree_mine`: `EnterWorktree` is `Worktree`. `protection_orchestration_misc`: `SendMessage` `Message`, `RemoteTrigger` `Remote`, `Workflow` `Workflow` (its error result), `Agent` with isolation `Worktree`, nothing on `ListAgents` and `TaskStop`. `sandboxed` is `Some(true)` in the `protection_sandbox_*` and `protection_guard_off_sandbox_*` recordings and `Some(false)` in the others. `protection_bg_leader_extra_turn`: three `Completed`. `replay` of every older fixture is unchanged. |
| `adapter/claude_code.rs` (unit) | The changed exclusion test; matrix cells: `excludedCommands` is `git push *` and `git ls-remote *` with `remotes_allowed` and `off` whenever a sandbox block is written; the leader's `--tools` never has `ScheduleWakeup`, `CronCreate`, `CronDelete` or `CronList`, a Mine leader's deny rules keep all four with the setting on, and the leader keeps the background variable with the setting on; workers with the setting on have all four. Guard off with a sandbox block (skip prompts, and from settings with an `Unprompted` prediction): the file has exactly one PreToolUse command hook (the source's matcher, `onFailure: "block"`), no PostToolUse or PostToolUseFailure, `disableAllHooks: false` and, for Mine, `allowedDomains`. Guard off without a sandbox block: no command hook. |
| `crates/briareu-fake-agent`, `tests/fake_agent_templates.rs` | `init` carries `sandbox_enabled` from `--settings`; `nested_worktree` with `in: "main_checkout"`; the wakeup recording replayed with a delay before `command_lifecycle`. |
| `runner/tests.rs` | The replayed wakeup run is not ended by the first `result`, stays `running`, and ends `succeeded` with the second result's cost and the two `scheduled_turn` entries; cancelled during the delay, it ends `cancelled` with no process left. A sandboxed launch whose `init` says `sandbox_enabled: false` (`init_override`) ends `failed(sandbox_unavailable)` before any further line; `true` runs, and absent runs. An empty `.bashrc` written at the root is left out and listed as `sandbox_placeholder`. |
| `git_guard.rs` | Each row of section C's table is refused under the opt-in with its reach. Still allowed: `git push`, `git push -u origin HEAD`, `git fetch origin`, `git fetch origin main:refs/remotes/origin/main`, `git pull origin main`, `git ls-remote origin`, `git clone <url>` into the worktree. With the opt-in off, all of them are `remote`, as today. `escapes_sandbox` (decision A1) refuses `git push --receive-pack=x origin`, `git push --exec=x origin`, `git ls-remote --upload-pack=x origin`, `git ls-remote -u x origin`, `git push /abs/repo HEAD:x`, `git push ../main HEAD:x`, `git push file:///x HEAD:y` and the same inside `sh -c` and after `&&`. It allows `git push origin HEAD`, `git ls-remote origin`, `git fetch origin +a:b` (that one stays sandboxed), `git branch -f x` and any non-git command. |
| `orchestrator/guard.rs`, `mcp/hooks.rs` (decision A1) | A guard-off worker registered with `sandbox_exclusions` is denied an escaping push with the sandbox's reason and nothing recorded; it is answered empty for `git push origin HEAD` and `git tag v1`; a `skip_hooks` bash step does not stop it (rule 4). A guard-off worker without a sandbox block is not registered for commands. |
| `git.rs`, `apply/tests/` | Empty untracked `.bashrc` and `.mcp.json` and an empty `.vscode/` at the root are left out and listed; a non-empty `.bashrc`, an empty `.bashrc` in `sub/` and an edit to a tracked `.gitmodules` stay changes; `commit_leftovers` does not commit them; a manual worker's Apply does not write them. |
| `orchestrator/leader/tests.rs` (snapshots) | `worker_footer_remotes_sandboxed`, `manual_footer_guard_off_sandboxed`. |
| `orchestrator/repo_check.rs`, orchestrator tests | A worker that makes `<main>/.claude/worktrees/x` on `worktree-x` gets `repository_changed` naming `refs/heads/worktree-x`, for each git guard value, with the user's `HEAD` unchanged. |
| `api/`, CLI, UI | Round trips of `ScheduledTurn`, `SessionStarted.sandboxed`, `LeftOut`; the CLI prefixes, scheduled-turn lines and both left-out lines; the UI tags, titles and rows of section F; the texts of section F in `AdvancedSettings`, `MineWarning` and `OrchestrationHeader` tests. |

Business rule coverage: rule 3 adds the `git_guard.rs` table above and Verification step 7; rule 10 adds the runner wakeup test, the repository check's `worktree-*` test and steps 8 and 10. The edge case "CLI creates a worktree inside the agent's folder" is covered by the repository check test (main checkout) and the `git.rs` nested-repository tests. The edge case "Scheduled run after the orchestration ended" is covered by the runner wakeup test: nothing scheduled outlives the process with 2.1.345.

### H. Verification changes

Headless step 5 now reads: the `EnterWorktree` call is tagged `[in your folder]`; the worktree is under the main checkout's `.claude/worktrees/`; the repository check names `worktree-<name>`; the agent's changed files do not include it. New headless steps for task 13:

7. **Remotes and the sandbox.** `--git-guard remotes-allowed --permission-mode skip-prompts`, with the SSH stand-in remote:
   - `git push` over SSH works, and `git fetch` over SSH fails inside the sandbox;
   - `git fetch origin +refs/heads/main:refs/heads/other`, `git push --receive-pack=<script> <path>` and `git push <main checkout path> HEAD:refs/heads/other` are refused, naming the git guard;
   - record whether `GIT_SSH_COMMAND=<script> git push origin HEAD` matches the exclusion (the guard refuses it either way);
   - with `--git-guard off`, `git push origin HEAD` over SSH still works; the three escaping forms are refused with the sandbox's reason, the worker is not stopped, and the user's `other` branch and tags stay unchanged (decision A1); this checks the fix of [the remotes bug](../../backlog/bugs/2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo.md);
   - optionally, a fetch from a public HTTPS remote inside the sandbox.
8. **`ScheduleWakeup`.** A worker with the tools on, asked for a 60 s wakeup:
   - it stays `running` after its first result, `show` lists the scheduled turn, and it ends `succeeded` with the second result's cost;
   - a second worker cancelled during the wait ends `cancelled` with no process left;
   - a leader's `init.tools` has no `ScheduleWakeup`, `CronCreate`, `CronDelete` or `CronList` with the tools on.
9. **Placeholders.** A skip-prompts worker runs `git status --short` and then `git add -A` inside the sandbox: record whether `git add -A` fails, and check that no placeholder is among the changed files. Then a worker cancelled during `sleep 60`: check the worktree root for leftover empty placeholders, and check that `changed_files` leaves them out and lists them.
10. **`EnterWorktree` under the sandbox, and inbound messages.** With skip prompts and the sandbox, after `EnterWorktree`: where a `Write` and a shell write land, or how they fail. Record `init.messaging_socket_path` with the tools on and off.

Desktop check 7 also covers the "in your folder", "scheduled" and "background" tags, the scheduled-turn rows and both left-out reasons.

### I. Task changes

Task blocks were edited in place so `/implement` reads them: Done when sentences prefixed "Addendum 2026-12-10 (after task 1)" were added to tasks 3 to 7, 9 to 13 and 15 to 17. Task 7's Files gain `crates/briareu-core/src/adapter/claude_code.rs` (the placeholder list), and task 13's Files gain `scripts/protection-probe.sh`. No Status changed and no task was added. After the user's decisions (A1, A2), tasks 4, 6, 9, 13, 15 and 16 carry them in their Done when. Tasks 4, 6, 7 and 13 link the two registered bugs they fix or check. Tasks 15 and 16 name the approved mockup frames whose copy the app overrides.

### Decisions (this addendum)

Both were decided by the user on 2026-12-10, as recommended. The text below is the question as it was asked; sections B (point 3) and C (point 3) hold the resulting design.

- **A1. Guard off with the sandbox on: the two excluded commands. Decided: (b).** `git push` and `git ls-remote` with a program option, or with a local path as destination (the user's repository included), still write or run outside the sandbox when no hook runs (section C, point 3). Options:
  - (a) Accept it and say so in the line under Git guard, adding "a push to a folder path can change that repository". The repository check reports moved refs afterwards.
  - (b) A narrow PreToolUse hook that belongs to the sandbox setting, written whenever `excludedCommands` is written (so with the guard off too). It refuses only those forms of the two excluded commands (section C table rows 3, 5 and 6, limited to `push` and `ls-remote`), classifies nothing else and records nothing. Like any guard-off agent it has no tripwire, so rule 4 holds. Its refusal names the sandbox: "... would run outside Briareu's sandbox, so it is refused while the sandbox is on." If a policy blocks the hook, the repository check reports the result.
  - (c) No `excludedCommands` with the guard off; `git push` over SSH then fails too.

  **Recommendation: (b).** It keeps the stated goal of the user's decision (the user's branches and tags read-only to the agent's shell) with the smallest surface. It departs from "Briareu refuses nothing" only for commands that would leave the sandbox, which is the sandbox's own promise (rule 7). Effect on the tasks: task 4's matrix gets a "guard off, sandbox block" cell with a PreToolUse-only command hook (`onFailure: "block"`, `disableAllHooks: false`, Mine `allowedDomains`). Task 6 registers such a worker for that check. As implemented by section C, point 3: the Off consequence line stays as it is, and the refusal is told in the sandbox line under Git guard (section F), which only shows when the sandbox applies.
- **A2. `CronCreate` in the leader. Decided: (a); workers keep the Cron tools, with the warning.** The leader is one long multi-turn process, so a session-only cron job could fire while it is alive. That was not probed. If it fires, it is the same unsolicited turn that made the user drop `ScheduleWakeup`, and `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS` is not known to cover it. Options:
  - (a) Also leave `CronCreate`, `CronDelete` and `CronList` out of the leader's list.
  - (b) Keep them and have task 13 probe a leader-style session first.

  **Recommendation: (a).** The leader has no use for timers, and the failure mode is the one the user already ruled out.
