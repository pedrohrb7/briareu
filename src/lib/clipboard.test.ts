import { afterEach, describe, expect, it, vi } from "vitest";

import { copyText } from "./clipboard";

function setClipboard(value: unknown): void {
  Object.defineProperty(navigator, "clipboard", { value, configurable: true });
}

describe("copyText", () => {
  afterEach(() => {
    Reflect.deleteProperty(navigator, "clipboard");
    Reflect.deleteProperty(document, "execCommand");
    vi.restoreAllMocks();
  });

  it("uses the async clipboard API when it works", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    setClipboard({ writeText });
    const exec = vi.fn();
    Object.defineProperty(document, "execCommand", { value: exec, configurable: true });

    expect(await copyText("/tmp/worktree")).toBe(true);
    expect(writeText).toHaveBeenCalledWith("/tmp/worktree");
    expect(exec).not.toHaveBeenCalled();
  });

  it("falls back to a selected textarea when the API is missing", async () => {
    const exec = vi.fn().mockReturnValue(true);
    Object.defineProperty(document, "execCommand", { value: exec, configurable: true });
    let selected = "";
    exec.mockImplementation(() => {
      selected = document.querySelector("textarea")?.value ?? "";
      return true;
    });

    expect(await copyText("branch-name")).toBe(true);
    expect(exec).toHaveBeenCalledWith("copy");
    expect(selected).toBe("branch-name");
    expect(document.querySelector("textarea")).toBeNull(); // cleaned up
  });

  it("falls back when the API refuses, and says false when nothing works", async () => {
    setClipboard({ writeText: vi.fn().mockRejectedValue(new Error("denied")) });
    Object.defineProperty(document, "execCommand", { value: vi.fn().mockReturnValue(false), configurable: true });
    expect(await copyText("x")).toBe(false);
  });

  it("returns focus to where it was after the fallback", async () => {
    Object.defineProperty(document, "execCommand", { value: vi.fn().mockReturnValue(true), configurable: true });
    const button = document.createElement("button");
    document.body.append(button);
    button.focus();
    await copyText("x");
    expect(document.activeElement).toBe(button);
    button.remove();
  });
});
