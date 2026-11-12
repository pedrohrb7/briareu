# Apply the work to my folder

- **Date:** 2026-11-09
- **Status:** Approved (2026-11-12)
- **Related spec:** not written yet (`docs/specs/`), after this plan is approved

## Goal

The user sees and runs the agents' accepted work in their own project folder, where their local dev server and tests already run, without Briareu ever committing or pushing for them. They always know where the work is happening and what has reached their folder, and they can always go back.

## Context

Found by Pedro on 2026-11-09 while testing the app with a React to-do CRUD in `/mnt/data/workspaces/project-poc`: the orchestration was pointed at that repository, but the code and the leader's working folder appeared under `~/.local/share/dev.briareu.desktop/worktrees/<id>/`. Nothing on screen said so until a worker's panel was opened, and the work reaches the user's folder only through the final merge, which commits on their branch.

How it works today (phases 1 and 2a): each worker and the leader get a git worktree of the user's repository, on `briareu/*` branches, in the app's data folder (`<data dir>/worktrees/<short id>/<subtask slug>`, and `_orchestration` for the orchestration branch). The leader accepts results one at a time, merging each worker branch into the orchestration branch; a conflict there goes back to the leader. After the user approves the final result, worker worktrees and branches are removed and the user can merge the orchestration branch into their branch (a merge commit).

How Pedro works: he runs the project locally (dev server, tests) while agents work, and wants their finished work to show up in that running project, as uncommitted changes he reviews, tests and commits himself.

