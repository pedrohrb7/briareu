# Design System - Orquestra

<!-- Source of truth for the desktop UI. src/styles/tokens.css mirrors every token below; `npm run check:tokens` fails when they differ or a contrast pair drops under WCAG AA. Change both together. -->

## Principles

Orquestra is a developer tool for watching many agents at once, so the UI is **dense but calm**: information first, nothing decorative that competes with live data. Neutral surfaces carry the content, one restrained indigo accent marks the primary action and the current selection, and color otherwise appears only to say something (a worker state, an error).

Hard rules that shape everything below:

1. **State is never shown by color alone.** Every worker state is a badge with a dot or icon plus the text label; every status message has words.
2. **Numbers line up.** Tokens, cost, durations and counts use tabular figures (`.tabular`). Commands, paths, branches, SHAs and log lines use the monospace face.
3. **Offline and self-contained.** Fonts are bundled in the app (`@fontsource-variable/*`, SIL OFL 1.1), never loaded from a CDN; the CSP blocks remote content. A system fallback stack stays in place.
4. **Light and dark are both first-class.** Both come from `prefers-color-scheme`; there is no manual toggle in phase 1. Every token has a value in each theme and every pair is contrast-checked in each.
5. **The WebView is not Chrome.** The UI runs in WebKitGTK, WebKit and WebView2. Stick to features all three support and check layout in the real app.

Tokens are CSS custom properties named by role. Components reference tokens only; a value that is not a token is a missing token, so add it here and in `tokens.css`.

## Color

