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
| `assets/run.js` | The run engine: the Map, the worker panel, the event dock and Services, plus the robots drawn elsewhere. Plain script, loaded after `proto.js` (see "Map and Services"). |
| `assets/vendor/` | `three.min.js` (three.js r128, MIT) and `OrbitControls.js`, vendored because the prototype has no network resources. Only the Map and Services screens load them. |
| `screens/*.html` | One screen each. Page-specific rules stay in a small `<style>` block in the page. |
| `index.html` | The screen map. |

The sidebar is rendered by `proto.js` into `<aside class="side" data-sidebar>`. Per-page attributes:

- `data-selected`: `home`, `services`, `leader`, `manual`, `new`, `usage` or `settings`. The profile row at the bottom is always "Personal" in this story.
- `data-leader-dot` (dot kind), `data-leader-count` (text on the right) and `data-leader-href`: the state of the leader orchestration row, which links to the screen that matches the page (`plan.html`, `running.html`, `replan.html`, `summary.html`, `completed.html`).
- `data-workers`: the number in the "workers running" line. It counts the manual orchestration's 2 plus the leader orchestration's running workers. `0` hides it.
- `data-empty`: the first-run sidebar with no orchestrations.

`states.html`, `dialogs.html`, `apply.html` and `first-commit.html` are sheets, not app screens: they have no sidebar.

## Screens by group

| Group | Screens |
|---|---|
| Leader flow | `new`, `plan`, `running`, `board`, `activity`, `replan`, `summary`, `completed`, `apply` (the dialog behind every Apply to my folder) |
| Leader flow, Map and Services views | `map`, `plan-map`, `replan-map`, `summary-map`, `completed-map`, `services-repo` |
| Manual flow | `new-manual`, `manual`, `manual-map` |
| First run and profiles | `welcome` -> `profile-new` -> `onboarding-agents` -> `home-empty` -> `new`; `profiles` (startup picker, only with more than one profile); `settings-profile` |
| App | `home`, `services`, `home-empty`, `usage`, `settings`, `settings-agents` (Defaults), `integrations`, `settings-storage` |
| Sheets | `states`, `dialogs`, `apply`, `first-commit` |

The sidebar ends with a profile switcher (avatar and name, links to `profiles.html`). It always shows "Personal" in this story.

## Apply to my folder

Plan and spec: `docs/features/apply-to-my-folder/`. Accepted work reaches the user's folder only through **Apply to my folder**, as uncommitted changes, and **Undo last apply** puts the files back; nothing is committed or merged.

- The orchestration header has a second line (`.applybar`): how much accepted work is not in the folder, **Apply to my folder**, **Undo last apply** after an apply, **Open folder**, **Copy path**, and the "Git remotes allowed" flag when that opt-in is on. `running.html` shows the pending state, `board.html` and `activity.html` the state after an apply.
- `apply.html`: the dialog in its states (preview, conflicts with nothing written, changed since the preview, applying; since 2026-11-14 also the code of each file and the conflict-markers step, see the section below). Loading and error of the dialog itself reuse the same dialog and are not drawn; the viewer's own loading and error are in `states.html`.
- `summary.html`: Apply is the primary action next to Approve. `completed.html`: no merge; the applies, Apply when work is pending, and the old merge record as read-only history.
- `new.html` and `new-manual.html`: the repository note, the skip-prompts text, and **Let agents use git remotes**. `states.html` shows the skip-prompts switch disabled with its reason (Linux without bubblewrap and socat, Windows), the toasts with Undo and the Needs you rows. Since 2026-12-10 the two switches are the **Advanced** section (see Protection settings below), and the sandbox-unavailable reasons are lines of that section in `states.html`. `dialogs.html` shows the result of an undo with the files left and why.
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

## Protection settings (addendum 2026-12-10)

Plan and spec: `docs/features/protection-settings/` (Design 9 and 13, task 2). Each orchestration stores five protection settings (git guard, Briareu's sandbox, permission mode, the CLI's orchestration tools, permission prompts), each with a Briareu default equal to today's behavior. Both themes (Theme button), 1440 by 900. Approved by the user on 2026-12-10.

