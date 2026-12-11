# Protection settings

- **Date:** 2026-11-16
- **Status:** Approved (by the user, 2026-11-16)
- **Spec:** [spec.md](spec.md) (In progress since 2026-12-10, approved by the user that day; written after the [Precondition](#precondition-before-the-spec) was met)
- **Depends on:** [Agent configuration](../agent-configuration/plan.md) (the Mine source; **From your settings** needs it)
- **Addendum:** [2026-12-10 (after the spec's task 1)](#addendum-2026-12-10-after-the-specs-task-1) amends rules 2, 3, 7 and 10 and two edge cases; where it differs from the text above, it wins.

## Goal

The user decides, per orchestration, how far Briareu protects the agents: each protection Briareu applies today becomes a setting whose default is today's behavior, with its consequence shown before the user changes it. Briareu decides only where the orchestration would stop working.

Success criteria:

- An orchestration created with no change behaves exactly as today: the existing test suites and the real-CLI checks of `docs/concepts/agent-cli-contracts.md` pass unchanged.
- Every protection can be changed for one orchestration from the New orchestration form or the headless CLI.
- Every orchestration whose settings differ from the Briareu defaults names each difference in the header, in `briareu show` and in its list row.
- No setting lets Briareu itself write in the user's folder outside Apply, Undo and the first commit, and no setting lets accepted work be lost silently.

## Context

Split on 2026-11-16 from the agent configuration plan, as the second of five features delivered in this order: [Agent configuration](../agent-configuration/plan.md), this plan, Presets and Briareu configurations, Ask in Briareu, [Leader with editing tools](../leader-editing/plan.md) (`TASKS.md`).

**Premise (from the user, 2026-11-16).** Briareu shows choices and their consequences and lets the user configure as they see fit; fixed rules exist only where the orchestration stops working. The audience is developers and tech people with basic software knowledge.

**What exists today** (apply to my folder, `docs/features/apply-to-my-folder/plan.md`, rules 2a to 2e; `docs/concepts/architecture.md`, "Guard, sandbox and the repository check"):

- the git guard refuses remote and out-of-folder git commands, unless the user turns on **Let agents use git remotes**;
- the write block keeps every worker's file tools in its worktree, and a worker that skips permission prompts runs inside the OS sandbox;
- the permission mode is explicit: accept edits with the orchestration's allowlist, or **Skip permission prompts** as an opt-in;
- the CLI's own orchestration tools are left out of every agent's tool list;
- anything that would prompt is denied and listed;
- the `guard_bypassed` tripwire stops a worker when a command ran that the guard did not see, and the repository check reports ref changes after each run.

Agent configuration keeps all of this fixed. This plan turns it into settings.

### Precondition before the spec

`docs-writer` updates `CONSTRAINTS.md` before this plan's spec, after [Agent configuration](../agent-configuration/plan.md)'s rows are in:

| Line (after Agent configuration) | After this plan |
| --- | --- |
| Isolated keeps the isolation flags; Mine keeps the explicit permission mode, the guard and the sandbox | The Briareu defaults; each protection is a per-orchestration setting (rules 3 to 11) |
| Commands beyond edits come from the orchestration's allowlist (with Mine, the user's rules too) | The default permission mode; the mode is a setting (rule 9) |
| Permission-skipping modes require an explicit opt-in per orchestration and only ever apply inside worktrees | The opt-in stays; "inside worktrees" holds only while Briareu's sandbox is on (rule 7) |
| Apply's sentence: agents' git commands that reach beyond their folder are denied by default, in every permission mode, unless the user allows remotes | Denied by default, unless the git guard setting allows them (rule 3) |

## Scope

**In scope:**

- The protection settings, each with a Briareu default equal to today's behavior and overridable per orchestration: git guard (replacing **Let agents use git remotes**), Briareu's sandbox, permission mode (including **From your settings**), the CLI's own orchestration tools, and permission prompts (one value, read-only).
- The tripwire and the repository check under those settings, and the stop before losing accepted work.
- The New orchestration form's collapsed **Advanced** section and its summary line.
- Showing each difference from the Briareu defaults.
- The headless CLI: the settings in its orchestration files and leader options, and `show` printing the differences.

**Out of scope:**

- The configuration source ([Agent configuration](../agent-configuration/plan.md)).
- A leader with editing and shell tools ([Leader with editing tools](../leader-editing/plan.md)); this plan's settings apply to it once it exists (rule 2).
- Saving one's own defaults or sets of settings (Presets and Briareu configurations).
- Answering permission prompts in the UI (Ask in Briareu).
- Different settings for the leader and for the workers of one orchestration.

## Business rules

### Fixed rules this plan relies on

1. Fixed, whatever the settings ([Agent configuration](../agent-configuration/plan.md), rules 1 and 3):
   - every worker runs in its own git worktree, on its own branch;
   - Briareu itself writes in the user's folder only through Apply, Undo and the first commit.

   With the sandbox off, an agent can write in the user's folder like any program the user runs. Apply then treats those changes as the user's own edits: combined or reported, never overwritten (apply rules 7 to 9).

### The settings

2. Every orchestration has the protection settings of rules 3 to 11. Each has a default equal to today's behavior, the **Briareu defaults**. A new orchestration starts from them, and the user can change any of them for that orchestration. The git guard, the sandbox and the permission mode apply to every agent that can edit files or run commands: the workers, and the leader when it has editing and shell tools ([Leader with editing tools](../leader-editing/plan.md)). The leader's checks (`run_checks`) follow the git guard. The CLI's orchestration tools setting applies to every agent.
3. **Git guard**, three values. The **Let agents use git remotes** switch of apply rule 2c becomes the middle value:
   - **On** (default): git commands that reach beyond the agent's folder are refused (apply rule 2b: `push`, `pull`, `fetch`, `clone`, `remote`, `submodule update`, commands aimed at another folder or branch), in every permission mode, checks included; each refusal appears in the agent's activity.
   - **On, remotes allowed**: remote commands follow the orchestration's permissions, and each one that runs appears in Needs you (apply rule 2d); commands aimed at another folder or branch are still refused.
   - **Off**: git runs as in the user's terminal, with their remotes, credentials and SSH keys; the guard refuses nothing, Briareu's own branches included (decided 2026-11-16; rule 5 reports, rule 6 stops before losing work).
4. The `guard_bypassed` tripwire never stops a worker for something the settings allow. With the guard on, a command the guard had to check and could not see still stops the worker (fail closed, as today, with the exemption for calls the CLI blocks before running). With the guard off, no worker is ever stopped as guard bypassed.
5. The repository check after each run applies with every setting: a ref outside Briareu's branches that changed, or a moved user HEAD, is reported in Needs you, as today. It reports and never stops. Remote-tracking refs may change without a notice when remotes are allowed or the guard is off. A change to Briareu's own branches (the orchestration branch, another worker's branch) is reported too.
6. An accept or an Apply that finds the orchestration branch moved by anything other than Briareu's own accept steps stops with that reason and writes nothing, so accepted work is never lost silently (decided 2026-11-16).
7. **Briareu's sandbox**, on or off:
   - **On** (default): an agent's file tools never write outside its worktree, and an agent that runs commands without asking (permission prompts skipped, chosen here or in the user's settings) runs every command inside the OS sandbox, confined to its worktree, its temporary folder and the folders the sandbox opens for package caches. Commands granted by the allowlist run as the user granted them.
   - **Off**: an agent can write wherever the OS user can, with any tool its permissions allow.
8. With the sandbox on and permission prompts skipped, an orchestration cannot be created where the OS sandbox is unavailable (Linux without `bwrap` or `socat`), as today. The refusal names what is missing and offers turning the sandbox off, with its consequence.
9. **Permission mode**, three values:
   - **The orchestration's allowlist** (default): edits inside the worktree are accepted; commands run only when the allowlist grants them (with Mine, the user's permission rules apply too, Agent configuration rule 16).
   - **From your settings**: Briareu sets no mode; the mode and rules in the user's settings apply, as in their terminal. Offered only for a role whose source is Mine; with Isolated there are no user settings to take it from.
   - **Skip permission prompts** (bypass): every action is accepted without asking, except what the git guard, the sandbox and the remaining deny and ask rules refuse.
10. **The CLI's own orchestration tools** (Claude Code: its worktrees, background agents, scheduled runs, messaging between sessions, workflows):
    - **Off** (default) for every agent.
    - **On**: agents get them, and the form warns that what they start is not on the board, Cancel and quitting Briareu do not stop it, and its cost is not counted. Each call that starts such work is marked in the agent's events.
    - Subagents (the Agent tool) are not orchestration tools: they follow [Agent configuration](../agent-configuration/plan.md), rules 12 and 13.
    - With **On**, subagents defined with `isolation: worktree` are allowed; Agent configuration refuses them (its rule 13a). The CLI then creates their worktree and branch inside the user's main checkout (`.claude/worktrees/agent-<id>`, branch `worktree-agent-<id>`, verified with 2.1.326), and the form's warning says so.
11. **Permission prompts**: **Deny and list** is the only value in this plan. Anything that would ask is denied at once and listed, never silently approved, never a prompt that waits. Advanced shows it read-only and names **Ask in Briareu** as coming later. Skipping prompts is the permission mode's bypass value, not a value of this setting.

### With Mine

12. The refusals that Agent configuration says still win over the user's configuration (its rule 17: the guard's hook and deny rules, the write block) hold only while the setting that makes them is on. The Mine warning reflects the chosen settings: with **From your settings** the user's mode decides; with the sandbox off the user's own sandbox settings apply as in their terminal; with the guard off nothing refuses git.

### Stored, form and visibility

13. An orchestration stores its settings when it is created, with its sources; they never change afterwards. Reruns, a restarted or resumed leader and the workers of a replan use the stored settings.
14. The headless CLI takes the settings in its orchestration files and leader options. A setting left out takes its Briareu default.
15. On the New orchestration form, every protection setting sits in a collapsed **Advanced** section, each value with a one-line consequence. While collapsed, a one-line summary says "Briareu defaults" or names each difference.
16. Any setting different from the Briareu defaults is shown wherever the orchestration's permissions are shown, as the bypass notice does today: in the header, in `briareu show` and in its list row for assistive technology. The notice joins Agent configuration's source notice and names each difference ("Workers: your configuration · Sandbox off · Git guard off").

## Edge cases

| Situation | Expected behavior |
| --- | --- |
| The user's settings set no permission mode and the permission mode is **From your settings** | The CLI starts in its default mode, where anything that needs approval is denied and listed (rule 11); the form says so next to the choice. A settings mode such as plan runs as the CLI does (no edits). |
| **From your settings** and the user's settings skip prompts | The sandbox setting applies as for bypass chosen here (rule 7). |
| A role is switched from Mine to Isolated after **From your settings** was chosen | The permission mode goes back to its default, and the form says why (rule 9). |
| Sandbox on and permission prompts skipped, sandbox unavailable | Creation refused with what is missing; the way out is installing it or turning the sandbox off (rule 8). |
| Sandbox off and permission prompts skipped | Allowed; the form and the header say agents can write anywhere the OS user can, the user's folder included (rule 1). |
| The user allowlists `git *` with the guard on | Commits and local git commands run; the commands of apply rule 2b are still refused, and the refusal names the git guard setting. |
| Guard off and an agent pushes | The push runs as in the user's terminal; it appears in the agent's events like any command, and changed refs are reported by the repository check (rule 5). |
| The guard is off and a worker moves or resets the orchestration branch or another worker's branch | Nothing refuses it (rule 3); the repository check reports it in Needs you (rule 5), and the next accept or Apply stops with that reason instead of losing work (rule 6). |
| An organization's managed settings override Briareu's hooks or sandbox | Managed settings win. A protection that cannot run fails closed (the worker stops with the reason), and the user can turn that protection off for a new orchestration. |
| The CLI's orchestration tools are on and the CLI creates a worktree inside the agent's folder | That worktree is never taken as the agent's changes: it is left out of changed files and Apply, and the agent's events name it. |
| The CLI's orchestration tools are on and a scheduled run starts after the orchestration ended | Briareu does not see or stop it (rule 10); the call that scheduled it is marked in the agent's events. |
| An orchestration made before this plan | Its stored choices map to the settings: its remotes switch to the git guard, its bypass opt-in to the permission mode; everything else takes the Briareu defaults. |

## Approach

### New orchestration form, Advanced

| Setting | Values (default first) | Consequence line |
| --- | --- | --- |
| Git guard | On · On, remotes allowed · Off | What git commands agents can run, and that Off uses the user's remotes and credentials |
| Briareu's sandbox | On · Off | Off: agents can write anywhere the OS user can, the user's folder included |
| Permission mode | The orchestration's allowlist · From your settings (Mine only) · Skip permission prompts | Who decides what runs without asking |
| The CLI's orchestration tools | Off · On | On: work outside the board, not stopped by Cancel, not counted |
| Permission prompts | Deny and list (read-only) | "Ask in Briareu" comes later |

The current **Skip permission prompts** and **Let agents use git remotes** controls move into Advanced as values of permission mode and git guard. The allowlist stays where it is.

| State | Behavior |
| --- | --- |
| Loading | While the app's capabilities load (whether the OS sandbox is available), the settings show their defaults, disabled. |
| Default | Advanced collapsed, summary "Briareu defaults". |
| Changed | The summary names each difference; the header notice will name them too. |
| Mine selected for a role | **From your settings** becomes available for that role. |
| Error | Field errors from the core next to the setting (sandbox unavailable with bypass, rule 8; **From your settings** with Isolated). |
| Success | The orchestration starts with its settings stored (rule 13). |
| Permission denied, offline | Not applicable: there are no accounts, and every choice is local. |

### Orchestration view

The header notice names each difference (rule 16). Refusals, remote commands, marked orchestration-tool calls and repository notices appear as today, in the agent's activity and in Needs you.

### Headless CLI

The orchestration file and the leader options take the settings (rule 14); `show` prints the differences from the Briareu defaults.

### API (product level)

- The orchestration input carries the settings; the core refuses a combination it cannot honor with a field error.
- The summary and the detail return the stored settings and the differences from the defaults.
- The app's capabilities say whether the OS sandbox is available.

### Prototype

The Advanced section with its summary and consequence lines, the error states and the header notice with several differences are added to `docs/concepts/ui-mockups/` and approved by the user before implementation.

## Risks & mitigations

- **A protection turned off has a consequence the user did not expect.** Every value shows its consequence on the form, the summary names the differences, and the header names them for the whole run.
- **The user's folder written by an agent.** Only with the sandbox off; Briareu's own writes stay limited to Apply, Undo and the first commit (rule 1), and Apply never overwrites what it finds.
- **Accepted work lost when an agent moves Briareu's branches.** Reported by the repository check (rule 5), and accept and Apply stop before writing (rule 6).
- **Work the board cannot show, and its cost.** The CLI's orchestration tools are off by default; when on, the warning says what is not shown, stopped or counted, and each such call is marked (rule 10).

## Open questions

None open.

### Decisions

Decided by the user on 2026-11-16:

- Today's protections become settings with Briareu defaults equal to today's behavior, each overridable per orchestration (rule 2).
- The git guard replaces **Let agents use git remotes**; Off means git runs as in the user's terminal, and the tripwire never stops a worker for something the settings allow (rules 3 and 4).
- Git guard Off refuses nothing, Briareu's branches included; the repository check reports changes to them, and an accept or Apply that finds the orchestration branch moved stops with that reason (rules 3, 5 and 6). Rejected: refusing commands aimed at Briareu's branches as a third fixed rule.
- Briareu's sandbox on or off; off means a worker can write wherever the OS user can (rule 7).
- Permission mode: the orchestration's allowlist, from the user's settings, or bypass (rule 9).
- The CLI's own orchestration tools are off by default; on comes with a warning (rule 10).
- Permission prompts: deny and list is the only value until Ask in Briareu (rule 11).
- Every setting sits in a collapsed Advanced section with a summary of what differs from the defaults (rule 15), and any difference is shown like the bypass notice (rule 16).
- This plan is the second of five features (Context).

## To verify in the spec

- How the sandbox follows a bypass mode that comes from the user's settings (rule 7): known before the agent starts, or from its `init` line.
- Which Claude Code tools make up "the CLI's own orchestration tools" in the installed version (recorded today: `EnterWorktree`, `CronCreate`, `Workflow`, `SendMessage` and background agents), and what the write block removes on its own when the sandbox is on.
- How a worktree the CLI creates can be told apart from the agent's changes. Answered for subagents with `isolation: worktree` on 2026-11-16 (`agent-cli-contracts.md`, "Agent configuration: Mine", item 7): the CLI puts it inside the user's main checkout, not the agent's folder.
- That with the guard off and no guard hooks installed, the tripwire and the repository check behave as rules 4 and 5 say, on a real run.

## Addendum 2026-12-10 (after the spec's task 1)

The spec's task 1 verified the Claude Code contracts on 2026-12-10 with Claude Code 2.1.345 ([agent-cli-contracts.md](../../concepts/agent-cli-contracts.md), "Protection settings (task 1)"; [log.md](log.md), task 1 blocks and "Decisions after task 1"; [spec.md](spec.md), "Addendum 2026-12-10 (after task 1)"). Two edge cases do not happen as written, and the user decided two points on 2026-12-10. The plan stays Approved; the text above is unchanged, and where it differs from this addendum, this addendum wins.

### 1. Two edge cases that do not happen with Claude Code 2.1.345

| Edge case above | What the CLI does (2.1.345) | Expected behavior now |
| --- | --- | --- |
| The CLI's orchestration tools are on and the CLI creates a worktree inside the agent's folder | `EnterWorktree`, and a subagent with `isolation: worktree`, create the worktree in the user's main checkout (`.claude/worktrees/<name>`, on a new branch `worktree-<name>` from the agent's `HEAD`) and move the agent's session there. The agent's own worktree then shows none of that work. | The repository check reports the new `worktree-<name>` branch in Needs you, whatever the git guard (rule 5). The call is marked "in your folder" in the agent's events, saying the work is not this agent's, Apply does not bring it, and how to remove the worktree. The agent can end with fewer changes or none, which is not a failure. Apply never reads `.claude/worktrees/`: it is the user's own untracked content (rule 1). A subagent worktree the CLI removed before the run ended leaves nothing to report. |
| The CLI's orchestration tools are on and a scheduled run starts after the orchestration ended | Nothing scheduled outlives the agent's process. `CronCreate` is session-only and dies with the process. `ScheduleWakeup` keeps the worker's process alive until the wakeup, which then runs one more turn in the same process. | A worker that called `ScheduleWakeup` stays running until its scheduled turn ends: the board shows the turn (started, ended), Cancel stops it, and its cost is counted (the newest result's cumulative cost). The call is marked "scheduled", not "outside the board". The leader never has these tools (section 2). |

