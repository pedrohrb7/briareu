# Apply the work to my folder

- **Date:** 2026-11-09
- **Status:** Approved (2026-11-12)
- **Spec:** [spec.md](spec.md)
- **Addenda:** [2026-11-14: see the code of the changes](#addendum-2026-11-14-see-the-code-of-the-changes)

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
- Addendum 2026-11-14: read-only code diffs of each file in the apply preview (for a conflict, both sides and the file as conflict markers would write it) and in each worker's result and the final review (rules 25 to 51); applying with conflict markers needs an explicit confirmation (rules 52 to 56); the CLI prints diffs on request (rule 57).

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
- Addendum 2026-11-14: a diff after the apply (in the toast or the activity line); editing, staging, reverting or accepting lines from a diff; a live diff while a worker runs; the user's own accept or reject per diff (PRD O8, phase 3).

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

`CONSTRAINTS.md` gains "Briareu never commits on the user's branch and never pushes; accepted work reaches the user's folder only through Apply, as uncommitted changes, and never overwrites the user's uncommitted work. Agents' git commands that reach beyond their folder are denied by default, in every permission mode, unless the user allows remotes for that orchestration." `PRD.md` (O28 says "optional merge into their branch"), `README.md` ("Worktrees and cleanup"), `docs/concepts/architecture.md` and `DESIGN_SYSTEM.md` (the apply and conflict dialog, the header line) are updated by the spec. Addendum 2026-11-14: also `DESIGN_SYSTEM.md` (the diff view and its colors) and `PRD.md` (O8), see the addendum.

## Risks & mitigations

- **Losing the user's work.** The worst failure for this feature. Mitigation: combine or ask, never overwrite (rules 7 to 9), all or nothing (rule 10), a snapshot and Undo (rules 11 to 13), and the spec tests on real repositories with uncommitted edits in every combination (same file, other lines, same lines, deleted, renamed, binary, new files, a branch that moved, a commit after the apply).
- **Applied changes the user did not expect.** Mitigation: never automatic (decision 3), a confirmation that names the folder, branch and files (rule 6), and Undo.
- **Conflict markers break the running project.** That is the expected signal; the dialog says so before the user chooses, and Undo is one click away.
- **Agents reaching the user's remote or other folders.** Mitigation: blocked by default even in skip-prompts mode (rules 2b to 2d), shown when allowed; the spec verifies that the agent CLIs honor deny rules in every permission mode and records it in `docs/concepts/agent-cli-contracts.md`.
- **The final merge goes away.** Users who liked a merge commit lose it. Mitigation: the orchestration branch is kept, so `git merge` stays one command away; the README says so.
- Addendum 2026-11-14: the risks of the code diffs, and of writing conflict markers by accident, are in the addendum.

## Open questions

None open. Decided on 2026-11-09 with Pedro: agents' git commands that reach beyond their folder are blocked by default, with a per-orchestration opt-in (decision 10, rules 2a to 2e), after Pedro noted that agents can commit, push and pull when the user allows the commands.

Also decided on 2026-11-09 with Pedro: manual orchestrations get Apply per worker (decision 6); edits in different places of the same file are combined automatically (decision 7); conflicts make an apply all or nothing, with conflict markers or cancel, and asking the leader to adapt comes later (decision 8); Undo last apply is in (decision 9).

Addendum 2026-11-14: the four questions on the code diffs were decided with Pedro the same day; see the addendum.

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