Minimum contrast (WCAG AA): body text 4.5:1, large text 3:1, icons and borders that carry meaning 3:1. Measured ratios for every pair are in [Contrast](#contrast).

### Surfaces, borders

| Token                    | Light     | Dark      | Usage                                                                                |
| ------------------------ | --------- | --------- | ------------------------------------------------------------------------------------ |
| `--color-background`     | `#f6f7f9` | `#0f1115` | App background behind everything                                                     |
| `--color-surface`        | `#ffffff` | `#161920` | Header, sidebar, board columns, cards, panels                                        |
| `--color-surface-raised` | `#ffffff` | `#1d212a` | Dialogs, popovers, toasts, menus (separated by shadow, lighter than surface in dark) |
| `--color-surface-sunken` | `#eceef2` | `#0b0d10` | Inputs, log and code areas, inactive tab track                                       |
| `--color-surface-hover`  | `#f0f2f5` | `#1b1f27` | Hovered list row or ghost button on surface                                          |
| `--color-border-subtle`  | `#e1e4ea` | `#262a33` | Dividers, card and panel outlines (decorative, carries no meaning alone)             |
| `--color-border-strong`  | `#7d8494` | `#646c7c` | Input and checkbox borders, any border that identifies a control (3:1)               |

### Text

| Token                    | Light     | Dark      | Usage                                                                    |
| ------------------------ | --------- | --------- | ------------------------------------------------------------------------ |
| `--color-text-primary`   | `#16181d` | `#e6e8ec` | Titles, body, values                                                     |
| `--color-text-secondary` | `#4a5060` | `#a3aab7` | Labels, meta, descriptions                                               |
| `--color-text-tertiary`  | `#5f6676` | `#8a919e` | Placeholders, timestamps, hints (still 4.5:1)                            |
| `--color-text-disabled`  | `#9aa1ae` | `#565d6a` | Disabled controls only; exempt from contrast, never used for information |

### Accent and focus

| Token                    | Light     | Dark      | Usage                                                                |
| ------------------------ | --------- | --------- | -------------------------------------------------------------------- |
| `--color-accent`         | `#4f46e5` | `#8b85ff` | Primary button fill, links, selected indicator, active tab underline |
| `--color-accent-hover`   | `#4338ca` | `#a09bff` | Primary button hover and pressed                                     |
| `--color-accent-subtle`  | `#eceeff` | `#23234a` | Selected row or card background, accent badges                       |
| `--color-text-on-accent` | `#ffffff` | `#0f1115` | Text and icons on solid accent or solid danger fill                  |
| `--color-focus-ring`     | `#4f46e5` | `#a5a0ff` | Focus-visible outline                                                |

Accent is the only chromatic color on neutral surfaces. It fills the primary button and marks the selected card and the active tab; it is not used for decoration. `--color-accent` doubles as link text (4.5:1 on every surface).

### Status

| Token                    | Light     | Dark      | Usage                                                                  |
| ------------------------ | --------- | --------- | ---------------------------------------------------------------------- |
| `--color-success`        | `#166534` | `#4ade80` | Success text and icons (changed file added, copied confirmation)       |
| `--color-success-subtle` | `#e3f5e9` | `#12281c` | Success banner or toast background                                     |
| `--color-warning`        | `#8a4b05` | `#fbbf24` | Warning text and icons (dirty tree, bypass permissions, parse warning) |
| `--color-warning-subtle` | `#fdf1dc` | `#2b2410` | Warning banner background                                              |
| `--color-danger`         | `#b91c1c` | `#f87171` | Errors, destructive actions, deleted file                              |
| `--color-danger-subtle`  | `#fdeaea` | `#2e1618` | Error banner, stderr row background                                    |
| `--color-info`           | `#0b61b8` | `#60a5fa` | Informational text and icons                                           |
| `--color-info-subtle`    | `#e4f0fd` | `#12223a` | Info banner background                                                 |

Status colors express a message (banner, toast, inline field error, changed-file status), always with an icon or words next to the color. Warning text is a dark amber so it passes 4.5:1 on light surfaces.

### Worker states

Seven states, each a foreground (text, dot, icon) and a subtle background. The convention is a **badge**: a dot or icon in `-fg`, the text label in `-fg`, on `-bg`. The glyph differs per state so the badge reads without color.

| Token                    | Light     | Dark      | Usage                          |
| ------------------------ | --------- | --------- | ------------------------------ |
| `--state-queued-fg`      | `#4a5060` | `#a3aab7` | queued text, dot and icon      |
| `--state-queued-bg`      | `#eceef2` | `#232730` | queued badge background        |
| `--state-starting-fg`    | `#0f6a73` | `#2dd4bf` | starting text, dot and icon    |
| `--state-starting-bg`    | `#def3f4` | `#0f2a2b` | starting badge background      |
| `--state-running-fg`     | `#4338ca` | `#a09bff` | running text, dot and icon     |
| `--state-running-bg`     | `#eceeff` | `#23234a` | running badge background       |
| `--state-succeeded-fg`   | `#166534` | `#4ade80` | succeeded text, dot and icon   |
| `--state-succeeded-bg`   | `#e3f5e9` | `#12281c` | succeeded badge background     |
| `--state-failed-fg`      | `#b91c1c` | `#f87171` | failed text, dot and icon      |
| `--state-failed-bg`      | `#fdeaea` | `#2e1618` | failed badge background        |
| `--state-cancelled-fg`   | `#5f6676` | `#8a919e` | cancelled text, dot and icon   |
| `--state-cancelled-bg`   | `#eceef2` | `#232730` | cancelled badge background     |
| `--state-interrupted-fg` | `#8a4b05` | `#fbbf24` | interrupted text, dot and icon |
| `--state-interrupted-bg` | `#fdf1dc` | `#2b2410` | interrupted badge background   |

| State         | Glyph (shape)                   | Label       | Motion                        | Board column |
| ------------- | ------------------------------- | ----------- | ----------------------------- | ------------ |
| `queued`      | hollow circle                   | Queued      | none                          | Queued       |
| `starting`    | circle with a gap (spinner arc) | Starting    | arc rotates                   | Running      |
| `running`     | filled dot                      | Running     | dot pulses (opacity 1 to 0.4) | Running      |
| `succeeded`   | check mark                      | Succeeded   | none                          | Succeeded    |
| `failed`      | cross                           | Failed      | none                          | Failed       |
| `cancelled`   | square                          | Cancelled   | none                          | Stopped      |
| `interrupted` | pause bars                      | Interrupted | none                          | Stopped      |

`queued` and `cancelled` share a neutral gray on purpose (neither is an event worth attention); the glyph and the label tell them apart, and the board separates them into columns. The `running` pulse and the `starting` rotation stop under `prefers-reduced-motion`; the static glyph still differs.

### Overlay and elevation colors

| Token           | Light                                                              | Dark                                                       | Usage                                          |
| --------------- | ------------------------------------------------------------------ | ---------------------------------------------------------- | ---------------------------------------------- |
| `--color-scrim` | `rgb(15 17 21 / 0.45)`                                             | `rgb(0 0 0 / 0.6)`                                         | Dialog backdrop                                |
| `--shadow-sm`   | `0 1px 2px rgb(15 17 21 / 0.06)`                                   | `0 1px 2px rgb(0 0 0 / 0.4)`                               | Resting card (optional)                        |
| `--shadow-md`   | `0 4px 12px rgb(15 17 21 / 0.1), 0 1px 3px rgb(15 17 21 / 0.06)`   | `0 4px 12px rgb(0 0 0 / 0.5), 0 1px 3px rgb(0 0 0 / 0.4)`  | Worker panel when overlaying, popovers, toasts |
| `--shadow-lg`   | `0 16px 40px rgb(15 17 21 / 0.18), 0 2px 6px rgb(15 17 21 / 0.08)` | `0 16px 40px rgb(0 0 0 / 0.6), 0 2px 6px rgb(0 0 0 / 0.5)` | Dialogs                                        |

## Typography

Font families (bundled variable fonts first, then the system fallback):

| Token         | Value                                                                                                 | Usage                                             |
| ------------- | ----------------------------------------------------------------------------------------------------- | ------------------------------------------------- |
| `--font-sans` | `"Inter Variable", system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif` | UI text                                           |
| `--font-mono` | `"JetBrains Mono Variable", ui-monospace, "SF Mono", Menlo, Consolas, "Liberation Mono", monospace`   | Commands, paths, branches, SHAs, log lines, diffs |

- **UI:** Inter Variable (`@fontsource-variable/inter` 5.3.0, OFL-1.1), latin subset, weight axis 100-900.
- **Monospace:** JetBrains Mono Variable (`@fontsource-variable/jetbrains-mono` 5.3.0, OFL-1.1), latin subset, weight axis 100-800.
- Text outside the latin subset (Cyrillic, Greek, CJK, symbols in agent output) renders in the system font from the fallback stack. Adding a subset later is one `@font-face` block in `global.css`.
- Anti-aliasing is greyscale (`-webkit-font-smoothing`), and `text-size-adjust` is pinned so the WebView never rescales text.

### Type scale, UI font

Six steps. Body is 14px: this is a dense tool, and 13px is the floor for text people read for long (meta rows).

| Size token   | Size   | Line-height token | Line height | Weight token        | Weight | Usage                                                  |
| ------------ | ------ | ----------------- | ----------- | ------------------- | ------ | ------------------------------------------------------ |
| `--text-xs`  | `12px` | `--leading-xs`    | `16px`      | `--weight-medium`   | `500`  | Table and card captions, badge text, column counts     |
| `--text-sm`  | `13px` | `--leading-sm`    | `18px`      | `--weight-regular`  | `400`  | Card meta, secondary rows, buttons (small), tab labels |
| `--text-md`  | `14px` | `--leading-md`    | `20px`      | `--weight-regular`  | `400`  | Default body, form fields, buttons, list rows          |
| `--text-lg`  | `16px` | `--leading-lg`    | `24px`      | `--weight-semibold` | `600`  | Panel and dialog titles                                |
| `--text-xl`  | `20px` | `--leading-xl`    | `28px`      | `--weight-semibold` | `600`  | Page title, empty state title                          |
| `--text-2xl` | `24px` | `--leading-2xl`   | `32px`      | `--weight-semibold` | `600`  | Orchestration totals (cost, tokens) in the header      |

### Type scale, monospace

| Size token       | Size   | Line-height token   | Line height | Weight token       | Weight | Usage                                                          |
| ---------------- | ------ | ------------------- | ----------- | ------------------ | ------ | -------------------------------------------------------------- |
| `--text-mono-sm` | `12px` | `--leading-mono-sm` | `18px`      | `--weight-regular` | `400`  | Raw lines, event output, dense log rows                        |
| `--text-mono-md` | `13px` | `--leading-mono-md` | `20px`      | `--weight-regular` | `400`  | Commands, paths, branches, SHAs in cards and panels            |
| `--text-mono-lg` | `14px` | `--leading-mono-lg` | `22px`      | `--weight-regular` | `400`  | Editable monospace fields (repository path, allowlist entries) |

Monospace sizes are one pixel under the UI size at the same row so a mixed line (a sentence with a path in it) aligns on the baseline without looking larger.

### Weights

| Token               | Value | Usage                             |
| ------------------- | ----- | --------------------------------- |
| `--weight-regular`  | `400` | Body, log text                    |
| `--weight-medium`   | `500` | Captions, labels, badges, buttons |
| `--weight-semibold` | `600` | Titles, brand, totals             |

### Numbers

Use the `.tabular` class (`font-variant-numeric: tabular-nums`) on any number that updates live or sits in a column: input and output tokens, cost, elapsed time, counts, percentages. Monospace text is tabular by nature. Format rules for the values (compact tokens, USD with 4 decimals under $1) live in `lib/format.ts`.

## Spacing scale

A single 4px grid. Every margin, padding and gap is one of these. If a layout needs a value outside the scale, reconsider the layout.

| Token        | Value  | Usage                                            |
| ------------ | ------ | ------------------------------------------------ |
| `--space-1`  | `4px`  | Dot to label, icon to text, tight stacks         |
| `--space-2`  | `8px`  | Inside badges and dense rows, button icon gap    |
| `--space-3`  | `12px` | Card padding, gap between cards, field label gap |
| `--space-4`  | `16px` | Panel and page padding, gap between form fields  |
| `--space-5`  | `20px` | Dialog padding, section gaps in forms            |
| `--space-6`  | `24px` | Gap between sections                             |
| `--space-8`  | `32px` | Page vertical padding                            |
| `--space-10` | `40px` | Empty-state breathing room                       |
| `--space-12` | `48px` | Large empty-state stacks                         |
| `--space-16` | `64px` | Maximum, rare                                    |

## Layout

Layout tokens for the screens to come (header, sidebar, worker panel, board, rows).

| Token                  | Value   | Usage                                                                                          |
| ---------------------- | ------- | ---------------------------------------------------------------------------------------------- |
| `--size-header`        | `44px`  | App header height                                                                              |
| `--size-sidebar`       | `280px` | Orchestrations sidebar width                                                                   |
| `--size-worker-panel`  | `520px` | Worker panel width                                                                             |
| `--size-card-min`      | `184px` | Worker card minimum width                                                                      |
| `--size-column`        | `208px` | Board column width (card minimum plus column padding)                                          |
| `--gap-card`           | `12px`  | Gap between cards and between columns                                                          |
| `--size-row-sm`        | `28px`  | Dense row: changed file, raw line minimum                                                      |
| `--size-row`           | `40px`  | Standard list row, event row minimum                                                           |
| `--size-row-lg`        | `56px`  | Orchestration row in the sidebar (goal plus meta); the minimum, the row grows with its content |
| `--size-row-indicator` | `3px`   | Accent bar on the leading edge of the selected list row                                        |

Screen skeleton: a fixed header (`--size-header`), a sidebar (`--size-sidebar`) with the orchestrations list, and a main area. The board is five columns (Queued, Running, Succeeded, Failed, Stopped) in a grid of `minmax(--size-column, 1fr)` with `--gap-card` between columns and between cards: they share a wide window and scroll horizontally in a narrow one, and never squeeze a card under `--size-card-min`. From a 1440 px window, without the worker panel, all five fit side by side. Each column has its own title row and its own vertical scroll. Selecting a card opens the worker panel (`--size-worker-panel`): from `bp.docked` it sits beside the board, below it it overlays the board over the full height of the view (the orchestration header included), on `--z-panel` with `--shadow-md`.

### Breakpoints

The app is a desktop window (Tauri `minWidth` 960px, default 1280px); there is no mobile target. Breakpoints are window widths used in media queries (custom properties cannot be used in media queries, so these are documented constants).

| Name         | Width                  | Behavior                                                                                                |
| ------------ | ---------------------- | ------------------------------------------------------------------------------------------------------- |
| `bp.compact` | 960px (window minimum) | Sidebar and panel never dock together; the worker panel overlays the board (`--z-panel`, `--shadow-md`) |
| `bp.docked`  | 1360px                 | Sidebar (280) + two board columns + worker panel (520) fit: the panel docks beside the board            |

### Controls and icons

| Token                 | Value   | Usage                                                                  |
| --------------------- | ------- | ---------------------------------------------------------------------- |
| `--size-control-sm`   | `24px`  | Small button and icon button; the minimum target size (WCAG 2.2: 24px) |
| `--size-control`      | `32px`  | Default button, input, tab                                             |
| `--size-control-lg`   | `40px`  | Primary call to action, dialog buttons                                 |
| `--size-icon`         | `16px`  | Icon box                                                               |
| `--size-dot`          | `8px`   | State dot                                                              |
| `--focus-ring-width`  | `2px`   | Focus outline width                                                    |
| `--focus-ring-offset` | `2px`   | Focus outline offset                                                   |
| `--size-illustration` | `112px` | Empty-state illustration width                                         |
| `--measure-text`      | `44ch`  | Maximum line length of prose                                           |
| `--measure-dialog`    | `480px` | Dialog width                                                           |
| `--measure-dialog-wide` | `880px` | Wide dialog (the full text of a log entry); never wider than the window |
| `--measure-toast`     | `360px` | Toast width                                                            |
| `--measure-form`      | `720px` | Maximum width of the form column (new orchestration)                   |

## Radius and borders

| Token            | Value    | Usage                           |
| ---------------- | -------- | ------------------------------- |
| `--radius-sm`    | `4px`    | Badges, inline code, checkboxes |
| `--radius-md`    | `6px`    | Buttons, inputs, cards, tabs    |
| `--radius-lg`    | `10px`   | Dialogs, panels, toasts         |
| `--radius-full`  | `9999px` | Dots, pills                     |
| `--border-width` | `1px`    | All borders                     |

## Elevation

Flat by default: surfaces are separated by borders, not shadows. Three levels only (values in [Overlay and elevation colors](#overlay-and-elevation-colors)):

| Level | Token         | Used by                                          |
| ----- | ------------- | ------------------------------------------------ |
| 0     | none          | Header, sidebar, board, cards, rows              |
| 1     | `--shadow-sm` | Card on hover or when selected (optional)        |
| 2     | `--shadow-md` | Overlaying worker panel, menus, popovers, toasts |
| 3     | `--shadow-lg` | Dialogs, over `--color-scrim`                    |

In dark mode shadows are barely visible, so raised surfaces are also lighter (`--color-surface-raised`) and keep a `--color-border-subtle` outline.

## Motion

Motion explains a change (something entered, something selected); it never decorates. Short and quiet.

| Token             | Value                        | Usage                                                                                                  |
| ----------------- | ---------------------------- | ------------------------------------------------------------------------------------------------------ |
| `--duration-fast` | `100ms`                      | Hover and press color changes                                                                          |
| `--duration-base` | `160ms`                      | Tab underline, toast and menu enter, card selection                                                    |
| `--duration-slow` | `240ms`                      | Panel slide, dialog enter                                                                              |
| `--duration-loop` | `1000ms`                     | One turn of a looping indicator (spinner, `starting` arc); the `running` pulse takes 1.6 times as long |
| `--ease-standard` | `cubic-bezier(0.2, 0, 0, 1)` | State changes in place                                                                                 |
| `--ease-enter`    | `cubic-bezier(0, 0, 0.2, 1)` | Elements entering                                                                                      |
| `--ease-exit`     | `cubic-bezier(0.4, 0, 1, 1)` | Elements leaving                                                                                       |

- Transition only `color`, `background-color`, `border-color`, `opacity`, `transform` and `box-shadow`. Never animate layout properties on a board that updates live.
- Live data does not animate: a card moving to another column, a counter changing and a new log row appear at once. Only the `running` dot pulse and the `starting` arc loop.
- **Reduced motion:** under `prefers-reduced-motion: reduce`, `tokens.css` sets every `--duration-*` to `0.01ms` and `global.css` ends all animations and transitions at once (`animation-iteration-count: 1`). Looping animations must define their static (end) state as the neutral look, so the glyph is correct when the loop stops.

## Layers

| Token          | Value | Usage                                         |
| -------------- | ----- | --------------------------------------------- |
| `--z-base`     | `0`   | Normal flow                                   |
| `--z-sticky`   | `10`  | Sticky headers (column titles, panel tab bar) |
| `--z-panel`    | `20`  | Worker panel when it overlays the board       |
| `--z-dropdown` | `30`  | Menus and popovers                            |
| `--z-scrim`    | `40`  | Dialog backdrop                               |
| `--z-dialog`   | `50`  | Dialogs                                       |
| `--z-toast`    | `60`  | Toasts                                        |
| `--z-tooltip`  | `70`  | Tooltips                                      |

## Component conventions

Primitives (`ui/Button`, `Badge`, `StateBadge`, `Tabs`, `Dialog`, `Notice`, `CopyButton`, `TextField`, `TextArea`, `Toast`, `Skeleton`, `Spinner`) are created when the first screen needs them, in `src/ui/` with a CSS module each. They take explicit variants (`variant="primary"`), not boolean flags, and compose through `children`. A component goes to `ui/` only if a second feature would reuse it as is; anything knowing about workers, orchestrations or events lives in `components/<feature>/`. All sizing, spacing, color and type come from the tokens above.

### Buttons

| Variant     | Look                                                                                                               | Use                                                                                                     |
| ----------- | ------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------- |
| `primary`   | `--color-accent` fill, `--color-text-on-accent` text; hover `--color-accent-hover`                                 | The one main action per view (Start, Create)                                                            |
| `secondary` | `--color-surface` fill, `--color-border-strong` border, `--color-text-primary` text; hover `--color-surface-hover` | Other actions (Browse, Add subtask, Copy)                                                               |
| `ghost`     | No fill or border, `--color-text-secondary` text; hover `--color-surface-hover`                                    | Toolbar and inline actions, icon buttons (always with an accessible name)                               |
| `danger`    | `--color-danger` fill, `--color-text-on-accent` text                                                               | Only actions that stop or delete (Cancel worker); confirm in a dialog when the effect is not reversible |

- Heights `--size-control-sm` / `--size-control` / `--size-control-lg`; horizontal padding `--space-3`; radius `--radius-md`; label `--text-md` at `--weight-medium` (`--text-sm` for the small size).
- Disabled: `--color-text-disabled` text, `--color-surface-sunken` fill, no hover, `aria-disabled` or `disabled`. A disabled button that needs explaining shows the reason next to it as text.
- Pending: the label stays, a `Spinner` replaces the leading icon, `aria-busy="true"`, and clicks are ignored (no double submit).

### Text fields

- Label always visible above the field (`--text-sm`, `--weight-medium`, `--color-text-secondary`), linked with `for`/`id`. Placeholder is an example, never the label.
- Field: `--size-control` high, `--color-surface-sunken` fill, `--border-width` solid `--color-border-strong`, `--radius-md`, `--space-3` side padding. Paths, branches and commands use `--font-mono` at `--text-mono-lg`.
- Hover: border `--color-text-tertiary`. Focus: border `--color-accent` plus the focus ring. Invalid: border `--color-danger`, `aria-invalid="true"`, the message below in `--color-danger` with an icon, linked with `aria-describedby`. Helper text uses `--color-text-tertiary`.
- Validate on blur and on submit, not on every keystroke; show server errors next to the field they name.

### Badges

- Height `--space-5`, side padding `--space-2`, gap `--space-1`, radius `--radius-sm`, text `--text-xs` at `--weight-medium`.
- **State badge:** `-bg` fill, `-fg` text, with the dot or icon from the state table before the label. Never a dot alone, never color alone. The dot is `--size-dot`, icons are `--size-icon` minus padding.
- **Status badge** (warning, danger, info, success): the same shape with `--color-*-subtle` fill and `--color-*` text and an icon, for notes like "repository missing" or "bypass permissions".
- Neutral badge (provider, model): `--color-surface-sunken` fill, `--color-text-secondary` text; the model name is mono.

### Cards

- Worker card: a `<button>` (or a link) with an accessible name of title and state. `--color-surface` fill, `--border-width` solid `--color-border-subtle`, `--radius-md`, padding `--space-3`, vertical gap `--space-2`, minimum width `--size-card-min`.
- Content order: title (`--text-md`, `--weight-medium`, one line, ellipsis, full text in `title`), state badge, provider and model (neutral badges), numbers row (elapsed, input and output tokens, cost; `.tabular`, `--text-sm`, tokens and cost marked "est." while running), last step (mono, `--text-mono-sm`, one line with an ellipsis, full text in `title`), denial count when above zero (warning badge), failure reason in words when failed (`--color-danger`), the bypass-permissions warning badge. A queued card has no numbers: it says it waits for a free slot. A worker that failed before any message says "No usage reported" instead of dashes.
- Hover: `--color-surface-hover` and `--color-border-strong`. Selected (its panel is open): `--color-accent-subtle` fill, `--color-accent` border and `aria-pressed="true"`; the card is a toggle, so a second click closes the panel. Focus: the ring, never replaced; when the panel closes, focus returns to its card. The accessible name is the title and the state; the numbers, last step and flags are its description.
- A card's position and content change in place without animation (live data).

### Tabs

- ARIA tabs pattern: `role="tablist"`, `role="tab"` with `aria-selected` and `aria-controls`, `role="tabpanel"` labelled by its tab. Roving `tabindex`; Left/Right move and activate, Home/End jump to first and last.
- Bar `--size-control` high with a `--border-width` bottom border `--color-border-subtle`; tab label `--text-sm`, `--weight-medium`, `--color-text-secondary`, active `--color-text-primary` with a `--focus-ring-width` `--color-accent` underline. Counts next to a label are `.tabular`.
- The tab bar is sticky (`--z-sticky`) inside the worker panel.

### Dialogs

- Native `<dialog>` opened with `showModal()` (focus trap, Escape and inert background for free) or an equivalent with the same behavior. `--color-surface-raised`, `--radius-lg`, `--shadow-lg`, width `--measure-dialog`, padding `--space-5`, over `--color-scrim` at `--z-dialog`.
- `size="wide"` (width `--measure-dialog-wide`, never wider than the window) is for the full text of a log entry or raw line; its text sits in a `--color-surface-sunken` mono block that scrolls inside the dialog.
- Structure: title (`--text-lg`, `aria-labelledby`), body, footer with actions right-aligned: secondary (Cancel) then primary or danger. Initial focus goes to the safest action (Cancel) for destructive dialogs, otherwise the first field.
- Escape and the backdrop close it unless closing would lose input; focus returns to the element that opened it. Enter animation: `--duration-slow`, `--ease-enter`, fade plus a `--space-1` rise.

### Toasts

- Bottom-right stack, `--z-toast`, width `--measure-toast`, `--color-surface-raised`, `--shadow-md`, `--radius-lg`, a status icon, message (`--text-sm`) and an optional action. A live region: `role="status"` (`role="alert"` for errors).
- Auto-dismiss after 6 seconds, paused on hover and focus; errors stay until dismissed. Toasts confirm or report something that already happened; blocking problems use an inline banner or dialog.

### Empty, loading and error states

Every async view has all four states: loading, error, empty, success.

| State   | Convention                                                                                                                                                                                                                                      |
| ------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Empty   | Centered in the region, `--measure-text` wide: illustration (decorative, `aria-hidden`), `--text-xl` title, one or two sentences in `--color-text-secondary`, and the single next action as a primary button when there is one. Calm, no humor. |
| Loading | A skeleton of the final layout (`--color-surface-sunken` blocks, no shimmer under reduced motion) for lists and the board; a `Spinner` with a text label only for a short action. Regions set `aria-busy="true"`.                               |
| Error   | An inline banner or centered block: danger icon, what failed in plain words, the reason when known, and a Retry button. Never only a color. Raw backend codes go in a secondary mono line.                                                      |
| Success | The content. Confirmations of actions use a toast.                                                                                                                                                                                              |

### Lists and logs

- List row: `--size-row` (orchestrations: `--size-row-lg`), `--space-3` side padding, `--color-border-subtle` divider, hover `--color-surface-hover`, selected `--color-accent-subtle` with an accent indicator bar on the leading edge. Rows are links or buttons, never a clickable `div`.
- Event and raw rows sit on `--color-surface-sunken`; commands, paths, output and raw lines are mono (`--text-mono-sm`), messages stay in the UI face. A row is the time (mono, `--color-text-tertiary`), a label (`--text-xs`, `--weight-semibold`) and a headline, with the body under it. `stderr` rows get `--color-danger-subtle` with a "stderr" label, parse warnings and denials `--color-warning-subtle` with a "warning" or "Denied" label, provider errors `--color-danger-subtle`; state changes, usage and process facts are quiet (`--color-text-secondary`). The output of a command or tool call sits under it behind a `--focus-ring-width` rule in `--color-border-strong`, not in a row of its own.
- Long content is collapsed in the list (events: 8 lines or 480 characters; raw lines: 3 lines or 200 characters, ending in "...") and a ghost "Show full" button opens it in the wide dialog. Content the core cut at 16 KiB is fetched whole when the dialog opens; content that was only collapsed is shown from what the list holds.
- Virtualized lists (events, raw lines) follow the tail while the user is at the bottom; scrolling up stops that and shows a secondary "Jump to latest" button, centered at the bottom of the list on `--shadow-md`. Rows keep their measured height, so a result can arrive under its command.
- Changed files: a status letter (A added, M modified, D deleted, T type changed) plus a status color (`--color-success`, `--color-warning`, `--color-danger`, `--color-info`) and the word for assistive technology, path in mono, the folder shrinking with an ellipsis before the file name does (the full path in `title`).

### Focus and keyboard

- Every interactive element shows `:focus-visible`: `--focus-ring-width` solid `--color-focus-ring` at `--focus-ring-offset` (set globally in `global.css`). Never `outline: none` without an equivalent.
- Tab order follows visual order. Board: each card is a tab stop; Enter or Space opens the panel; Escape closes the panel and returns focus to the card. Lists use Up/Down only when they are a composite widget (tabs, menus); otherwise plain tab stops.
- Dialogs trap focus and restore it. Shortcuts are never the only way to do something.

## Accessibility baseline

- Focus states visible on every interactive element, never removed without an equivalent replacement (ring at least 3:1 on all surfaces, measured below).
- State and status are never conveyed by color alone: a glyph or icon plus a text label always accompanies the color.
- Text contrast 4.5:1, large text and meaningful icons and borders 3:1, in both themes, verified by `npm run check:tokens`.
- Pointer targets at least 24x24px (WCAG 2.2 target size); this is a mouse and keyboard desktop app, with `--size-control` (32px) as the default.
- Every interactive element reachable and operable by keyboard alone; semantic HTML (`button`, `a`, `label`, `dialog`, landmarks) over `div`s with click handlers. ARIA only where semantics are missing.
- Live updates do not steal focus. Counters and logs are not announced on every change; only toasts and errors use live regions.
- Motion respects `prefers-reduced-motion` (see [Motion](#motion)).
- Layout works from the window minimum (960px wide) up; text never overflows its container (truncate with `title`, or wrap).

## Contrast

Measured by `scripts/check-tokens.js` (WCAG 2.x relative luminance), light and dark. Re-run `npm run check:tokens -- --table` after any color change and paste the result here. Every row passes its minimum.

Summary of the one correction made while designing: `--color-success` (and `--state-succeeded-fg`) started at `#15803d` and measured 4.32:1 on `--color-surface-sunken` and 4.42:1 on its own subtle background in light mode, so it was darkened to `#166534`. Every other token passed on the first measurement. `--color-text-disabled` is intentionally not in the table: disabled text is exempt from WCAG contrast and never carries information.

| Foreground               | Background               | Role                  | Min   | Light | Dark  |
| ------------------------ | ------------------------ | --------------------- | ----- | ----- | ----- |
| `--color-text-primary`   | `--color-background`     | text                  | 4.5:1 | 16.57 | 15.40 |
| `--color-text-secondary` | `--color-background`     | text                  | 4.5:1 | 7.51  | 8.09  |
| `--color-text-tertiary`  | `--color-background`     | text                  | 4.5:1 | 5.37  | 5.96  |
| `--color-accent`         | `--color-background`     | link text             | 4.5:1 | 5.87  | 6.21  |
| `--color-focus-ring`     | `--color-background`     | focus ring            | 3:1   | 5.87  | 8.16  |
| `--color-border-strong`  | `--color-background`     | control border        | 3:1   | 3.50  | 3.58  |
| `--color-success`        | `--color-background`     | status text           | 4.5:1 | 6.65  | 10.84 |
| `--color-warning`        | `--color-background`     | status text           | 4.5:1 | 6.34  | 11.32 |
| `--color-danger`         | `--color-background`     | status text           | 4.5:1 | 6.04  | 6.83  |
| `--color-info`           | `--color-background`     | status text           | 4.5:1 | 5.73  | 7.43  |
| `--state-queued-fg`      | `--color-background`     | state dot or icon     | 3:1   | 7.51  | 8.09  |
| `--state-starting-fg`    | `--color-background`     | state dot or icon     | 3:1   | 5.88  | 10.15 |
| `--state-running-fg`     | `--color-background`     | state dot or icon     | 3:1   | 7.37  | 7.76  |
| `--state-succeeded-fg`   | `--color-background`     | state dot or icon     | 3:1   | 6.65  | 10.84 |
| `--state-failed-fg`      | `--color-background`     | state dot or icon     | 3:1   | 6.04  | 6.83  |
| `--state-cancelled-fg`   | `--color-background`     | state dot or icon     | 3:1   | 5.37  | 5.96  |
| `--state-interrupted-fg` | `--color-background`     | state dot or icon     | 3:1   | 6.34  | 11.32 |
| `--color-text-primary`   | `--color-surface`        | text                  | 4.5:1 | 17.76 | 14.34 |
| `--color-text-secondary` | `--color-surface`        | text                  | 4.5:1 | 8.05  | 7.53  |
| `--color-text-tertiary`  | `--color-surface`        | text                  | 4.5:1 | 5.76  | 5.55  |
| `--color-accent`         | `--color-surface`        | link text             | 4.5:1 | 6.29  | 5.78  |
| `--color-focus-ring`     | `--color-surface`        | focus ring            | 3:1   | 6.29  | 7.60  |
| `--color-border-strong`  | `--color-surface`        | control border        | 3:1   | 3.75  | 3.33  |
| `--color-success`        | `--color-surface`        | status text           | 4.5:1 | 7.13  | 10.09 |
| `--color-warning`        | `--color-surface`        | status text           | 4.5:1 | 6.80  | 10.54 |
| `--color-danger`         | `--color-surface`        | status text           | 4.5:1 | 6.47  | 6.36  |
| `--color-info`           | `--color-surface`        | status text           | 4.5:1 | 6.15  | 6.92  |
| `--state-queued-fg`      | `--color-surface`        | state dot or icon     | 3:1   | 8.05  | 7.53  |
| `--state-starting-fg`    | `--color-surface`        | state dot or icon     | 3:1   | 6.31  | 9.45  |
| `--state-running-fg`     | `--color-surface`        | state dot or icon     | 3:1   | 7.90  | 7.23  |
| `--state-succeeded-fg`   | `--color-surface`        | state dot or icon     | 3:1   | 7.13  | 10.09 |
| `--state-failed-fg`      | `--color-surface`        | state dot or icon     | 3:1   | 6.47  | 6.36  |
| `--state-cancelled-fg`   | `--color-surface`        | state dot or icon     | 3:1   | 5.76  | 5.55  |
| `--state-interrupted-fg` | `--color-surface`        | state dot or icon     | 3:1   | 6.80  | 10.54 |
| `--color-text-primary`   | `--color-surface-raised` | text                  | 4.5:1 | 17.76 | 13.14 |
| `--color-text-secondary` | `--color-surface-raised` | text                  | 4.5:1 | 8.05  | 6.90  |
| `--color-text-tertiary`  | `--color-surface-raised` | text                  | 4.5:1 | 5.76  | 5.08  |
| `--color-accent`         | `--color-surface-raised` | link text             | 4.5:1 | 6.29  | 5.29  |
| `--color-focus-ring`     | `--color-surface-raised` | focus ring            | 3:1   | 6.29  | 6.96  |
| `--color-border-strong`  | `--color-surface-raised` | control border        | 3:1   | 3.75  | 3.05  |
| `--color-success`        | `--color-surface-raised` | status text           | 4.5:1 | 7.13  | 9.25  |
| `--color-warning`        | `--color-surface-raised` | status text           | 4.5:1 | 6.80  | 9.65  |
| `--color-danger`         | `--color-surface-raised` | status text           | 4.5:1 | 6.47  | 5.83  |
| `--color-info`           | `--color-surface-raised` | status text           | 4.5:1 | 6.15  | 6.34  |
| `--state-queued-fg`      | `--color-surface-raised` | state dot or icon     | 3:1   | 8.05  | 6.90  |
| `--state-starting-fg`    | `--color-surface-raised` | state dot or icon     | 3:1   | 6.31  | 8.66  |
| `--state-running-fg`     | `--color-surface-raised` | state dot or icon     | 3:1   | 7.90  | 6.62  |
| `--state-succeeded-fg`   | `--color-surface-raised` | state dot or icon     | 3:1   | 7.13  | 9.25  |
| `--state-failed-fg`      | `--color-surface-raised` | state dot or icon     | 3:1   | 6.47  | 5.83  |
| `--state-cancelled-fg`   | `--color-surface-raised` | state dot or icon     | 3:1   | 5.76  | 5.08  |
| `--state-interrupted-fg` | `--color-surface-raised` | state dot or icon     | 3:1   | 6.80  | 9.65  |
| `--color-text-primary`   | `--color-surface-sunken` | text                  | 4.5:1 | 15.29 | 15.86 |
| `--color-text-secondary` | `--color-surface-sunken` | text                  | 4.5:1 | 6.93  | 8.33  |
| `--color-text-tertiary`  | `--color-surface-sunken` | text                  | 4.5:1 | 4.95  | 6.14  |
| `--color-accent`         | `--color-surface-sunken` | link text             | 4.5:1 | 5.41  | 6.39  |
| `--color-focus-ring`     | `--color-surface-sunken` | focus ring            | 3:1   | 5.41  | 8.41  |
| `--color-border-strong`  | `--color-surface-sunken` | control border        | 3:1   | 3.23  | 3.69  |
| `--color-success`        | `--color-surface-sunken` | status text           | 4.5:1 | 6.14  | 11.17 |
| `--color-warning`        | `--color-surface-sunken` | status text           | 4.5:1 | 5.85  | 11.66 |
| `--color-danger`         | `--color-surface-sunken` | status text           | 4.5:1 | 5.57  | 7.03  |
| `--color-info`           | `--color-surface-sunken` | status text           | 4.5:1 | 5.29  | 7.65  |
| `--state-queued-fg`      | `--color-surface-sunken` | state dot or icon     | 3:1   | 6.93  | 8.33  |
| `--state-starting-fg`    | `--color-surface-sunken` | state dot or icon     | 3:1   | 5.43  | 10.45 |
| `--state-running-fg`     | `--color-surface-sunken` | state dot or icon     | 3:1   | 6.80  | 7.99  |
| `--state-succeeded-fg`   | `--color-surface-sunken` | state dot or icon     | 3:1   | 6.14  | 11.17 |
| `--state-failed-fg`      | `--color-surface-sunken` | state dot or icon     | 3:1   | 5.57  | 7.03  |
| `--state-cancelled-fg`   | `--color-surface-sunken` | state dot or icon     | 3:1   | 4.95  | 6.14  |
| `--state-interrupted-fg` | `--color-surface-sunken` | state dot or icon     | 3:1   | 5.85  | 11.66 |
| `--color-success`        | `--color-success-subtle` | status text on subtle | 4.5:1 | 6.28  | 8.95  |
| `--color-warning`        | `--color-warning-subtle` | status text on subtle | 4.5:1 | 6.08  | 9.23  |
| `--color-danger`         | `--color-danger-subtle`  | status text on subtle | 4.5:1 | 5.59  | 6.10  |
| `--color-info`           | `--color-info-subtle`    | status text on subtle | 4.5:1 | 5.32  | 6.28  |
| `--color-text-on-accent` | `--color-accent`         | primary button        | 4.5:1 | 6.29  | 6.21  |
| `--color-text-on-accent` | `--color-accent-hover`   | primary button hover  | 4.5:1 | 7.90  | 7.76  |
| `--color-text-on-accent` | `--color-danger`         | danger button         | 4.5:1 | 6.47  | 6.83  |
| `--color-accent`         | `--color-accent-subtle`  | accent on subtle      | 4.5:1 | 5.46  | 4.89  |
| `--color-text-primary`   | `--color-accent-subtle`  | selected row          | 4.5:1 | 15.43 | 12.13 |
| `--color-text-primary`   | `--color-surface-hover`  | hovered row           | 4.5:1 | 15.83 | 13.46 |
| `--color-text-secondary` | `--color-surface-hover`  | hovered row           | 4.5:1 | 7.18  | 7.07  |
| `--state-queued-fg`      | `--state-queued-bg`      | state badge           | 4.5:1 | 6.93  | 6.40  |
| `--state-starting-fg`    | `--state-starting-bg`    | state badge           | 4.5:1 | 5.48  | 8.14  |
| `--state-running-fg`     | `--state-running-bg`     | state badge           | 4.5:1 | 6.86  | 6.12  |
| `--state-succeeded-fg`   | `--state-succeeded-bg`   | state badge           | 4.5:1 | 6.28  | 8.95  |
| `--state-failed-fg`      | `--state-failed-bg`      | state badge           | 4.5:1 | 5.59  | 6.10  |
| `--state-cancelled-fg`   | `--state-cancelled-bg`   | state badge           | 4.5:1 | 4.95  | 4.72  |
| `--state-interrupted-fg` | `--state-interrupted-bg` | state badge           | 4.5:1 | 6.08  | 9.23  |

## Tooling

- `npm run check:tokens` verifies that this file and `src/styles/tokens.css` list the same tokens with the same values (light and dark), and re-measures every contrast pair above. It exits non-zero on any difference or failure.
- Fonts: `@fontsource-variable/inter` and `@fontsource-variable/jetbrains-mono`, pinned exact, license OFL-1.1 (the license files ship inside the packages). Only the `latin` woff2 of each is referenced, so Vite copies only those two files into `dist/assets/`.
