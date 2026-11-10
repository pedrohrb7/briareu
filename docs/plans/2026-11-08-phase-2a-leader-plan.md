# Phase 2a - Leader with Claude Code

- **Date:** 2026-11-08
- **Status:** Implemented (2026-11-10)
- **Related spec:** [`docs/specs/2026-11-08-phase-2a-leader-design.md`](../specs/2026-11-08-phase-2a-leader-design.md) (approved 2026-11-08)

## Goal

The user gives a goal and a leader agent does the rest of the planning and coordination. It reads the repository, proposes a plan of subtasks for the user to approve, runs them through workers on one orchestration branch, answers the workers' questions (passing on to the user what it cannot answer), reviews the result and reports back with a final summary. The user approves the plan, every replan and the final result. A live graph shows the leader, the subtasks and their dependencies.

## Context

Phase 2 of `PRD.md` was split on 2026-11-08 into **2a** (this plan: the whole leader experience, with Claude Code as the only agent) and **2b** (the Codex adapter, agents on local models for offline use, other CLIs as leader). The product decisions below were made with the user on 2026-11-08 after phase 1 was validated in the desktop app (`OPEN_QUESTIONS.md`, Resolved, "Phase 2a product decisions"):

1. The leader plans, the user approves the plan, and the leader then coordinates the run and handles questions.
2. The user approves the plan and every replan; nothing else needs approval.
3. Subtasks of the same feature build on one branch, so later subtasks start from the earlier ones' code and conflicts surface early.
4. Any agent CLI with an adapter can lead, chosen per orchestration (2a ships the choice with Claude Code only).
5. The leader reviews the result and returns a final summary; the user approves it or asks for changes.
6. The user can send the leader a message at any time, for information they forgot to give (decided at approval).

It builds on phase 1 (`docs/plans/2026-11-07-phase-1-workers-plan.md`): workers, worktrees, the event log, the board and the worker panel stay as they are. The leader is a client of the orchestrator like the UI (`PRD.md`, Positioning): it acts only through Briareu's tools, so every decision is recorded and visible.

**Addendum 2026-11-08 (spec approval):** decisions that refine the rules below, from the spec's open questions, accepted by the user:

- Rule 25: a replan that changes a running subtask cancels its worker on approval and runs the subtask again with the new definition.
- Rule 28a: a message reaches the leader at once, even in the middle of a turn (after its current step), not only after the turn.
- Rule 38: when the app closes while the leader is idle and nothing else runs (for example a plan waits for approval), the leader is `dormant`, not `interrupted`: no Resume is shown, and it starts again by itself when the user's next decision has to reach it.
- Rule 17 and acceptances: Briareu's own commits skip the repository's hooks; the merge into the user's branch (rule 39) runs them. Briareu's commits use the repository's configured identity, or `Briareu <briareu@localhost>` when none is set.
- Rule 31: each check command has a 30 minute limit, and results cannot be accepted while a check runs.
- The user keeps the phase 1 Cancel on workers in leader mode; the leader is told.

**Addendum 2026-11-08 (design review of the phase 2a mockups):** two additions accepted by the user:

- **Suggested answers (rules 27 and 28):** when the leader passes a question on to the user, or asks one, it may attach a suggested answer. The question card offers "Use the leader's suggestion", which fills the answer box; the user still sends it.
- **Notifications (moved into scope):** when something new needs the user (a plan or replan to review, a question, the final summary, the leader stopped, an interrupted orchestration) and the app window is not focused, the app shows a system notification and asks for the window's attention (taskbar highlight). Clicking the notification opens the orchestration. Notifications never steal focus. Over SSH with X11 forwarding only the attention request reaches the user's screen, since system notifications go to the remote machine's session.

**Addendum 2026-11-10 (step 20, final summary as the prototype draws it):** two refinements of rule 32 decided by the user:

- **Verdict:** the leader's summary carries a verdict, one of ready, ready with known issues, or not ready, shown as the title of its recommendation ("Ready to merge"). It is required when the leader submits the summary.
- **Line counts:** each file changed on the orchestration branch is shown with the lines added and removed.

## Scope

**In scope:**

