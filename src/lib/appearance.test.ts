import { describe, expect, it } from "vitest";

import {
  APPEARANCE_KEY,
  DEFAULT_APPEARANCE,
  applyAppearance,
  parseAppearance,
  resolveMode,
  serializeAppearance,
} from "./appearance";

describe("appearance", () => {
  it("is stored under one key, Briareu and System by default (rule 14)", () => {
    expect(APPEARANCE_KEY).toBe("briareu.appearance");
    expect(DEFAULT_APPEARANCE).toEqual({ theme: "briareu", mode: "system" });
  });

  it("reads a stored choice", () => {
    expect(parseAppearance('{"v":1,"theme":"quiet","mode":"dark"}')).toEqual({ theme: "quiet", mode: "dark" });
    expect(parseAppearance('{"v":1,"theme":"briareu","mode":"light","extra":true}')).toEqual({ theme: "briareu", mode: "light" });
  });

  it("falls back to the defaults, as a whole, for anything it cannot read (rule 19)", () => {
    for (const raw of [
      null,
      "",
      "not json",
      "null",
      "[]",
      '"quiet"',
      '{"theme":"quiet","mode":"dark"}',
      '{"v":2,"theme":"quiet","mode":"dark"}',
      '{"v":1,"theme":"sepia","mode":"dark"}',
      '{"v":1,"theme":"quiet","mode":"dim"}',
      '{"v":1,"theme":"quiet"}',
    ]) {
      expect(parseAppearance(raw), String(raw)).toEqual(DEFAULT_APPEARANCE);
    }
  });

  it("writes what it reads", () => {
    const value = { theme: "quiet", mode: "light" } as const;
    expect(JSON.parse(serializeAppearance(value))).toEqual({ v: 1, theme: "quiet", mode: "light" });
    expect(parseAppearance(serializeAppearance(value))).toEqual(value);
  });

  it("resolves System from the platform and keeps Light and Dark as chosen (rule 15)", () => {
    expect(resolveMode("system", true)).toBe("dark");
    expect(resolveMode("system", false)).toBe("light");
    expect(resolveMode("light", true)).toBe("light");
    expect(resolveMode("light", false)).toBe("light");
    expect(resolveMode("dark", true)).toBe("dark");
    expect(resolveMode("dark", false)).toBe("dark");
  });

  it("marks the element with the theme and the resolved mode", () => {
    const root = document.createElement("div");
    applyAppearance(root, "quiet", "dark");
    expect(root).toHaveAttribute("data-theme", "quiet");
    expect(root).toHaveAttribute("data-mode", "dark");
    expect(root.style.colorScheme).toBe("dark");

    applyAppearance(root, "briareu", "light");
    expect(root).toHaveAttribute("data-theme", "briareu");
    expect(root).toHaveAttribute("data-mode", "light");
    expect(root.style.colorScheme).toBe("light");
  });
});
