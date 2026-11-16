# Design System - Briareu

<!-- Source of truth for the desktop UI. src/styles/tokens.css mirrors every token below; `npm run check:tokens` fails when they differ or a contrast pair drops under WCAG AA. Change both together. -->

Direction 2, "quiet", adopted on 2026-11-08, with the Briareu brand and its two color themes since 2026-11-09 (`docs/features/briareu-theme/plan.md`). The layout reference is the static prototype in `docs/concepts/ui-mockups/` (its `assets/app.css` holds the tokens of the Quiet theme under shorter names). Where this file and the prototype differ, this file is the contract and the difference is listed under [Differences from the prototype](#differences-from-the-prototype).

## Principles

Briareu is a developer tool for watching many agents at once, so the UI is **quiet and dense**: information first, nothing decorative that competes with live data.

1. **Surfaces are separated by tone, not by borders.** The page, the sidebar, cards and buttons are four steps of one ramp (warm in Briareu, gray in Quiet). A hairline appears only between list rows, between settings rows and under the tab bar.
2. **State is a dot plus words.** No filled badges. The dot's style (a ring, a solid dot with a halo, a diamond, a square, pause bars, a spinning arc) tells states apart without color, and the words always say it.
3. **Metadata is one quiet monospace line** (base commit, repository). Totals are small text. Almost no helper sentences.
4. **One accent per theme** (clay in Briareu, indigo in Quiet) marks the primary action, the selection, the focus ring and what needs the user. It never marks an error, which is always `danger`. Color otherwise says only a state or a problem.
5. **Thin line icons** for secondary actions, always with an accessible name.
6. **Numbers line up.** Tokens, cost, durations and counts use tabular figures (`.tabular`). Commands, paths, branches, SHAs and log lines use the monospace face.
7. **Offline and self-contained.** Fonts (Instrument Sans, Bricolage Grotesque, JetBrains Mono) are bundled (`@fontsource-variable/*`, SIL OFL 1.1); the CSP blocks remote content.
8. **Light and dark follow the system or the user's choice.** Settings offers System (the default), Light and Dark, next to the theme. Every color token has a value in each of the four combinations of theme and mode, and every pair is contrast-checked in each.
9. **The WebView is not Chrome.** The UI runs in WebKitGTK, WebKit and WebView2. Stick to features all three support (no `:has()`, no `color-mix()`) and check layout in the real app.

Tokens are CSS custom properties named by role. Components reference tokens only; a value that is not a token is a missing token, so add it here and in `tokens.css`.

## Brand

The brand comes from the Briareu Design System artifact (claude.ai, 2026-11-09): "a hundred arms, one mind", the orchestrator being the mind and the agents the arms. Its six logo files live in `src/assets/brand/` with their checksums; that folder's README says which goes where.

- **Use the files as delivered.** Never redraw, recolor, rotate, outline or retype a logo. Their colors are fixed: clay `#b84a27`, obsidian `#16120f`, marble `#f4efe6`, the same in every theme and mode.
- **Sidebar.** The brand row shows the symbol alone (`briareu-simbolo.svg`) in a 24px box, so the drawn symbol is 19.5px high (the minimum is 16px). It is the button to Home, named "Briareu". The SVG's own margin plus the button's padding keep the clear space (twice the stem width) and put the stem in line with the nav icons below.
- **App icon.** `briareu-icone.svg` (the marble symbol on a clay square) is the only source of `src-tauri/icons/`: `npx tauri icon src/assets/brand/briareu-icone.svg -o src-tauri/icons`, then delete the `android/` and `ios/` folders.
- **README.** The signature logo, `briareu-assinatura.svg` on light backgrounds and `briareu-assinatura-negativo.svg` on dark ones.
- **Voice.** UI copy is sentence case in titles and buttons ("New orchestration"); actions start with the verb; no emoji, no exclamation marks; uppercase only in section labels (`.label`). The product is always "Briareu". A myth reference is rare: at most the slogan "A hundred arms, one mind.", never on the working screens.

## Themes

Two color themes, each in light and dark. **Briareu** (the default) is the brand palette: clay (`argila`) on marble and obsidian, with Aegean blue for running work. **Quiet** is direction 2's neutral grays with an indigo accent, unchanged. A theme changes colors only: fonts, sizes, spacing and layout are the same in both.

- **Mechanism.** `<html>` carries `data-theme` (`briareu` or `quiet`) and `data-mode` (`light` or `dark`, already resolved from System). `tokens.css` has one block of color tokens per combination, selected by those two attributes; non-color tokens stay on `:root`. A page without the attributes gets Briareu light.
- **Scoping.** The selectors are not tied to `:root`: any element can carry both attributes and its subtree takes that palette. The theme previews in Settings do this.
- **The choice.** `src/lib/appearance.ts` (theme Briareu or Quiet, mode System, Light or Dark; defaults Briareu and System) is stored in the WebView's `localStorage` under `briareu.appearance`. Anything unreadable means the defaults. It belongs to this app on this machine: the CLI never sees it.
- **Before the first paint.** `public/appearance-boot.js`, loaded first in `index.html` (the CSP allows only same-origin scripts), applies the stored choice before anything is drawn. The window starts hidden and is shown, through `set_window_theme`, once the page is themed (a 3-second fallback shows it anyway). So the app never shows another theme first.
- **Switching.** `hooks/AppearanceProvider.tsx` applies a change at once, everywhere, in a layout effect, with `data-switching` on `<html>` for that frame so no transition fades into the new theme. In System mode it follows the platform's `prefers-color-scheme` live. It also sets the native window frame to the chosen mode where the platform allows it (on Linux the frame follows GTK).
- **Adding a color token.** Give it a value in all four blocks of `tokens.css` and a row with four values (Briareu light, Briareu dark, Quiet light, Quiet dark) in the tables below; `npm run check:tokens` fails otherwise.
- **Separation.** In Briareu, colors that must be told apart also differ in lightness (running and waiting, warning, danger and the accent): see [Separation of state colors](#separation-of-state-colors). Quiet keeps its values, so it is reported, not enforced.

## Color

Minimum contrast (WCAG AA): text 4.5:1, icons, dots, focus rings and borders that carry meaning 3:1. Measured ratios for every pair are in [Contrast](#contrast).

### Surfaces

One ramp. From the page outward: `background`, `sidebar`, `surface`, `surface-raised`, `surface-strong`. Cards sit on the page, buttons and chips on a card or the page, a pressed control is one step up again.

| Token                     | Briareu light | Briareu dark | Quiet light | Quiet dark | Usage                                                                      |
| ------------------------- | ------------- | ------------ | ----------- | ---------- | -------------------------------------------------------------------------- |
| `--color-background`      | `#f4efe6`     | `#14110e`    | `#f7f7f8`   | `#0d0e10`  | Main area, form pages, the field inside a dialog or an inbox               |
| `--color-sidebar`         | `#efe9df`     | `#191512`    | `#f1f1f3`   | `#111215`  | Sidebar and worker inspector                                               |
| `--color-surface`         | `#fbf8f2`     | `#1e1a16`    | `#ffffff`   | `#16171a`  | Cards, inbox, callouts, panels, filled fields                              |
| `--color-surface-raised`  | `#ebe4d8`     | `#27221d`    | `#e7e7eb`   | `#1c1d21`  | Buttons, chips, the selected sidebar row, hovered cards                    |
| `--color-surface-strong`  | `#e6dfd2`     | `#2f2923`    | `#dedee3`   | `#232429`  | Pressed or current control, danger button, segmented control, switch track |
| `--color-surface-overlay` | `#fbf8f2`     | `#27221d`    | `#ffffff`   | `#1c1d21`  | Dialogs, toasts and popovers (white in light, so they lift off the page)   |

### Borders

| Token                   | Briareu light | Briareu dark | Quiet light | Quiet dark | Usage                                                                              |
| ----------------------- | ------------- | ------------ | ----------- | ---------- | ---------------------------------------------------------------------------------- |
| `--color-border-subtle` | `#ddd4c5`     | `#3a322a`    | `#e4e4e8`   | `#24262b`  | Hairlines between list rows and under the tab bar (decorative, never the only cue) |
| `--color-border-strong` | `#85796b`     | `#857a6d`    | `#747987`   | `#6c707a`  | Rule beside command output (3:1)                                                   |

A card or tile that is selected gets a `--border-width` border in `--color-accent` (every card has a transparent one, so nothing shifts).

### Text

| Token                    | Briareu light | Briareu dark | Quiet light | Quiet dark | Usage                                                                    |
| ------------------------ | ------------- | ------------ | ----------- | ---------- | ------------------------------------------------------------------------ |
| `--color-text-primary`   | `#16120f`     | `#f1ebe1`    | `#16171a`   | `#e6e7ea`  | Titles, values, body                                                     |
| `--color-text-secondary` | `#685e53`     | `#a99e90`    | `#4d5059`   | `#a1a5ad`  | Descriptions, button labels on quiet buttons, event text                 |
| `--color-text-tertiary`  | `#685e53`     | `#9d9284`    | `#5c606a`   | `#8a8f98`  | Metadata, timestamps, placeholders, labels (still 4.5:1)                 |
| `--color-text-disabled`  | `#a89d8f`     | `#5f564c`    | `#9a9ea9`   | `#555a64`  | Disabled controls only; exempt from contrast, never used for information |

### Accent and focus

| Token                    | Briareu light | Briareu dark | Quiet light | Quiet dark | Usage                                                                              |
| ------------------------ | ------------- | ------------ | ----------- | ---------- | ---------------------------------------------------------------------------------- |
| `--color-accent`         | `#a9451f`     | `#e06a43`    | `#4f46e5`   | `#8b85ff`  | Primary button fill, links, selected border, active tab underline, "needs you" dot |
| `--color-accent-hover`   | `#8f3a1a`     | `#ea8460`    | `#4338ca`   | `#a09bff`  | Primary button hover and pressed                                                   |
| `--color-accent-subtle`  | `#f2d9cc`     | `#4a2618`    | `#eae9f7`   | `#1c1c2d`  | Text selection and accent tints on a page surface                                  |
| `--color-text-on-accent` | `#ffffff`     | `#1a0d07`    | `#ffffff`   | `#0d0e10`  | Text on the accent fill                                                            |
| `--color-focus-ring`     | `#a9451f`     | `#e06a43`    | `#4f46e5`   | `#a5a0ff`  | Focus outline                                                                      |

### Status and state

Status colors are used for words and dots; never on their own. In light mode warning text is a dark tone (bronze in Briareu, amber in Quiet) so it passes 4.5:1. In Briareu, waiting is plum (darker than running in light, lighter in dark), so running and waiting differ in hue and lightness.

| Token             | Briareu light | Briareu dark | Quiet light | Quiet dark | Usage                                                                      |
| ----------------- | ------------- | ------------ | ----------- | ---------- | -------------------------------------------------------------------------- |
| `--color-running` | `#1f5c99`     | `#7baee3`    | `#4f46e5`   | `#a09bff`  | Running and starting: dot, halo and words                                  |
| `--color-info`    | `#5b2d70`     | `#dcc0ea`    | `#0b61b8`   | `#60a5fa`  | Waiting for an answer, informational notes                                 |
| `--color-success` | `#3f6b2e`     | `#8ebb70`    | `#166534`   | `#4ade80`  | Succeeded, added file, copied confirmation                                 |
| `--color-warning` | `#5b420f`     | `#e2b04a`    | `#854d0e`   | `#fbbf24`  | Denied command, bypass permissions, interrupted, modified file, dirty tree |
| `--color-danger`  | `#a3203a`     | `#f27a8c`    | `#b91c1c`   | `#f87171`  | Failed, errors, destructive actions, deleted file                          |
| `--color-idle`    | `#807467`     | `#958a7c`    | `#6b7080`   | `#8a919e`  | Queued and cancelled: ring or square, never words                          |

#### Worker states

The convention is a dot (or ring, or shape) in the state color followed by the state's words in the same color (or `--color-text-secondary` for `idle` states). The dot style differs for every state, so the state reads without color.

| State       | Dot                   | Words       | Color   | Motion          | Board lane |
| ----------- | --------------------- | ----------- | ------- | --------------- | ---------- |
| queued      | thin ring             | Queued      | idle    | none            | Queued     |
| starting    | ring with a gap       | Starting    | running | the arc turns   | Running    |
| running     | solid dot with a halo | Running     | running | the halo pulses | Running    |
| waiting     | thick ring            | Waiting     | info    | none            | Running    |
| succeeded   | solid dot             | Succeeded   | success | none            | Done       |
| failed      | diamond               | Failed      | danger  | none            | Problems   |
| cancelled   | square                | Cancelled   | idle    | none            | Problems   |
| interrupted | two bars              | Interrupted | warning | none            | Problems   |

The leader states of phase 2a reuse or vary the queued ring: `idle` is the queued ring, and `dormant` (worded "Dormant", a paused leader) is the same ring with a dashed edge, so it never reads as cancelled. Motion stops under `prefers-reduced-motion`; the static shape still differs.

Status notes reuse the shapes by tone, so the same color always has the same shape (principle 2): `danger` is a diamond like failed, `success` is a solid dot like succeeded, `warning` stays a round dot, `info` is the thick ring and `accent` is a solid dot. Interrupted draws its two bars as two boxes, each a third of `--size-dot`, so their edges snap to whole pixels; cancelled is a filled box the size of `--size-dot`, in the idle color.

### Overlay, tints and elevation

| Token                    | Briareu light                                                     | Briareu dark                                              | Quiet light                                                       | Quiet dark                                                | Usage                                  |
| ------------------------ | ----------------------------------------------------------------- | --------------------------------------------------------- | ----------------------------------------------------------------- | --------------------------------------------------------- | -------------------------------------- |
| `--color-running-halo`   | `rgb(31 92 153 / 0.16)`                                           | `rgb(123 174 227 / 0.18)`                                 | `rgb(79 70 229 / 0.16)`                                           | `rgb(160 155 255 / 0.18)`                                 | Ring around the running dot            |
| `--color-added-subtle`   | `rgb(63 107 46 / 0.1)`                                            | `rgb(142 187 112 / 0.12)`                                 | `rgb(21 128 61 / 0.08)`                                           | `rgb(74 222 128 / 0.1)`                                   | Background of an added line or row     |
| `--color-changed-subtle` | `rgb(176 128 32 / 0.1)`                                           | `rgb(226 176 74 / 0.1)`                                   | `rgb(161 98 7 / 0.08)`                                            | `rgb(251 191 36 / 0.1)`                                   | Background of a changed line or row    |
| `--color-removed-subtle` | `rgb(163 32 58 / 0.1)`                                            | `rgb(242 122 140 / 0.12)`                                 | `rgb(185 28 28 / 0.08)`                                           | `rgb(248 113 113 / 0.1)`                                  | Background of a removed line           |
| `--color-marker-subtle`  | `rgb(91 45 112 / 0.11)`                                           | `rgb(220 192 234 / 0.14)`                                 | `rgb(11 97 184 / 0.1)`                                            | `rgb(96 165 250 / 0.12)`                                  | Background of a conflict-marker line   |
| `--color-scrim`          | `rgb(22 18 15 / 0.45)`                                            | `rgb(10 8 6 / 0.7)`                                       | `rgb(22 23 26 / 0.45)`                                            | `rgb(8 9 10 / 0.7)`                                       | Backdrop behind a dialog               |
| `--shadow-md`            | `0 4px 12px rgb(22 18 15 / 0.12), 0 1px 3px rgb(22 18 15 / 0.08)` | `0 4px 12px rgb(0 0 0 / 0.5), 0 1px 3px rgb(0 0 0 / 0.4)` | `0 4px 12px rgb(22 23 26 / 0.12), 0 1px 3px rgb(22 23 26 / 0.08)` | `0 4px 12px rgb(0 0 0 / 0.5), 0 1px 3px rgb(0 0 0 / 0.4)` | Overlaying inspector, toasts, popovers |
| `--shadow-lg`            | `0 12px 32px rgb(22 18 15 / 0.18)`                                | `0 16px 40px rgb(0 0 0 / 0.6)`                            | `0 12px 32px rgb(22 23 26 / 0.18)`                                | `0 16px 40px rgb(0 0 0 / 0.6)`                            | Dialogs                                |

Flat by default: no shadow on cards. `--shadow-md` for things that overlay (the inspector below the docked width, toasts), `--shadow-lg` for dialogs. In dark mode shadows barely show, so overlays are also one tone lighter (`--color-surface-overlay`).

## Typography

| Token            | Value                                                                                                           | Usage                                                          |
| ---------------- | --------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------- |
| `--font-sans`    | `"Instrument Sans Variable", system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif` | UI text                                                        |
| `--font-display` | `"Bricolage Grotesque Variable", "Instrument Sans Variable", system-ui, sans-serif`                             | Page titles, the form heading and the empty-state heading only |
| `--font-mono`    | `"JetBrains Mono Variable", ui-monospace, "SF Mono", Menlo, Consolas, "Liberation Mono", monospace`             | Commands, paths, branches, SHAs, log lines, metadata line      |

- **UI:** Instrument Sans Variable (`@fontsource-variable/instrument-sans` 5.3.0, OFL-1.1), latin subset, weight axis 400-700. It has tabular figures (`tnum`), so `.tabular` works.
- **Display:** Bricolage Grotesque Variable (`@fontsource-variable/bricolage-grotesque` 5.3.0, OFL-1.1), latin subset, optical size and weight axes, with `font-optical-sizing: auto`. Used only on page titles, the form heading and the empty-state heading; never on body text, controls, labels or data.
- **Monospace:** JetBrains Mono Variable (`@fontsource-variable/jetbrains-mono` 5.3.0, OFL-1.1), latin subset, weight axis 100-800.
- Text outside the latin subset renders in the system font from the fallback stack.
- Anti-aliasing is greyscale and `text-size-adjust` is pinned so the WebView never rescales text.

### Type scale, UI font

The body is 13px on a 20px line. Section labels are 11px uppercase with `0.06em` tracking in `--color-text-tertiary` at `--weight-semibold`.

| Token               | Value  | Usage                                                                                                    |
| ------------------- | ------ | -------------------------------------------------------------------------------------------------------- |
| `--text-2xs`        | `11px` | Section labels (uppercase), timestamps                                                                   |
| `--leading-2xs`     | `16px` | Line height of the 11px step                                                                             |
| `--text-xs`         | `12px` | Chips, state words, hints, totals, button small                                                          |
| `--leading-xs`      | `16px` | Line height of the 12px step                                                                             |
| `--leading-note`    | `18px` | Line height of 12px notes, captions, summaries and field errors (dialog notes, flagged reasons, diff note lines) |
| `--text-sm`         | `13px` | Default body, buttons, fields, list rows                                                                 |
| `--leading-sm`      | `20px` | Line height of the body step                                                                             |
| `--text-md`         | `14px` | Quoted question, emphasized sentence                                                                     |
| `--leading-md`      | `22px` | Line height of the 14px step                                                                             |
| `--text-lg`         | `15px` | Dialog and inspector titles, section titles                                                              |
| `--leading-lg`      | `22px` | Line height of the 15px step                                                                             |
| `--text-xl`         | `17px` | Page title (display face)                                                                                |
| `--leading-xl`      | `24px` | Line height of the 17px step                                                                             |
| `--text-2xl`        | `22px` | Empty-state heading, form heading (display face)                                                         |
| `--leading-2xl`     | `30px` | Line height of the 22px step                                                                             |
| `--leading-reading` | `21px` | Line height of prose the user reads to decide: the leader's rationale and the brief of a changed subtask |

### Type scale, monospace

| Token               | Value  | Usage                                                               |
| ------------------- | ------ | ------------------------------------------------------------------- |
| `--text-mono-sm`    | `11px` | Event times, line numbers                                           |
| `--leading-mono-sm` | `16px` | Line height of the 11px step                                        |
| `--text-mono-md`    | `12px` | Metadata line, commands, paths, raw lines, event output             |
| `--leading-mono-md` | `20px` | Line height of the 12px step                                        |
| `--text-mono-lg`    | `13px` | Editable monospace fields (repository path, model, allowed command) |
| `--leading-mono-lg` | `20px` | Line height of the 13px step                                        |

### Weights

| Token               | Value | Usage                                          |
| ------------------- | ----- | ---------------------------------------------- |
| `--weight-regular`  | `400` | Body, log text                                 |
| `--weight-medium`   | `500` | Buttons, labels, row titles                    |
| `--weight-semibold` | `600` | Page and section titles, section labels, brand |

### Numbers

Use `.tabular` (`font-variant-numeric: tabular-nums`) on any number that updates live or sits in a column: tokens, cost, elapsed time, counts. Format rules (compact tokens, USD with 4 decimals under $1, "est." and "partial" markers) live in `lib/format.ts`.

## Spacing scale

A 4px grid with half steps (2px) for dense controls. Every margin, padding and gap is one of these.

| Token        | Value  | Usage                                                                       |
| ------------ | ------ | --------------------------------------------------------------------------- |
| `--space-px` | `1px`  | One-pixel optical nudges the prototype draws (a highlighted word's padding) |
| `--space-0`  | `2px`  | Hairline gaps (tool lines)                                                  |
| `--space-1`  | `4px`  | Dot to words, icon to text                                                  |
| `--space-1h` | `6px`  | Gap inside chips and state words                                            |
| `--space-2`  | `8px`  | Default gap in a row, card stack                                            |
| `--space-2h` | `10px` | Gap between a dot and a title, tab rows                                     |
| `--space-3`  | `12px` | Padding of inbox and callouts, gap between form fields                      |
| `--space-3h` | `14px` | Inline padding of cards and the inbox (block padding is --space-3)          |
| `--space-4`  | `16px` | Section gap, dialog gap, lane gap                                           |
| `--space-4h` | `18px` | Top padding of a page title                                                 |
| `--space-5`  | `20px` | Dialog padding, inspector side padding                                      |
| `--space-5h` | `22px` | Gap between the fields of the leader form                                   |
| `--space-6`  | `24px` | Page side padding                                                           |
| `--space-7`  | `28px` | Gap between blocks of the empty state                                       |
| `--space-8`  | `32px` | Form top padding                                                            |
| `--space-10` | `40px` | Rare, large breathing room                                                  |
| `--space-12` | `48px` | Rare                                                                        |
| `--space-16` | `64px` | Maximum, rare                                                               |

## Layout

| Token              | Value   | Usage                                                              |
| ------------------ | ------- | ------------------------------------------------------------------ |
| `--size-sidebar`   | `248px` | Sidebar width                                                      |
| `--size-inspector` | `440px` | Worker inspector width                                             |
| `--size-lane`      | `220px` | Board lane minimum width                                           |
| `--gap-lane`       | `16px`  | Gap between lanes                                                  |
| `--gap-card`       | `8px`   | Gap between cards in a lane                                        |
| `--size-row-sm`    | `28px`  | Dense row: changed file                                            |
| `--size-row`       | `40px`  | List row on Home                                                   |
| `--size-row-nav`   | `34px`  | Sidebar row                                                        |
| `--size-row-list`  | `43px`  | Row of the Home list, hairline included                            |
| `--size-tab`       | `36px`  | Inspector tab                                                      |
| `--size-time-col`  | `56px`  | Time column of the inspector's events and of the Activity timeline |
| `--size-rail`      | `18px`  | Rail of the Activity timeline (the line and its dot)               |
| `--size-kv-label`  | `96px`  | Label column of the inspector's definition list                    |
| `--size-theme-preview` | `76px` | Height of a theme tile's preview in Settings                   |

- **No header strip.** The sidebar starts with the brand row: the brand (a button to Home) and a small **New** button. Below it: Home, the Orchestrations list, the connection banner when needed. The main area fills the rest of the window.
- **Orchestration view:** a header (title, state words, a quiet metadata line, small totals), then the board, then the worker **inspector** on the right. The inspector is `--color-sidebar`, `--size-inspector` wide, with no border.
- **Board:** lanes of `--size-lane` with `--gap-lane` between them and `--gap-card` between cards. Only non-empty lanes are shown: Queued, Running (starting, running, waiting), Done (succeeded) and Problems (failed, cancelled, interrupted). A lane has a label with its count and no frame. The lanes scroll horizontally when they do not fit.
- **Forms** are one column of `--measure-form`, with a sticky footer holding the primary action.
- **Empty state:** one column of `--measure-empty`, left aligned, starting about 120px from the top.

### Breakpoints

The app is a desktop window (Tauri `minWidth` 960px, default 1280px). Breakpoints are window widths (custom properties cannot be used in media queries, so they are documented constants).

| Name       | Width                  | Behavior                                                                       |
| ---------- | ---------------------- | ------------------------------------------------------------------------------ |
| bp.compact | 960px (window minimum) | The inspector overlays the board (`--z-panel`, `--shadow-md`)                  |
| bp.docked  | 1200px                 | Sidebar, two lanes and the inspector fit: the inspector docks beside the board |
| bp.docked  | 1200px                 | The final summary and the completed result show their side column beside the main one; below, after it |

### Controls and icons

| Token                   | Value  | Usage                                                              |
| ----------------------- | ------ | ------------------------------------------------------------------ |
| `--size-control-sm`     | `26px` | Small button, view tab, lane filter (also the minimum target size) |
| `--size-control`        | `30px` | Default button                                                     |
| `--size-control-lg`     | `34px` | Fields, form buttons                                               |
| `--size-control-xl`     | `36px` | The one call to action of an empty state                           |
| `--size-icon-button`    | `28px` | Square icon button                                                 |
| `--size-icon-button-sm` | `22px` | Copy button beside a value in the inspector                        |
| `--size-icon`           | `16px` | Icon in an icon button                                             |
| `--size-icon-sm`        | `14px` | Icon inside a labelled button                                      |
| `--size-dot`            | `7px`  | State dot                                                          |
| `--size-dot-ring`       | `8px`  | State ring (waiting, queued)                                       |
| `--size-switch-width`   | `30px` | Switch track width                                                 |
| `--size-switch-height`  | `18px` | Switch track height                                                |
| `--size-switch-knob`    | `12px` | Switch knob                                                        |
| `--size-diff-files`     | `280px` | File list column beside the code viewer                           |
| `--size-diff-number`    | `48px` | Each line-number column of the code viewer                         |
| `--size-diff-sign`      | `20px` | The sign column of the code viewer                                 |
| `--size-dialog-list`    | `168px` | Height of the file list in the applying state of the apply dialog |
| `--size-dialog-tree`    | `224px` | Height of the entry tree in the first commit dialog (8 rows of 28px) |
| `--size-dialog-first-commit-reading` | `196px` | Height of the first commit dialog while it reads the folder |
| `--size-dialog-first-commit-committing` | `232px` | Height of the first commit dialog while it commits |

| Token                    | Value   | Usage                                                                   |
| ------------------------ | ------- | ----------------------------------------------------------------------- |
| `--measure-empty`        | `440px` | Width of the empty-state column                                         |
| `--measure-dialog`       | `400px` | Dialog width                                                            |
| `--measure-dialog-wide`  | `880px` | Wide dialog (the full text of a log entry); never wider than the window |
| `--measure-dialog-apply` | `520px` | The apply dialog while it applies                                       |
| `--measure-dialog-diff`  | `1120px` | The apply dialog and the changes dialog with the code viewer; both shrink to the window minus `--space-6` on each side |
| `--measure-dialog-first-commit` | `680px` | The first commit dialog (640px of content inside the `--space-5` padding); shrinks to the window minus `--space-6` on each side |
| `--measure-toast`        | `360px` | Toast width                                                             |
| `--measure-form`         | `760px` | Width of the form column (the manual form)                              |
| `--measure-form-compact` | `640px` | Width of the form column of the leader form                             |
| `--measure-home`         | `792px` | Width of Home's column (the prototype's left column at 1440px)          |
| `--measure-plan`         | `920px` | Width of the plan and replan review column                              |
| `--measure-result`       | `1040px` | Width of the final summary and the completed result, two columns        |
| `--measure-prose`        | `760px` | Longest line of the leader's rationale                                  |

Fixed columns of the new-orchestration forms:

| Token                      | Value   | Usage                                    |
| -------------------------- | ------- | ---------------------------------------- |
| `--size-col-leader`        | `200px` | Leader select                            |
| `--size-col-parallel`      | `110px` | Parallel field of the leader form        |
| `--size-col-parallel-manual` | `90px` | Parallel field of the manual form        |
| `--size-col-index`         | `20px`  | Number of a subtask row                  |
| `--size-col-title`         | `220px` | Title of a subtask row                   |
| `--size-col-actions`       | `90px`  | Move and remove buttons of a subtask row |
| `--size-col-state`         | `150px` | State words of a Home row                |
| `--size-col-cost`          | `56px`  | Cost of a Home row                       |
| `--size-col-started`       | `84px`  | Start time of a Home row                 |
| `--size-col-found`         | `64px`  | State of a tool on the first-run Home    |

Fixed columns of the plan review (index, model, runs, row actions) and of the replan review (ref, model, runs, change):

| Token                       | Value   | Usage                                                                                                     |
| --------------------------- | ------- | --------------------------------------------------------------------------------------------------------- |
| `--size-col-plan-index`     | `24px`  | Number of a subtask in the plan                                                                           |
| `--offset-plan-index`       | `1px`   | Drop of a subtask's number to its title's line (plan.html)                                                |
| `--offset-plan-index-open`  | `7px`   | The same drop for a row in edit mode, to the title field's text                                           |
| `--size-col-plan-model`     | `150px` | Model of a subtask in the plan                                                                            |
| `--size-col-plan-runs`      | `150px` | When a subtask runs, in the plan                                                                          |
| `--size-col-plan-actions`   | `56px`  | Edit and More buttons of a plan row (Done while editing)                                                  |
| `--size-col-replan-ref`     | `28px`  | Ref of a subtask in the replan                                                                            |
| `--size-col-result-side`    | `340px` | Right column of the final summary and the completed result (checks, files, what happened)                 |
| `--size-col-did-ref`        | `28px`  | Ref of a subtask in "What each subtask did"                                                               |
| `--size-col-did-title`      | `150px` | Title of a subtask in "What each subtask did"                                                             |
| `--size-col-timeline-time`  | `44px`  | Time column of "What happened" on the completed result                                                    |
| `--size-col-replan-model`   | `130px` | Model of a subtask in the replan                                                                          |
| `--size-col-replan-runs`    | `120px` | When a subtask runs, in the replan                                                                        |
| `--size-col-replan-change`  | `120px` | What the replan does to a subtask                                                                         |
| `--size-col-replan-actions` | `56px`  | Edit and More buttons of a replan row (the prototype draws none; editing a replan is the user's decision) |

Opacity:

| Token                | Value  | Usage                                                |
| -------------------- | ------ | ---------------------------------------------------- |
| `--opacity-dimmed`   | `0.7`  | A subtask that waits on another, and a queued worker |
| `--opacity-disabled` | `0.45` | A disabled control                                   |

The delegation graph (`running.html`). Node width, row height and the gaps between columns and rows are the layout's (`DEFAULT_METRICS` in `src/lib/graphLayout.ts`), because the layout computes positions from them; they are not CSS tokens.

| Token                         | Value   | Use                                                              |
| ----------------------------- | ------- | ---------------------------------------------------------------- |
| `--size-graph-grid`           | `20px`  | Spacing of the dotted field behind the graph                     |
| `--stroke-graph-edge`         | `1.2px` | Width of every edge                                              |
| `--dash-graph-leader-edge`    | `3 4`   | Dashes of an edge from the leader to a subtask with no dependency |
| `--opacity-graph-edge`        | `0.8`   | A dependency edge and its arrow                                  |
| `--opacity-graph-leader-edge` | `0.6`   | An edge from the leader                                          |
| `--opacity-graph-dimmed`      | `0.55`  | A blocked node, and the pending plan drawn before its approval   |

## Radius and borders

| Token            | Value    | Usage                                    |
| ---------------- | -------- | ---------------------------------------- |
| `--radius-sm`    | `4px`    | Tags, bars, inline code                  |
| `--radius-md`    | `6px`    | Buttons, chips, sidebar rows, view tabs  |
| `--radius-lg`    | `8px`    | Fields, command lines, segmented control |
| `--radius-xl`    | `10px`   | Cards, inbox, callouts, panels           |
| `--radius-2xl`   | `12px`   | Dialogs                                  |
| `--radius-full`  | `9999px` | Dots, switch, avatars                    |
| `--border-width` | `1px`    | All hairlines and field borders          |

## Focus

| Token                 | Value | Usage                |
| --------------------- | ----- | -------------------- |
| `--focus-ring-width`  | `2px` | Focus outline width  |
| `--focus-ring-offset` | `2px` | Focus outline offset |

## Motion

Motion explains a change (something entered, something selected); it never decorates. Short and quiet.

| Token             | Value                        | Usage                                                                                              |
| ----------------- | ---------------------------- | -------------------------------------------------------------------------------------------------- |
| `--duration-fast` | `100ms`                      | Hover and press color changes                                                                      |
| `--duration-base` | `160ms`                      | Toast enter, tab underline                                                                         |
| `--duration-slow` | `240ms`                      | Inspector slide, dialog enter                                                                      |
| `--duration-loop` | `1000ms`                     | One turn of a looping indicator (spinner, starting arc); the running pulse takes 1.6 times as long |
| `--ease-standard` | `cubic-bezier(0.2, 0, 0, 1)` | State changes in place                                                                             |
| `--ease-enter`    | `cubic-bezier(0, 0, 0.2, 1)` | Elements entering                                                                                  |
| `--ease-exit`     | `cubic-bezier(0.4, 0, 1, 1)` | Elements leaving                                                                                   |

- Transition only `color`, `background-color`, `border-color`, `opacity`, `transform` and `box-shadow`. Never animate layout on a board that updates live.
- Live data does not animate: a card moving to another lane, a counter changing and a new log row appear at once. Only the running halo and the starting arc loop.
- **Reduced motion:** under `prefers-reduced-motion: reduce`, `tokens.css` sets every `--duration-*` to `0.01ms` and `global.css` ends all animations and transitions at once. Looping animations define their static state as the neutral look.

## Layers

| Token          | Value | Usage                                |
| -------------- | ----- | ------------------------------------ |
| `--z-base`     | `0`   | Normal flow                          |
| `--z-sticky`   | `10`  | Sticky tab bar, sticky form footer   |
| `--z-panel`    | `20`  | Inspector when it overlays the board |
| `--z-dropdown` | `30`  | Menus and popovers                   |
| `--z-scrim`    | `40`  | Dialog backdrop                      |
| `--z-dialog`   | `50`  | Dialogs                              |
| `--z-toast`    | `60`  | Toasts                               |
| `--z-tooltip`  | `70`  | Tooltips                             |

## Components

Primitives (`ui/Button`, `Chip`, `StateText`, `Dot`, `Tabs`, `Segmented`, `Dialog`, `Notice`, `CopyButton`, `Field`, `TextField`, `TextArea`, `Select`, `Switch`, `Checkbox`, `LinkButton`, `Toast`, `Skeleton`, `Spinner`; icons in `ui/icons`, `FolderIcon` included) live in `src/ui/` with a CSS module each. They take explicit variants (`variant="primary"`), not boolean flags, and compose through `children`. Anything that knows about workers, orchestrations or events lives in `components/<feature>/`.

### Buttons

| Variant   | Look                                       | Use                                                      |
| --------- | ------------------------------------------ | -------------------------------------------------------- |
| primary   | accent fill, on-accent text; hover darker  | The one main action of a view (Start, New orchestration) |
| secondary | raised fill, primary text                  | Other actions (Browse, Add, Copy, Retry)                 |
| ghost     | no fill, secondary text; hover raised fill | Cancel, toolbar and icon buttons                         |
| danger    | strong fill, danger text                   | Only actions that stop or delete; confirm in a dialog    |

- Heights: small 26, default 30, large 34 (form actions), extra large 36 (the call to action of an empty state). Padding `--space-3`, radius `--radius-md`, label `--text-sm` at `--weight-medium` (`--text-xs` small).
- An icon-only button is a 28px square, `ghost`, `--size-icon` icon, and always has an accessible name and a `title`.
- Disabled: 45% opacity, `not-allowed` cursor, a reason next to it as text when it needs one. Pending: the label stays, a spinner replaces the icon, `aria-busy="true"`, clicks are ignored.

### Fields

- Label above (`--text-xs`, `--weight-medium`, secondary), linked with `for`/`id`. A placeholder is an example, never the label.
- Field (the prototype's `.input.filled`): `--size-control-lg` high, `--color-surface` fill, a transparent `--border-width` border, `--radius-lg`, `--space-3` side padding. Paths, models and commands use `--font-mono` at `--text-mono-lg`.
- Focus: the ring only. Invalid: border `--color-danger`, `aria-invalid`, the message below in `--color-danger` with an icon, on `--leading-note`, linked with `aria-describedby`. Hints are `--text-xs` tertiary and used sparingly. A note drawn elsewhere on the page that describes a field (the rule 22 note across both columns of the manual form) is linked through `ui/Field`'s `describedBy`; the description order is hint, those notes, then the error.
- A boolean is a switch: a checkbox (`role="switch"`) drawn as a `--size-switch-width` track, labelled, with the hint linked as its description. A switch that cannot be used shows disabled with its reason under it as a warning dot and words (the skip-prompts switch without bubblewrap or socat).
- A confirmation tick ("I checked these files") is `ui/Checkbox`: a native checkbox with `accent-color: var(--color-accent)` and its label beside it, never a switch.
- Repository field state line: a sentence with a warning dot under the field (`role="status"`, part of the field's description, not `aria-invalid`) for a folder Briareu can start from after an action, with the action as a small secondary button on the same line ("Make the first commit..."); a folder that cannot be used at all is the field's error.

### Chips and tags

- **Chip:** `--color-surface-raised`, secondary text, `--text-xs`, 22px high, `--radius-md`; mono for models, commands and branches. For facts, never for state.
- **Status note:** a dot in a status color plus words in the same color (`3 denials`, `Bypass permissions`). Same look as state words.

### State words and dots

A `Dot` (state shape) followed by words, `--text-xs`, gap `--space-1h`. Used in the sidebar, cards, the header and the inspector. Never a filled badge. The diamond, the bars and the square are drawn inside the same `--size-dot` box, on pseudo-elements, so a backdrop such as the activity rail's mask (`--dot-backdrop`) is not clipped.

### Inbox and callouts

A callout is a `--radius-xl` block on `--color-surface` with a status dot, a title in `--weight-medium` and plain text under it. Failures, hints, warnings and denials use it; the dot color carries the tone and the words carry the meaning. It replaces the tinted banners of phase 1. The inbox ("Needs you", steps 16 to 21) is the same block with the accent dot. A single question or a stopped leader opens in place (who asks, the question, the suggestion and the answer box; or the reason and Restart leader or Resume); several items are one line each, and Answer opens that question where its row was. A plan, a replan and the final summary open as focused views with a sticky footer. `Notice` takes the `success` tone too, for a verdict that is ready and a branch that is merged.

### View tabs and tabs

- **View tabs** (Graph, Board, Activity; Graph first in a leader orchestration, with the counts of its subtasks at the end of the row): text buttons 28px high, `--color-text-tertiary`, current one on `--color-surface-raised` with primary text, `aria-pressed` or `aria-current`.
- **Tabs** (the inspector): the ARIA tabs pattern with roving tabindex; Left/Right/Home/End. 36px high, 20px apart, the current one in primary text with a 2px accent underline. Counts next to a label are `.tabular`.

### Segmented control

`ui/Segmented`: one choice among a few short options that applies at once (the mode in Settings). The ARIA radio group pattern (`ui/useRovingRadio.ts`): one tab stop on the checked option, the arrows move and select (wrapping), Home and End go to the ends. A `--radius-lg` track on `--color-background` with `--space-0` padding; segments `--size-control-sm` high, `--space-3` side padding, `--radius-md`, secondary text at `--weight-medium`; the checked one on `--color-surface-strong` with primary text. It is not navigation: view tabs keep `aria-pressed` or `aria-current`.

### Settings

The prototype's settings rows (`settings.html`): a page title, then sections, each a section label over a group (`--color-surface`, `--radius-xl`) of rows with a hairline between them. A row has its name (`--weight-medium`) and an optional hint (`--text-xs`, tertiary) on the left and its control on the right; a control that needs the width (the theme tiles) goes under the name. Controls inside a group sit on `--color-background`, like fields. There is no Save button: every choice applies and is kept at once.

- **Theme tiles:** a radio group of two tiles (the same keyboard model), each a `--size-theme-preview` preview, the theme's name and one line of description. The checked tile has the accent border of a selected card. The preview carries the tile's `data-theme` and the current `data-mode`, so it draws that palette in the mode in effect: a sidebar strip, a card with a text bar and three state dots, and the accent, framed by an inset hairline.

### Cards

A worker card is a `<button>` with an accessible name of title and state, `--color-surface`, `--radius-xl`, padding `--space-3` `--space-3h`, a transparent border that turns accent when selected (`aria-pressed`). Content: dot and title; one quiet line of model, elapsed time and cost; state words with the last step or a note. A queued card is dimmed. A card's position and content change in place without animation.

- **Card with an action** (Apply this result on a succeeded, not applied manual worker): a wrapper holds the card button and a small secondary action button under it, side by side in the tab order (buttons never nest); hover and the selected border cover the whole card. The card's accessible name ends with "not in your folder" or "applied to your folder"; the action's name names the card.
- **Applied mark:** a check icon plus "Applied" in the note line, following applies and undos.

### Header folder line

The second line of the orchestration header (`ApplyBar`): the folder and branch the work applies to, the pending count with Apply to my folder (secondary), Undo last apply, Open folder and Copy path, and the "Git remotes allowed" flag. In a manual orchestration it shows only Undo last apply, the remotes flag, and Show files while the latest undo left files (opening the undo result). It wraps without horizontal scroll at narrow widths. The base commit carries "(your first commit, made with Briareu)" when it is the first commit Briareu made: plain secondary text in a leader orchestration (the Activity has the line); in a manual one a dotted underline with the whole line as `title` and as visually hidden text, the visible words `aria-hidden`.

### Inspector

The right side of the orchestration view. Header: dot, title, icon buttons (cancel, close). Then the callouts for what happened (failure, hints, denials), a definition list (model, provider, worktree with Open folder and Copy icon buttons while the worktree exists, branch with copy buttons) and the Events, Raw and Files tabs over a log. It is a labelled region; focus moves to its title when it opens and returns to the card on close.

### Dialogs

- A modal dialog with focus trap, Escape and inert background. `--color-surface-overlay`, `--radius-2xl`, `--shadow-lg`, `--measure-dialog` wide, padding `--space-5`, over `--color-scrim`.
- Title (`--text-lg`), one question or sentence in secondary text, a mono box for paths, actions right-aligned: the safe choice first as a ghost button, the risky one named by what it does. Initial focus goes to the safest action in a destructive dialog.
- `size="wide"` (`--measure-dialog-wide`) shows the full text of a log entry in a mono block on `--color-background`.
- Sizes live in `ui/Dialog`'s `size` prop: `wide`, `apply` (`--measure-dialog-apply`), `diff` (`--measure-dialog-diff`, full height: the window height minus `--space-6` on each side, the body a growing column), `first-commit` (`--measure-dialog-first-commit`) and its fixed heights `first-commit-reading` (`--size-dialog-first-commit-reading`) and `first-commit-committing` (`--size-dialog-first-commit-committing`). Components never size a dialog with their own rules.
- The apply dialog and the changes dialog use `--measure-dialog-diff`: a file list (`--size-diff-files`) beside the code viewer. The applying state narrows to `--measure-dialog-apply`. Applying with conflict markers is never one action: the conflicts state offers Cancel and Review conflict markers, and a separate confirmation step names what it writes ("Write conflict markers to N files") as a danger button, with initial focus on Back; Enter alone never confirms. The preview shows "As of HH:MM" with Refresh and keeps Apply and Cancel enabled while a diff loads or fails; the conflicts state opens on the "With conflict markers" view of the first conflicting file, with Cancel focused; loading, applying and error use `size="apply"`; a `changed` outcome voids the confirmation and returns to the conflicts with a banner; an expired preview offers Refresh. After applying, a toast with Undo; after an undo that left files, a toast with Show files opening the undo result (the files left and why).
- The first commit dialog uses `--measure-dialog-first-commit`, at most the window height minus `--space-6` on each side; its body scrolls between a fixed title and footer. Name and Email sit side by side; the entry tree is `--size-dialog-tree` tall, folders first, sizes aligned (`role="tree"`, one tab stop with `aria-activedescendant`, rows at `--size-row-sm`, children read lazily). "Check these first" (the flagged group) sits above the tree, expanded, each item with its reason on `--leading-note` and a dot on its tree row. Reading and committing use the fixed heights. Initial focus goes to Cancel, or to the first empty identity field. Enter alone never confirms; a flagged list needs its tick on every preview. Approved with the prototype on 2026-11-16 (`docs/concepts/ui-mockups/screens/first-commit.html`).
- A scrolling dialog body keeps 4px of padding on every side (8px on the scrollbar side), cancelled by an equal negative margin, so the focus ring (2px plus 2px offset) of its edge controls is never clipped. A focusable element that clips its own children (the entry tree) draws its ring inset (`outline-offset: -2px`).

### Code viewer

Read-only, one column, `--text-mono-sm` on `--leading-mono-sm`. Columns: old and new line numbers (`--size-diff-number` each, `--color-text-tertiary`, not selectable), the sign (`--size-diff-sign`, `+` in `--color-success`, `-` in `--color-danger`), then the line. Added lines on `--color-added-subtle`, removed lines on `--color-removed-subtle`, conflict-marker lines on `--color-marker-subtle` with a "conflict marker" tag in `--color-info`. Unchanged runs fold into a row ("21 unchanged lines") on `--color-sidebar`; the current change has a `--color-focus-ring` outline, with Previous and Next change. File lists use the Changed files row; a renamed row shows the old path, then the new one, with the letter R in `--color-info` and the words "Renamed from old to new" for assistive technology. Too large, binary and unavailable files show one sentence and, where it helps, Open folder. Keyboard: the file list is one tab stop (arrows move); Enter or a click opens the file and moves focus to its diff; Escape in the diff returns to the list; a second Escape does what the dialog's step does (close or Back). Paths, folders and git text are drawn through `visibleText`, so control and bidirectional characters show as `<U+202E>`. Approved with the prototype on 2026-11-14 (`docs/concepts/ui-mockups/screens/apply.html`, `states.html`).

### Toasts

Bottom-right stack, `--z-toast`, `--measure-toast`, `--color-surface-overlay`, `--shadow-md`, `--radius-xl`, a status dot, the message and an optional mono detail. `role="status"`, `role="alert"` for errors. Auto-dismiss after 6 seconds, paused on hover and focus; errors stay until dismissed. A toast may carry one action (Undo, Show files): a small button before the dismiss button; it runs the action and closes the toast. A toast with an action stays 10 seconds; hover and focus pause it separately, and moving focus between its own buttons keeps it paused. A toast action is never the only way to reach what it does.

### Empty, loading and error states

Every async view has loading, error, empty and success states.

| State   | Convention                                                                                                                                                      |
| ------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Empty   | One left-aligned column: a title (`--text-2xl`), one sentence in secondary text, the single next action as a primary button. Calm, no illustration, no humor.   |
| Loading | Skeleton blocks on `--color-surface` (no shimmer) for lists and the board; a spinner with a text label only for a short action. Regions set `aria-busy="true"`. |
| Error   | A callout with a danger dot, what failed in plain words, the reason in mono and a Retry button.                                                                 |
| Success | The content. Confirmations of actions use a toast.                                                                                                              |

### Lists and logs

- Sidebar row: `--size-row-nav` or two lines when it carries counts, `--radius-md`, hover `--color-surface`, current `--color-surface-raised`. Home rows use a hairline between them.
- Event rows sit on the inspector's tone: a time (mono, tertiary) and the content beside it. Commands and output are mono; messages stay in the UI face. A `stderr` or error row names itself in danger words, a warning or denial in warning words; state changes, usage and process facts are secondary text. The output of a command sits under it behind a 2px rule in `--color-border-strong`.
- Long content is collapsed in the list (events: 8 lines or 480 characters; raw lines: 3 lines or 200 characters) and a ghost "Show full" button opens it in the wide dialog.
- Virtualized lists follow the tail while the user is at the bottom; scrolling up shows a "Jump to latest" button on `--shadow-md`.
- Changed files: a status letter in a status color plus the word for assistive technology, the path in mono with the folder shrinking before the file name.

### Focus and keyboard

Every interactive element shows `:focus-visible`: `--focus-ring-width` solid `--color-focus-ring` at `--focus-ring-offset`, set globally. Tab order follows visual order. Board: each card is a tab stop; Enter or Space opens the inspector; Escape closes it and returns focus. Dialogs trap focus and restore it. `Ctrl+,` (`Cmd+,` on macOS) opens Settings, except while a modal is open; the sidebar's Settings row names it in `aria-keyshortcuts`. Shortcuts are never the only way to do something.

## Accessibility

- Focus visible on every interactive element (ring at least 3:1 on all surfaces, measured below).
- State and status are never conveyed by color alone: the dot's shape and the words always accompany the color.
- Text contrast 4.5:1, meaningful dots, borders and rings 3:1, in both themes, verified by `npm run check:tokens`.
- Pointer targets at least 24x24px; the smallest control is 26px.
- Everything operable by keyboard; semantic HTML (`button`, `a`, `label`, landmarks) over clickable `div`s; ARIA only where semantics are missing.
- Live updates do not steal focus. Counters and logs are not announced on every change; only toasts, errors and a few status lines use live regions.
- Motion respects `prefers-reduced-motion`.
- Layout works from the window minimum (960px wide) up; text never overflows its container (truncate with `title`, or wrap).

## Differences from the prototype

- The board has four lanes (Queued, Running, Done, Problems) and no "Finished" lane; the prototype's manual board shows three because nothing had failed.
- Sidebar rows carry a second quiet line (state words, worker counts) and the cost, where the prototype shows a dot, the title and one count.
- The inspector docks from 1200px and overlays below it; the prototype is drawn at 1440px.
- The prototype's Usage and profiles screens are proposals and are not built here. Settings is built with its Appearance section only and without the sub-navigation: Theme is two tiles (Briareu, Quiet) and Mode the System, Light, Dark control, as the theme plan says; Language, Notifications and About are not built yet. The sidebar's Settings row draws a gear where the prototype draws sliders, and sits alone at the bottom (there is no Usage row).
- The sidebar's brand row shows the Briareu symbol, not the prototype's "B" mark and wordmark.
- The prototype's colors are the Quiet theme; Briareu, the default, is in the tables above.
- Dark tints for statuses are opaque tone steps instead of translucent overlays wherever a contrast pair has to be measured.

## Contrast

Measured by `scripts/check-tokens.js` (WCAG 2.x relative luminance) in the four combinations of theme and mode. Re-run `npm run check:tokens -- --table` after any color change and paste the result here. Every row passes its minimum.

| Foreground               | Background                | Role                          | Min   | Briareu light | Briareu dark | Quiet light | Quiet dark |
| ------------------------ | ------------------------- | ----------------------------- | ----- | ------------- | ------------ | ----------- | ---------- |
| `--color-text-primary`   | `--color-background`      | text                          | 4.5:1 | 16.26         | 15.87        | 16.74       | 15.62      |
| `--color-text-secondary` | `--color-background`      | text                          | 4.5:1 | 5.53          | 7.15         | 7.52        | 7.82       |
| `--color-text-tertiary`  | `--color-background`      | text                          | 4.5:1 | 5.53          | 6.16         | 5.88        | 5.94       |
| `--color-running`        | `--color-background`      | state or status words         | 4.5:1 | 6.01          | 8.07         | 5.87        | 7.93       |
| `--color-info`           | `--color-background`      | state or status words         | 4.5:1 | 8.93          | 11.44        | 5.74        | 7.60       |
| `--color-success`        | `--color-background`      | state or status words         | 4.5:1 | 5.47          | 8.50         | 6.66        | 11.08      |
| `--color-warning`        | `--color-background`      | state or status words         | 4.5:1 | 8.22          | 9.44         | 6.40        | 11.57      |
| `--color-danger`         | `--color-background`      | state or status words         | 4.5:1 | 6.49          | 7.11         | 6.04        | 6.98       |
| `--color-text-primary`   | `--color-sidebar`         | text                          | 4.5:1 | 15.42         | 15.30        | 15.89       | 15.15      |
| `--color-text-secondary` | `--color-sidebar`         | text                          | 4.5:1 | 5.25          | 6.90         | 7.14        | 7.58       |
| `--color-text-tertiary`  | `--color-sidebar`         | text                          | 4.5:1 | 5.25          | 5.94         | 5.58        | 5.76       |
| `--color-running`        | `--color-sidebar`         | state or status words         | 4.5:1 | 5.70          | 7.78         | 5.57        | 7.69       |
| `--color-info`           | `--color-sidebar`         | state or status words         | 4.5:1 | 8.47          | 11.03        | 5.45        | 7.37       |
| `--color-success`        | `--color-sidebar`         | state or status words         | 4.5:1 | 5.19          | 8.20         | 6.32        | 10.75      |
| `--color-warning`        | `--color-sidebar`         | state or status words         | 4.5:1 | 7.80          | 9.11         | 6.07        | 11.22      |
| `--color-danger`         | `--color-sidebar`         | state or status words         | 4.5:1 | 6.16          | 6.86         | 5.74        | 6.77       |
| `--color-text-primary`   | `--color-surface`         | text                          | 4.5:1 | 17.57         | 14.58        | 17.92       | 14.50      |
| `--color-text-secondary` | `--color-surface`         | text                          | 4.5:1 | 5.98          | 6.57         | 8.05        | 7.26       |
| `--color-text-tertiary`  | `--color-surface`         | text                          | 4.5:1 | 5.98          | 5.66         | 6.29        | 5.52       |
| `--color-running`        | `--color-surface`         | state or status words         | 4.5:1 | 6.50          | 7.41         | 6.29        | 7.36       |
| `--color-info`           | `--color-surface`         | state or status words         | 4.5:1 | 9.64          | 10.52        | 6.15        | 7.05       |
| `--color-success`        | `--color-surface`         | state or status words         | 4.5:1 | 5.91          | 7.82         | 7.13        | 10.29      |
| `--color-warning`        | `--color-surface`         | state or status words         | 4.5:1 | 8.88          | 8.68         | 6.85        | 10.74      |
| `--color-danger`         | `--color-surface`         | state or status words         | 4.5:1 | 7.01          | 6.54         | 6.47        | 6.48       |
| `--color-text-primary`   | `--color-surface-raised`  | text                          | 4.5:1 | 14.74         | 13.29        | 14.53       | 13.62      |
| `--color-text-secondary` | `--color-surface-raised`  | text                          | 4.5:1 | 5.01          | 5.99         | 6.53        | 6.82       |
| `--color-text-tertiary`  | `--color-surface-raised`  | text                          | 4.5:1 | 5.01          | 5.16         | 5.10        | 5.18       |
| `--color-running`        | `--color-surface-raised`  | state or status words         | 4.5:1 | 5.45          | 6.76         | 5.10        | 6.92       |
| `--color-info`           | `--color-surface-raised`  | state or status words         | 4.5:1 | 8.09          | 9.58         | 4.98        | 6.62       |
| `--color-success`        | `--color-surface-raised`  | state or status words         | 4.5:1 | 4.96          | 7.12         | 5.78        | 9.66       |
| `--color-warning`        | `--color-surface-raised`  | state or status words         | 4.5:1 | 7.45          | 7.91         | 5.56        | 10.09      |
| `--color-danger`         | `--color-surface-raised`  | state or status words         | 4.5:1 | 5.88          | 5.96         | 5.25        | 6.09       |
| `--color-text-primary`   | `--color-surface-strong`  | text                          | 4.5:1 | 14.06         | 12.11        | 13.37       | 12.53      |
| `--color-text-secondary` | `--color-surface-strong`  | text                          | 4.5:1 | 4.78          | 5.46         | 6.01        | 6.27       |
| `--color-text-tertiary`  | `--color-surface-strong`  | text                          | 4.5:1 | 4.78          | 4.70         | 4.69        | 4.77       |
| `--color-running`        | `--color-surface-strong`  | state or status words         | 4.5:1 | 5.20          | 6.16         | 4.69        | 6.36       |
| `--color-info`           | `--color-surface-strong`  | state or status words         | 4.5:1 | 7.72          | 8.73         | 4.59        | 6.09       |
| `--color-success`        | `--color-surface-strong`  | state or status words         | 4.5:1 | 4.73          | 6.49         | 5.32        | 8.89       |
| `--color-warning`        | `--color-surface-strong`  | state or status words         | 4.5:1 | 7.10          | 7.21         | 5.11        | 9.28       |
| `--color-danger`         | `--color-surface-strong`  | state or status words         | 4.5:1 | 5.61          | 5.43         | 4.83        | 5.60       |
| `--color-text-primary`   | `--color-surface-overlay` | text                          | 4.5:1 | 17.57         | 13.29        | 17.92       | 13.62      |
| `--color-text-secondary` | `--color-surface-overlay` | text                          | 4.5:1 | 5.98          | 5.99         | 8.05        | 6.82       |
| `--color-text-tertiary`  | `--color-surface-overlay` | text                          | 4.5:1 | 5.98          | 5.16         | 6.29        | 5.18       |
| `--color-running`        | `--color-surface-overlay` | state or status words         | 4.5:1 | 6.50          | 6.76         | 6.29        | 6.92       |
| `--color-info`           | `--color-surface-overlay` | state or status words         | 4.5:1 | 9.64          | 9.58         | 6.15        | 6.62       |
| `--color-success`        | `--color-surface-overlay` | state or status words         | 4.5:1 | 5.91          | 7.12         | 7.13        | 9.66       |
| `--color-warning`        | `--color-surface-overlay` | state or status words         | 4.5:1 | 8.88          | 7.91         | 6.85        | 10.09      |
| `--color-danger`         | `--color-surface-overlay` | state or status words         | 4.5:1 | 7.01          | 5.96         | 6.47        | 6.09       |
| `--color-accent`         | `--color-background`      | link text and selected border | 4.5:1 | 5.15          | 5.65         | 5.87        | 6.34       |
| `--color-focus-ring`     | `--color-background`      | focus ring                    | 3:1   | 5.15          | 5.65         | 5.87        | 8.34       |
| `--color-border-strong`  | `--color-background`      | control border                | 3:1   | 3.71          | 4.48         | 4.06        | 3.90       |
| `--color-idle`           | `--color-background`      | idle dot or ring              | 3:1   | 3.98          | 5.56         | 4.61        | 6.09       |
| `--color-accent`         | `--color-sidebar`         | link text and selected border | 4.5:1 | 4.89          | 5.45         | 5.57        | 6.15       |
| `--color-focus-ring`     | `--color-sidebar`         | focus ring                    | 3:1   | 4.89          | 5.45         | 5.57        | 8.09       |
| `--color-border-strong`  | `--color-sidebar`         | control border                | 3:1   | 3.52          | 4.32         | 3.86        | 3.78       |
| `--color-idle`           | `--color-sidebar`         | idle dot or ring              | 3:1   | 3.77          | 5.36         | 4.38        | 5.91       |
| `--color-accent`         | `--color-surface`         | link text and selected border | 4.5:1 | 5.57          | 5.20         | 6.29        | 5.89       |
| `--color-focus-ring`     | `--color-surface`         | focus ring                    | 3:1   | 5.57          | 5.20         | 6.29        | 7.74       |
| `--color-border-strong`  | `--color-surface`         | control border                | 3:1   | 4.01          | 4.12         | 4.35        | 3.62       |
| `--color-idle`           | `--color-surface`         | idle dot or ring              | 3:1   | 4.30          | 5.11         | 4.94        | 5.65       |
| `--color-accent`         | `--color-surface-raised`  | link text and selected border | 4.5:1 | 4.67          | 4.74         | 5.10        | 5.53       |
| `--color-focus-ring`     | `--color-surface-raised`  | focus ring                    | 3:1   | 4.67          | 4.74         | 5.10        | 7.27       |
| `--color-border-strong`  | `--color-surface-raised`  | control border                | 3:1   | 3.36          | 3.75         | 3.53        | 3.40       |
| `--color-idle`           | `--color-surface-raised`  | idle dot or ring              | 3:1   | 3.60          | 4.66         | 4.00        | 5.31       |
| `--color-accent`         | `--color-surface-overlay` | link text and selected border | 4.5:1 | 5.57          | 4.74         | 6.29        | 5.53       |
| `--color-focus-ring`     | `--color-surface-overlay` | focus ring                    | 3:1   | 5.57          | 4.74         | 6.29        | 7.27       |
| `--color-border-strong`  | `--color-surface-overlay` | control border                | 3:1   | 4.01          | 3.75         | 4.35        | 3.40       |
| `--color-idle`           | `--color-surface-overlay` | idle dot or ring              | 3:1   | 4.30          | 4.66         | 4.94        | 5.31       |
| `--color-idle`           | `--color-surface-strong`  | idle dot or ring              | 3:1   | 3.44          | 4.24         | 3.68        | 4.89       |
| `--color-text-primary`   | `--color-accent-subtle`   | selected text                 | 4.5:1 | 13.81         | 11.20        | 14.93       | 13.55      |
| `--color-text-on-accent` | `--color-accent`          | primary button                | 4.5:1 | 5.90          | 5.71         | 6.29        | 6.34       |
| `--color-text-on-accent` | `--color-accent-hover`    | primary button hover          | 4.5:1 | 7.53          | 7.21         | 7.90        | 7.93       |
| `--color-text-primary` | `--color-added-subtle@--color-background` | code on a diff line | 4.5:1 | 14.25 | 13.11 | 15.04 | 13.23 |
| `--color-text-tertiary` | `--color-added-subtle@--color-background` | line numbers on a diff line | 4.5:1 | 4.85 | 5.09 | 5.28 | 5.03 |
| `--color-text-primary` | `--color-removed-subtle@--color-background` | code on a diff line | 4.5:1 | 13.80 | 13.37 | 14.62 | 13.87 |
| `--color-text-tertiary` | `--color-removed-subtle@--color-background` | line numbers on a diff line | 4.5:1 | 4.69 | 5.19 | 5.13 | 5.28 |
| `--color-text-primary` | `--color-marker-subtle@--color-background` | code on a diff line | 4.5:1 | 13.57 | 11.85 | 14.48 | 13.27 |
| `--color-text-tertiary` | `--color-marker-subtle@--color-background` | line numbers on a diff line | 4.5:1 | 4.61 | 4.60 | 5.08 | 5.05 |
| `--color-success` | `--color-added-subtle@--color-background` | + sign | 4.5:1 | 4.79 | 7.03 | 5.98 | 9.39 |
| `--color-success` | `--color-marker-subtle@--color-background` | + sign of a marker line | 4.5:1 | 4.56 | 6.35 | 5.76 | 9.42 |
| `--color-danger` | `--color-removed-subtle@--color-background` | - sign | 4.5:1 | 5.51 | 5.99 | 5.28 | 6.20 |

A `tint@base` background is the translucent tint composited over the opaque base, as the browser draws it. Only the pairs the code viewer renders are checked: its rows always sit on `--color-background`; signs are checked as text (4.5:1).

### Separation of state colors

Colors that must be told apart differ in lightness, not only in hue (plan rule 12): CIELAB lightness (L\*) at least 6 apart for each pair below, and running and waiting also at least 20° of hue apart. The check enforces it for Briareu. Quiet keeps direction 2's values unchanged (rule 9), so its numbers are listed and not enforced; there, as everywhere, the dot's shape and the words carry the state.

| Pair                   | Briareu light | Briareu dark  | Quiet light   | Quiet dark     |
| ---------------------- | ------------- | ------------- | ------------- | -------------- |
| running and waiting    | 10.8 L\*, 43° | 11.7 L\*, 51° | 0.6 L\*, 21°  | 1.4 L\*, 23°   |
| warning and danger     | 6.4 L\*, 61°  | 9.1 L\*, 68°  | 1.5 L\*, 31°  | 16.6 L\*, 57°  |
| warning and the accent | 12.6 L\*, 34° | 16.1 L\*, 37° | 2.3 L\*, 124° | 19.5 L\*, 145° |
| danger and the accent  | 6.2 L\*, 27°  | 6.9 L\*, 31°  | 0.8 L\*, 93°  | 2.9 L\*, 88°   |

## Tooling

- `src/styles/tokens.css` mirrors this file; `npm run check:tokens` (part of `npm run lint`) fails when a token is missing from either, a value differs in any of the four combinations, a combination lacks a color token, a pair is under WCAG AA, or two Briareu state colors get too close in lightness.
- Fonts are loaded in `src/styles/global.css`; components never name a font family, only `--font-sans`, `--font-display` or `--font-mono`.
- Visual checks run in the real WebView under Xvfb (see `src/CLAUDE.md`), in both themes and both modes, at 1440x900 and at the 960x600 minimum.
