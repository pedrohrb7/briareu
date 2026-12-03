# Briareu UI prototype (direction 2)

The visual reference for the desktop app. Direction 2 ("quiet": dark by default with a light variant, surfaces separated by tone, state as a dot plus words, one indigo accent) was adopted on 2026-11-08 and is what spec steps 15b to 21 implement. It is plain HTML and CSS, with no React and no build step, so it can be opened, read and edited by anyone.

It stays the layout reference. Its colors are the Quiet theme of direction 2: since 2026-11-09 the app's default theme is Briareu (the brand palette), and `DESIGN_SYSTEM.md` holds both palettes (sections Brand and Themes). Fonts are global, so the prototype uses the app's UI face, Instrument Sans (it was Inter until 2026-11-09); its titles stay in that face rather than the app's display face.

The screens tell one story: the repository `/home/user/projects/sales`, base `main@4f2a91c`, the goal "Add a CSV export to the sales report" with subtasks s1 Export endpoint, s2 CSV formatter, s3 Export button, s4 Endpoint tests and s5 README section, plus a manual orchestration, "Rename the config keys". Since 2026-11-12 the story also has the apply history of the leader orchestration (s1 applied to the folder at 13:30, undone at 13:31 with `src/server/routes.ts` left as it is, applied again at 13:31) and, in `manual.html`, a later moment where m1 is applied with conflict markers and m2 waits for Apply this result.

## View it

- With fonts: serve the repository root and open the folder.

  ```
  python3 -m http.server 8800
  # then open http://127.0.0.1:8800/docs/concepts/ui-mockups/
  ```

  The fonts load from `node_modules/@fontsource-variable/` at the repository root, so run `npm install` once.
- From disk: open `index.html` directly. Everything works from `file://`, with the system fonts.

`?theme=light` or `?theme=dark` forces a theme and is kept while you click through the links. `?hotspots=1` and `?fit=1` start with those toggles on.

## The prototype toolbar

Above every frame, `assets/proto.js` renders: a Screens link back to the index, the screen title, **Hotspots** (outlines every clickable link in the frame, so you can see what is wired), **Theme** (dark or light, remembered in `localStorage`) and **Fit** (scales the 1440 by 900 frame to the window). The toolbar is not part of the app.

## How it is built

| File | What it holds |
|---|---|
| `assets/app.css` | The direction 2 tokens and every component (`.q` is the 1440 by 900 frame, `.q.light` the light variant). `DESIGN_SYSTEM.md` will adopt these tokens. |
| `assets/proto.css` | Toolbar, stage and hotspot outline only. Nothing in it belongs to the app. |
| `assets/proto.js` | The toolbar and the sidebar. A plain script: no modules, no fetch. |
| `screens/*.html` | One screen each. Page-specific rules stay in a small `<style>` block in the page. |
| `index.html` | The screen map. |

The sidebar is rendered by `proto.js` into `<aside class="side" data-sidebar>`. Per-page attributes:

- `data-selected`: `home`, `leader`, `manual`, `new`, `usage` or `settings`. The profile row at the bottom is always "Personal" in this story.
- `data-leader-dot` (dot kind), `data-leader-count` (text on the right) and `data-leader-href`: the state of the leader orchestration row, which links to the screen that matches the page (`plan.html`, `running.html`, `replan.html`, `summary.html`, `completed.html`).
- `data-workers`: the number in the "workers running" line. It counts the manual orchestration's 2 plus the leader orchestration's running workers. `0` hides it.
- `data-empty`: the first-run sidebar with no orchestrations.

`states.html`, `dialogs.html`, `apply.html` and `first-commit.html` are sheets, not app screens: they have no sidebar.

## Screens by group

| Group | Screens |
|---|---|
| Leader flow | `new`, `plan`, `running`, `board`, `activity`, `replan`, `summary`, `completed`, `apply` (the dialog behind every Apply to my folder) |
| Manual flow | `new-manual`, `manual` |
| First run and profiles | `welcome` -> `profile-new` -> `onboarding-agents` -> `home-empty` -> `new`; `profiles` (startup picker, only with more than one profile); `settings-profile` |
| App | `home`, `home-empty`, `usage`, `settings`, `settings-agents` (Defaults), `integrations`, `settings-storage` |
| Sheets | `states`, `dialogs`, `apply`, `first-commit` |

