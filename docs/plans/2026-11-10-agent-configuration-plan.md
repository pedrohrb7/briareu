# Agents with the user's own configuration

- **Date:** 2026-11-10
- **Status:** Draft
- **Related spec:** not written yet (`docs/specs/`), after this plan is approved

## Goal

Let the user choose, per agent CLI and per orchestration, whether the leader and the workers start isolated (as today) or with the user's own configuration of that CLI: for Claude Code, the skills, agents, `CLAUDE.md`, plugins, hooks, MCP servers and settings the user has built to work the way they expect.

## Context

Requested by the user on 2026-11-10. Today every Claude Code process Briareu starts is isolated (`CONSTRAINTS.md`; flags in `docs/concepts/agent-cli-contracts.md`):

- `--setting-sources=project` keeps the user's `~/.claude` out (verified 2026-11-07: a SessionStart hook from `~/.claude` stopped running in workers);
- `--strict-mcp-config` leaves only Briareu's MCP server;
- an explicit `--tools` list (workers: Read, Edit, Write, Glob, Grep, Bash; the leader: Read, Glob, Grep) leaves out the Skill and Agent tools, so neither skills nor subagents can be used, not even those committed in the repository's `.claude/`.

Isolation was chosen so that runs do not depend on whose machine they run on and so that nothing acts outside the orchestrator. The user's point: their skills and agents were made to develop the way they expect, so workers and the leader do worse work without them. Both are valid, so the choice goes to the user, with isolation kept as one of the two options.

It relates to two other pieces of work:

- **Context providers** (`docs/plans/2026-11-08-context-providers-plan.md`, Draft): the user's knowledge sources reach agents through Briareu's MCP server as a gateway, per role, with every call in the event log, and they work for isolated agents. This plan is the other way: the CLI loads the user's MCP servers itself, with no gateway in between. Both stay, and they are independent.
- **Local profiles** (PRD O31, after phase 2a): a profile may give each CLI its own configuration directory (`CLAUDE_CONFIG_DIR`). "The user's configuration" is then the profile's.

The PRD's non-goal "Managing the CLIs' MCP servers and skills" holds: Briareu loads what the user already set up in the CLI and never creates, edits or lists it for editing.

## Scope

**In scope:**

- The choice per agent CLI: **Isolated** or **My configuration**, with a default per CLI the user sets, and the value per orchestration.
- What each choice loads for the leader and for the workers, in leader and manual orchestrations.
- The permission choice that comes with My configuration: the user's permission rules apply too, or the orchestration's allowlist alone.
- Showing what an orchestration uses and what each agent actually loaded.
- The headless CLI: the same fields in its orchestration files, and `show` printing them.
- Claude Code. Other CLIs (Codex and the Gemini CLI in phase 2b) declare whether they support the choice; until an adapter does, its CLI is always isolated.

**Out of scope:**

- Loading part of a configuration (skills without hooks, for example): one switch per CLI in this version.
- A different choice for the leader and for the workers of one orchestration.
- Copying the repository's untracked local settings (`.claude/settings.local.json`) into worktrees (decided 2026-11-10: they are usually personal permission rules for one checkout).
- Claude Code's own orchestration tools (worktrees, cron, team messaging, workflows), in either choice (rule 9).
- Editing or listing the user's skills, agents or MCP servers for editing (PRD, Non-goals).
- The Defaults screen of the prototype as a whole: only the default of this choice is built with this plan (rule 3).

## Business rules

### The choice

1. Each agent CLI that has an adapter has a configuration choice: **Isolated** or **My configuration**. A CLI whose adapter does not support loading the user's configuration is always Isolated, and the choice shows why.
2. The choice is made per orchestration and applies to every agent of that CLI in it: the leader and every worker, in leader and manual orchestrations.
3. The user sets the default per CLI. A new orchestration starts from it, and the user can change it on the form before starting. The first default is Isolated.
4. The choice is stored with the orchestration and never changes after it started: reruns, a restarted or resumed leader and the workers of a replan use the stored choice, not the current default.
5. The headless CLI takes the same choice in its orchestration files, with the same default.

### Isolated

6. Isolated is today's behavior, unchanged: nothing from the user's CLI configuration is loaded; the repository's committed project settings are, because they are part of the worktree.

### My configuration

7. With My configuration, a Claude Code agent loads what it loads when the user runs `claude` in a terminal: the user's settings, `CLAUDE.md`, skills, agents (subagents), plugins, hooks and MCP servers, together with the repository's committed project configuration.
8. Agents get the tools that make that configuration usable: the Skill and Agent tools, and the tools of the user's MCP servers. Workers keep their editing and shell tools.
9. In either choice, agents never get the CLI's own orchestration tools (worktrees, scheduled runs, messaging between sessions, workflows): they would start work outside the orchestrator, in other worktrees or at other times, which the board could not show or stop.
10. The leader keeps its read-only built-in tools (Read, Glob, Grep) in either choice and never gets editing or shell tools: it acts on the repository only through Briareu's tools. With My configuration it also has the user's skills, agents and MCP servers. Its subagents are allowed and limited to the tools the leader has, so they can only read the repository (decided 2026-11-10).
11. Briareu's MCP server is always there, in either choice, and Briareu's tools behave the same.

### Permissions

12. With My configuration, the user also chooses how commands are granted:
    - **My rules too** (the default with My configuration, decided 2026-11-10): the user's permission rules apply in addition to the orchestration's allowlist, as in the user's terminal;
    - **Allowlist only**: only the orchestration's allowlist grants commands and tools, as in Isolated.
