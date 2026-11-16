# Apply the work to my folder

- **Date:** 2026-11-09
- **Status:** Implemented (2026-11-16)
- **Spec:** [spec.md](spec.md)
- **Addenda:** [2026-11-14: see the code of the changes](#addendum-2026-11-14-see-the-code-of-the-changes) · [2026-11-15: start from a plain folder](#addendum-2026-11-15-start-from-a-plain-folder)

## Goal

The user sees and runs the agents' accepted work in their own project folder, where their local dev server and tests already run, without Briareu ever committing or pushing for them. They always know where the work is happening and what has reached their folder, and they can always go back.

Addendum 2026-11-15: one exception, on the user's explicit action only: the first commit of a folder that has none, so a plain folder can be used (decision 17).

## Context

Found by Pedro on 2026-11-09 while testing the app with a React to-do CRUD in `/mnt/data/workspaces/project-poc`: the orchestration was pointed at that repository, but the code and the leader's working folder appeared under `~/.local/share/dev.briareu.desktop/worktrees/<id>/`. Nothing on screen said so until a worker's panel was opened, and the work reaches the user's folder only through the final merge, which commits on their branch.

How it works today (phases 1 and 2a): each worker and the leader get a git worktree of the user's repository, on `briareu/*` branches, in the app's data folder (`<data dir>/worktrees/<short id>/<subtask slug>`, and `_orchestration` for the orchestration branch). The leader accepts results one at a time, merging each worker branch into the orchestration branch; a conflict there goes back to the leader. After the user approves the final result, worker worktrees and branches are removed and the user can merge the orchestration branch into their branch (a merge commit).

How Pedro works: he runs the project locally (dev server, tests) while agents work, and wants their finished work to show up in that running project, as uncommitted changes he reviews, tests and commits himself.

The first draft of this plan (same day) moved the worktrees inside the repository (`<repo>/.briareu/`) so the code would be "in the chosen path". It was dropped in the same conversation: a folder inside the repository cannot be kept out of every tool (ESLint's flat config ignores `.gitignore`, Jest, Vite and `tsc` have their own rules) without editing the project's configuration, and applying the work to the folder answers the real need better.

Decisions taken on 2026-11-09, in conversation with Pedro:

1. Workers keep their isolated worktrees outside the repository, in the app's data folder, so no project tool ever sees them. `CONSTRAINTS.md` keeps its isolation rule.
2. The leader keeps merging accepted results one at a time into the orchestration branch, so conflicts between agents are resolved there, before anything reaches the user's folder.
3. A button applies the accepted work to the user's folder as uncommitted changes. It is never automatic.
4. Briareu itself never commits on the user's branch and never pushes. The user's folder stays on whatever branch it is on. Agents are different: they can run whatever commands the user allows them (the allowlist, or skipping permission prompts), git included; see "What agents can do". Addendum 2026-11-15: revised as "Briareu itself never pushes, and never commits on the user's branch except the first commit of a folder that has none, made only when the user asks for it (decision 17)."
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
- Addendum 2026-11-14: read-only code diffs of each file in the apply preview (for a conflict, both sides and the file as conflict markers would write it) and in each worker's result and the final review (rules 25 to 51); applying with conflict markers needs an explicit confirmation (rules 52 to 56); the CLI prints diffs on request (rule 57).
- Addendum 2026-11-15: starting from a plain folder: the New orchestration form and the CLI offer to make the first commit of a folder that is not a git repository or has no commits, on the user's explicit action (rules 58 to 79).

**Out of scope:**

- Workers or the leader writing in the user's working tree or branch.
- Automatic apply when a result is accepted.
- Briareu reverting applied changes on its own (decision 5); only the user's Undo does.
- Asking the leader to adapt its change to the user's edits (a follow-up, decision 8).
- Writing the agent's version of a conflicting file next to the user's (for example `file.briareu`).
- Moving worktrees into the repository or letting the user choose their location.
- Briareu committing, pushing or opening pull requests itself. Addendum 2026-11-15: except the first commit of decision 17.
- An operating-system sandbox that confines every command an agent runs to its folder (blocking here works on commands, see rule 2d).
- Remote hosts (phase 2.5): the same rules apply on the host that owns the repository.
- Addendum 2026-11-14: a diff after the apply (in the toast or the activity line); editing, staging, reverting or accepting lines from a diff; a live diff while a worker runs; the user's own accept or reject per diff (PRD O8, phase 3).
- Addendum 2026-11-15: any commit by Briareu other than the first commit of decision 17; Briareu writing a `.gitignore` or any other file; saving the identity typed for the first commit; choosing the branch name in the dialog; undoing the first commit from Briareu; adding a remote.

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
6. Before writing anything, the app shows what the apply will do: the folder and its current branch, the subtasks it brings, and the files it will add, change, delete or rename. The user confirms with **Apply** or backs out with **Cancel**. Addendum 2026-11-14: selecting a file in the preview shows its code diff (rules 25 to 27).

### The user's own edits

7. The user's uncommitted edits are never lost. Where the applied work and the user's edits change the same file in different places, both are combined in that file automatically.
8. A file has a conflict when the applied work and the user's edits change the same lines, or when one side deletes or renames a file the other changed, or when the file is binary and both changed it.
9. An apply is all or nothing. When any file has a conflict, nothing is written: the app lists the conflicting files, says for each what both sides did, and offers two choices:
   - **Apply with conflict markers:** everything is applied; each conflicting text file gets the standard git markers around both versions, labelled as the user's and the agent's, so nothing is lost and the user's editor can resolve them. A conflicting binary, deleted or renamed file keeps the user's version, and the agent's version is named in the result so the user can take it from the orchestration branch.
   - **Cancel:** the folder stays exactly as it was. The user can commit or stash their edits and apply again.

   Addendum 2026-11-14: selecting a conflicting file shows your change, the agents' change and the file as conflict markers would write it (rule 26). **Apply with conflict markers** is never one click: nothing with conflict markers is written without the user's explicit confirmation (rules 52 to 56).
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
19. A worker's result is applied at most once unless that apply was undone; the board shows which results are in the folder. Addendum 2026-11-14: the worker panel shows the code diff of the result before **Apply this result** (rules 28 and 30).

### The end of an orchestration

20. Approving the final result ends the orchestration: worker worktrees and branches are removed as today, and the orchestration branch is kept. There is no merge into the user's branch and no commit by Briareu.
21. If accepted work was never applied, the final review makes **Apply to my folder** the primary action, next to Approve; approving without applying is allowed and the work stays on the orchestration branch.

### Showing where the work is

22. The New orchestration form says, in one sentence next to the repository field, that agents work in isolated copies and that their accepted work reaches this folder when the user applies it, never as a commit.
23. The orchestration header shows the orchestration branch, how much accepted work is not yet in the folder ("2 accepted subtasks not applied"), **Apply to my folder**, and **Open folder** and **Copy path** for the orchestration's worktree. The worker panel gains **Open folder** next to its worktree path.
24. The CLI offers the same: `apply` and `undo` commands in the leader loop (with the conflict choice), and `briareu show` lists what was applied, undone and pending. Addendum 2026-11-14: the conflict choice is an explicit act of its own (rule 55), and the CLI prints a file's diff on request (rule 57).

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
- Addendum 2026-11-14: the edge cases of the code diffs (stale preview, worktree removed, large, binary, renamed and other files) are in [the addendum](#edge-cases-of-the-code-diffs).
- Addendum 2026-11-15: the edge cases of the first commit (no identity, empty or very large folder, flagged files, a parent repository, failing halfway and others) are in [the addendum](#edge-cases-of-the-first-commit).

## Approach

### Screens

- **New orchestration:** under the repository field, one quiet line: "Agents work in isolated copies. Their accepted work reaches this folder when you apply it, never as a commit."
- **Orchestration header:** the branch, then "N accepted subtasks not applied" with **Apply to my folder** (secondary during the run), **Undo last apply** after an apply, **Open folder** and **Copy path**.
- **Apply confirmation:** a dialog naming the folder and its current branch, the subtasks it brings and the files by kind (added, changed, deleted, renamed); **Apply** and **Cancel**. Addendum 2026-11-14: the file list and the diff of the selected file side by side in a wider dialog.
- **Conflicts:** when any file conflicts, the same dialog lists the conflicting files and what each side did, and offers **Apply with conflict markers** and **Cancel**; nothing is written yet. Addendum 2026-11-14: a selected conflicting file shows "Your change", "The agents' change" and "With conflict markers" as code, and **Apply with conflict markers** becomes **Review conflict markers**, which opens a separate confirmation step (rules 52 to 56).
- **After applying:** a toast with **Undo**, and a line in the activity: "Applied 3 subtasks to `project-poc` (main): 12 files changed, 1 with conflict markers". Files with conflict markers stay in "Needs you" until the user dismisses them.
- **After undoing:** a toast and an activity line: "Undid the apply of 3 subtasks: 12 files restored", plus any files left as they are with the reason.
- **Final review:** **Apply to my folder** as the primary action while work is unapplied; then **Approve** ends the orchestration. The text says that nothing is committed.
- **Manual orchestration:** **Apply this result** in a succeeded worker's panel and card; a quiet "Applied" mark once it is in the folder.
- **Worker panel:** **Open folder** next to the worktree path. Addendum 2026-11-14: selecting a file in Changed files shows its diff; the final review opens each subtask's diff and each file changed on the branch.

### Docs

`CONSTRAINTS.md` gains "Briareu never commits on the user's branch and never pushes; accepted work reaches the user's folder only through Apply, as uncommitted changes, and never overwrites the user's uncommitted work. Agents' git commands that reach beyond their folder are denied by default, in every permission mode, unless the user allows remotes for that orchestration." `PRD.md` (O28 says "optional merge into their branch"), `README.md` ("Worktrees and cleanup"), `docs/concepts/architecture.md` and `DESIGN_SYSTEM.md` (the apply and conflict dialog, the header line) are updated by the spec. Addendum 2026-11-14: also `DESIGN_SYSTEM.md` (the diff view and its colors) and `PRD.md` (O8), see the addendum. Addendum 2026-11-15: the `CONSTRAINTS.md` sentence above is replaced, and phase 1's rule 2 gets a note, see [the addendum's docs](#docs-of-the-first-commit).

## Risks & mitigations

- **Losing the user's work.** The worst failure for this feature. Mitigation: combine or ask, never overwrite (rules 7 to 9), all or nothing (rule 10), a snapshot and Undo (rules 11 to 13), and the spec tests on real repositories with uncommitted edits in every combination (same file, other lines, same lines, deleted, renamed, binary, new files, a branch that moved, a commit after the apply).
- **Applied changes the user did not expect.** Mitigation: never automatic (decision 3), a confirmation that names the folder, branch and files (rule 6), and Undo.
- **Conflict markers break the running project.** That is the expected signal; the dialog says so before the user chooses, and Undo is one click away.
- **Agents reaching the user's remote or other folders.** Mitigation: blocked by default even in skip-prompts mode (rules 2b to 2d), shown when allowed; the spec verifies that the agent CLIs honor deny rules in every permission mode and records it in `docs/concepts/agent-cli-contracts.md`.
- **The final merge goes away.** Users who liked a merge commit lose it. Mitigation: the orchestration branch is kept, so `git merge` stays one command away; the README says so.
- Addendum 2026-11-14: the risks of the code diffs, and of writing conflict markers by accident, are in the addendum.
- Addendum 2026-11-15: the risks of the first commit (secrets or build output committed, the wrong folder, the exception growing) are in its addendum.

## Open questions

None open. Decided on 2026-11-09 with Pedro: agents' git commands that reach beyond their folder are blocked by default, with a per-orchestration opt-in (decision 10, rules 2a to 2e), after Pedro noted that agents can commit, push and pull when the user allows the commands.

Also decided on 2026-11-09 with Pedro: manual orchestrations get Apply per worker (decision 6); edits in different places of the same file are combined automatically (decision 7); conflicts make an apply all or nothing, with conflict markers or cancel, and asking the leader to adapt comes later (decision 8); Undo last apply is in (decision 9).

Addendum 2026-11-14: the four questions on the code diffs were decided with Pedro the same day; see the addendum.

Addendum 2026-11-15: the four questions on the first commit were decided with Pedro the same day; see that addendum.

## Addendum 2026-11-14: see the code of the changes

Decided with Pedro on 2026-11-14, while approving the prototype (`docs/concepts/ui-mockups/screens/apply.html`): "senti falta de ver as mudanças de fato, ver o código, e não apenas os arquivos que mudaram". Until now the app lists changed files only, with no code anywhere. The plan stays Approved. This addendum adds rules 25 to 57 and tightens rule 9 (and the CLI choice of rule 24): applying with conflict markers now needs an explicit confirmation. Rules 1 to 24 are otherwise unchanged.

Decisions:

11. **In the apply dialog**, selecting a file of the preview shows its code diff: what will land in the user's folder compared with what is there now. For a conflict, both sides (what the agents changed and what the user changed since the base) and, for a text conflict, the file as **Apply with conflict markers** would write it, so the user picks between the two conflict choices knowing the code.
12. **In each worker's result**, the worker panel, the final review's subtasks and the final review's "files changed on the branch" show the code diff of what the agents changed compared with the commit they started from, so the user reviews the work before applying it.
13. Not chosen: a diff after the apply (in the toast or the activity line). The diffs are read-only; the user's own accept or reject per diff stays PRD O8 (phase 3), which this addendum brings forward only as viewing.
14. **Conflicts are never applied by accident.** In Pedro's words: "se o código tem conflito não permite merge, a menos que o usuário confirme de fato que quer fazer merge mesmo com conflito". Rule 9 offered **Apply with conflict markers** as a direct choice next to Cancel; from now on that choice needs a separate, deliberate confirmation after the user has the conflict markers view in front of them (app), or its own explicit command (CLI). Without it nothing with conflict markers is written.
15. **One column now**; side by side comes with O8 in phase 3.
16. **The CLI prints the same diffs** on request, as plain one-column text with the same limits.

### Where diffs appear and what each compares

25. **Apply preview, a file without conflict.** Selecting it shows the file as it is in the user's folder now against the file as the apply would leave it:

    | The apply would | The diff shows |
    |---|---|
    | write the agents' version | the folder's file now against the agents' version |
    | combine it with the user's edits (rule 7) | the folder's file now against the combined result, so only the agents' lines show as changes, labelled "Combined with your edits" |
    | add it | the whole file as added |
    | delete it | the whole file as removed, labelled "Deleted" |
    | nothing (the folder already has it) | no diff, the line "Already in your folder" |

26. **Apply preview, a conflicting file.** Selecting it shows two diffs, both against the base the apply uses (the commit the orchestration started from, or the last apply that was not undone; for **Apply this result**, the commit the worker started from): **Your change** (the base against the folder's file now) and **The agents' change** (the base against what the apply brings, naming the subtasks or the worker). For a text conflict (same lines, or both added), a third view, **With conflict markers**, shows the folder's file now against the file as **Apply with conflict markers** would write it, with the marker lines it would add (labelled as in rule 9: your folder, the base when the folder's git settings ask for it, and the agents) marked as such. For a binary, deleted, renamed or other conflict that keeps the user's version, that view says "Your version stays; the agents' version is named in the result" instead. Each view follows rules 31 to 40 on its own (for example "Deleted" or "Binary file"). The words of rule 9 stay next to them: what applying with conflict markers does to this file, and that **Cancel** leaves it as it is.
27. Diffs are informational: viewing them is never required to apply, and they never change the apply's decisions, the conflict list or the choices offered. Apply and Cancel stay available while a diff loads or fails. The one exception is the conflict confirmation of rule 53, which always presents the conflict markers view.
28. **Worker panel.** Selecting a file in the Changed files tab shows what that worker changed, against the commit it started from. The files are the same as the tab's list. In a leader orchestration every attempt of a subtask has its own panel and its own diff; in a manual orchestration the diff is what **Apply this result** would bring, uncommitted files of the worker's folder included (rule 18).
29. **Final review.** Each subtask in "what each subtask did" offers **View changes**, which shows the diff of the attempt the leader accepted, against the commit it started from, with the same file list and viewer as the worker panel. Each file of "files changed on the branch" opens the diff of the orchestration branch against the orchestration's base commit, in the same viewer.
30. A worker's diff is available once the worker has ended, like its changed files today; while it runs the tab keeps saying "Available when the worker ends". A worker that changed nothing keeps "This worker changed no files".

### What a diff shows

31. One file at a time, in one column (side by side comes with O8, phase 3): line numbers of both versions, a `+` or `-` sign and a color on every added or removed line, 3 lines of context around each change with folded unchanged lines between them, **Show whole file** (within the limits of rule 38), and **Previous change** and **Next change**. A header names the file, what happens to it (added, changed, deleted, renamed, combined) and its added and removed line counts.
32. Text is shown as it lands in the folder: in working-tree form, after the folder's end-of-line settings and content filters, the same content the apply writes and compares (the engine's filtered, per-file versions). The diff and the result of the apply never disagree. A worker's diff shows the files as they are in the worker's folder, or as checked out from its recorded commit (rule 43) with the same settings.
33. A file whose only difference is its line endings shows one line, "Only line endings change (LF to CRLF)" (or the other way), instead of every line as changed. Any other whitespace change is shown as it is, never hidden.
34. A renamed file shows "Renamed from `old` to `new`"; when its content changed too, the diff of the old content against the new; otherwise "Renamed, content unchanged". The rename is a label for showing only, as today: the apply's decisions never depend on it.
35. A file whose only change is its executable bit shows "Only the permission changes: becomes executable" (or "stops being executable"), with no text diff. A mode change together with a content change shows that line above the diff.
36. A binary file (by the same test the apply uses) shows "Binary file, not shown" with the size of each version. A symbolic link shows its target before and after as text, and is never followed. A submodule shows "Submodule moves from `<short commit>` to `<short commit>`".
37. Lines with conflict markers already in a file (left by an earlier apply with conflict markers, or written by an agent) are shown as ordinary lines, exactly as in the file: never interpreted, resolved or hidden.
38. **Too large to show.** When either version of a file is over 1 MB, or the diff has more than 5,000 added and removed lines, the file shows "Too large to show" with the size of each version and **Open folder** for the folder that holds the version: the user's folder, or the worker's folder or the orchestration's folder while it exists. A line longer than 2,000 characters is cut, with a mark saying the line was shortened.
39. Text that is not valid UTF-8 is shown with the unreadable characters replaced, and a note says some characters cannot be shown.
40. Every limit and label of rules 31 to 39 applies the same way in the apply dialog, the worker panel and the final review.

### Freshness

41. The apply preview's diffs show the folder at the moment of the preview, and the dialog says when that was. Editing files afterwards does not update them on its own: **Refresh** recomputes the preview and its diffs. The preview check of rule 6 still decides: if the folder changed in a way that matters, Apply writes nothing and shows the "changed since the preview" state with a new preview and new diffs; a stale diff can never make the apply write something the user did not confirm.
42. A worker's diff is read when the user opens it, from where the result is at that moment (rules 43 to 45).

### When the worker's folder is gone

43. After a worker's folder is removed (approving the final result, rule 20, or the user's clean-up), its diff comes from the commit Briareu recorded for that result, as long as the repository still has that commit.
44. A manual worker's uncommitted files go away with its folder: its diff then shows the work committed on its branch and says that the uncommitted files are no longer available.
45. When there is no recorded commit, the repository no longer has it (for example after git cleaned up unreachable commits) or the repository is missing, the diff says "Changes unavailable" with that reason in plain words. The changed files list stays as it is.

### Read-only, private, accessible

46. Diffs are read-only: no editing, staging, reverting or accepting lines from them. The user can select and copy their text.
47. Diffs are computed on the user's computer, from the local repository and Briareu's own folders, only when shown. They are never sent to any service, never given to an agent, and never copied into the orchestration's record or the logs.
48. Every diff view has its states: loading ("Loading the changes"), no file selected ("Select a file to see its changes"), the result, an error with its reason and **Try again**, unavailable (rule 45), too large (rule 38) and binary (rule 36). The worker panel and the final review work offline, like the rest of the app.
49. **Keyboard.** The file list is one stop in the tab order, moved through with the arrow keys; Enter shows the selected file's diff and moves focus to it. The diff can be scrolled with the keyboard, **Previous change** and **Next change** have shortcuts, and Escape goes back to the file list (in the apply dialog, a second Escape closes it as today). Focus never leaves the dialog while it is open.
50. **Screen readers.** The file header is read with what happens to the file and its line counts. Every line is read with its kind (added, removed or unchanged) and its line number, so nothing depends on color; the text states of rules 33 to 39 are read as text.
51. **Themes.** The diff works in both themes (Briareu and Quiet) and both modes (light and dark). Added, removed and highlight colors come from design tokens and keep text at WCAG AA contrast in all four combinations; the `+` and `-` signs carry the meaning without color, and nothing moves under reduced motion.

### Applying with conflict markers needs an explicit confirmation

52. When the preview has any conflict, nothing is written, and no single action writes conflict markers. The conflicts state offers **Cancel** and **Review conflict markers**; applying with conflict markers is no longer a button of that state (rule 9 as tightened by decision 14). This holds for **Apply to my folder** and **Apply this result** alike.
53. **Review conflict markers** opens a separate confirmation step in the dialog, titled "Apply with conflict markers?". It shows: the conflicting files in two groups, "Get conflict markers" (text conflicts) and "Keep your version" (every other conflict, each with where the agents' version can be taken from); the **With conflict markers** view of rule 26 for the first file that gets markers, already open, and the other files selectable; how many files apply without conflict; and, in plain words, that markers can break the running project until they are resolved and that **Undo last apply** puts every file back. When no file gets markers (only binary, deleted, renamed or other kept-version conflicts), the step says so.
54. The step confirms only through a button that names what it does: "Write conflict markers to N files", or "Apply and keep your version of N files" when none gets markers. It is never the default action: focus starts on **Back**, Enter alone never confirms, and Escape goes back to the conflicts list. **Back** returns to the conflicts list and **Cancel** closes the dialog, both with nothing written. There is no "don't ask again": every apply with conflicts asks again.
55. **In the CLI**, the explicit act is its own command or flag. In the leader loop, `apply` with conflicts prints them and writes nothing, and `apply yes` never applies while there are conflicts (it says to use `apply markers` or leave the folder as it is); only `apply markers`, typed after that preview, applies with conflict markers, and the loop prints the files that get markers and those that keep the user's version. In `briareu apply`, `--yes` alone with conflicts writes nothing and ends as "conflicts left unapplied"; only `--conflict-markers`, given by the user, applies with markers, and it is never implied by `--yes`, `--json` or any setting. The output lists the files that got markers.
56. A confirmation covers exactly the preview it was given for. If the folder or the work changes before the write (the preview check of rule 6), the confirmation is void: nothing is written, the new preview is shown, and conflict markers need a new confirmation (in the app, the step again; in the leader loop, a new `apply markers` after the new preview). The record of an apply with conflict markers says that the user confirmed them, and when.

### The CLI

57. The CLI prints the same diffs on request. In the leader loop, after `apply` prints a preview, the user can print one file's diff from that preview (for a conflict, your change, the agents' change and, for a text conflict, the file with conflict markers). `briareu show` prints, on request, the diff of a worker's result, of an accepted subtask or of the orchestration branch, one file or all of them. The text is one column, with line numbers and a `+` or `-` sign on every changed line (color only as an extra, never the only signal), the labels and limits of rules 31 to 45, and the folder's path where the app offers **Open folder**. Control characters in file content are shown escaped, never passed to the terminal. Like the app, the CLI reads everything locally (rule 47).

### Edge cases of the code diffs

| Situation | Expected behavior |
|---|---|
| The user edits a file after the preview | The diff stays as of the preview (rule 41); Refresh shows the new state; Apply returns "changed since the preview" when the edit matters. |
| The user edits a file nobody else changed | No effect on the preview or its diffs. |
| The agents renamed a file the user edited under its old name | A conflict (rule 8): Your change shows the edit, The agents' change the rename and its content diff. |
| A combined file (rule 7) | Only the agents' lines show as changes; the user's own edits are context, labelled "Combined with your edits". |
| A file already identical in the folder | "Already in your folder", no diff. |
| Hundreds of files in the preview | The list scrolls; only the selected file's diff is computed and shown. |
| A minified file or a lock file | Too large or with shortened lines (rule 38), with Open folder. |
| An image or other binary file changed | "Binary file, not shown" with both sizes. |
| A file stored with LF and written with CRLF by the folder's settings | Shown with the line endings it would have on disk (rule 32); "Only line endings change" when nothing else differs. |
| A symbolic link pointing outside the repository | Its target is shown as text; the target is never read. |
| A leader subtask rerun after a rejected attempt | Each attempt's panel shows its own diff; the final review shows the accepted one. |
| An orchestration approved weeks ago, opened again | Diffs from the recorded commits while the repository has them; otherwise "Changes unavailable" with the reason (rule 45). |
| A manual worker whose folder was removed | The committed work on its branch, with the note about uncommitted files (rule 44). |
| A cancelled or failed worker | Its diff like any ended worker's, against the commit it started from. |
| The repository moved or is missing | "Changes unavailable", with the same reason as the refused Apply. |
| The folder changes between **Review conflict markers** and the confirmation | The confirmation is void (rule 56): nothing is written, the new preview shows, and markers need a new confirmation. |
| Only binary, deleted or renamed conflicts | The confirmation step still applies; its button reads "Apply and keep your version of N files" (rule 54). |
| The conflict markers view of a file is too large | "Too large to show" with **Open folder**; the step still lets the user confirm, and says the file can be read in the folder. |
| A file already holds markers from an earlier apply and conflicts again | The old markers are ordinary lines (rule 37); only the markers the new apply would add are marked as such. |
| `apply yes` in the leader loop, or `briareu apply --yes`, with conflicts | Nothing is written; the CLI says that applying with markers needs `apply markers` or `--conflict-markers` (rule 55). |

### Approach

| Screen | Change |
|---|---|
| Apply dialog, preview | Wider: the file list beside the diff of the selected file; no file selected at first, and Apply reachable without opening any diff. "As of HH:MM" and **Refresh** near the list. |
| Apply dialog, conflicts | The conflicting file selected shows **Your change**, **The agents' change** and, for a text conflict, **With conflict markers**, each with its own header, plus rule 9's words for the two choices. Actions: **Cancel** and **Review conflict markers**. |
| Apply dialog, confirm conflict markers (new step) | "Apply with conflict markers?": the two groups of files, the markers view of the first file open, the warning and Undo in plain words; **Back**, **Cancel** and the named confirmation button, which is never the default (rules 53 and 54). |
| Apply dialog, changed since the preview | The new preview, with diffs recomputed. |
| Worker panel, Changed files | Selecting a file shows its diff in the panel, with **Back to files**; the tab's basis line stays. |
| Final review | **View changes** on each subtask of "what each subtask did", and each file of "files changed on the branch", opening the same viewer. |
| CLI | A file's diff on request in the leader loop's apply preview and in `briareu show`; `apply markers` and `--conflict-markers` as the only ways to write markers (rules 55 and 57). |

The prototype gains these states before implementation (`apply.html` with the new confirmation step, `summary.html`, `manual.html` and the worker panel), in both themes and both modes, for the user's approval. `DESIGN_SYSTEM.md` gains the diff view and its color tokens; `PRD.md` notes under O8 that read-only per-worker diffs arrived with this feature and that phase 3 keeps the user's accept and reject. The spec gets its own addendum, by `specker`.

### Risks & mitigations

- **The diff and the apply disagree.** The worst failure here: the user confirms something other than what lands. Mitigation: the same base, the same working-tree form and the same per-file versions as the apply (rules 26 and 32), the preview check still deciding (rule 41), and spec tests that compare the diff of every case of the real-repository matrix with what the apply writes.
- **A large diff freezes the app.** Mitigation: one file at a time, computed only when shown, the limits of rule 38.
- **A stale preview misleads.** Mitigation: the time of the preview on screen, Refresh, and Apply never writing on a stale preview (rule 41).
- **Secrets in the code on screen.** They are the user's own files; nothing leaves the computer or reaches an agent (rule 47).
- **Drifting into an editor.** Mitigation: read-only (rule 46), in line with the "Code editor or IDE" non-goal of `PRD.md`.
- **Conflict markers written by accident.** Mitigation: no single action writes them (rule 52), a separate step with the markers view and a named, non-default button (rules 53 and 54), explicit commands in the CLI (rule 55), a void confirmation when the preview changes (rule 56), and Undo.
- **Old diffs disappear.** Once a folder is removed and git cleans up the commit, the diff is gone; the changed files list stays and the reason is shown (rule 45).

### Open questions

None open. Decided with Pedro on 2026-11-14, after this addendum's first draft: one column now, side by side with O8 in phase 3 (decision 15, rule 31); the final review's "files changed on the branch" opens the same viewer (rule 29); the CLI prints diffs on request (decision 16, rule 57); the third view of a text conflict, the file as conflict markers would write it, is in (rule 26); and applying with conflict markers needs an explicit confirmation (decision 14, rules 52 to 56).

## Addendum 2026-11-15: start from a plain folder

Decided with Pedro on 2026-11-15: pointing an orchestration at a plain folder must be possible. Until now, creating an orchestration is refused when the folder is not a git repository (`RepoNotGit`) or has no commits (`RepoNoCommits`), by rule 2 of [phase 1](../phase-1-workers/plan.md), and the form says "This repository has no commits yet. Make a first commit, then try again." A base commit is required because every worktree branches from the orchestration's base commit (`HEAD` at creation, phase 1 rule 3). The agents cannot make that commit: they run only inside worktrees, which need it first, and running one in the user's folder breaks the isolation of `CONSTRAINTS.md`. The plan stays Approved. This addendum adds decisions 17 to 22 and rules 58 to 79, and narrows decision 4 (and the out-of-scope line on Briareu committing) by one exception. Rules 1 to 57 are unchanged.

Decisions:

17. **A plain folder can be used.** When the chosen folder is not a git repository, or is one with no commits, the New orchestration form offers **Make the first commit...**, which runs `git init` (only when needed) and makes the first commit on the user's branch. This is a deliberate, narrow exception to decision 4: only on the user's explicit action, only for a folder with no commits, and only that one first commit. Everything else of decision 4 stays: Briareu never pushes, Apply leaves uncommitted changes, and Briareu never commits on the user's branch after that. Decision 4 now reads: "Briareu itself never pushes, and never commits on the user's branch except the first commit of a folder that has none, made only when the user asks for it (decision 17)."
18. **The identity is typed in the dialog, used once, never saved.** Name and Email fields, filled from whatever part of the user's git identity is already configured, are the commit's author for this commit only. Nothing is written to any git config, and Briareu does not keep them.
19. **What goes into the commit:** every file the user's ignore rules do not exclude. The dialog shows a summary of the top-level folders and files with counts and sizes, which expands down to files. Flagged files come first, already expanded.
20. **Flagged files need a deliberate check.** Files that look like secrets or build output, a file over 50 MiB, or a commit over 1 GB, with no ignore rule covering them, appear in "Check these first". The user must tick "I checked these files" before the commit button turns on. This applies only when something was flagged, in line with decision 14's explicit confirmations.
21. **The message is fixed:** "Initial commit", with no line naming Briareu or the agents. Briareu's own activity records that the commit was made at the user's request.
22. **The action stands on its own.** It is a separate action of the repository field with its own confirmation, not part of Start. The first orchestration created on that folder afterwards records it. An empty folder gets an empty first commit. The CLI has the same action as its own command (headless parity, as rule 24 does for Apply).

### When it is offered

58. The repository field offers **Make the first commit...** when the chosen folder is not a git repository ("This folder is not a git repository yet.") or is the top folder of a repository with no commits ("This repository has no commits yet."). It replaces "Make a first commit, then try again." Start stays unavailable until the folder has a commit: phase 1 rule 2 still holds for creating an orchestration.
59. It is not offered, and the refusal stays with its reason, when:

    | The folder | The field says |
    |---|---|
    | is inside another repository that has no commits | "This folder is inside the git repository at `<root>`, which has no commits yet. Choose that folder to make its first commit." |
    | is the user's home folder, the filesystem root or the root of a drive | "Briareu does not make a repository of this folder. Choose your project's folder." |
    | is a bare repository, does not exist, or git cannot be run | the refusal of today, unchanged |

    A folder inside a repository that has commits works as today: the orchestration uses that repository.

### What it does

60. When the folder is not a repository, Briareu runs `git init` there first. It then makes one commit holding every file the user's ignore rules do not exclude (the folder's `.gitignore` files, the repository's exclude file and the user's global excludes file), plus any file the user had already staged. These are the files `git add --all` would stage. Symbolic links are committed as links and never followed.
61. Nested repositories (subfolders with their own `.git`) are left out of the commit and named in the dialog.
62. Briareu never changes, moves or deletes the user's files. It creates nothing in the folder except the `.git` folder: no `.gitignore`, no other file.
63. When the folder is empty, or every file in it is ignored, the action makes one empty commit so the agents start from nothing. The dialog says so.
64. The commit goes on the branch `HEAD` names. In a new repository that is the user's `init.defaultBranch`, or git's own default when it is not set. In an existing repository with no commits it is the branch the repository is on, whatever its name. The dialog names the branch before the user confirms. Choosing another name is not offered; the user can rename the branch with git.
65. The message is exactly "Initial commit", with no other line and no trailer.
66. The Name and Email of the dialog are the commit's author and committer (rule 70). Hooks and commit signing from the user's git config apply as they do to any commit of the user's; Briareu never skips or disables them.
67. Exactly one commit is made. Briareu never commits on that branch again (decision 4), pushes nothing and adds no remote.

### The dialog

68. **Make the first commit...** opens a dialog. While it reads the folder it shows "Reading the folder" with **Cancel**. Then it shows:
    - the folder's path;
    - what will happen: "Briareu will run `git init` here and make the first commit" or "Briareu will make the first commit of this repository";
    - the branch and the message;
    - the identity fields;
    - the summary: "N files, X MB". It adds "No .gitignore in this folder: every file goes into the commit" when the top folder has no `.gitignore`, "N files you already staged are included" when some were staged, and each nested repository as "Has its own git repository: left out";
    - the file list;
    - "As of HH:MM" with **Refresh**.
69. **The file list** shows the top-level folders and files. A folder shows its file count and total size and expands to its folders and files; a file shows its size. "Check these first" (rule 71) sits above the list, always expanded. Ignored files are neither listed nor counted.
70. **Identity.** The Name and Email fields are filled from the identity git would use for this folder, from any level where it is set (the repository, global or system config, or git's identity environment variables). A part that is not configured starts empty. Both are required:
    - trimmed of surrounding spaces, neither may be empty;
    - each is one line with no `<` or `>`;
    - the Email has no spaces.

    An error shows under its field after the field loses focus, or when the user tries to confirm. A note under the fields says "Used for this commit only. To set them for every commit, use git config." The values are never written to any git config and never kept by Briareu. The next dialog fills them again from git.
71. **Check these first.** Files that go into the commit are flagged when they match:

    | Kind | Matches | Shown as |
    |---|---|---|
    | May hold a secret | `.env` and `.env.*` (except `.env.example`, `.env.sample`, `.env.template`), `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.jks`, `*.keystore`, `id_rsa`, `id_dsa`, `id_ecdsa`, `id_ed25519` (not their `.pub`), `.netrc`, `.npmrc`, `.pypirc`, `credentials`, `credentials.*` | the file, "May hold a secret" |
    | Build or dependency output | a folder named `node_modules`, `target`, `dist`, `build`, `out`, `.next`, `.venv`, `venv`, `__pycache__`, `coverage` or `.gradle`, at any depth | the folder with its file count and size, "Usually build or dependency output" |
    | Large file | any file over 50 MiB | the file and its size, "Over 50 MiB: git hosts warn above 50 MiB, and GitHub refuses files over 100 MiB" |
    | Large commit | a total over 1 GB | one line, "The commit would hold X GB" |

    Only files that go into the commit are checked, so an ignored file is never flagged. Flagging is advice: it never takes a file out of the commit. To leave a file out, the user cancels or keeps the dialog open, adds an ignore rule, then uses **Refresh**.
72. **Confirming.** The button names what it does: "Commit N files", or "Make an empty first commit" (rule 63). It turns on only when both identity fields are valid. When anything is flagged, an unticked checkbox "I checked these files" sits next to the button, and the button stays off until it is ticked. The checkbox starts unticked on every preview, and there is no "don't ask again". The button is never the default action: Enter in a field never confirms. **Cancel** closes the dialog with nothing changed, not even `git init`.
73. **A confirmation covers exactly its preview:** the same files with the same content, the same ignore rules, and a folder still without a commit. If anything differs at confirmation, Briareu does nothing, not even `git init`. The dialog shows the new preview with "The folder changed since the preview", the tick is cleared, and the typed identity stays. If the folder got a commit meanwhile, the dialog says "This folder already has a commit" and closes, and the field checks the folder again.

### Result and record

74. **All or nothing.** Either the commit exists with exactly the previewed files, or there is no commit, even if the app closes during the action. When `git init` ran and a later step failed (a hook, signing, a file that could not be read, the disk):
    - the new `.git` stays (it holds no history);
    - the staging area goes back to how it was (empty after a new `git init`);
    - the dialog shows the reason in plain words, with git's or the hook's output, and **Try again**;
    - the field now says "This repository has no commits yet.", and the next attempt does not run `git init`.

    The user's files are never touched.
75. **After success** the dialog closes and a toast says "First commit made on `main`: `1a2b3c4`, 128 files". The repository field checks the folder again and shows its branch and commit, as for any repository. The working tree is clean, so phase 1's dirty-tree warning (rule 4) does not appear. It applies as usual to anything changed after the commit, including nested repositories left out (rule 61), which count as uncommitted folders like any other.
76. **The record.** Briareu keeps a note of each first commit it made: folder, commit, branch and time, never the identity. The note survives a restart. The first orchestration created on that folder afterwards shows it as the first line of its activity: "First commit `1a2b3c4` made at your request on `main` at 14:03: 128 files". When that orchestration's base commit is this commit, the header's base commit says "your first commit, made with Briareu". `briareu show` prints the same line. If no orchestration is ever created on the folder, the commit lives only in git, like any other commit of the user's.

### The CLI

77. `briareu first-commit <folder>` prints the same preview: what will happen, the branch, the message, the identity, the summary, the top-level list with counts and sizes, and "Check these first". It writes nothing. `--all` lists every file instead of the top-level summary, and `--json` prints the preview and the result as JSON. Paths and names are escaped like every terminal-facing view (`CONSTRAINTS.md`). The refusals of rule 59 come with the same reasons.
78. `--yes` makes the commit, of exactly what the same run previewed (rule 73): if the folder changed in between, nothing is written and the new preview is printed.
    - **Identity:** `--name` and `--email` give the identity for this commit only, replacing the configured parts, with the checks of rule 70. Nothing is saved. When either part is still missing, `--yes` writes nothing and says which flag to add.
    - **Flagged files:** `--yes` alone writes nothing and says to check them and add `--files-checked`. Only `--files-checked`, given by the user, confirms them. It is never implied by `--yes`, `--json` or any setting.
79. When `briareu run` or `briareu lead` is refused for a folder that is not a git repository or has no commits, the message names `briareu first-commit`. After the first commit, orchestrations on that folder follow every rule of this plan and of phase 1 as on any repository.

### Edge cases of the first commit

| Situation | Expected behavior |
|---|---|
| No git identity configured | Both fields empty, with the note of rule 70; the button stays off until both are valid. CLI: `--yes` asks for `--name` and `--email`. |
| Only the name, or only the email, configured | That field is filled and the other is empty. |
| The configured identity is not what the user wants here | The user edits the fields; only this commit uses the new values, and git config is untouched. |
| Empty folder, or only ignored files | "Make an empty first commit" (rule 63). |
| A folder with only a `.gitignore` | A commit of that one file. |
| Very large folder, or build output or files that look like secrets with no `.gitignore` | The summary and "Check these first" with the tick (rules 69, 71, 72); nothing is left out automatically. The user can add a `.gitignore` and use **Refresh**. |
| Tens of thousands of files | "Reading the folder" with **Cancel**; the list shows top-level entries only until expanded. |
| Folder inside another repository that has no commits | Not offered; the field names that repository's root (rule 59). |
| Folder inside a repository that has commits | Works as today: the orchestration uses that repository; no first commit. |
| The home folder, the filesystem root or a drive's root | Not offered (rule 59). |
| A bare repository | Refused as today; not offered. |
| Git missing or cannot run | Refused as today ("Git could not be run on this machine..."); not offered. |
| A repository with no commits whose `HEAD` names a branch other than the default (for example `trunk`) | The commit goes on that branch, named in the dialog (rule 64). |
| A repository with no commits and files already staged | Included, and the dialog says how many (rule 68). |
| Nested repositories in the folder | Left out and named (rule 61); the dirty-tree warning lists them at Start (rule 75). |
| The folder changes between the preview and the confirmation | Nothing is done, and the new preview shows with the tick cleared (rule 73). |
| Someone makes the first commit in a terminal meanwhile | "This folder already has a commit"; the dialog closes, and the field shows the repository (rule 73). |
| `git init` ran, then the commit failed | `.git` stays, staging is restored, and the reason and output show with **Try again**; the next attempt does not run `git init` (rule 74). |
| A hook of the user's config rejects the commit | No commit; the hook's output shows (rules 66, 74). |
| Commit signing is on and fails (no key, no passphrase prompt) | No commit; git's output shows. The user can sign from a terminal with `briareu first-commit`, or change the setting. |
| A file cannot be read | The preview or the commit fails naming the file; nothing is committed. |
| The folder cannot be written (read-only disk, permissions) | `git init` fails with the reason; nothing changes. |
| A symbolic link that points outside the folder | Committed as a link; its target is never read. |
| The app closes during the action | No commit, or the complete commit; the field shows which on the next start (rule 74). |
| The user closes the form after the commit without starting | The commit stays in git; the note waits for the first orchestration on that folder (rule 76). |
| The user wants the first commit gone | It is the user's history: Briareu does not undo it, and git can. |

### Approach

| Screen | Change |
|---|---|
| New orchestration, repository field | For a plain folder or a repository with no commits: the state's sentence (rule 58) and **Make the first commit...**; for the cases of rule 59, the refusal with its reason and no action. Start stays unavailable until the folder has a commit. |
| First commit dialog, loading | "Reading the folder", **Cancel**. |
| First commit dialog, preview | What will happen, folder, branch, message "Initial commit", Name and Email with the note, summary, the top-level list, "As of HH:MM" and **Refresh**; **Cancel** and "Commit N files". |
| First commit dialog, flagged | "Check these first" above the list, expanded; "I checked these files", unticked; the button off until ticked. |
| First commit dialog, empty folder | "This folder is empty: the first commit will hold no files", and "Make an empty first commit". |
| First commit dialog, identity incomplete | The empty or invalid field with its error; the button off. |
| First commit dialog, committing | "Making the first commit"; no action that can interrupt it halfway. |
| First commit dialog, changed since the preview | The new preview with "The folder changed since the preview"; the tick cleared. |
| First commit dialog, error | The reason in plain words, git's or the hook's output, **Try again** and **Cancel**. |
| After success | The toast of rule 75; the field shows the branch and commit; no dirty-tree warning. |
| Orchestration activity and header | The first line of rule 76; the base commit label when it matches. |
| CLI | `briareu first-commit` with preview by default, `--yes`, `--name`, `--email`, `--files-checked`, `--all`, `--json`; the `run` and `lead` refusals name it. |

Everything happens on the user's computer and works offline. Before task 18, the prototype (`new.html` and `new-manual.html`, or a new screen next to them) gains the repository field states and every dialog state above, in both themes and both modes, for the user's approval.

**For the spec** (written by `specker` as its own addendum): the backend and CLI work for this addendum (preflight of a plain folder, the preview, the commit, the note, `briareu first-commit`, the `run` and `lead` refusals) comes before task 18. Task 18 depends on it and takes on the repository field states and the first commit dialog. Task 22 adds the end-to-end checks of a plain folder, an empty folder and a flagged folder.

### Docs of the first commit

- `CONSTRAINTS.md`: the sentence given in this plan's Docs section becomes "Briareu never pushes and never commits on the user's branch, with one exception: the first commit of a folder that has none (running `git init` first when needed), made only on the user's explicit action, with the identity the user confirms for that commit. Accepted work reaches the user's folder only through Apply, as uncommitted changes, and never overwrites the user's uncommitted work. Agents' git commands that reach beyond their folder are denied by default, in every permission mode, unless the user allows remotes for that orchestration."
- [Phase 1 plan](../phase-1-workers/plan.md), a dated note on rule 2 and its edge case "Repository without commits": "Addendum 2026-11-15 (apply-to-my-folder, rules 58 to 79): a folder that is not a git repository, or a repository with no commits, is no longer a dead end. The form and `briareu first-commit` offer to make its first commit on the user's explicit action. Creating an orchestration still needs a commit, so rule 2 refuses until then, and the refusal offers the action."
- `README.md`: "it needs at least one commit" in the quick start, and the exit-code table's "no commits", point to the first commit action and `briareu first-commit`.
- `DESIGN_SYSTEM.md`: the first commit dialog, its summary list and the "Check these first" group.
- `PRD.md`: wherever it says the repository must already have a commit, if anywhere.

### Risks & mitigations

- **A secret or build output committed.** Mitigation: "Check these first" with a required tick (rules 71 and 72), the commit stays local because Briareu never pushes, and the dialog points to ignore rules and **Refresh**.
- **A commit in the wrong folder.** The worst case is the whole home folder, or a parent repository the user did not mean. Mitigation: rule 59 guards a parent repository with no commits, the home folder and the filesystem and drive roots, and the dialog names the folder and the branch.
- **The wrong author.** Mitigation: the fields are filled from git and shown before confirming (rule 70); nothing is saved, so a typo affects only this commit, which the user can amend with git.
- **The exception growing.** Mitigation: one action, one commit (rule 67), the revised `CONSTRAINTS.md` sentence, and spec tests asserting that no other path of Briareu commits on the user's branch.
- **The dialog and the commit disagree.** Mitigation: the confirmation is tied to the exact preview, content included (rule 73), and the action is all or nothing (rule 74).

### Open questions

None open. Decided with Pedro on 2026-11-15, after this addendum's first round:
- the identity is typed in the dialog, filled from git, used once and never saved (decision 18, rule 70);
- the file list is a top-level summary that expands, with flagged files first (decision 19, rule 69);
- flagged files need the "I checked these files" tick (decision 20, rules 71 and 72);
- the message is fixed as "Initial commit" (decision 21, rule 65).

The other behaviors (the separate action and its record, the empty commit, the cases of rule 59, ignore rules and staged files, the branch, hooks and signing, the confirmation tied to the preview, failure halfway, nested repositories, no dirty-tree warning right after, the CLI command and the spec order) were proposed in that round and accepted for writing. They go to Pedro for review with this addendum.
