import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from "react";

import {
  APPEARANCE_KEY,
  DARK_QUERY,
  applyAppearance,
  parseAppearance,
  resolveMode,
  serializeAppearance,
  type Appearance,
  type Mode,
  type ThemeName,
} from "../lib/appearance";
import type { Transport } from "../lib/transport";
import { AppearanceContext, type AppearanceApi } from "./appearanceContext";

/** The platform's preference, or none where the host has no media queries (tests, old hosts). */
function darkQuery(): MediaQueryList | null {
  return typeof window.matchMedia === "function" ? window.matchMedia(DARK_QUERY) : null;
}

/** The platform's preference as an external store, so System mode follows it live (rule 15). */
function subscribeToSystem(onChange: () => void): () => void {
  const query = darkQuery();
  if (query === null) {
    return () => undefined;
  }
  query.addEventListener("change", onChange);
  return () => {
    query.removeEventListener("change", onChange);
  };
}

function systemPrefersDark(): boolean {
  return darkQuery()?.matches ?? false;
}

function readStored(): Appearance {
  try {
    return parseAppearance(window.localStorage.getItem(APPEARANCE_KEY));
  } catch {
    return parseAppearance(null);
  }
}

function store(value: Appearance): void {
  try {
    window.localStorage.setItem(APPEARANCE_KEY, serializeAppearance(value));
  } catch {
    // Not kept for the next start, but it still applies now (rule 19: no error shown).
  }
}

/**
 * Owns the appearance choice: starts from what public/appearance-boot.js already applied, keeps
 * <html> marked with the theme and the resolved mode, stores every change, follows the platform
 * while in System mode, and keeps the native window frame in the chosen mode (`host`).
 */
export function AppearanceProvider({
  host,
  children,
}: {
  host: Pick<Transport, "setWindowTheme">;
  children: ReactNode;
}) {
  const [appearance, setAppearance] = useState(readStored);
  const systemDark = useSyncExternalStore(subscribeToSystem, systemPrefersDark);
  // System mode follows the platform; Light and Dark ignore it (rule 15).
  const resolved = resolveMode(appearance.mode, systemDark);

  // A layout effect runs before the browser paints the update, so a change shows at once, with
  // no frame of the old theme (rule 16). `data-switching` turns transitions off (global.css) while
  // the new tokens are applied, so no hover color fades into the new theme.
  const applied = useRef(false);
  useLayoutEffect(() => {
    const root = document.documentElement;
    if (!applied.current) {
      // The first application repeats what the boot script did before the first paint.
      applied.current = true;
      applyAppearance(root, appearance.theme, resolved);
      return;
    }
    root.setAttribute("data-switching", "");
    applyAppearance(root, appearance.theme, resolved);
    // Forces the style recalculation now, while transitions are off.
    root.getBoundingClientRect();
    const frame = requestAnimationFrame(() => {
      root.removeAttribute("data-switching");
    });
    return () => {
      cancelAnimationFrame(frame);
      root.removeAttribute("data-switching");
    };
  }, [appearance.theme, resolved]);

  // The native frame, at start (which also shows the window) and on every mode change (rule 20).
  useEffect(() => {
    host.setWindowTheme(appearance.mode === "system" ? null : appearance.mode).catch(() => undefined);
  }, [host, appearance.mode]);

  // Kept for the next start. Also rewrites an unreadable stored value as the defaults.
  useEffect(() => {
    store(appearance);
  }, [appearance]);

  const update = useCallback((change: Partial<Appearance>) => {
    setAppearance((current) => ({ ...current, ...change }));
  }, []);

  const api = useMemo<AppearanceApi>(
    () => ({
      appearance,
      resolved,
      setTheme: (theme: ThemeName) => {
        update({ theme });
      },
      setMode: (mode: Mode) => {
        update({ mode });
      },
    }),
    [appearance, resolved, update],
  );

  return <AppearanceContext value={api}>{children}</AppearanceContext>;
}
