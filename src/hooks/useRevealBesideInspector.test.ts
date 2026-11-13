import { act, renderHook } from "@testing-library/react";
import type { FocusEvent } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockRects } from "../test/layout";
import { useRevealBesideInspector } from "./useRevealBesideInspector";

// Root 0-712, panel 272-712 over it, card A clear of the panel (24-244), card B behind it (268-488).
const BOXES: Record<string, { left: number; right: number }> = {
  root: { left: 0, right: 712 },
  panel: { left: 272, right: 712 },
  a: { left: 24, right: 244 },
  b: { left: 268, right: 488 },
};

interface Dom {
  root: HTMLElement;
  scroller: HTMLElement;
  panel: HTMLElement;
  a: HTMLElement;
  b: HTMLElement;
  inPanel: HTMLElement;
}

function build(): Dom {
  document.body.innerHTML = `
    <div id="root">
      <div id="scroller" style="overflow-x:auto">
        <button id="a">A</button><button id="b">B</button>
        <div id="title" style="overflow-x:hidden"><button id="t">truncated</button></div>
      </div>
      <div id="panel"><button id="p">close</button></div>
    </div>`;
  const get = (id: string) => document.getElementById(id) as HTMLElement;
  return { root: get("root"), scroller: get("scroller"), panel: get("panel"), a: get("a"), b: get("b"), inPanel: get("p") };
}

const frames = () =>
  act(async () => {
    for (let i = 0; i < 2; i += 1) {
      await new Promise<void>((resolve) => {
        requestAnimationFrame(() => {
          resolve();
        });
      });
    }
  });

