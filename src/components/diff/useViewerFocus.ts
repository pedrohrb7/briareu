import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react";

/** Where focus lands in a viewer: the code region, else the viewer's root, else the container. */
export function viewerTarget(root: HTMLElement | null): HTMLElement | null {
  return root?.querySelector<HTMLElement>("[data-diff-focus]") ?? root?.querySelector<HTMLElement>("[data-diff-root]") ?? root;
}

/** Escape in a viewer goes back to the list and stops there, so a dialog around it stays open (rule 49). */
export function escapeToList(event: KeyboardEvent, back: () => void): void {
  if (event.key === "Escape") {
    event.stopPropagation();
    event.preventDefault();
    back();
  }
}

/** A viewer is ready for focus once nothing in it is loading and it shows a diff or a message. */
function ready(root: HTMLElement): boolean {
  return root.querySelector('[aria-busy="true"]') === null && root.querySelector("[data-diff-focus], [data-diff-root]") !== null;
}

/**
 * Rule 49 for a list and a viewer whose content loads by itself (the conflict views): `open`
 * moves focus to the viewer once its diff is on screen, `onViewKeyDown` returns it to the list on
 * Escape. `DiffPane` shares `viewerTarget` and `escapeToList`; it knows its own loading state.
 */
export function useViewerFocus() {
  const list = useRef<HTMLDivElement>(null);
  const view = useRef<HTMLDivElement>(null);
  const watcher = useRef<MutationObserver | null>(null);
  const [wanted, setWanted] = useState(0);

  const stop = useCallback(() => {
    watcher.current?.disconnect();
    watcher.current = null;
  }, []);

  // After the render that shows the file, wait for its diff, then focus it.
  useEffect(() => {
    const root = view.current;
    if (wanted === 0 || root === null) {
      return undefined;
    }
    const focus = (): boolean => {
      if (!ready(root)) {
        return false;
      }
      viewerTarget(root)?.focus();
      return true;
    };
    if (!focus()) {
      const observer = new MutationObserver(() => {
        if (focus()) {
          observer.disconnect();
        }
      });
      observer.observe(root, { subtree: true, childList: true, attributes: true, attributeFilter: ["aria-busy"] });
      watcher.current = observer;
    }
    return stop;
  }, [wanted, stop]);

  const open = useCallback(() => {
    setWanted((count) => count + 1);
  }, []);

  const onViewKeyDown = useCallback(
    (event: KeyboardEvent<HTMLElement>) => {
      escapeToList(event, () => {
        stop();
        list.current?.focus();
      });
    },
    [stop],
  );

  return { list, view, open, onViewKeyDown };
}
