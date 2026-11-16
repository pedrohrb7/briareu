import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import { Button } from "./Button";
import { Dialog, type DialogSize } from "./Dialog";

function Harness({ onClose = () => undefined }: { onClose?: () => void }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        onClick={() => {
          setOpen(true);
        }}
      >
        Open
      </Button>
      <Dialog
        open={open}
        title="Delete it?"
        onClose={() => {
          onClose();
          setOpen(false);
        }}
        footer={
          <>
            <Button>Cancel</Button>
            <Button variant="danger">Delete</Button>
          </>
        }
      >
        <input aria-label="Reason" />
      </Dialog>
    </>
  );
}

describe("Dialog", () => {
  it("is a labelled modal dialog and focuses its first control", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.click(screen.getByRole("button", { name: "Open" }));

    const dialog = screen.getByRole("dialog", { name: "Delete it?" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(screen.getByLabelText("Reason")).toHaveFocus();
  });

  it("keeps Tab and Shift+Tab inside", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.click(screen.getByRole("button", { name: "Open" }));

    await user.tab();
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Delete" })).toHaveFocus();
    await user.tab();
    expect(screen.getByLabelText("Reason")).toHaveFocus();
    await user.tab({ shift: true });
    expect(screen.getByRole("button", { name: "Delete" })).toHaveFocus();
  });

  it("closes on Escape and gives focus back to the opener", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<Harness onClose={onClose} />);
    const opener = screen.getByRole("button", { name: "Open" });
    await user.click(opener);

    await user.keyboard("{Escape}");

    expect(onClose).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(opener).toHaveFocus();
  });

  it("closes on a click on the backdrop but not inside the dialog", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<Harness onClose={onClose} />);
    await user.click(screen.getByRole("button", { name: "Open" }));

    await user.click(screen.getByText("Delete it?"));
    expect(onClose).not.toHaveBeenCalled();

    const backdrop = screen.getByRole("dialog").parentElement;
    expect(backdrop).not.toBeNull();
    await user.click(backdrop as HTMLElement);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("makes the rest of the page inert while open and restores it", async () => {
    const user = userEvent.setup();
    const { container } = render(<Harness />);
    await user.click(screen.getByRole("button", { name: "Open" }));
    expect(container).toHaveAttribute("inert");
    // The dialog itself must stay live: the scrim is a body child like the app root.
    expect(screen.getByRole("dialog").parentElement).not.toHaveAttribute("inert");

    await user.keyboard("{Escape}");
    expect(container).not.toHaveAttribute("inert");
  });
});

describe("Dialog sizes", () => {
  function panelOf(size?: DialogSize): HTMLElement {
    render(
      <Dialog open title="Sized" onClose={() => undefined} footer={<Button>Close</Button>} {...(size === undefined ? {} : { size })}>
        <p>Body</p>
      </Dialog>,
    );
    return screen.getByRole("dialog", { name: "Sized" });
  }

  it("gives each size a class of its own, so no content-side rule has to resize the panel", () => {
    const sizes: DialogSize[] = ["wide", "apply", "diff", "first-commit", "first-commit-reading", "first-commit-committing"];
    const seen = new Set<string>([panelOf().className]);
    cleanup();
    for (const size of sizes) {
      seen.add(panelOf(size).className);
      cleanup();
    }
    expect(seen.size).toBe(sizes.length + 1);
  });

  it("marks the diff size as the full-height one and the waiting sizes as the first commit one with a height", () => {
    expect(panelOf("diff").className).toMatch(/diff/);
    cleanup();
    const reading = panelOf("first-commit-reading").className;
    expect(reading).toMatch(/firstCommit/);
    expect(reading).toMatch(/reading/);
    cleanup();
    const committing = panelOf("first-commit-committing").className;
    expect(committing).toMatch(/firstCommit/);
    expect(committing).toMatch(/committing/);
    cleanup();
    expect(panelOf("first-commit").className).not.toMatch(/reading|committing/);
  });

  it("changes size on the same dialog when the prop changes, keeping its content", () => {
    const view = (size: DialogSize) => (
      <Dialog open title="Sized" onClose={() => undefined} footer={<Button>Close</Button>} size={size}>
        <input aria-label="Kept" />
      </Dialog>
    );
    const { rerender } = render(view("apply"));
    const before = screen.getByRole("dialog").className;
    const input = screen.getByLabelText("Kept");
    rerender(view("diff"));
    expect(screen.getByRole("dialog").className).not.toBe(before);
    expect(screen.getByLabelText("Kept")).toBe(input);
  });
});