The sidebar ends with a profile switcher (avatar and name, links to `profiles.html`). It always shows "Personal" in this story.

## Apply to my folder

Plan and spec: `docs/features/apply-to-my-folder/`. Accepted work reaches the user's folder only through **Apply to my folder**, as uncommitted changes, and **Undo last apply** puts the files back; nothing is committed or merged.

- The orchestration header has a second line (`.applybar`): how much accepted work is not in the folder, **Apply to my folder**, **Undo last apply** after an apply, **Open folder**, **Copy path**, and the "Git remotes allowed" flag when that opt-in is on. `running.html` shows the pending state, `board.html` and `activity.html` the state after an apply.
- `apply.html`: the dialog in its states (preview, conflicts with nothing written, changed since the preview, applying; since 2026-11-14 also the code of each file and the conflict-markers step, see the section below). Loading and error of the dialog itself reuse the same dialog and are not drawn; the viewer's own loading and error are in `states.html`.
- `summary.html`: Apply is the primary action next to Approve. `completed.html`: no merge; the applies, Apply when work is pending, and the old merge record as read-only history.
- `new.html` and `new-manual.html`: the repository note, the skip-prompts text, and **Let agents use git remotes**. `states.html` shows the skip-prompts switch disabled with its reason (Linux without bubblewrap and socat, Windows), the toasts with Undo and the Needs you rows. `dialogs.html` shows the result of an undo with the files left and why.
- `manual.html`: **Apply this result** on a finished card and in the panel, the Applied mark, **Open folder** next to the worktree path, and the conflict-marker notice.
- New measures, for `DESIGN_SYSTEM.md` when the screens are built: `--dialog-apply-width` (520px) and `--dialog-list-height` (168px), at the top of the apply block in `app.css`.

## Code diffs and the conflict-markers step (addendum 2026-11-14)

Plan addendum "see the code of the changes" and spec Design 13 and 16 (task 23). Read-only, one column, one file at a time. Frames are 1440 by 900 unless a caption says 960 by 600 (the minimum window); light and dark come from the Theme button, and the orchestration modes are leader (`apply.html`, `running.html`, `summary.html`) and manual (`manual.html`, and the Apply this result dialog in `apply.html`).

