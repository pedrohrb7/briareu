// The appearance choice: which theme (Briareu or Quiet) and which mode (System, Light, Dark).
// The choice belongs to this app on this machine (plan rule 18): it lives in the WebView's
// localStorage, never in the core. public/appearance-boot.js applies the same rules before the
// first paint; src/lib/appearanceBoot.test.ts keeps the two in step. No React and no copy here.

export type ThemeName = "briareu" | "quiet";
export type Mode = "system" | "light" | "dark";
export type ResolvedMode = "light" | "dark";

export interface Appearance {
  theme: ThemeName;
  mode: Mode;
}

export const THEMES: readonly ThemeName[] = ["briareu", "quiet"];
export const MODES: readonly Mode[] = ["system", "light", "dark"];

export const APPEARANCE_KEY = "briareu.appearance";
export const DEFAULT_APPEARANCE: Appearance = { theme: "briareu", mode: "system" };

/** The media query of the platform's preference, followed live in System mode. */
export const DARK_QUERY = "(prefers-color-scheme: dark)";

const VERSION = 1;

function isTheme(value: unknown): value is ThemeName {
  return typeof value === "string" && (THEMES as readonly string[]).includes(value);
}

function isMode(value: unknown): value is Mode {
  return typeof value === "string" && (MODES as readonly string[]).includes(value);
}

/**
 * The stored choice, or the defaults as a whole when it is missing, unreadable, from another
 * version or names a theme or mode that does not exist (rule 19). Never throws.
 */
export function parseAppearance(raw: string | null): Appearance {
  if (raw === null) {
    return DEFAULT_APPEARANCE;
  }
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    return DEFAULT_APPEARANCE;
  }
  if (typeof value !== "object" || value === null) {
    return DEFAULT_APPEARANCE;
  }
  const { v, theme, mode } = value as Record<string, unknown>;
  if (v !== VERSION || !isTheme(theme) || !isMode(mode)) {
    return DEFAULT_APPEARANCE;
  }
  return { theme, mode };
}

export function serializeAppearance(value: Appearance): string {
  return JSON.stringify({ v: VERSION, theme: value.theme, mode: value.mode });
}

/** System follows the platform; Light and Dark ignore it (rule 15). */
export function resolveMode(mode: Mode, systemDark: boolean): ResolvedMode {
  if (mode === "system") {
    return systemDark ? "dark" : "light";
  }
  return mode;
}

/**
 * Marks `root` so the token blocks of `tokens.css` apply to it and everything inside, and sets
 * `color-scheme` so the canvas and native controls match before any stylesheet loads.
 */
export function applyAppearance(root: HTMLElement, theme: ThemeName, resolved: ResolvedMode): void {
  root.setAttribute("data-theme", theme);
  root.setAttribute("data-mode", resolved);
  root.style.colorScheme = resolved;
}
