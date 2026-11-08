import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { Button } from "./Button";
import { StateBadge } from "./StateBadge";

describe("Button", () => {
  it("is busy and ignores clicks while pending, keeping its label", async () => {
    const onClick = vi.fn();
    render(
      <Button pending onClick={onClick}>
        Save
      </Button>,
    );
    const button = screen.getByRole("button", { name: "Save" });

    await userEvent.setup().click(button);

    expect(button).toHaveAttribute("aria-busy", "true");
    expect(onClick).not.toHaveBeenCalled();
  });

  it("is a plain button by default, so it never submits a form by accident", () => {
    render(<Button>Go</Button>);
    expect(screen.getByRole("button", { name: "Go" })).toHaveAttribute("type", "button");
  });
});

describe("StateBadge", () => {
  it("always has the label, so state is never color alone", () => {
    render(<StateBadge state="interrupted" />);
    expect(screen.getByText("Interrupted")).toBeInTheDocument();
  });
});
