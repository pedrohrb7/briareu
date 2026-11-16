# Leader with editing tools

- **Date:** 2026-11-16
- **Status:** Approved (by the user, 2026-11-16)
- **Spec:** not written yet (`spec.md` in this folder), after this plan is approved and `CONSTRAINTS.md` is brought up to date (see [Precondition](#precondition-before-the-spec))
- **Shares with:** [Protection settings](../protection-settings/plan.md) (the git guard, sandbox and permission mode apply to the leader as to workers) and [Agent configuration](../agent-configuration/plan.md) (the leader's source and subagents)

## Goal

The user can let the leader edit files and run commands itself, for work too small to delegate or for fixing results, without the leader ever touching the user's folder: its work is visible on the board like a worker's and reaches the folder only through Apply.

Success criteria:

- An orchestration created with no change behaves exactly as today (read-only leader).
- With the setting on, every change the leader makes is on its own card, goes through the same accept step as a worker's result, and reaches the user's folder only through Apply.
- The leader's commands are refused, allowed and shown under the same protections as the workers'.

## Context

Split on 2026-11-16 from the agent configuration plan, as the last of five features delivered in this order: [Agent configuration](../agent-configuration/plan.md), [Protection settings](../protection-settings/plan.md), Presets and Briareu configurations, Ask in Briareu, this plan (`TASKS.md`).

**Premise (from the user, 2026-11-16).** Briareu shows choices and their consequences and lets the user configure as they see fit; fixed rules exist only where the orchestration stops working. A read-only leader was a fixed rule (`CONSTRAINTS.md`: "The leader agent acts only through Briareu's MCP tools. It never launches processes itself."). On 2026-11-16 it became a default.

**What exists today** (phase 2a, `docs/features/phase-2a-leader/plan.md`; `docs/concepts/architecture.md`, "Leader"): the leader is one long Claude Code session with only Read, Glob and Grep plus Briareu's tools. It plans, accepts workers' results into the orchestration branch (`briareu/<goal slug>-<short id>`, checked out in `_orchestration`) and asks Briareu to run allowlisted checks there. Apply brings accepted work to the user's folder (`docs/features/apply-to-my-folder/plan.md`).

**Dependencies.**

- [Agent configuration](../agent-configuration/plan.md): nothing essential. With Mine, the leader's subagents get the leader's tools (rule 7).
- [Protection settings](../protection-settings/plan.md): its git guard, sandbox and permission mode apply to the leader as to workers (its rule 2). That plan ships first in the delivery order. If this plan were built without it, the leader would get the Briareu defaults (rule 6).

### Precondition before the spec

`docs-writer` updates `CONSTRAINTS.md` before this plan's spec:

| Line today | After this plan |
| --- | --- |
| The leader agent acts only through Briareu's MCP tools. It never launches processes itself. | The default. With **Leader with editing and shell tools** on, the leader edits and runs commands in its own worktree, under the orchestration's protections, and its changes reach the orchestration branch only through its own accept step (rules 1 to 6) |

## Scope

**In scope:**

- The setting **Leader with editing and shell tools**, off by default, per orchestration, leader orchestrations only.
- The leader's own worktree and branch, its card and panel on the board, accepting its own result, and its place in the final review and Apply.
- The protections that apply to it, and its subagents' tools.
- The headless CLI: the setting in its orchestration files and leader options, and `show` printing it.

**Out of scope:**

- The leader editing the user's folder or the orchestration worktree directly.
- Different protection settings for the leader and the workers.
- Accepting the leader's changes automatically at the end of a turn or only with the final summary (rejected on 2026-11-16, Decisions).

## Business rules

### Fixed rules this plan relies on

1. Fixed, whatever the settings ([Agent configuration](../agent-configuration/plan.md), rules 1 to 3):
   - every agent that edits runs in its own git worktree, on its own branch, in the app's data folder; with this setting on, that includes the leader;
   - Briareu's MCP server is connected to the leader;
   - Briareu itself writes in the user's folder only through Apply, Undo and the first commit.

### The setting

2. **Leader with editing and shell tools**, leader orchestrations only, chosen per orchestration and stored with it like every other choice: reruns, a restarted or resumed leader and a replan keep it. The headless CLI takes it in its orchestration files and leader options; left out, it is off.
   - **Off** (default): the leader keeps Read, Glob and Grep and acts on the repository only through Briareu's tools, as today ([Agent configuration](../agent-configuration/plan.md), rule 11).
   - **On**: the leader also gets editing and shell tools. With Mine, it gets the built-in tools a worker with Mine gets.

### Where the leader works

3. With the setting on, the leader gets its own worktree, on its own branch taken from the orchestration branch. It never edits the user's folder or the orchestration worktree directly.
4. The leader appears on the board like a worker, marked as the leader: a card with its state, cost and last step, and a panel with its events, raw output, changed files and their diffs.
5. The leader's changes reach the orchestration branch only when the leader accepts its own result, with the same accept step, record and conflict handling as a worker's result (decided 2026-11-16). From there, Apply covers them and the count of accepted work not yet applied includes them. The final review lists the leader's accepted changes as their own entry, next to the subtasks.

### Protections

6. The git guard, the sandbox and the permission mode apply to the leader's edits and commands as to a worker's, with the orchestration's values ([Protection settings](../protection-settings/plan.md), rule 2), the tripwire and the repository check included. Without that plan, the leader gets the Briareu defaults: git commands beyond its folder refused unless remotes are allowed, file tools kept in its worktree, commands only from the orchestration's allowlist, or the OS sandbox when the orchestration skips permission prompts.
7. The leader's subagents get at most the leader's tools (decided 2026-11-10). With this setting on, they can edit and run commands too, only in the leader's worktree.

### Visibility

8. With the setting on, the orchestration says so wherever its permissions are shown: in the header notice, in `briareu show` and in its list row for assistive technology ("Leader edits").
9. On the New orchestration form, the setting sits in the Advanced section of [Protection settings](../protection-settings/plan.md), with its consequence: the leader works in its own copy like a worker, and its changes need its own accept before Apply.

## Edge cases

| Situation | Expected behavior |
| --- | --- |
| A worker's result is accepted while the leader edits | The leader's later accept of its own result merges into the moved orchestration branch like any worker's; a conflict goes back to the leader, as between two workers (rule 5). |
| The leader and a worker change the same lines | Whichever is accepted second conflicts, and the leader resolves it as it does between workers (a rerun, a replan, or its own edit). |
| The leader submits its summary with changes it never accepted | They stay on the leader's branch and are not in Apply; the review lists them as not accepted, as for a worker's result that was not accepted. |
| The leader is restarted or resumed | It keeps its worktree, branch and unaccepted changes. |
| The orchestration ends | The leader's worktree is removed with the workers' worktrees; its accepted changes are on the orchestration branch. |
| A command the leader runs is not on the allowlist | Denied and listed, like a worker's (rule 6). |
| The setting in a manual orchestration | Not offered: there is no leader. |

## Approach

- **New orchestration form:** a switch in Advanced (rule 9), shown only in leader mode.
- **Board:** the leader's card, marked as the leader, in the same columns as the workers; its panel like a worker's.
- **Activity and final review:** the leader's accept is recorded like a worker's; the review's list of changes has a "Leader" entry.
- **Header:** "Leader edits" in the notice (rule 8).
- **Headless CLI:** the setting in the orchestration file and the leader options; `show` prints it and the leader's changes like a worker's.
- **API (product level):** the orchestration input carries the setting; the summary and the detail return it; the leader's worker view carries its worktree, changed files and accept state like a worker's.
- **Prototype:** the switch, the leader's card and panel and the review entry are added to `docs/concepts/ui-mockups/` and approved by the user before implementation.

## Risks & mitigations

- **The leader does the work itself instead of delegating.** It is the user's choice, off by default; the leader's cost and changes are on its own card.
- **The leader's edits bypass review.** Its changes need its own accept (rule 5), are recorded, and reach the user's folder only through Apply.
- **More conflicts in the orchestration branch.** Resolved there, as between workers, before anything reaches the user's folder.

## Open questions

None open.

### Decisions

- Decided by the user on 2026-11-10: the leader's subagents are limited to the leader's tools (rule 7).
- Decided by the user on 2026-11-16: a leader with editing and shell tools is a setting, off by default. On means its own worktree, a place on the board like a worker, and Apply covering its changes; it never edits the user's folder directly (rules 2 to 5).
- Decided by the user on 2026-11-16: the leader accepts its own result with the same accept step as a worker's (rule 5). Rejected: automatic acceptance at the end of each turn; acceptance only with the final summary.
- Decided by the user on 2026-11-16: this plan is the last of five features (Context).

## To verify in the spec

- Whether subagents stay within the leader's tools and its working folder (rule 7); shared with [Agent configuration](../agent-configuration/plan.md).
- That a resumed leader session (`--resume`) can move to the leader's worktree as its working folder (`agent-cli-contracts.md` notes a different working directory worked in 2.1.319).
