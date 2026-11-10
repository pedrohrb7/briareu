# Briareu brand and themes: technical design

- **Date:** 2026-11-09
- **Status:** Implemented (2026-11-09)
- **Related plan:** [`docs/plans/2026-11-09-briareu-theme-plan.md`](../plans/2026-11-09-briareu-theme-plan.md)

## Summary

The app takes the Briareu identity (symbol, app icon, fonts, voice) and gets two color themes, Briareu (default) and Quiet (today's palette), each in light and dark, chosen on a new Settings screen. Everything is frontend work except one Tauri command that sets the native window theme and shows the window.

| Layer | Path | Change |
| --- | --- | --- |
| Frontend | `src/` | Brand symbol in the sidebar; Instrument Sans and Bricolage Grotesque bundled; `tokens.css` split into four color blocks selected by `data-theme` and `data-mode` on `<html>`; the appearance choice (`lib/appearance.ts`, `hooks/AppearanceProvider.tsx`); the Settings view (`pages/SettingsPage.tsx`, `components/settings/`), a radio segmented control (`ui/Segmented.tsx`) and a sidebar row with `Ctrl+,`; the copy pass. |
| Boot script | `public/appearance-boot.js`, `index.html` | Applies the remembered choice before the first paint. |
| Desktop shell | `src-tauri/` | Command `set_window_theme` (native frame theme, and shows the window the first time); the window starts hidden; the app icon regenerated from the brand file. |
| Tooling | `scripts/check-tokens.js` | Mirror and contrast checks over the four combinations, plus the lightness separation of rule 12 for Briareu. |
| Docs | `DESIGN_SYSTEM.md`, `README.md`, `src/CLAUDE.md`, root `CLAUDE.md`, `docs/concepts/ui-mockups/README.md` | Principles 4, 7, 8; Brand and Themes sections; both palettes; the signature logo. |

## Background

This spec implements the approved plan: business rules 1 to 26, its edge cases and its screens. The rename (`docs/specs/2026-11-09-briareu-rename-design.md`) is done, so every name below is already Briareu. The six logo files are in `src/assets/brand/` with their checksums (exported from the brand artifact on 2026-11-09).

What the numbers and the code force. Every ratio below was computed with the formula of `scripts/check-tokens.js` (WCAG 2.x relative luminance) over the same pairs it checks; lightness and hue are CIELAB (D65); the color vision deficiency (CVD) simulation uses Machado et al. 2009 at full severity in linear RGB.

1. **The artifact's `argila` (`#b84a27`) cannot be the light-mode UI accent.** It reaches 4.53:1 on the page (`#f4efe6`) and less on anything darker: 4.30 on a sidebar tone, about 4.0 on a button tone. The product needs darker tones than the page (principle 1, surfaces separated by tone), and the accent is link text, selected border and the "needs you" words on those tones (4.5:1). So the light accent is a darker clay, `#a9451f` (4.67:1 on the button tone, white text on it 5.90:1). Dark mode keeps the artifact's `#e06a43`. The logo files keep `#b84a27` (rule 1). This changes one value of the plan's table (rule 10): open question 1.
2. **`ink-muted` (`#685e53`) sits near the AA floor.** As secondary text it gives 4.78:1 on the pressed-control tone, which leaves no room for a lighter tertiary text. The light ramp is therefore compressed (the pressed tone is `#e6dfd2`, not as dark as Quiet's step), and light tertiary text equals secondary. Dark keeps three ink levels. Open question 3.
3. **`argila` on `argila-soft` is 3.85:1 (light) and 3.99:1 (dark)**, as the artifact itself notes. `--color-accent-subtle` is used only as the text selection background (`global.css`). The selection now also sets the text to `--color-text-primary`, so accent text never sits on it, and the token check drops the pairs "accent on accent-subtle" and "secondary on accent-subtle" and keeps "primary on accent-subtle" (13.81:1 and 11.20:1). This also changes how a selection looks in Quiet: selected link or secondary text turns primary.
4. **Quiet does not meet rule 12 today.** Running and waiting differ by 0.6 L\* in light and 1.4 in dark; warning and danger by 1.5 in light; danger and accent by 0.8 in light. Rule 9 keeps Quiet's values exactly. The check enforces rule 12 for Briareu and reports Quiet's numbers without failing: open question 2.
5. **WebKitGTK takes `prefers-color-scheme` from the desktop portal.** Observed during the rename's WebView check (rename spec, addendum): with `GTK_THEME=Adwaita`, an empty `XDG_CONFIG_HOME` and in-memory gsettings, the page still rendered dark until the app ran on a private session bus. So an explicit Light or Dark cannot be produced by forcing the platform's preference and keeping only `prefers-color-scheme` rules in CSS. The frontend resolves the mode itself and marks `<html>` with it (section 3).
6. **The CSP blocks inline scripts** (`default-src 'self'`, no `script-src` in production). The code that applies the choice before the first paint is a separate file served from the app's own origin (section 6).
7. **Fonts.** `@fontsource-variable/instrument-sans` 5.3.0 and `@fontsource-variable/bricolage-grotesque` 5.3.0 (both OFL-1.1, published 2026-07-19, the same release line as Inter 5.3.0). Instrument Sans latin, weight axis 400 to 700, 30 KB; Bricolage Grotesque latin with optical size and weight, 77 KB. Both carry `tnum`, `case` and `zero` (read from their `GSUB` tables), so `.tabular` keeps working (principle 6).
8. **The WebView paints its default background before the page.** A dark choice can flash white between the window appearing and the first frame of the page. The window therefore starts hidden and is shown once the appearance is applied (section 6.5).

## Design

### 1. Brand assets

- **Sidebar symbol (rule 2).** `pages/AppShell.tsx`: the brand button keeps its place and its `onClick` (Home) and drops the "B" mark and the word: it holds `<img src={symbolUrl} alt="" width={20} height={20} />` (`import symbolUrl from "../assets/brand/briareu-simbolo.svg"`, bundled by Vite, allowed by `img-src 'self'`) and carries `aria-label="Briareu"`. At 20px the drawn symbol is 16.25px high (minimum 16). Its stem is 2.8px, so the clear space is 5.6px: the image itself leaves 1.9px above and below and 6.6px on the left, and the button's `--space-1` vertical and `--space-2` horizontal padding make up the rest. The `.mark` rule goes. The symbol is clay in every theme and mode (rule 1 and the Quiet edge case): from 3.50:1 (Briareu dark sidebar) to 4.60:1 (Quiet light sidebar), always above 3:1.
- **App icon (rule 3).** `npx tauri icon src/assets/brand/briareu-icone.svg -o src-tauri/icons`, then delete `src-tauri/icons/android/` and `src-tauri/icons/ios/`. `src-tauri/icons/app-icon.svg` is deleted: the brand file is the only source, so the icon can never drift from it. The root `CLAUDE.md` command changes to that path.
- **README (rule 4).** The `# Briareu` heading becomes a heading that holds the signature logo with a dark variant:

  ```html
  <h1>
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="src/assets/brand/briareu-assinatura-negativo.svg">
      <img alt="Briareu" src="src/assets/brand/briareu-assinatura.svg" height="48">
    </picture>
  </h1>
  ```

  48px keeps the signature above its 20px minimum, and the negative version brings its own obsidian block.

### 2. Fonts

- `package.json`: `@fontsource-variable/instrument-sans` and `@fontsource-variable/bricolage-grotesque` at `5.3.0`, installed with `--save-exact`. `@fontsource-variable/inter` is removed.
- `styles/global.css`: two `@font-face` rules in the existing style (latin subset, `woff2-variations`, `font-display: swap`, the same `unicode-range`): `"Instrument Sans Variable"` from `instrument-sans-latin-wght-normal.woff2` (`font-weight: 400 700`) and `"Bricolage Grotesque Variable"` from `bricolage-grotesque-latin-opsz-normal.woff2` (`font-weight: 200 800`). The Inter face goes. JetBrains Mono stays.
- `styles/tokens.css` and `DESIGN_SYSTEM.md`:
  - `--font-sans`: `"Instrument Sans Variable", system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif`.
  - New `--font-display`: `"Bricolage Grotesque Variable", "Instrument Sans Variable", system-ui, sans-serif`.
- **Display face (rule 5)**, `font-family: var(--font-display)` and `font-optical-sizing: auto` on exactly these classes: `HomePage.module.css` `.heading` (empty-state heading, 22px) and `.title` (page title), `NewOrchestrationPage.module.css` `.title` (form heading), `OrchestrationPage.module.css` and `board/OrchestrationHeader.module.css` titles (page titles), and the new `SettingsPage.module.css` `.title`. Nothing else: dialog and section titles, controls, labels and data stay in `--font-sans`.
- Sizes, weights and line heights do not change (rule 6). If the check of rule 7 (step 2) finds new truncation, the fallback is Instrument Sans's width axis: switch to `instrument-sans-latin-standard-normal.woff2` (weight and width) and set `font-stretch` just below 100% on the UI face, never a smaller size.

### 3. Token architecture

`styles/tokens.css` keeps every non-color token on `:root`. The color tokens (every `--color-*` and the two shadows) move into four blocks, one per combination:

```css
:root,
[data-theme="briareu"][data-mode="light"] { color-scheme: light; /* every color token */ }
[data-theme="briareu"][data-mode="dark"]  { color-scheme: dark;  /* every color token */ }
[data-theme="quiet"][data-mode="light"]   { color-scheme: light; /* today's light values */ }
[data-theme="quiet"][data-mode="dark"]    { color-scheme: dark;  /* today's dark values */ }
```

- `<html>` always carries both attributes (section 6). `:root` alone (no attributes) falls back to Briareu light, so a page that somehow missed the boot script is still readable.
- The selectors are not tied to `:root`, so any element can carry the attributes and its subtree takes that palette. The theme tiles use this for their previews (section 7.5).
- The `@media (prefers-color-scheme: dark)` block goes: the mode is resolved in script, once for the page. `prefers-reduced-motion` stays as it is.
- Every block defines the same set of color tokens (rule 8); the token check fails otherwise.
- No `color-mix()` and no `:has()` (principle 9): plain custom property overrides, supported by all three WebViews.
- `index.html` drops `<meta name="color-scheme">`: the boot script sets `color-scheme` on `<html>` before the first paint (section 6.3), so the canvas never starts in the other mode.
- `global.css`: `::selection { background: var(--color-accent-subtle); color: var(--color-text-primary); }` (Background, item 3).

### 4. The Briareu palette

Rule 10's table, with the change of Background item 1, plus the derived tokens. "Artifact" names the token of the brand artifact a value comes from; "derived" values are new, in the same warm ramp.

| Token | Light | Dark | Source |
| --- | --- | --- | --- |
| `--color-background` | `#f4efe6` | `#14110e` | artifact `surface` |
| `--color-sidebar` | `#efe9df` | `#191512` | derived, one step from the page |
| `--color-surface` | `#fbf8f2` | `#1e1a16` | artifact `surface-raised` |
| `--color-surface-raised` | `#ebe4d8` | `#27221d` | derived |
| `--color-surface-strong` | `#e6dfd2` | `#2f2923` | derived |
| `--color-surface-overlay` | `#fbf8f2` | `#27221d` | derived (light: the card tone, dark: one tone up, as in Quiet) |
| `--color-border-subtle` | `#ddd4c5` | `#3a322a` | artifact `line` |
| `--color-border-strong` | `#85796b` | `#857a6d` | derived |
| `--color-text-primary` | `#16120f` | `#f1ebe1` | artifact `ink` |
| `--color-text-secondary` | `#685e53` | `#a99e90` | artifact `ink-muted` |
| `--color-text-tertiary` | `#685e53` | `#9d9284` | derived (light equals secondary, Background item 2) |
| `--color-text-disabled` | `#a89d8f` | `#5f564c` | derived (exempt from contrast) |
| `--color-accent` | `#a9451f` | `#e06a43` | artifact `argila` (light darkened, Background item 1) |
| `--color-accent-hover` | `#8f3a1a` | `#ea8460` | derived |
| `--color-accent-subtle` | `#f2d9cc` | `#4a2618` | artifact `argila-soft` |
| `--color-text-on-accent` | `#ffffff` | `#1a0d07` | artifact `on-argila` |
| `--color-focus-ring` | `#a9451f` | `#e06a43` | the accent (rule 10) |
| `--color-running` | `#1f5c99` | `#7baee3` | artifact `egeu` |
| `--color-info` | `#5b2d70` | `#dcc0ea` | derived (waiting: plum, darker than running in light, lighter in dark) |
| `--color-success` | `#3f6b2e` | `#8ebb70` | artifact `oliva` |
| `--color-warning` | `#5b420f` | `#e2b04a` | derived (bronze in light, ochre in dark) |
| `--color-danger` | `#a3203a` | `#f27a8c` | artifact `alerta` |
| `--color-idle` | `#807467` | `#958a7c` | derived |
| `--color-running-halo` | `rgb(31 92 153 / 0.16)` | `rgb(123 174 227 / 0.18)` | running with alpha |
| `--color-added-subtle` | `rgb(63 107 46 / 0.1)` | `rgb(142 187 112 / 0.12)` | success with alpha |
| `--color-changed-subtle` | `rgb(176 128 32 / 0.1)` | `rgb(226 176 74 / 0.1)` | ochre with alpha |
| `--color-scrim` | `rgb(22 18 15 / 0.45)` | `rgb(10 8 6 / 0.7)` | `ink` / obsidian |
| `--shadow-md` | `0 4px 12px rgb(22 18 15 / 0.12), 0 1px 3px rgb(22 18 15 / 0.08)` | `0 4px 12px rgb(0 0 0 / 0.5), 0 1px 3px rgb(0 0 0 / 0.4)` | Quiet's, tinted with `ink` in light |
| `--shadow-lg` | `0 12px 32px rgb(22 18 15 / 0.18)` | `0 16px 40px rgb(0 0 0 / 0.6)` | as above |

Quiet is today's values, unchanged (rule 9).

Measured on this palette, over every pair `check-tokens.js` checks (after the change of Background item 3). Every pair passes. The lowest ratio per role:

| Role | Light | Dark |
| --- | --- | --- |
| Primary text | 13.81 (on accent-subtle) | 11.20 (on accent-subtle) |
| Secondary and tertiary text | 4.78 (on surface-strong) | 5.46 and 4.70 (on surface-strong) |
| State words: running, waiting, success, warning, danger | 5.20, 7.72, 4.73, 7.10, 5.61 | 6.16, 8.73, 6.49, 7.21, 5.43 |
| Accent text and selected border | 4.67 (on surface-raised) | 4.74 (on surface-overlay) |
| Focus ring (3:1) | 4.67 | 4.74 |
| Control border (3:1) | 3.36 | 3.75 |
| Idle ring (3:1) | 3.44 | 4.24 |
| Text on the accent fill | 5.90 | 5.71 |

Separation (rule 12), as differences in CIELAB lightness (ΔL\*) and hue, and the smallest color difference (ΔE76) between the two colors under protanopia, deuteranopia and tritanopia:

| Pair | Light ΔL\* | Dark ΔL\* | Hue apart | Smallest ΔE76 under CVD |
| --- | --- | --- | --- | --- |
| Running and waiting | 10.8 | 11.7 | 43° and 51° | 14.6 and 13.8 |
| Warning and danger | 6.4 | 9.1 | 61° and 68° | 12.6 and 28.8 |
| Warning and accent | 12.6 | 16.1 | 34° and 37° | 8.5 and 17.6 |
| Danger and accent | 6.2 | 6.9 | 27° and 31° | 9.3 and 12.6 |

The dots keep their shapes and the words, so color is never the only cue (principle 2).

### 5. Token check (`scripts/check-tokens.js`)

- **Parsing.** `:root` gives the non-color tokens; each of the four selector blocks gives a color map. Each block must define the same color token set, and no color token may appear on `:root` outside the first block.
- **Mirror.** A color token's row in `DESIGN_SYSTEM.md` has four value cells in a fixed order: Briareu light, Briareu dark, Quiet light, Quiet dark. Other tokens keep one value cell. Both directions are checked, as today.
- **Contrast.** The current pair list (minus the two selection pairs, Background item 3), run for each of the four combinations. `--table` prints one column per combination.
- **Separation (rule 12).** For Briareu, light and dark: ΔL\* of at least 6 between running and info, warning and danger, warning and accent, danger and accent; hue at least 20° apart between running and info. Quiet's values are printed and not enforced (open question 2).
- The summary line names the number of tokens, contrast checks and separation checks.

### 6. Appearance

#### 6.1 The choice

`src/lib/appearance.ts` (no React, no copy):

```ts
export type ThemeName = "briareu" | "quiet";
export type Mode = "system" | "light" | "dark";
export type ResolvedMode = "light" | "dark";
export interface Appearance { theme: ThemeName; mode: Mode }

export const APPEARANCE_KEY = "briareu.appearance";
export const DEFAULT_APPEARANCE: Appearance = { theme: "briareu", mode: "system" };

export function parseAppearance(raw: string | null): Appearance;   // invalid or unknown: the defaults (rule 19)
export function serializeAppearance(value: Appearance): string;    // {"v":1,"theme":...,"mode":...}
export function resolveMode(mode: Mode, systemDark: boolean): ResolvedMode;
export function applyAppearance(root: HTMLElement, theme: ThemeName, resolved: ResolvedMode): void;
  // sets data-theme, data-mode and style.colorScheme
```

The stored value is `{"v":1,"theme":"briareu","mode":"system"}` under `briareu.appearance` in the WebView's `localStorage`. Anything else (missing, not JSON, another `v`, an unknown theme or mode) means the defaults, as a whole, with no error shown (rule 19). It lives in the WebView's data under the bundle identifier, so it belongs to this machine and this app; the CLI never sees it, and a future web client keeps its own in the browser (rule 18).

#### 6.2 Boot script

`public/appearance-boot.js`, a classic script referenced first in `<head>`: `<script src="/appearance-boot.js"></script>`. Vite copies `public/` to the root of `dist`, and the CSP allows it (same origin). It runs before the body is parsed, so before the first paint (rule 17):

```js
// Applies the remembered appearance before the first paint. Mirrors parseAppearance, resolveMode
// and applyAppearance in src/lib/appearance.ts; src/lib/appearanceBoot.test.ts keeps them equal.
(function () {
  var theme = "briareu", mode = "system";
  try {
    var saved = JSON.parse(localStorage.getItem("briareu.appearance") || "null");
    if (saved && saved.v === 1 && (saved.theme === "briareu" || saved.theme === "quiet") &&
        (saved.mode === "system" || saved.mode === "light" || saved.mode === "dark")) {
      theme = saved.theme; mode = saved.mode;
    }
  } catch (e) { /* unreadable storage: the defaults */ }
  var dark = mode === "dark" || (mode === "system" && window.matchMedia("(prefers-color-scheme: dark)").matches);
  var root = document.documentElement;
  root.setAttribute("data-theme", theme);
  root.setAttribute("data-mode", dark ? "dark" : "light");
  root.style.colorScheme = dark ? "dark" : "light";
})();
```

It is the only logic outside `src/`, so it stays this small. A contract test runs it in jsdom against `parseAppearance`, `resolveMode` and `applyAppearance` over a table of stored values and system modes (section Testing). `eslint.config.js` gives `public/**/*.js` browser globals, as it does for `docs/**/*.js`.

#### 6.3 Provider

`src/hooks/AppearanceProvider.tsx` and `src/hooks/useAppearance.ts` (a context, like the app store's). `App.tsx` wraps everything in `<AppearanceProvider host={transport}>`, where `host` is the `Transport` (tests inject the fake one).

- **State:** `{ theme, mode, resolved }`, read at mount with `parseAppearance(localStorage)` and `matchMedia`, so it agrees with what the boot script applied.
- **`setTheme(theme)` and `setMode(mode)`:** compute the new `resolved`, call `applyAppearance` on `document.documentElement` at once in the event handler (rule 16: no wait for a render, no transition: no token property is transitioned, and `color-scheme` switches instantly), write `serializeAppearance` to storage (a throwing `setItem` is ignored: the choice still applies for this session), update the state, and on a mode change call `host.setWindowTheme(mode === "system" ? null : mode)`.
- **System mode (rule 15):** a `change` listener on `matchMedia("(prefers-color-scheme: dark)")`, active only while the mode is `system`, re-applies the resolved mode live. Light and Dark ignore it.
- **Startup:** after the first render, `host.setWindowTheme(...)` with the stored mode. This also shows the window (6.5).
- Open dialogs, toasts, the inspector and logs need nothing: they read tokens from `<html>`.

#### 6.4 Transport

`src/lib/transport.ts` gains a host method next to `pickDirectory` and `notifyUser`:

```ts
/**
 * Sets the native window's theme (`null`: follow the system) and shows the window if it is still
 * hidden. Best effort: resolves even where the host has no native frame.
 */
setWindowTheme(theme: "light" | "dark" | null): Promise<void>;
```

`src/lib/bridge.ts` invokes `set_window_theme` with `{ theme }`. `src/test/fakeTransport.ts` records the calls. A future web transport resolves without doing anything.

#### 6.5 Desktop shell

- `src-tauri/src/commands.rs`: `set_window_theme(window: WebviewWindow, theme: Option<WindowTheme>)`, where `WindowTheme` is a two-value enum (`light`, `dark`, serde lowercase) mapped to `tauri::Theme`. It calls `window.set_theme(...)` (rule 20; on Linux the frame follows GTK and may not change, as the plan's edge case accepts) and then `window.show()` if the window is not visible yet. Errors are logged, never returned: the frontend cannot do anything about them.
- `build.rs` lists the command; `capabilities/default.json` grants `allow-set-window-theme`.
- `tauri.conf.json`: the main window gets `"visible": false`. `lib.rs` starts a 3-second timer at setup that shows the window if the frontend has not, so a frontend that fails to start can never leave an invisible app.
- The "cannot start" dialogs of `lib.rs` are native dialogs shown before the core opens; they do not depend on the window being visible.

### 7. Settings screen

#### 7.1 View and navigation

- `lib/appState.ts`: `View` gains `{ kind: "settings" }`. `App.tsx` `CurrentView` renders `<SettingsPage />` for it.
- **Sidebar (rule 21):** `AppShell.tsx` adds a `navItem` button after `.listArea` (which grows, so the row sits at the bottom) and before the "workers running" line, as the prototype orders them: `SettingsIcon` (new in `ui/icons.tsx`, a gear in the same thin line style as the other icons) and "Settings", `aria-current="page"` while the view is open, `aria-keyshortcuts` set to the shortcut.
- **Shortcut (rule 21):** `hooks/useSettingsShortcut.ts`, used by `AppShell`. One `keydown` listener on `window`: `,` with `metaKey` on macOS (`navigator.userAgent` contains `Mac`) or `ctrlKey` elsewhere, and no other modifier, opens Settings and prevents the default. It does nothing while an in-app modal is open (`[aria-modal="true"]` in the document). Settings stays reachable without it.

#### 7.2 Page

`pages/SettingsPage.tsx` and `SettingsPage.module.css`, in Home's page frame (the `.header` padding and the `.title` style, display face). Content is one column of `--measure-form-compact` (640px), which fits the 960x600 window: the main area is 712px wide and the frame's side padding totals 48px (rule 24).

```
Settings                                            page title, h1
APPEARANCE                                          section label (.label), h2
+-----------------------------------------------+   group: --color-surface, --radius-xl
| Theme                                         |
| [ preview      ]  [ preview      ]            |   two tiles, radiogroup
| Briareu           Quiet                       |
| Warm clay and ... Neutral grays ...           |
|-----------------------------------------------|   hairline (--color-border-subtle)
| Mode                          [System|Light|Dark]   radio segmented control
| System follows your operating system.        |
+-----------------------------------------------+
```

There is no Save button: every change applies and is kept at once.

#### 7.3 Copy

`components/settings/messages.ts` (whole sentences, ready for O25):

| Key | Text |
| --- | --- |
| Page title, sidebar row | Settings |
| Section label | Appearance |
| Theme label | Theme |
| Briareu tile | Briareu; "Warm clay and marble, the brand palette." |
| Quiet tile | Quiet; "Neutral grays with an indigo accent." |
| Mode label | Mode |
| Mode options | System, Light, Dark |
| Mode hint | System follows your operating system. |

#### 7.4 Radio controls (rule 23)

- `ui/useRovingRadio.ts`: the WAI-ARIA radio group keyboard model for a list of options: one tab stop (the checked option), Left and Up select the previous, Right and Down the next (wrapping), Home and End the first and last, Space selects the focused one. Selection follows focus, so the change applies as the user moves.
- `ui/Segmented.tsx`: a generic segmented control with radio semantics (`role="radiogroup"` with `aria-labelledby`, `role="radio"` buttons with `aria-checked`), on `--color-background` inside a group, `--radius-lg`, the checked segment on `--color-surface-strong` with primary text, as the prototype's `.seg`. It does not replace the view tabs (`aria-pressed`), which are navigation.
- `components/settings/ThemePicker.tsx`: the two tiles as one radio group (`aria-labelledby` the Theme label), each tile a `role="radio"` button with `aria-checked`, its name as the accessible name and its description linked with `aria-describedby`. The checked tile gets the accent border, as a selected card does (every tile has a transparent `--border-width` border, so nothing shifts).

#### 7.5 Theme preview (rule 22)

`components/settings/ThemePreview.tsx`, decorative (`aria-hidden="true"`), `--size-theme-preview` high (new layout token, 76px), `--radius-lg`. The wrapper carries `data-theme="<the tile's theme>"` and `data-mode="<the current resolved mode>"`, so everything inside draws with that palette (section 3):

- a sidebar strip (`--space-10` wide, `--color-sidebar`) with two short bars in `--color-surface-raised`;
- on `--color-background`, a card (`--color-surface`, `--radius-md`) with a text bar in `--color-text-secondary`;
- an accent pill in `--color-accent`, the shape of a small primary button;
- three real `Dot`s: running, succeeded, failed.

#### 7.6 Layout tokens

New in `tokens.css` and `DESIGN_SYSTEM.md`: `--font-display` (section 2) and `--size-theme-preview` (`76px`). The rest uses existing tokens.

### 8. Copy pass (rules 25 and 26)

A search over `src/` found no exclamation marks, no emoji and no Title Case labels by pattern. The pass reviews by hand the nine message files (`pages/shell.messages.ts`, `pages/home.messages.ts`, `components/*/messages.ts`) and the JSX text of `pages/` and `components/` against the voice rules: sentence case, the verb first in actions, no emoji or exclamation marks, uppercase only in section labels (CSS), the name written "Briareu", and no myth reference on working screens. Each change updates its test. The slogan appears nowhere in the app.

### 9. Docs

- `DESIGN_SYSTEM.md`:
  - Principle 4 becomes "One accent per theme"; principle 7 names the new fonts; principle 8 becomes "Light and dark follow the system or the user's choice".
  - A **Brand** section: the six files, which one goes where, the clear space and minimum sizes, "never recolored", the symbol in the sidebar, the app icon and its regeneration command.
  - A **Themes** section: Briareu (default) and Quiet, the attribute mechanism, the boot script, how to add a color token (four values, both files), and the separation rule with its thresholds.
  - Every color table gets the four value columns; Typography gets `--font-display` and the display face's three uses.
  - The Contrast table is regenerated with `npm run check:tokens -- --table`.
  - Differences from the prototype: Settings is built with Appearance only and no sub-navigation; its theme row is the plan's Theme tiles and Mode control; the sidebar row uses a gear (the prototype draws sliders); the Quiet palette is the prototype's.
- `docs/concepts/ui-mockups/README.md`: its colors are the Quiet theme; `DESIGN_SYSTEM.md` holds both palettes.
- `src/CLAUDE.md`: fonts (Instrument Sans, Bricolage Grotesque for the display face, JetBrains Mono), themes from `data-theme` and `data-mode` (not `prefers-color-scheme`), and the visual check over two themes. Root `CLAUDE.md`: the icon command.
- `README.md`: the logo (section 1).

## Alternatives considered

- **Keep `prefers-color-scheme` in CSS and force the platform preference** (`window.set_theme` for Light and Dark, `None` for System). One less mechanism, but WebKitGTK reads the portal's preference (Background item 5), so a forced mode would not reach the page on Linux, and there is no way to scope it to a preview tile.
- **Store the choice in a file through a Tauri command.** Rust would know the mode before creating the window, so the frame would be right from the start. But the frontend would need the value synchronously before the first paint (an injected initialization script), and the future web client would need a second path. `localStorage` with a boot script works the same in both.
- **Store it in the core.** The CLI has no use for it and it is not product data (rule 18).
- **A second accent token (`--color-accent-fill` at `#b84a27`, `--color-accent` darker)** to keep the exact brand clay on the primary button. Every component that uses the accent would need to pick one of the two, in both themes, for a difference most people would not see. Open question 1 keeps it as the alternative.
- **Keep the WebView visible from the start.** Simpler, but a dark choice shows the WebView's default white, and the frame starts in the system mode on macOS and Windows.
- **A palette generator (one hue, computed ramps).** The plan fixes most values from the artifact; the derived ones are few and are checked by the script.

## Trade-offs

- The light-mode UI accent is not the logo's clay, but a darker step of it. The brand color stays exact in the logo, the symbol and the app icon.
- Briareu light has two levels of ink instead of three.
- The window appears about one frame of React later than today. A 3-second fallback covers a frontend that never starts.
- The choice lives in WebView storage: clearing the app's WebView data resets it to the defaults (rule 19), and the dev server (`localhost:1420`) and the built app keep separate choices.
- Selected text is always primary text, in both themes.
- Two more font files in the bundle (107 KB together) and one less (Inter, 48 KB).

## Testing

Tests first, per file:

| File | Cases |
| --- | --- |
| `lib/appearance.test.ts` | Parse: valid, missing, not JSON, `v` 2, unknown theme, unknown mode, extra fields: defaults as a whole where invalid. Serialize round trip. `resolveMode` for the six combinations. `applyAppearance` sets both attributes and `colorScheme`. |
| `lib/appearanceBoot.test.ts` | Runs `public/appearance-boot.js` in jsdom for each stored value of the table above and each system mode (stubbed `matchMedia`), and for a throwing `localStorage`: the attributes equal what `applyAppearance(resolveMode(parseAppearance(...)))` gives. |
| `hooks/AppearanceProvider.test.tsx` | A theme change sets `data-theme` before the next render and stores it; a mode change does the same and calls `setWindowTheme` (`null` for System); startup calls `setWindowTheme` once with the stored mode; System follows a `matchMedia` change, Light and Dark ignore it; a throwing `setItem` still applies the choice and shows nothing. |
| `ui/Segmented.test.tsx` | Radio roles and names, one tab stop, arrows wrap and select, Home and End, Space. |
| `components/settings/ThemePicker.test.tsx` | Radio semantics; arrows switch the theme; the checked tile; each preview carries its tile's theme and the current resolved mode. |
| `pages/SettingsPage.test.tsx` | Title, label, tiles, mode and hint; choosing Quiet and Light updates `<html>`; nothing to save. |
| `pages/HomePage.test.tsx` (shell) | The brand button is named "Briareu" and shows the symbol; the Settings row opens Settings and is current there; `Ctrl+,` opens Settings, `Cmd+,` on macOS, neither while a modal is open. |
| `src-tauri/src/commands.rs` | `WindowTheme` deserializes `"light"` and `"dark"` and maps to `tauri::Theme`; `null` maps to `None`. |
| `scripts/check-tokens.js` | Runs in `npm run lint`: mirror over four combinations, contrast, separation. |

Rule coverage:

| Rule | Proved by |
| --- | --- |
| 1, 3, 4 | Checksums of `src/assets/brand/` (README there); icons regenerated from that file; README rendered on GitHub in both modes |
| 2 | Shell test; WebView check |
| 5, 6, 7 | Display face only on the listed classes (review); WebView check of rule 7 in step 2 |
| 8, 9, 10, 13 | `check-tokens.js` (four blocks, mirror, contrast); Quiet's block compared with today's values |
| 11 | Review of accent uses; no component uses the accent for an error |
| 12 | `check-tokens.js` separation; CVD screenshots in Verification |
| 14 to 19 | `appearance`, boot and provider tests; first-frame check in Verification |
| 20 | Command test; frame checked on Linux (GTK) in Verification |
| 21 to 24 | Settings, shell, segmented and picker tests; 960x600 capture |
| 25, 26 | Copy pass review |

## Implementation order

1. **Brand assets.** (done) Stack: frontend-react. Files: `src/pages/AppShell.{tsx,module.css}`, `src-tauri/icons/` (regenerated, `app-icon.svg` deleted), `README.md`, root `CLAUDE.md`. Depends on: none. Done when: shell tests pass; the icons come from `briareu-icone.svg`; the symbol shows in the WebView at 20px with its clear space.
2. **Fonts.** (done) Stack: frontend-react. Files: `package.json`, `package-lock.json` (by npm), `src/styles/{global.css,tokens.css}`, the five heading classes, `DESIGN_SYSTEM.md` Typography. Depends on: none. Done when: lint and tests pass; screenshots of every screen at 960x600 and 1440x900 with Inter (before) and Instrument Sans (after) show no new truncation or wrapping (rule 7), or the width fallback of section 2 is applied and documented.
3. **Palette and token architecture.** (done; the dot and CVD captures run in step 7, once both modes render) Stack: frontend-react. Files: `src/styles/tokens.css`, `src/styles/global.css` (selection), `scripts/check-tokens.js`, `DESIGN_SYSTEM.md` (color tables, Contrast). Depends on: 2. Done when: `npm run check:tokens` passes over four combinations with the separation check; Quiet's values are byte-for-byte today's; the board's dots captured side by side in both Briareu modes and through the three CVD simulations look distinct.
4. **Theme and mode switching.** (done) Stack: frontend-react, backend-rust (shell). Files: `src/lib/appearance.ts`, `public/appearance-boot.js`, `index.html`, `src/hooks/{AppearanceProvider.tsx,useAppearance.ts}`, `src/App.tsx`, `src/lib/{transport.ts,bridge.ts}`, `src/test/fakeTransport.ts`, `eslint.config.js`, `src-tauri/{build.rs,tauri.conf.json,capabilities/default.json,src/commands.rs,src/lib.rs}`. Depends on: 3. Done when: the tests of section Testing for these files pass; `cargo clippy -p briareu-desktop` is clean; the first-frame check passes.
5. **Settings screen.** (done) Stack: frontend-react. Files: `src/lib/appState.ts`, `src/pages/SettingsPage.{tsx,module.css}`, `src/components/settings/`, `src/ui/{Segmented.tsx,Segmented.module.css,useRovingRadio.ts,icons.tsx}`, `src/hooks/useSettingsShortcut.ts`, `src/pages/AppShell.{tsx,module.css}`, `src/styles/tokens.css` and `DESIGN_SYSTEM.md` (`--size-theme-preview`). Depends on: 4. Done when: the tests pass; Settings works by mouse and keyboard in the WebView at both sizes.
6. **Copy pass and docs.** (done) Stack: frontend-react, docs. Files: section 8, section 9. Depends on: 5. Done when: the review is done with tests updated, and the docs of section 9 are written.
7. **Visual check.** (done) Stack: frontend-react. Depends on: 6. Done when: Verification passes, and any visual problem caused by this delivery is fixed (older ones go to `docs/backlog/bugs/`).

## Verification

Commands (all green):

```
cargo fmt --all --check
npm run lint && npm run typecheck && npm test && npm run build
cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings
cargo test -p briareu-desktop --locked
sha256sum src/assets/brand/*.svg   # equal to the list in src/assets/brand/README.md
```

In the real WebView (Xvfb, as in `src/CLAUDE.md`), scripted:

1. **The matrix.** Every screen (Home empty, Home with orchestrations, New with a leader, New manual, an orchestration's board, activity and inspector, plan review and replan, the final summary, a dialog, a toast, Settings) in Briareu and Quiet, light and dark, at 1440x900 and 960x600. The theme and mode are chosen through the Settings screen with the keyboard (XTest key events: `Ctrl+,`, then the arrows), which also exercises rules 21 and 23. Pixel-level review of each capture; Quiet compared with captures of the previous build.
2. **First frame (rule 17).** With Quiet and Light stored while the system prefers dark, start the app and capture every 100 ms from the window's first map for 2 seconds: every frame shows Quiet light (sampled sidebar and page colors), none shows white or the default theme. Repeat with Briareu and Dark.
3. **Restart (rule 17).** The choice survives a restart; a corrupted stored value (written through the WebView's storage by a test build, or by clearing the app's WebView data) starts with the defaults and no error.
4. **System mode (rule 15).** With System chosen, switch the platform's preference while the app runs (a private session bus with a portal stub, or the desktop's setting on a real session): the app follows without a reload; with Light or Dark chosen it does not.
5. **Frame (rule 20).** Where the platform allows it (macOS, Windows), the title bar follows the chosen mode; on Linux, note what GTK does.
6. **Dots (rule 12).** The board with every state, both Briareu modes, run through protanopia, deuteranopia and tritanopia simulations (ImageMagick color matrix): the states stay apart by shape and lightness.

## Open questions

**Decided at approval (2026-11-09):** Pedro accepted the three recommendations: the light accent is `#a9451f`, rule 12 is enforced for Briareu only (Quiet reported, rule 9 wins), and Briareu light has two ink levels.

1. **Light accent `#a9451f` instead of `#b84a27`** (plan rule 10). Recommendation: accept. The artifact's clay fails 4.5:1 on every tone darker than the page, which the product needs for buttons and the sidebar. Alternative: two accent tokens, the exact clay for fills and the darker one for text, borders and dots.
2. **Rule 12 for Quiet.** Quiet does not separate running from waiting, or warning from danger, by lightness today, and rule 9 keeps its values exactly. Recommendation: rule 9 wins; the check enforces rule 12 for Briareu and reports Quiet's numbers. Alternative: change Quiet's `info` and `warning`, which breaks rule 9.
3. **Two ink levels in Briareu light** (tertiary equals secondary). Recommendation: accept, it follows the artifact. Alternative: a darker secondary than `ink-muted`, so tertiary can stay lighter.

The plan's own open questions (appearance per profile with O31, the half-ring graphic in empty states) stay in the plan.

## Addendum 2026-11-09: implementation of steps 1 to 7

- **All steps done.** Checks green: `cargo fmt --all --check`, `npm run lint` (157 tokens mirrored, 288 contrast checks, 8 separation checks), `npm run typecheck`, `npm test` (653 tests), `npm run build` (the built `index.html` keeps the classic boot script and `dist/` holds `appearance-boot.js`), `cargo clippy -p briareu-desktop` and its 23 tests, the logo checksums.
- **Symbol (step 1).** 24px box instead of 20px (the drawn symbol is 19.5px high), with `--space-0` vertical and `--space-px` left padding: the brand row stays 28px high and the stem lines up with the nav icons below (measured in the WebView). Vite inlines the SVG as a `data:` URI (allowed by `img-src`).
- **Separators (step 2).** Instrument Sans has a narrower word space than Inter (2 to 3px against 4 to 5px at 12px, measured), which crowded the `·` in metadata lines. Inline facts now join with `SEPARATOR` (`lib/format.ts`: a middle dot between U+2004 three-per-em spaces) in board, plan, worker, activity and Needs you strings. A global `word-spacing` was rejected: it would also widen mono text and break aligned log columns. Rule 7 checked on six screens at both sizes: the same or more text shows everywhere.
- **Appearance (step 4).** Applied in a layout effect (before the browser paints the update) rather than in the event handler; the platform's preference comes from `useSyncExternalStore` on the media query. The boot script's contract test runs it with `node:vm`. First frame checked in the WebView, system dark and light: frames go from no window straight to Briareu, never white. The 3-second fallback shows the window when no frontend loads.
- **Moved to step 7:** the dot captures and CVD simulation of step 3 (they need both modes, which step 4 brought), and the first-frame check with a stored non-default choice (it needs the Settings screen).
- **No fade on a switch (step 5, found while building it).** Button, Switch, Tabs and the sidebar rows transition their colors on hover, so a theme switch would have faded them for 100ms against rule 16. The provider sets `data-switching` on `<html>` for the frame of a change and `global.css` turns every transition off under it.
- **Settings (step 5).** As designed, plus: the test render helper (`src/test/render.tsx`) wraps the appearance provider like the app; each theme preview has an inset hairline in its own palette, because in Briareu dark its page tone equals the tile's and its edges disappeared; tiles take their accessible name from the theme's name only (`aria-labelledby`). Checked in the WebView with mouse and keys (XTest): Quiet, then Light with the system dark, ArrowLeft to System, ArrowRight to Light, each landing on the expected colors.
- **Copy pass (step 6).** A review of the 10 message files (319 strings) found nothing against the voice rules: sentence case everywhere, actions start with a verb; "Leader activity" stays a noun because it is a view toggle (`aria-current`), not an action. No test changed.
- **Prototype font (step 6).** `docs/concepts/ui-mockups/assets/app.css` and `proto.css` loaded Inter from `node_modules`, which this delivery removed; they now use Instrument Sans (fonts are global), and the prototype's README says its colors are the Quiet theme.
- **Visual check (step 7).** In the real WebView, every screen (Home empty and with data, New with a leader and manual, board, inspector, plan review, cancel dialog, leader activity, completed orchestration, Settings) in Briareu and Quiet, light and dark, at 1440x900 and 960x600: 88 captures, reviewed. Quiet's surfaces are pixel-equal to the previous build. Through protanopia, deuteranopia and tritanopia simulations of the board, finished, interrupted and failed keep their words and different lightness. First frame with Quiet and Light stored while the system is dark: no window, then Quiet light, nothing else; the choice survives the restart. The stored choice of the dev origin was set back to Briareu and System afterwards.
- **Logged, not caused by this delivery:** `docs/backlog/bugs/2026-11-09-cancel-dialog-title-whole-goal.md` (the cancel dialog's title holds the whole goal and overflows at 960x600) and `docs/backlog/bugs/2026-11-09-dot-shapes-not-distinct.md` (succeeded, failed and interrupted dots are all circles, against principle 2).
- **Not verifiable on this machine:** rule 15 end to end (the platform switching to dark while the app runs; covered by the provider tests on `matchMedia` events) and rule 20 on macOS and Windows (Xvfb has no window manager, so there is no frame to look at). Both stay on `TASKS.md` for a session on those desktops.

