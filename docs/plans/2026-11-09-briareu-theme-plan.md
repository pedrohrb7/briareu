# Briareu brand and themes

- **Date:** 2026-11-09
- **Status:** Implemented (2026-11-09)
- **Related spec:** [`docs/specs/2026-11-09-briareu-theme-design.md`](../specs/2026-11-09-briareu-theme-design.md)

## Goal

The app carries the Briareu identity: symbol, app icon, fonts and voice. It offers two color themes: **Briareu** (the brand palette, default) and **Quiet** (today's palette). Each theme comes in light and dark. A new Settings screen lets the user pick the theme and set light or dark mode, or follow the system.

This is the second of two deliveries. It starts after the rename (`docs/plans/2026-11-09-briareu-rename-plan.md`).

## Context

The brand identity was drafted in a Design System artifact on claude.ai (2026-11-09). It has a logo in six SVG versions and a warm palette from Greek pottery: clay (`argila`) on obsidian and marble, with Aegean blue (`egeu`) as support. It also has a type pairing (Bricolage Grotesque, Instrument Sans, JetBrains Mono) and voice rules.

`DESIGN_SYSTEM.md` is a product system: direction 2 "quiet", adopted on 2026-11-08. It is dense, separates surfaces by tone, shows state as a dot plus words, and must run offline in WebKitGTK, WebKit and WebView2. The brand fits into its token layer. The components reference tokens only, so a palette is a set of token values, not a component rewrite.

Decisions taken on 2026-11-09:

1. The artifact's palette becomes a full theme next to today's, not a replacement. Briareu is the default theme, Quiet the alternative.
2. Light and dark: System (default), Light or Dark, chosen next to the theme. This replaces "there is no manual toggle" in `DESIGN_SYSTEM.md`.
3. The brand fonts are global: every theme uses them, and a theme changes colors only.
4. The choice lives on a new Settings screen, which later hosts agents and integrations (PRD O30), profiles (O31) and the interface language (O25).
5. UI copy stays in English and follows the artifact's voice rules from now on. Brazilian Portuguese comes with O25.

Parts of the artifact are not adopted because they conflict with the product's principles:

| Artifact | Kept instead | Why |
| --- | --- | --- |
| Type scale with 15px body, 56px display | The 13px scale of `DESIGN_SYSTEM.md` | A dense tool for watching many agents. The artifact's scale fits a site and the README. |
| 1px borders on cards, no shadows | Surfaces separated by tone; shadows on overlays only | Principle 1. Overlays (inspector, toasts, dialogs) need the lift. |
| Fonts from a Google Fonts link | The same families, bundled | Principle 7: offline, and the CSP blocks remote content. |
| Radius scale 2 / 6 / 14px | The current radius scale | Already tuned to the component sizes, and the change would not show. |
| Lucide icons | The app's own thin line icons | Same drawing style (thin line, round caps). No new dependency. |

## Scope

**In scope:**

- The six logo SVGs in the repository, used as they are.
- The app icon regenerated from the icon version of the logo.
- The symbol in the sidebar brand row.
- The signature logo at the top of the README, with a light and a dark version.
- Instrument Sans as the UI face and Bricolage Grotesque as the display face, both bundled. JetBrains Mono stays.
- The Briareu theme: a value for every color token, in light and in dark.
- The Quiet theme: today's values, unchanged.
- The Settings screen with an Appearance section (theme and mode), opened from the sidebar and with a keyboard shortcut.
- Remembering the appearance choice across restarts.
- A pass over the existing English copy for the voice rules.
- `DESIGN_SYSTEM.md` updated: principles, a Brand section, a Themes section, both palettes, the display face. The token check covers both themes.

**Out of scope:**

- Brazilian Portuguese copy (O25).
- Other settings: agents and integrations (O30), profiles (O31), language (O25).
- Custom themes, accent pickers, per-orchestration themes.
- The artifact's brand graphic (concentric half-rings) in the app's empty states: a possible follow-up (open question 2).
- A product website and marketing visuals.

## Business rules

### Brand

1. The logo files are used exactly as delivered: never redrawn, recolored, rotated, outlined or retyped in another font. Their colors are fixed and do not change with the theme.
2. The sidebar brand row shows the symbol alone (`briareu-simbolo.svg`), at least 16px high, with clear space of twice the symbol's stem width around it. Its accessible name is "Briareu". It stays a button to Home, as today.
3. The app icon (window, taskbar, installers) comes from `briareu-icone.svg`: the marble symbol on a clay square. It is the same in every theme and mode.
4. The README opens with the signature logo: `briareu-assinatura.svg` on light backgrounds and `briareu-assinatura-negativo.svg` on dark ones.

### Typography

5. Instrument Sans replaces Inter for all UI text. JetBrains Mono stays for commands, paths, branches, SHAs, log lines and the metadata line. Bricolage Grotesque is used only for the empty-state heading, the form heading and page titles. It never appears on body text, controls, labels or data.
6. The type scale, weights and line heights of `DESIGN_SYSTEM.md` stay as they are. The fonts are bundled and work offline.
7. Changing the font does not add truncation or wrapping. At 960x600 and 1440x900, cards, sidebar rows, tabs and buttons show at least as much text as with Inter.

### Themes

8. There are two themes, Briareu and Quiet, each with a light and a dark mode. Every color token has a value in each of the four combinations.
9. Quiet keeps today's values exactly.
10. Briareu takes the artifact's colors for the roles they name (table below). It derives the tokens the artifact lacks in the same warm ramp.

    | Our token | Artifact token | Light | Dark |
    | --- | --- | --- | --- |
    | `--color-background` | `surface` | `#f4efe6` | `#14110e` |
    | `--color-surface` | `surface-raised` | `#fbf8f2` | `#1e1a16` |
    | `--color-border-subtle` | `line` | `#ddd4c5` | `#3a322a` |
    | `--color-text-primary` | `ink` | `#16120f` | `#f1ebe1` |
    | `--color-text-secondary` | `ink-muted` | `#685e53` | `#a99e90` |
    | `--color-accent`, `--color-focus-ring` | `argila` | `#b84a27` | `#e06a43` |
    | `--color-text-on-accent` | `on-argila` | `#ffffff` | `#1a0d07` |
    | `--color-accent-subtle` | `argila-soft` | `#f2d9cc` | `#4a2618` |
    | `--color-running` | `egeu` | `#1f5c99` | `#7baee3` |
    | `--color-success` | `oliva` | `#3f6b2e` | `#8ebb70` |
    | `--color-danger` | `alerta` | `#a3203a` | `#f27a8c` |

    Derived in the spec: `sidebar`, `surface-raised`, `surface-strong`, `surface-overlay`, `border-strong`, `text-tertiary`, `text-disabled`, `accent-hover`, `info`, `warning`, `idle`, the halo and the tints, the scrim and the shadows.
11. In Briareu the accent is `argila`. It marks the primary action (one per screen), the selection, the focus ring and the "needs you" dot. It is never used for an error, which is always `danger`.
12. The state colors stay apart in every theme and mode. Running and waiting must differ in hue and lightness. Warning, danger and the accent must differ in lightness, not only in hue. The dot shapes and the words still carry the state without color (principle 2).
13. Every text, state, icon and border pair meets WCAG AA in all four combinations: 4.5:1 for text, 3:1 for icons, dots, focus rings and meaningful borders. The token check fails otherwise.

### Appearance setting

14. The setting has two parts. **Theme** is Briareu or Quiet. **Mode** is System, Light or Dark. The defaults are Briareu and System.
15. In System mode the app follows the operating system and switches live when it changes. In Light or Dark mode the app ignores the system.
16. A change applies at once, everywhere, with no restart, no reload and no color transition. Open dialogs, toasts, the inspector and logs update too.
17. The choice is remembered across restarts. On startup the app shows the chosen theme and mode from the first frame, with no flash of another one.
18. The choice belongs to the desktop app on this machine. The CLI is not affected. The future web client will keep its own choice, as O25 plans for the language.
19. A stored choice that cannot be read, or names a theme that no longer exists, falls back to the defaults silently.
20. The native window frame follows the chosen mode where the platform allows it.

### Settings screen

21. Settings is a screen in the main area, like Home. A Settings row with a gear icon, pinned to the bottom of the sidebar, opens it. So does `Ctrl+,` (`Cmd+,` on macOS).
22. Its first section, Appearance, shows the two themes as selectable tiles. Each tile has a small preview of that palette in the current mode: a sidebar strip, a card, the accent and three state dots. Each has a name and one line of description. Mode is a segmented control: System, Light, Dark.
23. Both controls work with the keyboard and have radio semantics: arrow keys move the choice, and the choice is announced.
24. The screen fits the 960x600 minimum window without horizontal scrolling.

### Voice

25. UI copy uses sentence case in titles and buttons ("New orchestration", not "New Orchestration"). Actions start with the verb. There are no emoji and no exclamation marks. Uppercase appears only in section labels.
26. The product is always written "Briareu". A myth reference is rare: at most the slogan "A hundred arms, one mind.", and never in the working screens.

## Edge cases

- **The system switches to dark while the app is open.** System mode follows it live. Light and Dark ignore it.
- **The brand symbol in the Quiet theme.** It stays clay, by rule 1, next to an indigo accent. The symbol is the brand and the accent is the theme. No other clay appears in Quiet.
- **Quiet in light mode with a forced dark frame.** Rule 20 applies where the platform allows it. On Linux the frame comes from the GTK theme and may not follow, which is acceptable.
- **A screen opened before the stored choice is read.** Rule 17 forbids a visible default followed by a switch. The choice is read before the first paint.
- **A missing or corrupted choice**, for example after the user deleted app data. The defaults apply (rule 19), with no error shown.
- **Reduced motion.** Nothing changes: the switch is already instant (rule 16).
- **Tests and screenshots.** Tests run with the defaults unless a test sets a theme. The visual check covers both themes, both modes and both window sizes.

## Approach

### Screens

- **Sidebar:** the brand row gets the symbol (rule 2) and keeps the New button. A Settings row is pinned at the bottom (rule 21). It shows as current when Settings is open, like Home.
- **Settings:** the page title "Settings", the section label "APPEARANCE", then:
  - Theme: two tiles side by side. "Briareu: warm clay and marble, the brand palette." "Quiet: neutral grays with an indigo accent." The selected tile gets the accent border, as a selected card does today.
  - Mode: System / Light / Dark, with the hint "System follows your operating system."
  - There is no Save button: the choice applies and is kept at once.
- **Every other screen:** unchanged in layout. It takes the theme's colors and the new fonts.

### Order

1. Brand assets in the repository, the app icon and the README logo.
2. Fonts.
3. The Briareu palette derived and checked: tokens, contrast, state dots seen side by side, including a color vision deficiency simulation of the dots.
4. Theme and mode switching with the remembered choice.
5. The Settings screen.
6. The copy pass and `DESIGN_SYSTEM.md`.
7. The visual check in the real WebView. Every screen in 2 themes, 2 modes and 2 sizes.

### Docs

- `DESIGN_SYSTEM.md` stays the contract. Principle 4 becomes "one accent per theme". Principle 8 becomes "light and dark from the system or chosen by the user". New Brand and Themes sections. The color tables carry both themes.
- The prototype in `docs/concepts/ui-mockups/` stays the layout reference. Its README says its colors are the Quiet theme and that `DESIGN_SYSTEM.md` holds both palettes.

## Risks & mitigations

- **The logo files are not in the repository yet.** The artifact's assets cannot be read from outside the artifact, even though it is public. Pedro exports the six SVGs from the artifact page before step 1 starts. This blocks the delivery. Resolved on 2026-11-09: the six SVGs were read from the artifact's asset store with the Artifact tool and are in `src/assets/brand/`, with their checksums.
- **Warm status colors that look alike.** Clay, danger and warning are all warm. Rule 12 separates them by lightness. Step 3 looks at the dots side by side and through a color vision deficiency simulation, not only at the ratios.
- **Instrument Sans metrics differ from Inter's.** Rule 7 is checked at both window sizes before the fonts are accepted.
- **Four color sets double the visual check.** The Xvfb capture in `src/CLAUDE.md` is scripted over themes, modes and sizes.
- **WebView limits.** No `:has()` and no `color-mix()`. Themes are plain token overrides, so all three WebViews support them.

## Open questions

1. When local profiles (O31) arrive, does the appearance follow the profile or stay per machine? Leaning: per profile, like the agent CLI configuration.
2. Should the empty states use the brand's half-ring graphic? The artifact suggests it for empty states, and Home's empty state shows no live data, so it would not break principle 1. Decide after this delivery, with the app in hand.
