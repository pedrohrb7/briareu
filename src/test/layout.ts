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
