import { useEffect } from "react";

function isMac(): boolean {
  return /Mac/.test(navigator.userAgent);
}

/** The shortcut that opens Settings, as `aria-keyshortcuts` names it: Cmd+comma on macOS, Ctrl elsewhere. */
export function settingsKeyShortcut(): string {
  return isMac() ? "Meta+Comma" : "Control+Comma";
}

function matches(event: KeyboardEvent, mac: boolean): boolean {
  if (event.key !== "," || event.altKey || event.shiftKey) {
    return false;
  }
  return mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
}

/**
 * Opens Settings on its shortcut (theme plan rule 21), from anywhere in the window except while an
 * in-app modal is open. The sidebar row is always the other way there.
 */
export function useSettingsShortcut(open: () => void): void {
  useEffect(() => {
    const mac = isMac();
    const onKeyDown = (event: KeyboardEvent) => {
      if (!matches(event, mac) || document.querySelector('[aria-modal="true"]') !== null) {
        return;
      }
      event.preventDefault();
      open();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);
}
