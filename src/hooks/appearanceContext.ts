import { createContext } from "react";

import type { Appearance, Mode, ResolvedMode, ThemeName } from "../lib/appearance";

export interface AppearanceApi {
  appearance: Appearance;
  /** The mode in effect: the platform's in System mode, else the chosen one. */
  resolved: ResolvedMode;
  setTheme: (theme: ThemeName) => void;
  setMode: (mode: Mode) => void;
}

export const AppearanceContext = createContext<AppearanceApi | null>(null);