The first draft of this plan (same day) moved the worktrees inside the repository (`<repo>/.briareu/`) so the code would be "in the chosen path". It was dropped in the same conversation: a folder inside the repository cannot be kept out of every tool (ESLint's flat config ignores `.gitignore`, Jest, Vite and `tsc` have their own rules) without editing the project's configuration, and applying the work to the folder answers the real need better.

Decisions taken on 2026-11-09, in conversation with Pedro:

1. Workers keep their isolated worktrees outside the repository, in the app's data folder, so no project tool ever sees them. `CONSTRAINTS.md` keeps its isolation rule.
2. The leader keeps merging accepted results one at a time into the orchestration branch, so conflicts between agents are resolved there, before anything reaches the user's folder.
3. A button applies the accepted work to the user's folder as uncommitted changes. It is never automatic.
4. Briareu itself never commits on the user's branch and never pushes. The user's folder stays on whatever branch it is on. Agents are different: they can run whatever commands the user allows them (the allowlist, or skipping permission prompts), git included; see "What agents can do".
5. Briareu never takes back applied changes on its own: if the user requests changes or cancels afterwards, what was applied stays for the user to handle.
6. Manual orchestrations (subtasks written by hand, no leader) get Apply too, per worker result.
7. Where the applied work and the user's own uncommitted edits change the same file in different places, they are combined automatically.
8. An apply is all or nothing: when any file has a real conflict, nothing is written until the user chooses to apply with conflict markers or to cancel. Asking the leader to adapt its change to the user's edits comes later.
9. The user can undo the last apply: the folder goes back to exactly how it was before it.
10. Git commands that reach beyond the worker's isolated folder (push, pull, fetch, remote changes, working on other branches or other folders) are blocked for agents by default, even when they skip permission prompts. The user can allow them per orchestration with an explicit choice; whatever such command runs is shown to the user.

## Scope

**In scope:**

- **Apply to my folder:** applying the accepted work not yet applied to the user's working tree, as uncommitted changes, at any point of a leader orchestration that has accepted work.
- **Apply this result** for each succeeded worker of a manual orchestration.
- Combining the applied work with the user's own uncommitted edits, and the conflict dialog when they cannot be combined.
- **Undo last apply.**
- Keeping track of what was applied, per orchestration, so the next apply brings only what was accepted since.
- Showing where the work happens and what has reached the folder: the New orchestration form, the orchestration header, the worker panel, the final review, the CLI.
- Opening a worktree folder from the app and copying its path.
- Blocking agents' git commands that reach beyond their folder by default, the opt-in **Let agents use git remotes**, and showing those commands when they run.
- Replacing the final "Merge into `<branch>`" step, which commits, with Apply.

**Out of scope:**

- Workers or the leader writing in the user's working tree or branch.
- Automatic apply when a result is accepted.
- Briareu reverting applied changes on its own (decision 5); only the user's Undo does.
- Asking the leader to adapt its change to the user's edits (a follow-up, decision 8).
- Writing the agent's version of a conflicting file next to the user's (for example `file.briareu`).
- Moving worktrees into the repository or letting the user choose their location.
- Briareu committing, pushing or opening pull requests itself.
- An operating-system sandbox that confines every command an agent runs to its folder (blocking here works on commands, see rule 2d).
- Remote hosts (phase 2.5): the same rules apply on the host that owns the repository.

## Business rules

### Isolation and where the work lives

1. Workers and the leader keep their own worktrees and branches in the app's data folder, outside the user's repository. Nothing Briareu creates appears inside the user's folder except the changes the user applies.
2. The leader merges accepted results into the orchestration branch one at a time, as today. A conflict between two results is resolved there (the leader asks for a rerun or a replan), never in the user's folder.

### What agents can do

2a. The leader has no shell. Workers run only the commands the user allows (the orchestration's allowlist), or any command when the user lets them skip permission prompts; the leader can ask Briareu to run allowlisted commands as checks. A worker committing on its own branch, inside its own folder, is expected and always allowed.
2b. By default, agents cannot run git commands that reach beyond their own folder: `push`, `pull`, `fetch`, `clone`, `remote`, `submodule update`, and git commands aimed at another folder or branch (for example `git -C <path>`, `checkout` or `switch` of another branch, `branch -f`, `update-ref`). This holds even when the user lets workers skip permission prompts, and also for checks: Briareu refuses to run such a command as a check.
2c. The New orchestration form offers **Let agents use git remotes**, off by default, next to the permission settings. When the user turns it on, those commands follow the orchestration's normal permissions; the orchestration header shows that it is on.
2d. Every git command of rule 2b that an agent runs, or tries and is refused, appears in its activity, and those that ran with the opt-in on also appear in "Needs you" (for example "s2 pushed `briareu/aec2d48a/scaffold` to `origin`"). Blocking works on the commands an agent asks to run; a command that reaches the same effect another way (a script, another tool) is not caught, and the form says so next to the skip-prompts setting.
2e. The worker's instructions keep asking it not to merge, rebase, push or change any other branch, and say when remotes are allowed.

### Applying

3. **Apply to my folder** is offered whenever the orchestration branch has accepted work that has not been applied to the user's folder yet: in the orchestration header during the run, and as the main action of the final review.
4. Apply brings the changes of the accepted work since the last apply (or since the orchestration's base commit, the first time) into the user's working tree as uncommitted changes: modified, added, deleted and renamed files. Nothing is staged, committed or pushed.
5. The user's folder stays on its current branch, whatever it is. Applying works even if that branch moved since the orchestration started (the user committed, pulled or switched branches); the changes are applied onto what the folder has now.
6. Before writing anything, the app shows what the apply will do: the folder and its current branch, the subtasks it brings, and the files it will add, change, delete or rename. The user confirms with **Apply** or backs out with **Cancel**.

### The user's own edits

7. The user's uncommitted edits are never lost. Where the applied work and the user's edits change the same file in different places, both are combined in that file automatically.
8. A file has a conflict when the applied work and the user's edits change the same lines, or when one side deletes or renames a file the other changed, or when the file is binary and both changed it.
9. An apply is all or nothing. When any file has a conflict, nothing is written: the app lists the conflicting files, says for each what both sides did, and offers two choices:
   - **Apply with conflict markers:** everything is applied; each conflicting text file gets the standard git markers around both versions, labelled as the user's and the agent's, so nothing is lost and the user's editor can resolve them. A conflicting binary, deleted or renamed file keeps the user's version, and the agent's version is named in the result so the user can take it from the orchestration branch.
   - **Cancel:** the folder stays exactly as it was. The user can commit or stash their edits and apply again.
10. An apply never stops halfway: it completes, or it leaves the folder untouched, even if the app closes during it.

### Undo

11. Before every apply, Briareu keeps a snapshot of the folder's state: the current commit and every uncommitted change, including new files. Nothing in the folder or its history changes to take it.
12. **Undo last apply** puts every file the apply touched back exactly as it was before it, the user's own earlier edits included. It is offered after an apply, in the result toast, in the activity line of that apply and in the orchestration header, until the next apply of the same orchestration.
13. Undo never loses work done after the apply: a file the user changed after the apply is left as it is, and the undo lists it so the user can fix it by hand. Files the apply did not touch are never changed by an undo.
14. Undoing only changes the folder: the record of the apply stays, marked as undone, and the subtasks it brought count as not applied again, so a later apply brings them back.

### Recording and telling

15. After an apply, the app says what happened in plain words: the files changed, any files with conflict markers, and the subtasks the applied work came from. The orchestration records every apply with the time, the folder's branch and the commit of the orchestration branch it brought the folder up to.
16. Applying again brings only what was accepted after the previous apply that was not undone. If nothing new was accepted, Apply is not offered.
17. Briareu never takes back applied changes on its own: requesting changes, rejecting a replan or cancelling the orchestration leaves the folder as it is, and the review says that the applied changes remain in the folder (and that Undo is available for the last one).

### Manual orchestrations

18. In a manual orchestration, each succeeded worker's panel and board card offer **Apply this result**: the changes of that worker's branch since its base commit, applied by rules 4 to 15. There is no leader to merge results first, so a second worker's result can touch files the first one changed: in the folder those changes are uncommitted edits like the user's, combined by rule 7 or reported by rule 9.
19. A worker's result is applied at most once unless that apply was undone; the board shows which results are in the folder.

### The end of an orchestration

20. Approving the final result ends the orchestration: worker worktrees and branches are removed as today, and the orchestration branch is kept. There is no merge into the user's branch and no commit by Briareu.
21. If accepted work was never applied, the final review makes **Apply to my folder** the primary action, next to Approve; approving without applying is allowed and the work stays on the orchestration branch.

### Showing where the work is

22. The New orchestration form says, in one sentence next to the repository field, that agents work in isolated copies and that their accepted work reaches this folder when the user applies it, never as a commit.
23. The orchestration header shows the orchestration branch, how much accepted work is not yet in the folder ("2 accepted subtasks not applied"), **Apply to my folder**, and **Open folder** and **Copy path** for the orchestration's worktree. The worker panel gains **Open folder** next to its worktree path.
24. The CLI offers the same: `apply` and `undo` commands in the leader loop (with the conflict choice), and `briareu show` lists what was applied, undone and pending.

## Edge cases

- **The folder is on another branch than the orchestration's base.** Applying works (rule 5); the confirmation names both branches so the user is not surprised.
- **The user deleted or renamed a file the work changes.** A conflict (rule 8): listed, and with conflict markers the user's choice is kept and the agent's version named.
- **Two orchestrations on the same repository.** Each applies its own accepted work; changes the first one applied are uncommitted edits for the second, combined or reported the same way.
- **The app closes during an apply or an undo.** By rule 10 it completes or leaves the folder untouched; after a restart, the record says which.
- **The user requests changes after an apply.** The applied changes stay (rule 17); the next apply brings the reworked result on top, combined with what is in the folder by rules 7 to 9.
- **Undo after the user committed the applied work.** The files match the commit, not the apply: they are left as they are and listed (rule 13); nothing touches the user's history.
- **Undo after another orchestration applied to the same folder.** Each orchestration undoes only its own last apply; files the other one changed since are left and listed (rule 13).
- **The user allowlists `git *` without turning on remotes.** Commits and local git commands run; the commands of rule 2b are still refused, and the refusal says how to allow them.
- **A worker refused a push it needed (for example the task was to open a pull request).** The refusal reaches the leader like any denied command; the user can restart the orchestration with remotes allowed.
- **The repository is missing or no longer a git repository.** Apply and Undo are refused with that reason, as for the other repository errors.

## Approach

### Screens

- **New orchestration:** under the repository field, one quiet line: "Agents work in isolated copies. Their accepted work reaches this folder when you apply it, never as a commit."
- **Orchestration header:** the branch, then "N accepted subtasks not applied" with **Apply to my folder** (secondary during the run), **Undo last apply** after an apply, **Open folder** and **Copy path**.
- **Apply confirmation:** a dialog naming the folder and its current branch, the subtasks it brings and the files by kind (added, changed, deleted, renamed); **Apply** and **Cancel**.
- **Conflicts:** when any file conflicts, the same dialog lists the conflicting files and what each side did, and offers **Apply with conflict markers** and **Cancel**; nothing is written yet.
- **After applying:** a toast with **Undo**, and a line in the activity: "Applied 3 subtasks to `project-poc` (main): 12 files changed, 1 with conflict markers". Files with conflict markers stay in "Needs you" until the user dismisses them.
- **After undoing:** a toast and an activity line: "Undid the apply of 3 subtasks: 12 files restored", plus any files left as they are with the reason.
- **Final review:** **Apply to my folder** as the primary action while work is unapplied; then **Approve** ends the orchestration. The text says that nothing is committed.
- **Manual orchestration:** **Apply this result** in a succeeded worker's panel and card; a quiet "Applied" mark once it is in the folder.
- **Worker panel:** **Open folder** next to the worktree path.

### Docs

`CONSTRAINTS.md` gains "Briareu never commits on the user's branch and never pushes; accepted work reaches the user's folder only through Apply, as uncommitted changes, and never overwrites the user's uncommitted work. Agents' git commands that reach beyond their folder are denied by default, in every permission mode, unless the user allows remotes for that orchestration." `PRD.md` (O28 says "optional merge into their branch"), `README.md` ("Worktrees and cleanup"), `docs/concepts/architecture.md` and `DESIGN_SYSTEM.md` (the apply and conflict dialog, the header line) are updated by the spec.

## Risks & mitigations

- **Losing the user's work.** The worst failure for this feature. Mitigation: combine or ask, never overwrite (rules 7 to 9), all or nothing (rule 10), a snapshot and Undo (rules 11 to 13), and the spec tests on real repositories with uncommitted edits in every combination (same file, other lines, same lines, deleted, renamed, binary, new files, a branch that moved, a commit after the apply).
- **Applied changes the user did not expect.** Mitigation: never automatic (decision 3), a confirmation that names the folder, branch and files (rule 6), and Undo.
- **Conflict markers break the running project.** That is the expected signal; the dialog says so before the user chooses, and Undo is one click away.
- **Agents reaching the user's remote or other folders.** Mitigation: blocked by default even in skip-prompts mode (rules 2b to 2d), shown when allowed; the spec verifies that the agent CLIs honor deny rules in every permission mode and records it in `docs/concepts/agent-cli-contracts.md`.
- **The final merge goes away.** Users who liked a merge commit lose it. Mitigation: the orchestration branch is kept, so `git merge` stays one command away; the README says so.

## Open questions

None open. Decided on 2026-11-09 with Pedro: agents' git commands that reach beyond their folder are blocked by default, with a per-orchestration opt-in (decision 10, rules 2a to 2e), after Pedro noted that agents can commit, push and pull when the user allows the commands.

Also decided on 2026-11-09 with Pedro: manual orchestrations get Apply per worker (decision 6); edits in different places of the same file are combined automatically (decision 7); conflicts make an apply all or nothing, with conflict markers or cancel, and asking the leader to adapt comes later (decision 8); Undo last apply is in (decision 9).
