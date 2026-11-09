import { useContext } from "react";

import { AppearanceContext, type AppearanceApi } from "./appearanceContext";

/** The appearance choice and its setters (DESIGN_SYSTEM.md, Themes). */
export function useAppearance(): AppearanceApi {
  const api = useContext(AppearanceContext);
  if (api === null) {
    throw new Error("useAppearance must be used inside <AppearanceProvider>");
  }
  return api;
}