- `new.html` and `new-manual.html`: the **Advanced** section replaces the two switches (skip permission prompts, git remotes) after the allowlist, in every earlier frame as well, collapsed with "Briareu defaults". The new frames, after the Agent configuration ones: collapsed with two differences (summary "Git guard off · Sandbox off", a polite live region); expanded at the defaults with Isolated workers (**From your settings** disabled, with its reason); Git guard off, Sandbox off and **Skip permission prompts** (the extra warning line); the mode-reset line; Mine with **From your settings** chosen and the orchestration tools on (the consequence as a warning-toned line); and two Mine warnings with the changed items (3, 6, 7a, 7b, 11 and 12 in their variants). The older Mine frames now show item 7 split into 7a and 7b, and item 11. The leader form adds the note "The leader never edits or runs commands, so this applies to the workers."; the manual form does not. Forms that no longer fit the frame are drawn scrolled (`.fscroll`, `--scrolled`) to the part the caption names; the real form scrolls under its sticky footer.
- `running.html` and `manual.html`: the one header notice with differences (title "This orchestration changes Briareu's protections", warning dot), with one consequence line per high-impact difference in the order sandbox off, permission prompts skipped, git guard off, orchestration tools on. Strips for: Mine workers with two differences, both roles Mine with four, Isolated roles (no source sentence) with a difference that has no consequence line, and the info-only notice for comparison.
- `home.html`: an annotation of what a screen reader hears on rows with differences (the `.sr` text carries the notice's first line).
- `board.html`: a card with the **skips prompts** mark (open lock and words), next to the same card without it. The inspector's and the Graph node's mark belong to `run.js` and are not drawn.
- `states.html`: loading, the sandbox-unavailable line (Linux and Windows) with **Turn Briareu's sandbox off**, two core field errors, the `unsandboxed_mode` failure, the `guard_bypassed` text with its new sentence, the `orchestration_branch_moved` blocker, event rows tagged "outside the board" (with the tooltip drawn), and the changed files row with what is left out (a repository inside the worktree, a sandbox placeholder). The field error, failure, blocker and left-out texts are stand-ins; the app's `messages.ts` files hold the final ones. The difference labels ("Git remotes allowed", "Permission mode: your settings", "Skips permission prompts", "Orchestration tools on") are proposals.
- Each setting is a segmented radio group (`role="radiogroup"`, the segments `role="radio"` with `aria-checked`) with the one-line consequence of every value under it, the current one highlighted, as in **Agent configuration**. The consequence lines are the copy of Design 9.
- No new token and no new measure. New classes: `.adv`, `.adv-top`, `.adv-head`, `.adv-sum`, `.adv-body` (a `.group` panel), `.adv-why`, `.adv-line`, `.hnotice .clines`, `.card .mk` and `.ev .tag.out`; `.cfg-hints p.warn` is the warning-toned current consequence, and `.seg > [aria-checked="true"]` is now in the base segmented rule.

## Map and Services (addendum 2026-12-03)

Plans: `docs/features/map-view/plan.md` and `docs/features/services-view/plan.md`. Both are proposals (entries 27 to 35 of the index, tagged Proposal). The scene came from the claude.ai artifact "Briareu: Mapa com robôs" (2026-12-03), rebuilt on `app.css` and `proto.js` and translated to English. It uses the Quiet palette, not the artifact's brand palette.

### Screens

- `map.html`: the Map of the running leader orchestration (robots on rings by dependency, the limits as a wall, Live and Replay, Puppeteer and Quiet, the event dock, the worker panel). Below the first frame, two sheet frames: the robots by state, and the "where it fits" table that links to the other screens.
- `plan-map.html`, `replan-map.html`, `summary-map.html`, `completed-map.html`: the Map at plan review, replan review, the final summary and a completed run. `manual-map.html`: the manual orchestration (four workers on one ring, no leader).
- `services.html`: the host page, reached from the new sidebar row **Services** under Home (rendered by `proto.js`, `data-selected="services"`). `services-repo.html`: the Services view inside the leader orchestration, filtered by the sales repository.

### Navigation added to existing screens

- Running, Board and Activity: the view tabs are now Graph, Board, Activity, Map (`map.html`) and Services (`services-repo.html`).
- `plan.html` and `replan.html`: a List | Map segmented control. `summary.html`: Summary | Map in every frame. `completed.html`: Overview | Map, and a "Replay it on the map" link (`completed-map.html#mode=replay&t=0`). `manual.html`: the view tabs are links, Board | Map.
- Board and Activity load `run.js` too: Board cards carry `data-id` and select the worker, the panel is rendered by `run.js` and the dock sits under the lanes. Activity has the dock under the timeline and the panel opens on the right when a row is chosen.

### The run engine (`assets/run.js`)

One plain script (no modules, works from `file://`) for the Map (three.js 3D, with an SVG fallback when WebGL is unavailable), the worker panel (the same markup as the app's 440px inspector: status box, facts, tabs Events, Raw and Files), the event dock (newest first, a filter chip per kind, a row opens its worker) and Services (host or container panel, Map or List).

A screen declares its scene on `<body data-scene>`: `live`, `plan`, `replan`, `final`, `manual` or `services`. Optional `data-sel` is the default selected worker id, or `none`; `data-repo` filters Services by repository. The script draws only the parts whose element ids exist; a missing part becomes a detached element. Frames that use it carry `class="q run"`.

The story data (workers, events and timelines) lives in the `SCENES` object near the top of `run.js`:

| Scene | Moment |
|---|---|
| `live` | 13:20 to 13:35: plan v2 approved at 13:25, s1 applied at 13:31, s3 asks at 13:32:30 |
| `replan` | 13:41:40: the leader's change, s3 brief changed and s5 added |
| `final` | to 14:00: every subtask accepted |
| `plan` | 13:23: every subtask queued, before approval |
| `manual` | 13:50:58 to 13:57:03: m1 to m4, 2 at a time, no budget |
| `services` | the hosts and containers; no workers or events |

**View state is in the URL hash**, so Back, Forward, reload and links land on the same state. Defaults are omitted.

| Key | Meaning |
|---|---|
| `w` | Selected worker, or `none` |
| `tab` | Panel tab: `events`, `raw`, `files` |
| `mode=replay`, `t` | Replay, and seconds from the scene start |
| `off` | Hidden event kinds, comma separated |
| `style=quiet` | Quiet style (Puppeteer is the default) |
| `host`, `view=list`, `repo` (0 or 1), `c`, `ctab` | Services: host, List view, repository filter, container (or `none`), panel tab (`status`, `logs`, `details`) |

It uses fragment navigation (`location.hash`, `location.replace`) because `pushState` is refused on `file://`. Switching view (Board, Activity, Map, and the manual Board and Map links) carries the selected worker as `#w=`. Examples: `map.html#w=s2&tab=files`, `map.html#mode=replay&t=650`, `services.html#c=worker-1&ctab=logs`.

**Robots elsewhere.** `<span class="robot" data-robot="waiting" data-size="44" data-leader></span>` is drawn by `run.js` (decorative, `aria-hidden`; `data-leader` draws the leader). It replaces the Dot on Home (Needs you: waiting, hand raised), Settings: Integrations and Connect your agents (Claude Code signed in is succeeded, Codex and Gemini not installed are cancelled; git and the local model server keep their Dot) and Settings: Defaults (the leader robot on Leader, a worker on Worker model).

### Map controls

- Drag rotates and tilts, scroll zooms, double-click, **Reset view** or key `0` resets. Right-drag, Shift-drag, two fingers or Shift plus the arrow keys move the view sideways without turning (3D: kept within 360 units of the disc centre; SVG: within half the view).
- **Live** and **Replay** (labelled Final on the summary and completed maps); **Puppeteer** and **Quiet** style. The manual map has no style switch: no leader, no puppeteer.
- **Puppeteer arms.** The leader has one arm per agent up to 4 agents (fewer than 4 agents: one arm each). 5 to 16 agents share 4 arms, and a new arm appears only once every arm holds 4 (17 agents: 5 arms). In Services the host has one arm per 4 containers (3 containers: 1 arm; 5: 2 arms; none: no arm). Agents or containers are split in order around the robot, and each arm aims at the middle of its items.

### Tokens and classes

At the end of `app.css`, marked PROPOSED until the user approves them: `--map-plane`, `--map-grid`, `--map-ped`, `--map-ped-side`, `--map-visor`, `--map-robot`, `--map-edge`, `--map-halo`, `--map-stage`, `--map-stage-edge` and `--map-stage-text`, with dark and light values (the Puppeteer stage is dark in both themes). `.q.run` aliases them, and the colors the scene code reads, to the existing tokens (`--ink`, `--plane`, `--running` and so on).

Component classes: `.mbody`, `.mapwrap`, `.m-tool`, `.m-toolbar`, `.fig`, `.bot`, `.m-tag`, `.legend`, `.m-hint`, `.m-dot` (the full Dot set: shape says the state, color repeats it), `.m-sw`, the robot parts, `.insp` (the Services panel, 440px), `.dock` (160px), `.m-chip`, `.m-sheet`, `.m-card`, `.fit` and `.robot`.

## Proposals

Marked "Proposal" in the index and on the screen. They are not planned yet: Home, Home first run, Usage, and the Settings screens (the manual theme choice, the defaults, the worktree cleanup on Storage). Language, notifications and About are decided.

The first-run and profile screens are proposals for local profiles (`PRD.md` O31, planned after phase 2a): there is no account, no server and no password, because a profile is not a security boundary. `integrations` follows `PRD.md` O30 (phase 2b): Briareu detects each agent CLI and shows its sign-in and usage but never stores credentials. Codex, the Gemini CLI, local models and MCP knowledge sources (`docs/concepts/context-providers.md`) carry their phase on the screen.

**Settings split.** Integrations is what Briareu connects to (agent CLIs, local models, knowledge sources). Defaults (`settings-agents.html`, the file name is kept) is what a new orchestration starts with: leader, models, parallel limit, commands. The detection list lives only in Integrations, and Defaults links to it.

## Rules for editing

- Change tokens and components in `app.css`, never with a one-off color or size in a screen. Both themes must keep text at 4.5:1 or better.
- Use real `<a href>` for anything that navigates, styled like the button, tab, tile or card it stands in for. Everything else is a `<button>`. Icon-only controls need an `aria-label` and decorative SVG needs `aria-hidden`.
- Keep the story consistent: the same repository, branch, subtasks, costs and times in every screen.
- English copy, short and concrete. No em dash, use "-". No network resources: no CDN, no remote fonts.
- A screen that shows the story's run (map, panel, dock, Services) loads `run.js` and its frame carries `class="q run"`; change the story in `SCENES`, not in the page. Load `assets/vendor/` only where a 3D map is drawn.
- New screen: copy a similar one, set `data-title` on `<body>` and the sidebar attributes, add it to `index.html` and link it from where a user would reach it. Check it in both themes at 1440 by 900.
- Do not copy code or look from other apps. The look is inspired by the principles of Alethe (AGPL), not its implementation.
