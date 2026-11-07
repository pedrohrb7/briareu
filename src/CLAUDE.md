# CLAUDE.md - Orquestra frontend

Project-wide conventions are in the root `CLAUDE.md`; this file covers working in `src/`.

## Conventions

- `App.tsx` holds top-level providers and routing only. `pages/` compose components and wire data, with no heavy logic. Logic goes in `hooks/` or `lib/`, testable outside components.
- `ui/` = generic, reusable primitives with no business logic. `components/<feature>/` = feature-specific (board, graph, timeline, review). A component belongs in `ui/` only if a second feature would plausibly reuse it as-is. Folders are created when the first file needs them.
- Styling: CSS modules next to the component (`Name.module.css`). Design tokens live in the root `DESIGN_SYSTEM.md`, mirrored in `styles/tokens.css`. Never hardcode a one-off spacing, color or type value; add a token in both places. Light and dark themes come from `prefers-color-scheme`.
- Global state only for state that several unrelated screens need. Streams of worker events arrive from Tauri events; keep them in one store fed by the bridge, not in components.
- Types shared with Rust (events, commands) will be generated from the Rust code (decision pending in `OPEN_QUESTIONS.md`); never hand-write mirror types.
- TypeScript is strict, ESLint uses `strictTypeChecked`.
- The UI runs in the system WebView (WebKitGTK on Linux, WebKit on macOS, WebView2 on Windows), not Chrome: check layout in the real app (`npm run tauri dev`) before calling a visual change done.

## Testing

- Component and hook tests colocated (`*.test.tsx`), Vitest + Testing Library, run with `npm test`.
- End-to-end tests against the running desktop app are not set up yet; they will live in `test/e2e/` when the first real screen lands.
- Visual check in the real WebView without a desktop (needs `xorg-server-xvfb` and `ImageMagick`): start `Xvfb :99 -screen 0 1280x800x24 -nolisten tcp` and `npm run dev`, then run `DISPLAY=:99 WEBKIT_DISABLE_DMABUF_RENDERER=1 ./target/debug/orquestra-desktop` (add `GTK_THEME=Adwaita:dark` for the dark theme) and capture with `import -display :99 -window root shot.png`. Without a window manager the window fills the 1280x800 screen exactly.

## Gotchas

- Vite must stay on port 1420 (`strictPort`): `src-tauri/tauri.conf.json` points `devUrl` at it.
- The CSP in `tauri.conf.json` blocks remote content; images and fonts must be bundled.

## Reference

Root `DESIGN_SYSTEM.md` for tokens · Root `PRD.md` for product context · `design-system` skill for consistency, tokens and accessibility
