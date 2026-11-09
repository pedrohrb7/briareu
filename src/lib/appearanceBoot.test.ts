import { readFileSync } from "node:fs";
import { join } from "node:path";
import { runInThisContext } from "node:vm";

import { afterEach, describe, expect, it, vi } from "vitest";

import { installMatchMedia, type FakeColorScheme } from "../test/matchMedia";
import { APPEARANCE_KEY, applyAppearance, parseAppearance, resolveMode } from "./appearance";

// The boot script runs before the first paint, outside the bundle (spec 6.2). It must decide
// exactly what the app's own code decides, for every stored value and system preference.
// Vitest runs from the project root (jsdom gives import.meta.url no file: scheme).
const BOOT = readFileSync(join(process.cwd(), "public/appearance-boot.js"), "utf8");

const STORED = [
  null,
  "not json",
  '{"v":1,"theme":"quiet","mode":"dark"}',
  '{"v":1,"theme":"quiet","mode":"light"}',
  '{"v":1,"theme":"quiet","mode":"system"}',
  '{"v":1,"theme":"briareu","mode":"dark"}',
  '{"v":1,"theme":"briareu","mode":"light"}',
  '{"v":1,"theme":"briareu","mode":"system"}',
  '{"v":2,"theme":"quiet","mode":"dark"}',
  '{"v":1,"theme":"sepia","mode":"dark"}',
  '{"v":1,"theme":"quiet","mode":"dim"}',
];

/** Runs the repository's own boot script as the page would: a classic script in the global scope. */
function runBoot(): void {
  runInThisContext(BOOT, { filename: "public/appearance-boot.js" });
}

function expected(raw: string | null, dark: boolean): HTMLElement {
  const element = document.createElement("div");
  const { theme, mode } = parseAppearance(raw);
  applyAppearance(element, theme, resolveMode(mode, dark));
  return element;
}

describe("public/appearance-boot.js", () => {
  let scheme: FakeColorScheme | null = null;
  const root = document.documentElement;

  afterEach(() => {
    scheme?.restore();
    scheme = null;
    localStorage.clear();
    root.removeAttribute("data-theme");
    root.removeAttribute("data-mode");
    root.style.colorScheme = "";
  });

  for (const raw of STORED) {
    for (const dark of [false, true]) {
      it(`agrees with src/lib/appearance.ts for ${String(raw)} with the system ${dark ? "dark" : "light"}`, () => {
        scheme = installMatchMedia(dark);
        if (raw !== null) {
          localStorage.setItem(APPEARANCE_KEY, raw);
        }
        runBoot();
        const want = expected(raw, dark);
        expect(root.getAttribute("data-theme")).toBe(want.getAttribute("data-theme"));
        expect(root.getAttribute("data-mode")).toBe(want.getAttribute("data-mode"));
        expect(root.style.colorScheme).toBe(want.style.colorScheme);
      });
    }
  }

  it("applies the defaults when storage cannot be read", () => {
    scheme = installMatchMedia(true);
    const getItem = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    try {
      runBoot();
    } finally {
      getItem.mockRestore();
    }
    expect(root.getAttribute("data-theme")).toBe("briareu");
    expect(root.getAttribute("data-mode")).toBe("dark");
  });
});