13. The orchestration's permission mode always wins over a mode in the user's settings. Bypassing permissions stays an explicit opt-in per orchestration and only ever applies inside worktrees.
14. Anything not granted is denied and listed, as today: never silently approved, never a prompt that waits.

### Visibility

15. An orchestration that uses My configuration says so wherever its permissions are shown: in the header, as the bypass notice does, in `briareu show`, and in its list row for assistive technology.
16. Each agent's inspector lists what it actually loaded at start (Claude Code reports its skills, agents, plugins and MCP servers when a session starts), so the user can see which configuration a run used.
17. Calls an agent makes to the user's MCP servers and its subagents' work are shown in the agent's own events, like its other tool calls. They are not orchestrator records: Briareu does not stand between the agent and those servers (context providers do, rule 1 of that plan).
18. The cost of an agent includes its subagents.

## Edge cases

- **A hook that blocks or waits for input:** the agent's run stalls like any agent that hangs; the user can cancel it. The leader's or worker's stderr and events show the hook's output.
- **A user MCP server that cannot start or needs a sign-in:** the agent starts without it, as the CLI does in a terminal; the inspector's list (rule 16) shows it as not connected.
- **The user's configuration changes between runs:** a rerun or a restarted leader loads the configuration as it is then; the inspector of each run shows what it loaded.
- **The user's configuration breaks the CLI** (an invalid settings file, a plugin that fails): the agent fails at start with the CLI's own error, and the failure says the orchestration uses the user's configuration, with Isolated as the way out for a new orchestration.
- **Allowlist only with user MCP servers:** their tools are denied unless the allowlist grants them, so they are listed as denied (rule 14). The form says so when Allowlist only is chosen.
- **The repository's committed `.claude/` and the user's configuration both define a skill or agent with the same name:** the CLI's own precedence applies; Briareu does not merge or rename.
- **Remote hosts (phase 2.5):** the configuration is the one of the host where the agents run, not the laptop's.
- **A local profile with its own configuration directory (O31):** My configuration means that profile's directory.
- **A CLI is installed later or its adapter gains support:** its default is Isolated until the user changes it.

## Approach

- **New orchestration form** (both modes): next to the allowlist and the permissions switch, a "Configuration" field per CLI the orchestration uses (the leader's CLI and the workers' CLI; in phase 2a both are Claude Code, so one field): Isolated, or My configuration with its permission choice. A CLI that cannot load the user's configuration shows Isolated with the reason. The field starts from the CLI's default.
- **Default:** set per CLI in Settings (a small "Agents" section until the prototype's Defaults screen is built), and in the headless CLI's files.
- **Orchestration view:** a notice under the header, like the bypass notice, when My configuration is used, with the permission choice. The inspector of each agent gets a "Loaded" section: skills, agents, plugins and MCP servers, with a connected or failed state for each server.
- **Headless CLI:** the orchestration file gains the choice per CLI and the permission choice; `show` prints them and what each agent loaded.
- **API:** the orchestration input carries the choice per CLI and the permission choice; the summary and detail return them; the adapter reports whether it supports the choice and what an agent loaded.
- **Prototype:** the form field, the notice and the inspector section are added to `docs/concepts/ui-mockups/` and approved by the user before the spec, as for the other screens.
- **`CONSTRAINTS.md`** changes with this plan's approval: the isolation flags are mandatory for an Isolated orchestration; with My configuration the explicit tool list (rules 8 to 10) and the explicit permission mode (rule 13) stay mandatory.

## Risks & mitigations

- **Runs depend on the machine and change over time:** the choice is explicit and stored (rule 4), shown (rule 15), and each run lists what it loaded (rule 16). Isolated stays one click away.
- **The user's permission rules widen what workers may do:** the user chooses (rule 12); the mode never comes from the user's settings (rule 13); denials are still listed (rule 14). The spec must find how Allowlist only is guaranteed while the user's settings load; if it cannot be, Allowlist only is not offered rather than offered without the guarantee.
- **Work the board cannot show:** the CLI's orchestration tools stay out (rule 9), the leader cannot edit or run commands (rule 10), and subagents and MCP calls appear in the agent's events (rule 17).
- **Cost that is not seen:** subagents count in the agent's cost (rule 18); the spec verifies it against real output.
- **The user's hooks or plugins slow every agent:** visible in the run, and Isolated avoids it.

## Open questions

None left. Decided by the user on 2026-11-10, as recommended: the leader may use subagents, limited to its read-only tools (rule 10); My rules too is the default permission choice with My configuration (rule 12); untracked local settings are not copied into worktrees (Scope).

## To verify in the spec

Facts about Claude Code that the rules depend on, to check with the real CLI and record in `docs/concepts/agent-cli-contracts.md` before the design is fixed, as phase 2a did in its step 1:

- What `--setting-sources user,project,local` loads in a headless run: the user's `CLAUDE.md`, `~/.claude/skills`, `~/.claude/agents`, plugins and MCP servers.
- Whether subagents stay within the session's tools (rule 10).
- Whether the cost of subagents is in the run's total (rule 18).
- How a session reports what it loaded (rule 16).
- How the user's permission rules can be left out while the rest of their settings load (Allowlist only, rule 12). If it cannot be guaranteed, Allowlist only is not offered (Risks).