describe("useRevealBesideInspector", () => {
  let dom: Dom;
  let restore: () => void;
  let unmountHook: () => void;

  function setup(options: { withPanel?: boolean; scrollWidth?: number } = {}) {
    const { withPanel = true, scrollWidth = 1000 } = options;
    restore = mockRects({
      scroller: { element: dom.scroller, scrollWidth, clientWidth: 712 },
      rect: (element) => {
        if (element === dom.root || element === dom.scroller) {
          return BOXES["root"];
        }
        if (element === dom.panel) {
          return BOXES["panel"];
        }
        if (element === dom.a) {
          return BOXES["a"];
        }
        if (element === dom.b || element.id === "t") {
          return BOXES["b"];
        }
        return undefined;
      },
    });
    const panel = { current: withPanel ? dom.panel : null };
    const { result, unmount } = renderHook(() => useRevealBesideInspector(panel));
    unmountHook = unmount;
    return result.current;
  }

  const focus = (handlers: ReturnType<typeof setup>, target: HTMLElement) => {
    handlers.onFocus({ target, currentTarget: dom.root } as unknown as FocusEvent<HTMLElement>);
  };
  const key = (name: string) => {
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true }));
  };
  const pointer = () => {
    document.body.dispatchEvent(new Event("pointerdown", { bubbles: true }));
  };

  beforeEach(() => {
    BOXES["panel"] = { left: 272, right: 712 };
    BOXES["b"] = { left: 268, right: 488 };
    dom = build();
  });
  afterEach(() => {
    unmountHook();
    restore();
    document.body.innerHTML = "";
  });

  it("scrolls a target behind the panel to the scroller's start when the keyboard focuses it", async () => {
    const handlers = setup();
    key("Tab");
    focus(handlers, dom.b);
    await frames();
    // B started at 268; aligned to the scroller start (0, the gutter is unresolved in jsdom).
    expect(dom.scroller.scrollLeft).toBe(268);
  });

  it("does nothing for a target clear of the panel", async () => {
    const handlers = setup();
    key("Tab");
    focus(handlers, dom.a);
    await frames();
    expect(dom.scroller.scrollLeft).toBe(0);
  });

  it("does nothing for pointer focus", async () => {
    const handlers = setup();
    key("Tab");
    pointer();
    focus(handlers, dom.b);
    await frames();
    expect(dom.scroller.scrollLeft).toBe(0);
  });

  it("does nothing for focus inside the panel", async () => {
    const handlers = setup();
    key("Tab");
    focus(handlers, dom.inPanel);
    await frames();
    expect(dom.scroller.scrollLeft).toBe(0);
  });

  it("does nothing when no panel is mounted", async () => {
    const handlers = setup({ withPanel: false });
    key("Tab");
    focus(handlers, dom.b);
    await frames();
    expect(dom.scroller.scrollLeft).toBe(0);
  });

  it("does nothing without a scrollable ancestor, and a truncated title is not a scroller", async () => {
    const handlers = setup({ scrollWidth: 712 });
    // The title clips its text (overflow hidden, wider content) but is not a scroller.
    Object.defineProperty(document.getElementById("title"), "scrollWidth", { configurable: true, get: () => 900 });
    key("Tab");
    focus(handlers, document.getElementById("t") as HTMLElement);
    await frames();
    expect(dom.scroller.scrollLeft).toBe(0);
  });

  it("treats a modifier alone as no keyboard input", async () => {
    const handlers = setup();
    key("Shift");
    focus(handlers, dom.b);
    await frames();
    expect(dom.scroller.scrollLeft).toBe(0);
  });

  it("reveals focus that comes in by keyboard from outside the column, with no key event on the column", async () => {
    const handlers = setup();
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    focus(handlers, dom.b);
    await frames();
    expect(dom.scroller.scrollLeft).toBe(268);
  });

  it("forgets keyboard input after a click, and stops listening once unmounted", async () => {
    const handlers = setup();
    key("Tab");
    pointer();
    focus(handlers, dom.b);
    await frames();
    expect(dom.scroller.scrollLeft).toBe(0);
    unmountHook();
    key("Tab");
    focus(handlers, dom.b);
    await frames();
    expect(dom.scroller.scrollLeft).toBe(0);
  });

  it("moves the outermost scroller, not a lane-like inner one with a pixel of overflow", async () => {
    const handlers = setup();
    const lane = document.createElement("div");
    lane.style.overflowX = "auto";
    Object.defineProperty(lane, "scrollWidth", { configurable: true, get: () => 713 });
    Object.defineProperty(lane, "clientWidth", { configurable: true, get: () => 712 });
    const innerScroll = vi.fn();
    Object.defineProperty(lane, "scrollBy", { configurable: true, value: innerScroll });
    dom.b.replaceWith(lane);
    lane.append(dom.b);
    key("Tab");
    focus(handlers, dom.b);
    await frames();
    expect(innerScroll).not.toHaveBeenCalled();
    expect(dom.scroller.scrollLeft).toBe(268);
  });

  it("ignores a lane-like scroller whose only overflow is a pixel when the board does not scroll", async () => {
    const handlers = setup({ scrollWidth: 712 });
    const lane = document.createElement("div");
    lane.style.overflowX = "auto";
    Object.defineProperty(lane, "scrollWidth", { configurable: true, get: () => 713 });
    Object.defineProperty(lane, "clientWidth", { configurable: true, get: () => 712 });
    const innerScroll = vi.fn();
    Object.defineProperty(lane, "scrollBy", { configurable: true, value: innerScroll });
    dom.b.replaceWith(lane);
    lane.append(dom.b);
    key("Tab");
    focus(handlers, dom.b);
    await frames();
    expect(innerScroll).not.toHaveBeenCalled();
  });

  it("aligns to the scroller's padding, as a resolved length", async () => {
    dom.scroller.style.paddingLeft = "24px";
    const handlers = setup();
    key("Tab");
    focus(handlers, dom.b);
    await frames();
    expect(dom.scroller.scrollLeft).toBe(244);
  });

  it("aligns the target's right edge to the scroller's right edge in rtl", async () => {
    dom.scroller.style.direction = "rtl";
    dom.scroller.style.paddingRight = "24px";
    // Panel on the physical left, covering a target at 224-444.
    BOXES["panel"] = { left: 0, right: 440 };
    BOXES["b"] = { left: 224, right: 444 };
    const handlers = setup();
    const scrollBy = vi.fn();
    Object.defineProperty(dom.scroller, "scrollBy", { configurable: true, value: scrollBy });
    key("Tab");
    focus(handlers, dom.b);
    await frames();
    // Right edge 444 goes to 712 - 24: move the content right by 244.
    expect(scrollBy).toHaveBeenCalledWith({ left: 444 - (712 - 24), behavior: "auto" });
  });
});