The original edge case still holds for what can sit inside an agent's worktree: a repository the agent made there (`git clone`, `git init`) is left out of its changes and Apply, and the agent's events name it ("Left out of the changes: `<path>` (a repository inside the worktree)").

### 2. The leader never gets the CLI's scheduling tools (amends rules 2 and 10)

Decided by the user on 2026-12-10:

- `ScheduleWakeup`, `CronCreate`, `CronDelete` and `CronList` are never offered to the leader, with the orchestration tools setting on or off. A scheduled turn in the leader would be a turn nobody asked for, which breaks how the leader takes the user's messages.
- With the setting **On**, the leader gets the other orchestration tools; workers get all of them, `ScheduleWakeup` and the Cron tools included.
- A read-only leader cannot write files or run commands through these tools (verified), so the setting covers the leader as rule 2 says.
- The form's note under the setting, for the leader, names the tools it does not get.

### 3. Remote git commands and Briareu's sandbox (amends rules 3 and 7)

Decided by the user on 2026-12-10. When the git guard is not **On** and the agent's commands run inside Briareu's sandbox (**Skip permission prompts**, or **From your settings** with the sandbox on):

1. Only `git push` and `git ls-remote` leave the sandbox. `git fetch`, `git pull`, `git clone` and `git submodule` stay inside it: over SSH they fail, and the user's branches, tags and `HEAD` stay read-only to them. A fetch that brings new tags fails unless the agent passes `--no-tags`, and the agent's brief says so.
2. The forms of those two commands that would escape the sandbox are refused by a narrow check that belongs to the sandbox setting: a program option (`--receive-pack`, `--exec`, `--upload-pack`), a local path or `file://` URL as the repository (the user's own repository included), and an environment variable or `-c` setting that makes git run another program. The refusal names the sandbox ("would run outside Briareu's sandbox, so it is refused while the sandbox is on"). It checks nothing else and records nothing.
3. This check also applies with the git guard **Off**. Rule 3's "Off: the guard refuses nothing" still holds, since the refusal comes from the sandbox setting, as rule 7 promises. There is no tripwire: rule 4 holds, and a worker with the guard off is never stopped as guard bypassed. If a policy blocks the check, the repository check reports what changed (rule 5).
4. With the sandbox off, or when commands do not run in the sandbox (the orchestration's allowlist), nothing changes: the git guard is the only barrier.

**On, remotes allowed** (rule 3) now also reads the operands of remote commands, sandboxed or not, so "commands aimed at another folder or branch are still refused" holds for them too. Refused, naming the git guard: a fetch or pull refspec into a branch other than a remote-tracking one or the agent's own; `fetch --tags` or a refspec into tags; a local path or `file://` URL as the repository; a `clone` into a folder outside the worktree; a program option; the environment variables and `-c` settings above. Configured remote names stay allowed, local bare remotes included. A plain fetch that follows new tags is not refused; outside the sandbox the repository check reports the new tags.

| Git guard | Commands in the sandbox | What reaches the remotes | What is refused |
| --- | --- | --- | --- |
| On (default) | either | nothing | every remote and out-of-folder command, by the guard (unchanged) |
| On, remotes allowed | no | every remote command | out-of-folder and out-of-branch forms, by the guard |
| On, remotes allowed | yes | `git push`, `git ls-remote`; fetch, pull and clone over SSH fail | as above, by the guard |
| Off | no | everything, as in the user's terminal | nothing (unchanged) |
| Off | yes | `git push`, `git ls-remote`; fetch, pull and clone over SSH fail | only the escaping forms of push and ls-remote, by the sandbox |

**Behavior change for today's opt-in.** With **Skip permission prompts** and remotes allowed, `fetch`, `pull`, `clone` and `submodule update` over SSH run today and now fail inside the sandbox. The default orchestration is not affected (success criterion 1 holds). Under Git guard, the form shows, in warning tone, when the guard is not On and commands run in Briareu's sandbox: "Inside Briareu's sandbox only git push and git ls-remote reach your remotes; fetch, pull and clone over SSH fail." The Off consequence adds "except commands that would leave Briareu's sandbox".

**Pre-existing hole.** Today, with **Let agents use git remotes** on, the guard does not read these commands' operands, and with prompts skipped the sandbox lets fetch, pull, clone and submodule run outside it, so a fetch can move a user branch or write tags. This is [2026-12-10 git remotes allowed: guard and sandbox reach the user's repository](../../backlog/bugs/2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo.md); the points above fix it, and the spec plans the fix.

### 4. Rule 10's consequence and the marks in the events

The **On** consequence of the CLI's orchestration tools now names each kind of work:

- agents can open worktrees in the user's folder (`.claude/worktrees/`, on `worktree-*` branches): their work then lands in the user's checkout instead of their copy, and Apply does not bring it;
- a worker can schedule a later turn of itself (`ScheduleWakeup`) and stays running until then;
- `SendMessage` reaches other Claude Code sessions on the user's machine, and `RemoteTrigger` the account's remote triggers: what they start is not on the board, not stopped by Cancel and not counted.

The Mine warning and the header consequence name the worktrees in the user's folder, the other Claude Code sessions and the account's remote triggers. Each marked call in the agent's events (rule 10) carries its kind: "in your folder" (worktrees), "scheduled" (`ScheduleWakeup`, `CronCreate`), "outside the board" (`SendMessage`, `RemoteTrigger`, workflows) and "background" (a background subagent, which can add a turn after the agent's answer).