- `apply.html`: the wider dialog (file list beside the viewer). Preview with no file selected, with a modified file (folds, Previous and Next change, Show whole file) and with a combined file; conflicts with a text conflict and with a binary conflict (tabs Your change, The agents' change, With conflict markers); **Apply with conflict markers?** (focus on Back, the danger button names what it writes), its variant when no file gets markers, the changed state (also the one reached while confirming), applying, Apply this result, and three windows at 960 by 600.
- `states.html`: the code viewer's states (loading, no file selected, error, the five unavailable reasons, too large, binary, line endings only, permission only, renamed, symlink, submodule, a cut line, replaced characters, no final newline, a line ending change, already in your folder, preview expired).
- `manual.html`: the worker panel's Files tab with a diff before Apply this result, a renamed row, and a worker whose folder was removed. `running.html`: a leader worker's panel with its diff, docked and overlaying at 960 by 600. `summary.html`: **View changes** on each subtask, the files changed on the branch as buttons (one renamed), and the changes dialog open on both.
- **Proposed tokens** (Design 16.10), marked PROPOSED at the top of the diff block in `app.css` until the user approves them: `--removed-soft` (`--color-removed-subtle`), `--marker-soft` (`--color-marker-subtle`), `--dialog-diff-width` (1120px, `--measure-dialog-diff`), `--diff-files-width` (280px, `--size-diff-files`), `--diff-number-width` (48px, `--size-diff-number`) and `--diff-sign-width` (20px, `--size-diff-sign`). The values are the Quiet theme columns of the table; the diff otherwise reuses `--add-soft`, `--st-ok`, `--st-fail`, `--st-wait` (info, the marker tag and the rename letter), `--text-3`, `--side` and the accent outline of the current change. Text, `--text-3`, `--st-ok`, `--st-fail` and `--st-wait` measure 4.97:1 or better on the three line tints, dark and light.
- Diff classes: `.dpane`, `.dlist` and `.dfile` (the file list), `.dv`, `.dl` and `.dblk` (the viewer, its lines and change blocks), `.dvw` (viewer with tabs), `.pwrap` (worker panel), `.winmin` and `.q.min` (960 by 600), `.q.cap` (caption strip between frames).

## Start from a plain folder (addendum 2026-11-15)

Plan addendum "start from a plain folder" and spec Design 13 and 17 (task 34). The story gains a plain folder, `/home/user/projects/invoices` (no `.git`, 128 files, 4.2 MB, branch `main`), the identity Sam Rivera <sam@example.com>, and a first commit `1a2b3c4` made at 14:03. Both themes (Theme button) and both modes (leader and manual forms); frames are 1440 by 900 unless a caption says 960 by 600.

- `first-commit.html` (new sheet): the dialog behind **Make the first commit...**: loading, the preview of a plain folder (`git init`, then the commit; `src/` expanded; a nested repository left out), **Check these first** unticked (button off) and ticked, changed since the preview (tick cleared), a repository with no commits (staged files counted), an empty folder and one where every file is ignored, identity incomplete (Email empty) and not configured, committing, two errors (a hook stopped it, a hook changed the files), and two windows at 960 by 600.
- `new.html` and `new-manual.html`: the repository field on the plain folder ("This folder is not a git repository yet." and **Make the first commit...**, Start unavailable), and the dialog open over the form in each mode.
- `states.html`: the field's other states (no commits yet, inside another repository with no commits, the home folder or a root, after the first commit) and the toasts "First commit made on `main`: `1a2b3c4`, 128 files" and "This folder already has a commit".
- `running.html`, `manual.html`, `activity.html`: the header on the plain folder whose base commit is the first commit. Leader: "(your first commit, made with Briareu)" beside the base commit, and the whole line as the first line of the Activity. Manual (no Activity view): the same label carries the whole line as its tooltip (`title`) and as visually hidden text (decided 2026-11-15, open question 9); the dotted underline marks it, and `manual.html` draws what the tooltip looks like.
- **Proposed measures**, marked PROPOSED at the end of `app.css` until the user approves them (Design 17.10): `--dialog-first-commit-width` (680px, `--measure-dialog-first-commit`: the apply width 520px is too narrow for two identity fields side by side and the tree, the diff width 1120px too wide) and `--dialog-tree-height` (224px, `--size-dialog-tree`: 8 rows of 28px; the apply list height 168px shows 6). The dialog is at most the window minus 24px on each side, and its body scrolls between a fixed title and footer.
- New classes: `.fstate` (the field's state line with its action), `.dialog.fcd`, `.fc-body`, `.fc-foot`, `.fc-id`, `.fc-wait`, `.chk` (the checkbox), `.ferr`, `.fsum`, `.fflag` and `.fitem` (Check these first), `.etree` and `.erow` (the entry tree), `.base-note` and `.tip` (the base label and a drawing of its tooltip), `.q.cap.strip` (a caption strip that holds a header only). `.q.sheet` now has `height: auto; overflow: visible`, so a sheet is as tall as its content.

## Agent configuration: Isolated or Mine (addendum 2026-11-16)

Plan and spec: `docs/features/agent-configuration/` (Design 8 and 12, task 2). Approved by the user on 2026-11-16. Each orchestration stores a configuration source for its leader and one for its workers, Isolated or Mine. Both themes (Theme button), 1440 by 900. The frames that predate the feature (the plain-folder frames of the two forms, the first frames of the other pages) keep their story; the new frames say in their caption that they draw the same orchestration with Mine.

- `new.html` and `new-manual.html`: the **Agent configuration** control (a segmented Isolated and Mine, each with its one-line hint) in the first frame (Isolated default, no warning), then Mine selected with the warning (focus on the control, polite live region, the found `CLAUDE.local.md` and untracked skill), **Choose separately** with the generic sentence of item 8 and the git remotes switch on (item 7's second sentence), and a role that cannot load Mine (drawn with Codex, phase 2b). The manual form has one control and its warning shows "and 3 more" and item 9. The 900px frame cannot hold the whole form once the control and the warning are in it, so these frames draw the form scrolled (`.fscroll`, `--scrolled`); the real form scrolls under its sticky footer.
- `settings.html`: the **Agents** section (Leader and Workers rows, saved at once), Isolated by default and after choosing Mine for the workers.
- `running.html`: the header notice (an info callout under the apply bar) for three combinations, the inspector's **Loaded** section for a running Mine worker (Skills cut to 8 with Show all 11, Agents, Plugins with the built-in one marked, MCP servers connected, connecting, needs sign-in, failed and Briareu last), an Isolated worker ("Nothing from your configuration"), a worker that has not started ("Shown when the agent starts") and a Mine worker that failed before it reported ("Not reported", with the hint). One frame draws the panel's capped, scrolled summary with the events below: the quiet loaded row, a subagent row, tagged subagent calls and an MCP call as `server . tool`.
- `manual.html`: the notice "Workers: your configuration" and the Loaded section of a running worker (no Briareu server: manual workers have no Briareu tools), with a failed subagent in the events.
- `home.html`: the list row of orchestrations that use Mine, whose visually hidden text (`.sr`) is the notice's sentence; the annotation draws what a screen reader says.
- `states.html`: the control while the app loads, the field error, the `config_conflict` failure, the two hints, a denial under Mine, a Loaded group with all names shown and the toast when a default cannot be saved. The texts of the field error, the clash failure heading and the denial were stand-ins; the app's `messages.ts` files hold the final texts.
- No new token and no new measure: the new classes (`.cfg`, `.cfg-hints`, `.cfg-roles`, `.mwarn`, `.mlist`, `.mfiles`, `.hnotice`, `.loaded`, `.lgroup`, `.lnames`, `.lsrv`, `.sumcap`, `.fscroll`) only use the tokens above. `.fscroll` and `.sumcap` exist to draw a scrolled state in a fixed frame and are not app styles.

## Proposals

Marked "Proposal" in the index and on the screen. They are not planned yet: Home, Home first run, Usage, and the Settings screens (the manual theme choice, the defaults, the worktree cleanup on Storage). Language, notifications and About are decided.

The first-run and profile screens are proposals for local profiles (`PRD.md` O31, planned after phase 2a): there is no account, no server and no password, because a profile is not a security boundary. `integrations` follows `PRD.md` O30 (phase 2b): Briareu detects each agent CLI and shows its sign-in and usage but never stores credentials. Codex, the Gemini CLI, local models and MCP knowledge sources (`docs/concepts/context-providers.md`) carry their phase on the screen.

**Settings split.** Integrations is what Briareu connects to (agent CLIs, local models, knowledge sources). Defaults (`settings-agents.html`, the file name is kept) is what a new orchestration starts with: leader, models, parallel limit, commands. The detection list lives only in Integrations, and Defaults links to it.

## Rules for editing

- Change tokens and components in `app.css`, never with a one-off color or size in a screen. Both themes must keep text at 4.5:1 or better.
- Use real `<a href>` for anything that navigates, styled like the button, tab, tile or card it stands in for. Everything else is a `<button>`. Icon-only controls need an `aria-label` and decorative SVG needs `aria-hidden`.
- Keep the story consistent: the same repository, branch, subtasks, costs and times in every screen.
- English copy, short and concrete. No em dash, use "-". No network resources: no CDN, no remote fonts.
- New screen: copy a similar one, set `data-title` on `<body>` and the sidebar attributes, add it to `index.html` and link it from where a user would reach it. Check it in both themes at 1440 by 900.
- Do not copy code or look from other apps. The look is inspired by the principles of Alethe (AGPL), not its implementation.
