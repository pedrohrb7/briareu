// Copy of the Settings screen: whole sentences, one place (src/CLAUDE.md).

import type { Mode, ThemeName } from "../../lib/appearance";

export const SETTINGS_TITLE = "Settings";
export const APPEARANCE_LABEL = "Appearance";
export const THEME_LABEL = "Theme";
export const MODE_LABEL = "Mode";
export const MODE_HINT = "System follows your operating system.";

export const THEME_TEXT: Record<ThemeName, { name: string; description: string }> = {
  briareu: { name: "Briareu", description: "Warm clay and marble, the brand palette." },
  quiet: { name: "Quiet", description: "Neutral grays with an indigo accent." },
};

export const MODE_TEXT: Record<Mode, string> = {
  system: "System",
  light: "Light",
  dark: "Dark",
};