### 5. Edge cases added

| Situation | Expected behavior |
| --- | --- |
| Empty files the sandbox leaves at the worktree's root (`.bashrc`, `.gitconfig`, `.gitmodules`, `.mcp.json` ...) after a cancel or a crash | Left out of the agent's changes, its commits and Apply, and named in its events ("Left out of the changes: `<path>` (an empty file the sandbox left)"). A tracked file, a file with content or the same name in a subfolder stays a change. |
| A launch asks for Briareu's sandbox and the CLI reports it started without one | The agent stops before running anything, as sandbox unavailable (fail closed, rule 8). |
| An agent with the tools on calls `EnterWorktree` while the sandbox is on | Where its writes land, or how they fail, is not verified yet (the spec's task 13 records it); the repository check reports the new branch either way. |

### 6. To verify in the spec: answers

- The sandbox follows a bypass mode from the user's settings: the mode is known from the user's file before the agent starts, and `init` reports it.
- The orchestration tools in 2.1.345 are `EnterWorktree`, `ExitWorktree`, `CronCreate`, `CronDelete`, `CronList`, `ScheduleWakeup`, `RemoteTrigger`, `SendMessage`, `ListAgents`, `TaskStop` and `Workflow` (`Workflow` is not offered in headless runs).
- A worktree the CLI creates is never inside the agent's folder (section 1).
- The guard off with no hooks: verified on a real run in task 1 (push, branch, tag and ref changes run, nothing in the stream); the spec's task 13 checks the tripwire and the repository check end to end.

No open questions from this addendum.