- A second way to create an orchestration, **with a leader**, next to the phase 1 **manual** mode, which stays unchanged.
- Choosing the leader's CLI and model per orchestration.
- Clarifying questions from the leader before it plans.
- Plan proposal, plan editor and approval; replans with approval.
- An orchestration branch: workers start from it, accepted results are merged into it, dependent subtasks start after their dependencies are in it.
- Questions from workers to the leader, and from the leader to the user; free messages from the user to the leader.
- Checks (allowlisted commands) run by Briareu on the orchestration branch at the leader's request.
- The final summary, approval with cleanup, requests for changes, and an optional merge into the user's branch.
- Restarting a leader that stopped, and resuming an orchestration after the app closed.
- The live graph (PRD O7) next to the board.
- An example task for this pattern in `examples/`.

**Out of scope:** Codex, local-model agents and other CLIs as leader or worker (phase 2b); a side-by-side diff viewer, pause, reassign and rerun controls for the user (phase 3, O8 and O9); budgets with automatic stop (phase 3, O10); timeline and replay (phase 3, O11 and O14); playbooks (phase 3, O12); the orchestration branch in manual mode. (Desktop notifications were moved into scope on 2026-11-08, see the design review addendum.)

## Business rules

### Creating an orchestration

1. A new orchestration is created **with a leader** or **manual**. Manual mode is phase 1 exactly: hand-written subtasks, every worktree from the base commit, no orchestration branch, no leader.
2. An orchestration with a leader needs a goal, a repository, a leader (CLI and model), a concurrency limit, a command allowlist and the permission choice, all with the phase 1 rules (repository checks, base commit, dirty-tree warning, allowlist, `bypassPermissions` opt-in). It has no subtasks at creation.
3. The leader list offers only CLIs that have an adapter, are installed and can use Briareu's tools (MCP). In 2a that is Claude Code. The form starts with the leader CLI and model of the previous orchestration with a leader; an empty model means the CLI's default model.

### The leader

4. Each orchestration with a leader has one leader session. It runs through the same adapter layer and isolation flags as workers (`CONSTRAINTS.md`). It can read the repository but cannot edit files or run commands: its only actions are Briareu's leader tools.
5. The leader's activity is recorded in the event log like a worker's (messages, tool calls, tokens, cost) and shown in a leader panel. Its tokens and cost are part of the orchestration total and also shown on their own.
6. The concurrency limit applies to workers only; the leader does not count against it.
7. `bypassPermissions`, when opted in, applies to workers only, never to the leader.

### Planning

8. Before proposing a plan, the leader may ask the user clarifying questions (rules 26 to 28).
9. A plan is a list of subtasks, each with a title, a brief, a provider and model, and its dependencies (other subtasks of the same plan), plus the leader's short rationale. Titles follow the phase 1 rules (non-empty, unique). Dependencies must not form a cycle. In 2a the only provider is Claude Code; the model is free text.
10. Briareu refuses an invalid plan from the leader (duplicate or empty titles, empty briefs, cycles, unknown dependencies, unavailable provider) and tells the leader why; the user never sees an invalid plan.
11. Before approving, the user can edit anything in the plan: add, remove, edit and reorder subtasks, and change briefs, models and dependencies. The same validation applies to the user's edits; approval is disabled while the plan is invalid.
12. The user then approves the plan, rejects it with feedback (the leader proposes a new one), or cancels the orchestration.
13. Nothing runs before a plan is approved. Plans are versioned: every proposal, edit, approval and rejection is recorded, with who made it (leader or user).

### Orchestration branch

14. When an orchestration with a leader starts, Briareu records the base commit (phase 1 rules) and creates an orchestration branch from it, with its own worktree in the data directory. Its name contains the goal's slug and the orchestration's short id.
15. Only Briareu writes to the orchestration branch, by merging accepted results. The leader and the workers never write to it, and Briareu never touches the user's branch or working tree except through the explicit merge of rule 39.
16. Each worker runs on its own branch, created from the orchestration branch's latest commit when the worker starts.
17. When a worker succeeds, Briareu commits whatever it left uncommitted in its worktree, so its branch holds all of its work.

### Running the plan

18. An approved subtask starts automatically when all of its dependencies have been accepted into the orchestration branch and a concurrency slot is free. Among ready subtasks, the plan's order decides.
19. When a worker succeeds, the leader reads its result (final message, changed files and a summary of the diff) and either accepts it or proposes a replan. Accepting merges the worker's branch into the orchestration branch and needs no user approval.
20. If merging an accepted result would conflict, nothing is merged and the orchestration branch stays as it was. The leader is told which files conflict and proposes a resolution as a replan.
21. When a worker fails, its dependents stay blocked and the leader is told; it explains the failure and proposes a replan. The rest of the plan keeps running.
22. The leader may cancel a worker it judges stuck or looping, with a reason shown on the card and in the log. The cancelled subtask's dependents stay blocked until a replan resolves them.

