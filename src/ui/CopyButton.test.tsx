import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { CopyButton } from "./CopyButton";
import { ToastProvider } from "./Toast";

function setClipboard(writeText: () => Promise<void>): void {
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
}

afterEach(() => {
  Reflect.deleteProperty(navigator, "clipboard");
  Reflect.deleteProperty(document, "execCommand");
});

describe("CopyButton", () => {
  it("copies its value and announces it", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup(); // installs its own clipboard stub: ours goes in after
    setClipboard(writeText);
    render(
      <ToastProvider>
        <CopyButton value="/data/worktrees/w1" label="Copy worktree path" />
      </ToastProvider>,
    );

    await user.click(screen.getByRole("button", { name: "Copy worktree path" }));

    expect(writeText).toHaveBeenCalledWith("/data/worktrees/w1");
    expect(await screen.findByText("Copied to the clipboard.")).toBeInTheDocument();
  });

  it("says so in an error toast when nothing could copy", async () => {
    const user = userEvent.setup();
    setClipboard(vi.fn().mockRejectedValue(new Error("no")));
    Object.defineProperty(document, "execCommand", { value: vi.fn().mockReturnValue(false), configurable: true });
    render(
      <ToastProvider>
        <CopyButton value="x" label="Copy branch name" />
      </ToastProvider>,
    );

    await user.click(screen.getByRole("button", { name: "Copy branch name" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not copy to the clipboard.");
  });

  it("can be a labelled button", () => {
    render(
      <ToastProvider>
        <CopyButton variant="button" value="x" label="Copy full text" />
      </ToastProvider>,
    );
    expect(screen.getByRole("button", { name: "Copy full text" })).toBeVisible();
  });
});
