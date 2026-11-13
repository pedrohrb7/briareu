import { useCallback, useEffect, useRef, type FocusEvent, type RefObject } from "react";

/** Horizontal overflow of at most this many pixels is rounding, not content to scroll to. */
const INCIDENTAL_OVERFLOW = 1;

const scrollsSideways = (node: HTMLElement): boolean => {
  const { overflowX } = getComputedStyle(node);
  return (overflowX === "auto" || overflowX === "scroll") && node.scrollWidth - node.clientWidth > INCIDENTAL_OVERFLOW;
};

/**
 * The outermost sideways scroller below `root`. A lane's list scrolls vertically, and a scroller with
 * `overflow-y` set computes `overflow-x` as auto too, so the nearest one can be a lane with a pixel of
 * overflow; the board that holds the lanes is the one that moves them.
 */
function horizontalScroller(target: HTMLElement, root: HTMLElement): HTMLElement | null {
  let found: HTMLElement | null = null;
  for (let node = target.parentElement; node !== null && node !== root; node = node.parentElement) {
    if (scrollsSideways(node)) {
      found = node;
    }
  }
  return found;
}

/** The scroller's own inline-start padding as a resolved length (the board's gutter), 0 when unresolved. */
const gutterOf = (style: CSSStyleDeclaration, rtl: boolean): number => {
  const value = parseFloat(rtl ? style.paddingRight : style.paddingLeft);
  return Number.isFinite(value) ? value : 0;
};

export interface RevealHandlers {
  onFocus: (event: FocusEvent<HTMLElement>) => void;
}

/**
 * Below the docked width the inspector overlays the inline end of the main column. When the keyboard
 * moves focus to something the panel covers, scroll the column's horizontal scroller so the element
 * starts at the scroller's inline start plus its padding, clear of the panel. It is geometric: a docked
 * panel sits beside the column, so the rects never overlap and nothing happens. Pointer focus is left
 * alone, so a click never moves the card under the cursor. Input modality is tracked on the document,
 * so focus that arrives from outside the column (the inbox, the header) counts too. Spread the handler
 * on the element that holds the column and the panel.
 */
export function useRevealBesideInspector(panel: RefObject<HTMLElement | null>): RevealHandlers {
  const frame = useRef<number | null>(null);
  const byKeyboard = useRef(false);

  const cancel = useCallback(() => {
    if (frame.current !== null) {
      cancelAnimationFrame(frame.current);
      frame.current = null;
    }
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent): void => {
      // A modifier alone moves nothing; any other key may move focus (Tab, arrows, shortcuts).
      if (!["Shift", "Control", "Alt", "Meta"].includes(event.key)) {
        byKeyboard.current = true;
      }
    };
    const onPointer = (): void => {
      byKeyboard.current = false;
    };
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("pointerdown", onPointer, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("pointerdown", onPointer, true);
      cancel();
    };
  }, [cancel]);

  const onFocus = useCallback(
    (event: FocusEvent<HTMLElement>) => {
      cancel();
      const target = event.target;
      const root = event.currentTarget;
      const panelElement = panel.current;
      if (!byKeyboard.current || panelElement === null || panelElement.contains(target)) {
        return;
      }
      // The browser's own focus scroll may land after this event: measure on the next frame.
      frame.current = requestAnimationFrame(() => {
        frame.current = null;
        const covered = panelElement.getBoundingClientRect();
        const box = target.getBoundingClientRect();
        if (!(box.right > covered.left && box.left < covered.right)) {
          return;
        }
        const scroller = horizontalScroller(target, root);
        if (scroller === null) {
          return;
        }
        const style = getComputedStyle(scroller);
        const rtl = style.direction === "rtl";
        const edge = scroller.getBoundingClientRect();
        const gutter = gutterOf(style, rtl);
        // Inline start is the left edge, or the right edge in rtl. `scrollBy` is physical in both
        // directions (rtl scrollLeft is negative in WebKit and Chromium), so the distance is too.
        const delta = rtl ? box.right - (edge.right - gutter) : box.left - (edge.left + gutter);
        scroller.scrollBy({ left: delta, behavior: "auto" });
      });
    },
    [panel, cancel],
  );

  return { onFocus };
}