### Replanning

23. Without the user's approval, the leader may only: accept results, answer workers' questions, ask the user questions, cancel workers (rule 22) and request checks (rule 31). Anything that changes the approved plan or creates work outside it is a replan: adding, removing or changing subtasks, changing a brief, provider, model or dependency, running a failed or cancelled subtask again, resolving a conflict.
24. A replan is shown as the changes against the current plan version (added, removed and changed subtasks) with the leader's reason. The user approves it (after editing, if they like), or rejects it with feedback.
25. While a replan waits for the user, subtasks it does not touch keep running and starting. Subtasks it changes or removes do not start. A running worker of a subtask the replan removes keeps running until the replan is approved, and is then cancelled.

### Questions

26. A worker can ask the leader a question. The worker waits, in a new state `waiting`, and keeps its concurrency slot; its card shows the question. Other workers continue.
27. The leader answers the worker, or passes the question on to the user. The user's answer goes back to the leader, which answers the worker.
28. Questions for the user (the leader's own or passed on from a worker) appear in the orchestration view with who asked and why, and the orchestration is marked as needing the user in the sidebar. They wait for a free-text answer with no time limit; everything else continues meanwhile.
28a. The user can send the leader a free-text message at any time from the start of the orchestration until it is completed or cancelled (for example information they forgot to give, or "do not touch the database layer"). The leader receives it at once if it is idle, or right after its current turn. It acts on it within its autonomy (rule 23): anything that changes the plan becomes a replan for approval. If the leader is stopped or interrupted, the message waits and is delivered when it restarts.

### Review and approval

29. Each worker card shows, besides its phase 1 fields, whether its result was accepted into the orchestration branch.
30. When every subtask of the current plan has been accepted, the leader reviews the orchestration branch against the base commit.
31. At any point the leader may ask Briareu to run allowlisted commands (tests, builds) in the orchestration branch's worktree. Briareu runs them and records their output in the log; commands outside the allowlist are refused.
32. The leader then delivers a final summary: what each subtask did, the checks that ran and their results, known issues and its recommendation. The orchestration view shows it with the files changed on the orchestration branch.
33. The user approves the result or requests changes with free text.
34. Requesting changes makes the leader propose a replan on top of the orchestration branch. Once approved, it runs and ends with a new summary. There is no limit on the number of rounds.
35. Approving ends the orchestration as `completed` and ends the leader session. Briareu removes every worker worktree and worker branch (accepted work is already in the orchestration branch; the transcripts stay in the log) and the orchestration branch's worktree. The orchestration branch is kept.
36. The user can cancel an orchestration at any time. The leader and every worker stop, workers become `cancelled`, and branches and worktrees are kept, as in phase 1.

### Stops and restarts

37. If the leader stops unexpectedly (crash, error, not logged in), running workers continue, but no subtask starts and no result is accepted. The orchestration shows the leader's error and a **Restart leader** action, which resumes the same leader session and tells it what happened while it was stopped.
38. If the app closes or crashes, the leader and the workers become `interrupted` as in phase 1. The orchestration shows a **Resume** action, which restarts the leader; the leader then proposes a replan for the interrupted subtasks. Nothing starts on its own.

### Merging into the user's branch

39. After approval, **Merge into `<branch>`** merges the orchestration branch into the branch that was checked out when the orchestration was created. It is available only when that branch is checked out now and the working tree is clean, and it only completes when the merge has no conflicts. Otherwise Briareu explains why and changes nothing; the orchestration branch stays for the user to merge by hand. When the orchestration started from a detached `HEAD`, there is no merge action.

### Record

40. Every plan version, approval, rejection, edit, question, answer, message to the leader, acceptance, check, summary and review decision is recorded in the event log and visible in the orchestration.

## Edge cases

- **The leader proposes an empty plan** (the goal is already done, or it cannot be done): shown like any plan, with the leader's rationale; the user rejects it with feedback or cancels.
- **The leader keeps sending invalid plans:** each refusal is visible in the leader panel; the user can cancel at any time.
- **A worker succeeds without changing anything:** the leader may accept it (nothing is merged) or propose a replan.
- **Two parallel workers change the same lines:** the second acceptance conflicts (rule 20).
- **The user does not answer for hours:** the questions and the waiting workers wait; there is no timeout.
- **Several questions at once:** each is answered on its own, in any order.
- **The user's branch moved since the orchestration started:** the merge still works when it has no conflicts (rule 39).
- **The orchestration branch was deleted or changed by hand:** accepting results, resuming and merging fail with a message naming the branch; nothing is recreated silently.
- **The repository is deleted or moved:** as in phase 1; the leader is stopped too.
- **`claude` missing or not logged in for the leader:** the orchestration fails to plan, with the same error and hint as for workers.
- **A replan removes a subtask whose worker is waiting for an answer:** approving the replan cancels it; the question is closed as unanswered.
- **A message to the leader contradicts the approved plan** (for example "do not use library X" while a worker uses it): the leader proposes a replan; running workers continue until it is approved.
- **The app closes while a plan or a replan waits for approval:** after a restart it still waits; nothing was running, so nothing becomes `interrupted` except a leader turn in progress.

## Approach

Screens:

- **New orchestration:** a choice between **With leader** and **Manual** at the top. With leader: goal, repository, leader (CLI and model), concurrency, allowlist, permissions, Start. Manual: the phase 1 form.
- **Orchestration view (with leader):** the header from phase 1 plus the orchestration branch, the state and the leader's share of the cost. Above the content, a **Needs you** area whenever something waits for the user: a plan or replan to review, questions to answer, a final summary to review. Below it, a **Graph** and **Board** toggle (Graph by default) and the leader and worker panels.
- **Plan review:** the phase 1 subtask editor extended with model and dependencies, the leader's rationale, and for a replan the changes highlighted against the current version. Actions: Approve, Send feedback, Cancel orchestration.
- **Question:** who asked (the leader, or a worker through the leader), the question and its context, and an answer box.
- **Final summary:** the leader's summary, the checks and their results, the files changed on the orchestration branch. Actions: Approve, Request changes. After approval: the cleanup result and **Merge into `<branch>`**.
- **Graph:** a leader node, one node per subtask of the current plan, edges for dependencies, glyph and color by state (including `waiting`, blocked and accepted), updated live. Selecting a node opens its panel.
- **Leader panel:** the worker panel's Events and Raw tabs for the leader session.
- **Message to the leader:** a text box in the orchestration view, always available until the orchestration is completed or cancelled; sent messages appear in the leader's events.
- **Sidebar:** a "needs you" marker on orchestrations waiting for the user.

States of an orchestration with a leader: **planning** (the leader reads, asks or proposes), **awaiting approval** (a plan or a replan), **running**, **reviewing** (the leader checks and writes the summary), **awaiting your review** (the final summary), **completed**, **cancelled**, **leader stopped** (rule 37) and **interrupted** (rule 38). Questions waiting for the user are a marker, not a state.

What the core API is expected to add: creating an orchestration with a leader; reading, editing, approving and rejecting plan versions; answering questions; sending the leader a message; approving the result or requesting changes; merging; restarting the leader and resuming. The leader's and the workers' tools (MCP) reach the same orchestrator, so the UI, the CLI and later the TUI see every action live.

## Risks & mitigations

- **Bad plans:** nothing runs before the user approves, and the user can edit any part of a plan.
- **The leader's cost grows over a long run:** the leader works from results and diff summaries, never full transcripts; its cost is live and separate in the header; the user can cancel at any time. Budgets come in phase 3.
- **Waiting for answers inside a non-interactive CLI:** how a worker asks and waits (a tool call that blocks, or ending its turn and being resumed with the answer) depends on Claude Code's behavior with long tool calls and session resume. Verify both against the real CLI before the spec, as phase 1 did for its contracts.
- **Conflicts between parallel workers:** surfaced at acceptance, never merged silently, resolved through an approved replan.
- **`--bare` becoming the default for `claude -p`:** affects the leader as much as the workers (`OPEN_QUESTIONS.md`).

## Open questions

Not blocking the spec; each has a recommendation in the rules above or can wait:

- Should a worker waiting for an answer keep its concurrency slot (rule 26)? Decided yes for predictability; the spec may revisit it if waiting turns out to end the worker's process.
- How the leader's MCP server reaches the app (`OPEN_QUESTIONS.md`): a technical decision for the spec.
