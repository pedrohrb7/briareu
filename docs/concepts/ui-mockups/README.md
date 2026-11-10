# Briareu UI prototype (direction 2)

The visual reference for the desktop app. Direction 2 ("quiet": dark by default with a light variant, surfaces separated by tone, state as a dot plus words, one indigo accent) was adopted on 2026-11-08 and is what spec steps 15b to 21 implement. It is plain HTML and CSS, with no React and no build step, so it can be opened, read and edited by anyone.

It stays the layout reference. Its colors are the Quiet theme of direction 2: since 2026-11-09 the app's default theme is Briareu (the brand palette), and `DESIGN_SYSTEM.md` holds both palettes (sections Brand and Themes). Fonts are global, so the prototype uses the app's UI face, Instrument Sans (it was Inter until 2026-11-09); its titles stay in that face rather than the app's display face.

The screens tell one story: the repository `/home/user/projects/sales`, base `main@4f2a91c`, the goal "Add a CSV export to the sales report" with subtasks s1 Export endpoint, s2 CSV formatter, s3 Export button, s4 Endpoint tests and s5 README section, plus a manual orchestration, "Rename the config keys".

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

`states.html` and `dialogs.html` are sheets, not app screens: they have no sidebar.

## Screens by group

| Group | Screens |
|---|---|
| Leader flow | `new`, `plan`, `running`, `board`, `activity`, `replan`, `summary`, `completed` |
| Manual flow | `new-manual`, `manual` |
| First run and profiles | `welcome` -> `profile-new` -> `onboarding-agents` -> `home-empty` -> `new`; `profiles` (startup picker, only with more than one profile); `settings-profile` |
| App | `home`, `home-empty`, `usage`, `settings`, `settings-agents` (Defaults), `integrations`, `settings-storage` |
| Sheets | `states`, `dialogs` |

The sidebar ends with a profile switcher (avatar and name, links to `profiles.html`). It always shows "Personal" in this story.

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
