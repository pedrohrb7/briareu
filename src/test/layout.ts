// jsdom has no layout: every element is 0 by 0, so a virtualized list would render no rows.
// `mockLayout` gives the scroll region a viewport height and every measured row a height, and
// `scrollHeight` follows the list's own inner height, like a real browser. Call it in `beforeEach`;
// it returns the function that undoes it.

import { vi } from "vitest";

interface Layout {
  /** Height of the scrollable region. */
  viewport: number;
  /** Height of every row that is measured (`li[data-index]`). */
  row: number;
}

const isRegion = (element: Element): boolean => element.getAttribute("role") === "region";

const innerHeight = (element: Element): number => {
  const inner = element.querySelector("ul");
  return isRegion(element) && inner !== null ? parseFloat(inner.style.height) || 0 : 0;
};

export function mockLayout({ viewport, row }: Layout): () => void {
  // Like a browser: `scrollTop` is clamped to what can scroll, and a change fires a scroll event.
  const tops = new WeakMap<Element, number>();
  const spies = [
    vi.spyOn(Element.prototype, "scrollTop", "get").mockImplementation(function (this: Element) {
      return tops.get(this) ?? 0;
    }),
    vi.spyOn(Element.prototype, "scrollTop", "set").mockImplementation(function (this: Element, value: number) {
      const next = Math.min(Math.max(0, value), Math.max(0, innerHeight(this) - viewport));
      if (next !== (tops.get(this) ?? 0)) {
        tops.set(this, next);
        queueMicrotask(() => {
          this.dispatchEvent(new Event("scroll"));
        });
      }
    }),
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function (this: HTMLElement) {
      return isRegion(this) ? viewport : 0;
    }),
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
      return isRegion(this) ? 480 : 0;
    }),
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (this: HTMLElement) {
      return this.dataset["index"] === undefined ? 0 : row;
    }),
    vi.spyOn(Element.prototype, "scrollHeight", "get").mockImplementation(function (this: Element) {
      return innerHeight(this);
    }),
  ];
  return () => {
    spies.forEach((spy) => {
      spy.mockRestore();
    });
  };
}

// `mockRects` fakes geometry for tests that depend on where elements are, such as "is this focused
// element behind the overlaying panel". `getBoundingClientRect` answers from `rect` (elements it
// does not know keep the jsdom default of all zeros). An optional horizontal scroller gets
// `scrollWidth`, `clientWidth`, a `scrollLeft` that is clamped like a browser's (and fires a scroll
// event), and `scrollTo` / `scrollBy`; every element inside it is reported shifted by `-scrollLeft`,
// like content that scrolls. Rects are in viewport coordinates at `scrollLeft` 0. It returns the
// function that undoes it.

export interface Box {
  left: number;
  right: number;
  top?: number;
  bottom?: number;
}

interface HorizontalScroller {
  element: HTMLElement;
  scrollWidth: number;
  clientWidth: number;
}

interface Rects {
  /** The box of an element at `scrollLeft` 0, or `undefined` to leave it at the jsdom default. */
  rect: (element: Element) => Box | undefined;
  scroller?: HorizontalScroller;
}

export function mockRects({ rect, scroller }: Rects): () => void {
  let scrollLeft = 0;
  const toRect = (box: Box, shift: number): DOMRect => {
    const left = box.left - shift;
    const right = box.right - shift;
    const top = box.top ?? 0;
    const bottom = box.bottom ?? 0;
    return {
      x: left,
      y: top,
      left,
      right,
      top,
      bottom,
      width: right - left,
      height: bottom - top,
      toJSON: () => ({}),
    };
  };
  const spy = vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const box = rect(this);
    if (box === undefined) {
      return toRect({ left: 0, right: 0 }, 0); // what jsdom reports
    }
    const inside = scroller !== undefined && this !== scroller.element && scroller.element.contains(this);
    return toRect(box, inside ? scrollLeft : 0);
  });

  if (scroller === undefined) {
    return () => {
      spy.mockRestore();
    };
  }
  const { element } = scroller;
  const max = Math.max(0, scroller.scrollWidth - scroller.clientWidth);
  const setLeft = (value: number): void => {
    const next = Math.min(Math.max(0, value), max);
    if (next !== scrollLeft) {
      scrollLeft = next;
      queueMicrotask(() => {
        element.dispatchEvent(new Event("scroll"));
      });
    }
  };
  Object.defineProperties(element, {
    scrollWidth: { configurable: true, get: () => scroller.scrollWidth },
    clientWidth: { configurable: true, get: () => scroller.clientWidth },
    scrollLeft: { configurable: true, get: () => scrollLeft, set: setLeft },
    scrollTo: {
      configurable: true,
      value: (options?: ScrollToOptions | number) => {
        if (typeof options === "object" && options.left !== undefined) {
          setLeft(options.left);
        } else if (typeof options === "number") {
          setLeft(options);
        }
      },
    },
    scrollBy: {
      configurable: true,
      value: (options?: ScrollToOptions | number) => {
        if (typeof options === "object" && options.left !== undefined) {
          setLeft(scrollLeft + options.left);
        } else if (typeof options === "number") {
          setLeft(scrollLeft + options);
        }
      },
    },
  });
  return () => {
    spy.mockRestore();
    for (const key of ["scrollWidth", "clientWidth", "scrollLeft", "scrollTo", "scrollBy"]) {
      Reflect.deleteProperty(element, key);
    }
  };
}
