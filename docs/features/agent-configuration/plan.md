# Agent configuration

- **Date:** 2026-11-10
- **Revised:** 2026-11-16, rewritten in place from the user's decisions of that day, then split into three plans the same day: this one (the configuration source), [Protection settings](../protection-settings/plan.md) and [Leader with editing tools](../leader-editing/plan.md). See [Decisions](#decisions).
- **Revised:** 2026-11-16, corrected after task 1 of the spec verified Claude Code 2.1.326 (rules 8, 10, 13a, 16 and the related edge cases); see the [Addendum](#addendum-2026-11-16-verified-with-claude-code-21326).
- **Status:** Approved (by the user, 2026-11-16)
- **Spec:** [spec.md](spec.md) (Draft, 2026-11-16)

## Goal

The user decides, per orchestration, whether the leader and the workers load the user's own CLI configuration (their skills, agents, `CLAUDE.md`, plugins, hooks, MCP servers and settings) or start isolated, as today, with every consequence shown before they start.

Success criteria:

- A user who works with their own skills, agents, hooks and MCP servers can run an orchestration whose agents load all of them, in at most two changes on the New orchestration form (or none, once it is their default).
- An orchestration created with no change behaves exactly as today: the existing test suites and the real-CLI checks of `docs/concepts/agent-cli-contracts.md` pass unchanged.
- Every orchestration that uses Mine says so, per role, in the header, in `briareu show` and in its list row; each agent shows what it actually loaded.
- No protection changes with this plan: an orchestration with Mine keeps today's git guard, sandbox, permission mode and permission prompts.

## Context

**Premise (from the user, 2026-11-16).** The audience is developers and tech people with basic software knowledge, wider than the PRD's "the author" persona. Briareu shows choices and their consequences and lets the user configure as they see fit; it does not decide for them. Fixed rules exist only where the orchestration stops working. When the user loads their own configuration, Briareu respects it entirely and only warns that it loads with the same permissions as their terminal.

**What exists today.** Every Claude Code process Briareu starts is isolated (`CONSTRAINTS.md`; flags in `docs/concepts/agent-cli-contracts.md`, "Launch"):

- `--setting-sources=project` keeps the user's `~/.claude` out (verified 2026-11-07: a SessionStart hook from `~/.claude` stopped running in workers);
- `--strict-mcp-config` leaves only Briareu's MCP server;
- an explicit `--tools` list (workers: Read, Edit, Write, Glob, Grep, Bash; the leader: Read, Glob, Grep) leaves out the Skill and Agent tools and the CLI's own orchestration tools;
- an explicit `--permission-mode` (accept edits, or bypass as an opt-in) with `--permission-prompts=none`: anything that would prompt is denied and listed.

Apply to my folder (`docs/features/apply-to-my-folder/plan.md`, Implemented 2026-11-16) added the git guard (remote and out-of-folder git commands refused unless the user turns on **Let agents use git remotes**), the write block and the OS sandbox for bypass workers, the `guard_bypassed` tripwire and the repository check after each run (`docs/concepts/architecture.md`, "Guard, sandbox and the repository check").

The user's point (2026-11-10): their skills and agents were made to develop the way they expect, so agents do worse work without them.

**Split (decided 2026-11-16).** The work is five features, each carried end to end on its own, delivered in this order:

1. **Agent configuration** (this plan): the configuration source, Isolated or Mine. Every protection stays at today's behavior.
2. **Protection settings** (`docs/features/protection-settings/plan.md`): today's protections become settings whose Briareu defaults equal today's behavior. Depends on this plan.
3. **Presets and Briareu configurations** (`TASKS.md`, no plan yet): saved sets of choices, and a third source, a configuration directory owned by Briareu.
4. **Ask in Briareu** (`TASKS.md`, no plan yet): permission prompts answered in the UI through `--permission-prompt-tool` and Briareu's MCP server.
5. **Leader with editing tools** (`docs/features/leader-editing/plan.md`): a leader that edits and runs commands in its own worktree.

**Related work.**

- **Context providers** (`docs/features/context-providers/plan.md`, Draft): the user's knowledge sources reach agents through Briareu's MCP server as a gateway, per role, with every call in the event log, and they work for Isolated agents. This plan is the other way: with Mine, the CLI loads the user's MCP servers itself, with no gateway. Both stay, independent.
- **Local profiles** (PRD O31): a profile may give each CLI its own configuration directory (`CLAUDE_CONFIG_DIR`); Mine then means the profile's.
- The PRD's non-goal "Managing the CLIs' MCP servers and skills" holds: Briareu loads what the user set up and shows what loaded; it never creates or edits it.

### Precondition before the spec

`CONSTRAINTS.md` has not yet received apply to my folder's changes. `docs-writer` updates it before this plan's spec is written, with these rows (the other plans carry their own):

| Line today | After this plan |
| --- | --- |
| (missing) | Apply to my folder's sentence, as given in that plan's Docs section and replaced by its 2026-11-15 addendum |
| (new) | The fixed rules: one worktree per worker, Briareu's MCP server always present, Briareu writes in the user's folder only through Apply, Undo and the first commit (rules 1 to 3) |
| Claude Code workers always launch with `--setting-sources project`, `--strict-mcp-config`, an explicit `--tools` allowlist and an explicit `--permission-mode` | Isolated (the default) keeps them all. Mine loads the user's settings and MCP servers and gets the CLI's terminal tools (rules 8 and 9); the explicit permission mode, the guard and the sandbox stay as they are (rule 14) |
| Commands beyond edits come only from the orchestration's allowlist | With Mine, the user's permission rules apply too (rule 16) |

## Scope

**In scope:**

- The configuration source per orchestration, chosen for the leader and for the workers (same by default): **Isolated** or **Mine**, with a default per role in Settings.
- What Mine loads and which tools it brings, for the leader and the workers, in leader and manual orchestrations.
- The Mine warning on the New orchestration form: same permissions as the terminal, the protections the user's configuration then decides, and the files left out.
- Showing what an orchestration uses and what each agent loaded: header notice, `briareu show`, list row, the inspector's **Loaded** section, MCP and subagent calls in the agent's events, subagent cost.
- The headless CLI: the source in its orchestration files and leader options, and `show` printing it.
- Claude Code. Other CLIs (Codex and the Gemini CLI in phase 2b) declare whether their adapter supports Mine; until one does, its role is Isolated.

**Out of scope:**

- Making any protection configurable: git guard, sandbox, permission mode (including taking it from the user's settings), the CLI's orchestration tools, permission prompts ([Protection settings](../protection-settings/plan.md)).
- A leader with editing and shell tools ([Leader with editing tools](../leader-editing/plan.md)).
- A third source, a configuration directory owned by Briareu, and saved presets (Presets and Briareu configurations).
- Answering permission prompts in the UI (Ask in Briareu).
- Loading part of a configuration (skills without hooks, for example), or filtering anything from Mine.
- A different source per worker.
- Copying the repository's untracked `.claude/settings.local.json` into worktrees (decided 2026-11-10; rule 10 says why Mine still loads it).
- Editing or listing the user's skills, agents or MCP servers for editing (PRD, Non-goals).
- The prototype's Defaults screen as a whole: only the default source per role is built (rule 5).

## Business rules

### Fixed rules (not settings)

1. Every worker runs in its own git worktree, on its own branch, in the app's data folder, in either source. Parallel work, accepting results and Apply depend on it.
2. Briareu's MCP server is connected to every agent in either source, with the same tools per role. A user MCP server can never take its place (edge cases).
3. Briareu itself writes in the user's folder only through Apply, Undo and the first commit of a plain folder, as today. No source changes this.

### Configuration source

4. Each orchestration has a configuration source for the leader and one for the workers: **Isolated** or **Mine**. By default both are the same, and the user can choose them separately. A manual orchestration (no leader) has only the workers' source; all workers of an orchestration share it.
5. The user sets the default source of the leader and of the workers in Settings. A new orchestration starts from it and the user can change it on the form. The first default is Isolated for both.
6. A role whose CLI adapter cannot load the user's configuration is Isolated, and the form says why. Claude Code supports both sources.
7. **Isolated** is today's behavior, unchanged: nothing from the user's CLI configuration loads; the repository's committed project configuration does, because it is part of the worktree; the agent gets Briareu's tool list (workers: Read, Edit, Write, Glob, Grep, Bash; the leader: Read, Glob, Grep), with no skills and no subagents.
8. **Mine** loads everything the CLI loads when the user runs it from their terminal in a worktree of this repository: user, project and local settings, `CLAUDE.md` files, skills, agents (subagents), plugins, hooks, MCP servers, the account's claude.ai connectors and auto memory. Briareu filters nothing from it (connectors: decided 2026-11-16, [Addendum](#addendum-2026-11-16-verified-with-claude-code-21326)).
9. With Mine, an agent gets the built-in tools the CLI offers in a terminal session, the Skill and Agent tools included, plus the tools of the user's MCP servers, except two groups no agent gets in this plan: the CLI's own orchestration tools (Claude Code: its worktrees, background agents, scheduled runs, messaging between sessions, workflows; a setting in [Protection settings](../protection-settings/plan.md)), and the leader's editing and shell tools (rule 11; a setting in [Leader with editing tools](../leader-editing/plan.md)).
10. Mine needs no copy of the user's local settings: in a linked worktree, Claude Code always loads the main checkout's `.claude/settings.local.json`, also when the worktree has its own `.claude/` folder or its own local settings, and the main checkout's value wins on a conflict. It loads the main checkout's untracked project skills, agents and commands per kind, only when the worktree has no `.claude/skills` (or `agents`, `commands`) folder of its own (verified with 2.1.326, [Addendum](#addendum-2026-11-16-verified-with-claude-code-21326); [settings](https://code.claude.com/docs/en/settings), "Where Claude Code keeps the local file in a git repository"; [worktrees](https://code.claude.com/docs/en/worktrees), "What worktrees share with the main checkout"). So the 2026-11-10 decision not to copy it holds. Files the CLI reads only from the working folder and above it (an untracked `CLAUDE.local.md`, `CLAUDE.md` files in folders above the repository) are not in the agents' copies and do not load: Mine loads only what the CLI loads in a worktree of the repository, and the Mine warning names the files left out (decided 2026-11-16).

### The leader and subagents

11. The leader stays read-only in either source: its built-in tools are Read, Glob and Grep, and it acts on the repository only through Briareu's tools. With Mine it also has the user's skills, agents and MCP servers, and the user's permission rules apply to those tools.
12. With Mine, the leader may use subagents, limited to the leader's tools, so they can only read the repository (decided 2026-11-10).
13. With Mine, workers may use subagents. Every subagent runs inside its agent's session, and its work is shown and counted with that agent (rules 22 and 23).
13a. A subagent defined with `isolation: worktree` is refused in this feature, for the leader and the workers: the CLI would create a worktree and a branch inside the user's main checkout (`.claude/worktrees/agent-<id>`, branch `worktree-agent-<id>`), and the CLI's orchestration tools stay off here (rule 9). The Mine warning lists such subagents as not loading, and the agent's events show each refusal. [Protection settings](../protection-settings/plan.md)' orchestration-tools setting will allow them (decided 2026-11-16, [Addendum](#addendum-2026-11-16-verified-with-claude-code-21326)).

### Mine and the protections

14. This plan changes no protection. In either source, an orchestration keeps today's behavior and today's controls: the allowlist and the explicit permission mode, **Skip permission prompts** as an opt-in with the OS sandbox, the write block, the git guard with **Let agents use git remotes**, deny and list for permission prompts, the `guard_bypassed` tripwire and the repository check. A permission mode in the user's settings never applies: Briareu's explicit mode wins. [Protection settings](../protection-settings/plan.md) makes these configurable.
15. With Mine, the whole configuration loads with the same permissions as the user's terminal: their hooks, plugins and MCP servers run as programs of the OS user. The OS sandbox, when it applies, confines the agent's own commands, not them.
16. With Mine, the user's configuration decides these protections, and the Mine warning lists them:
    - their permission rules add to the orchestration's allowlist: allow rules grant more, deny rules refuse more, ask rules are denied as prompts;
    - their hooks run in every agent and can approve a command the allowlist would deny, block any call, or wait;
    - their sandbox settings add their paths to Briareu's sandbox, when it applies;
    - their auto memory for this repository is read and written by every agent, shared with their own sessions;
    - their MCP servers (user, local and project scope, plugins and the account's claude.ai connectors) start with the agent, but their tools are callable only where the user's own permission rules allow them; any other call is denied and listed (Briareu allows only its own server);
    - everything that loads adds to each agent's context and cost: the account's claude.ai connectors alone cost about USD 0.29 on a cold run in the 2026-11-16 probe, against under USD 0.01 without them.
17. With Mine, Briareu's own refusals still win over the user's allow rules and hooks: the git guard's hook and deny rules (verified 2026-11-12 with user settings loaded, `agent-cli-contracts.md`, item 6) and the write block, which no settings file can lift ([settings](https://code.claude.com/docs/en/settings), "Exceptions to managed settings precedence").

### Choices stored

18. An orchestration stores its sources when it is created; they never change afterwards. Reruns, a restarted or resumed leader and the workers of a replan use the stored sources, not the current defaults. The configuration's contents are not stored: each run loads them as they are at its start.
19. The headless CLI takes the sources in its orchestration files and its leader options. A source left out is Isolated.

### Visibility

20. An orchestration that uses Mine for any role says so wherever its permissions are shown, as the bypass notice does today: in the header, in `briareu show` and in its list row for assistive technology. The notice names the source of each role ("Leader: your configuration · Workers: isolated").
21. Each agent's inspector has a **Loaded** section listing what it loaded at start: skills, agents, plugins and MCP servers, with a connected or failed state for each server. An Isolated agent shows that nothing from the user's configuration loaded.
22. Calls an agent makes to the user's MCP servers and its subagents' work appear in the agent's own events, like its other tool calls. They are not orchestrator records: Briareu does not stand between the agent and those servers (context providers do, rule 1 of that plan).
23. The cost of an agent includes its subagents.

## Edge cases

| Situation | Expected behavior |
| --- | --- |
| A user hook blocks or waits for input | The agent stalls like any agent that hangs; the user can cancel it. Its stderr and events show the hook's output. |
| A user MCP server cannot start or needs a sign-in | The agent starts without it, as the CLI does in a terminal; the Loaded section shows it as failed. |
| The user's configuration changes between runs | A rerun or a restarted leader loads it as it is then (rule 18); each run's Loaded section shows what it used. |
| The user's configuration breaks the CLI (invalid settings, a failing plugin) | The agent fails at start with the CLI's own error; the failure says the role uses Mine, with Isolated as the way out for a new orchestration. |
| The repository's committed `.claude/` and the user's configuration define a skill or agent with the same name | The CLI's own precedence applies; Briareu does not merge or rename. |
| The repository commits a `.claude/skills` folder and the user also has untracked project skills | Only the committed folder loads in the worktree (the CLI's read-through needs the folder to be absent, rule 10); the Loaded section shows which. |
| A worker's task needs instructions from an untracked `CLAUDE.local.md` | They do not load (rule 10); the Mine warning names the file, and the user can import personal instructions from their home folder, as Claude Code's docs suggest for worktrees. |
| A user, local or project MCP server has the same name as Briareu's | Briareu's server wins and is the one agents reach (verified with 2.1.326); the user's same-named server does not load. Should a future CLI load the user's instead, the orchestration does not start and names the clashing server (rule 2). |
| The user's deny rules refuse Briareu's own tools | Denied and listed like any denial. A leader that cannot call Briareu's tools cannot plan; the failure names the denied tool. |
| A user MCP tool that the user's own rules do not allow | Denied and listed, as today (rule 16); the denial says a rule in the user's settings would allow it. The Loaded section shows the server as connected all the same. |
| The user's settings set a permission mode (bypass, auto) | Briareu's explicit mode wins (rule 14); the Mine warning says so. Taking the mode from the user's settings comes with [Protection settings](../protection-settings/plan.md). |
| Mine with **Skip permission prompts** | The OS sandbox applies to the agent's commands as today, with the user's sandbox paths added (rule 16); the user's hooks and MCP servers run outside it (rule 15). |
| A user hook rewrites a command before it runs | The guard judges the command it was shown. If the spec finds a rewritten command can escape the guard, the Mine warning lists the git guard among the protections the configuration decides (To verify). |
| An organization's managed settings override Briareu's flags, hooks or sandbox | Managed settings win over everything, in both sources. A protection that cannot run fails closed: the worker stops with the reason. |
| A user subagent asks for its own worktree (`isolation: worktree`) | Refused (rule 13a): nothing is created in the user's checkout; the agent's events show the refusal and the Mine warning lists the subagent as not loading. |
| The worktree has its own `.claude/` folder or its own `settings.local.json` | The main checkout's local settings still load and merge, and the main checkout's value wins on a conflict (rule 10). |
| Windows, or a repository whose root is the home folder or is not owned by the user | Claude Code keeps local settings with the worktree in these cases, so the checkout's `settings.local.json` does not load; the Mine warning says so on those systems. |
| A local profile with its own configuration directory (O31) | Mine means that profile's directory. |
| Remote hosts (phase 2.5) | Mine is the configuration of the host where the agents run, not the laptop's. |
| A CLI is installed later or its adapter gains support for Mine | Its roles default to Isolated until the user changes the default. |

## Approach

### New orchestration form (both modes)

| Part | Content |
| --- | --- |
| **Configuration** | Isolated or Mine, one control for the leader and the workers, with **Choose separately** to split it in two (manual mode: workers only). Starts from the Settings default. A CLI that cannot load Mine shows Isolated with the reason. |
| **Mine warning** | Shown when any role uses Mine: "Your whole configuration loads with the same permissions as your terminal", then the protections it decides (rule 16, including the cost line), then what does not load (rule 10, and subagents with `isolation: worktree`, rule 13a), with the system-specific line where it applies. |
| Existing controls | The allowlist, **Skip permission prompts** and **Let agents use git remotes** stay as they are (rule 14). |

| State | Behavior |
| --- | --- |
| Loading | While the app's capabilities load (which roles support Mine), the Configuration control shows its default, disabled. |
| Default | The Settings default (Isolated at first), no warning. |
| Mine selected | The warning appears under the control. |
| Error | Field errors from the core next to the field (a source the CLI cannot honor). |
| Success | The orchestration starts with its sources stored (rule 18). |
| Permission denied, offline | Not applicable: there are no accounts, and every choice is local. A configuration the CLI cannot read is the CLI's failure (edge cases). |

### Settings

A small **Agents** section, until the prototype's Defaults screen is built: the default source of the leader and of the workers (rule 5).

### Orchestration view

- **Header:** a notice under the header, like the bypass notice, when rule 20 applies, naming each role's source.
- **Inspector, Loaded:** before the agent starts, "Shown when the agent starts"; Isolated, "Nothing from your configuration"; Mine, skills, agents, plugins and MCP servers, each server connected or failed; an agent that failed before reporting, "Not reported".

### Headless CLI

The orchestration file and the leader options take the source per role (rule 19); `show` prints each role's source and what each agent loaded.

### API (product level)

- The orchestration input carries the source per role; the core refuses a source the CLI cannot honor with a field error.
- The summary and the detail return the stored sources.
- The app's capabilities say, per CLI, whether its adapter supports Mine.
- The adapter reports what an agent loaded at start.

### Prototype

The Configuration control, the Mine warning, the header notice, the inspector's Loaded section and the Settings section are added to `docs/concepts/ui-mockups/` and approved by the user before implementation, as the project workflow sets.

## Risks & mitigations

- **Runs depend on the machine and change over time.** The sources are explicit and stored (rule 18), shown (rule 20), and each run lists what it loaded (rule 21). Isolated stays one click away.
- **The user's configuration widens what agents may do.** The user chooses it, and the warning lists the protections the configuration decides before they start (rule 16); Briareu's own refusals still win (rule 17); denials are listed.
- **Work the board cannot show.** The CLI's orchestration tools stay out (rule 9); subagents and MCP calls appear in the agent's events (rule 22).
- **Cost that is not seen.** Subagents count in the agent's cost (rule 23); the spec verifies it against real output.
- **Shared auto memory written by parallel agents.** It is the user's configuration and the warning names it (rule 16); Isolated avoids it.
- **The user's hooks or plugins slow every agent.** Visible in the run; Isolated avoids it.

## Open questions

None open.

### Decisions

Decided by the user on 2026-11-10:

- The leader may use subagents, limited to its read-only tools (rule 12).
- Untracked local settings are not copied into worktrees (Scope, rule 10).
- Superseded on 2026-11-16: "My configuration" with a permission choice ("My rules too" or "Allowlist only") and a default per CLI. The permission choice was dropped; the mode becomes a setting of [Protection settings](../protection-settings/plan.md).

Decided by the user on 2026-11-16:

- The premise and the audience (Context).
- The source is chosen separately for the leader and for the workers, same by default: Isolated or Mine; a Briareu-owned configuration directory comes later, with Presets and Briareu configurations (rules 4 to 8).
- Fixed rules: one worktree per worker and Briareu's MCP server always present (rules 1 and 2).
- With Mine, Briareu filters nothing and only warns that the configuration loads with the same permissions as the terminal (rules 8, 15, 16).
- Mine loads only what the CLI loads in a worktree of the repository, and the Mine warning names the files left out (rule 10). Rejected: copying untracked `CLAUDE.local.md` files into worktrees; giving agents the main checkout as an extra folder (it would open the user's folder to them).
- The work is split into this plan, Protection settings, Presets and Briareu configurations, Ask in Briareu and Leader with editing tools, delivered in that order (Context). This plan keeps every protection at today's behavior (rule 14).

## To verify in the spec

Facts about Claude Code the rules depend on, checked with the real CLI and recorded in `docs/concepts/agent-cli-contracts.md` before the design is fixed, as phase 2a did in its step 1:

- What `--setting-sources user,project,local` without `--strict-mcp-config` loads in a headless run in a linked worktree outside the repository: the user's `CLAUDE.md`, skills, agents, plugins (user and project scope), MCP servers (user scope, local scope stored under the main checkout's path, committed `.mcp.json`), auto memory (documented as shared per repository) and local settings from the main checkout (documented since 2.1.211). Whether project MCP servers need an approval in `-p`.
- Whether hooks, plugins and stdio MCP servers run outside the OS sandbox (rule 15).
- Whether subagents stay within the session's tools (rule 12), and whether their cost is in the run's total (rule 23).
- How a session reports what it loaded (rule 21): the `init` line's skills, agents, plugins and MCP server states.
- Which server agents reach when a user MCP server has Briareu's name (rule 2).
- Whether a user PreToolUse hook that rewrites a command's input can run a command other than the one Briareu's guard was shown (rule 17).
- What a subagent with `isolation: worktree` does without the CLI's orchestration tools and with the write block on (rule 9). Answered 2026-11-16: it gets a worktree inside the user's main checkout, hence rule 13a.

## Addendum 2026-11-16: verified with Claude Code 2.1.326

Task 1 of the spec checked the rules against Claude Code 2.1.326 (`docs/concepts/agent-cli-contracts.md`, "Agent configuration: Mine"). The plan stays Approved; these corrections and decisions were folded into the rules above:

1. **Subagents with `isolation: worktree` (decided by the user on 2026-11-16):** refused in this feature, because the CLI creates their worktree and branch inside the user's main checkout; the Mine warning lists them as not loading and the agent's events show the refusal; Protection settings' orchestration-tools setting will allow them (rule 13a, edge case).
2. **Local settings:** the main checkout's `settings.local.json` always loads in a worktree and wins on conflict; the "no folder of its own" condition applies only to untracked skills, agents and commands, per kind (rule 10, edge case).
3. **The user's MCP servers:** their tools are callable only where the user's own permission rules allow them; the CLI denies them otherwise in a headless run (rule 16, edge case).
4. **The account's claude.ai connectors (decided by the user on 2026-11-16):** they load with Mine like the rest of the configuration, with no filter; the warning's cost line covers them (rules 8 and 16).
5. **Name clash:** Briareu's MCP server always wins over a same-named user, local or project server (edge case).
