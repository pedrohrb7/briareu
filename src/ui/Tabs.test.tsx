import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";

import { Tabs } from "./Tabs";

type Id = "events" | "raw" | "files";

function Harness() {
  const [value, setValue] = useState<Id>("events");
  return (
    <Tabs
      label="Worker details"
      value={value}
      onValueChange={setValue}
      tabs={[
        { id: "events", label: "Events" },
        { id: "raw", label: "Raw" },
        { id: "files", label: "Changed files", badge: "3" },
      ]}
    >
      <p>content of {value}</p>
    </Tabs>
  );
}

describe("Tabs", () => {
  it("follows the ARIA tabs pattern: tablist, selected tab, controlled and labelled panel, roving tabindex", () => {
    render(<Harness />);
    expect(screen.getByRole("tablist", { name: "Worker details" })).toBeInTheDocument();
    const events = screen.getByRole("tab", { name: "Events" });
    const raw = screen.getByRole("tab", { name: "Raw" });
    expect(events).toHaveAttribute("aria-selected", "true");
    expect(raw).toHaveAttribute("aria-selected", "false");
    expect(events).toHaveAttribute("tabindex", "0");
    expect(raw).toHaveAttribute("tabindex", "-1");

    const panel = screen.getByRole("tabpanel", { name: "Events" });
    expect(panel).toHaveTextContent("content of events");
    expect(events).toHaveAttribute("aria-controls", panel.id);
    expect(screen.getByRole("tab", { name: "Changed files 3" })).toBeInTheDocument();
  });

  it("moves and activates with Left and Right (wrapping), Home and End, and moves focus with it", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    screen.getByRole("tab", { name: "Events" }).focus();

    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Raw" })).toHaveFocus();
    expect(screen.getByRole("tabpanel", { name: "Raw" })).toHaveTextContent("content of raw");

    await user.keyboard("{End}");
    expect(screen.getByRole("tab", { name: "Changed files 3" })).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Events" })).toHaveFocus(); // wraps to the first

    await user.keyboard("{ArrowLeft}");
    expect(screen.getByRole("tab", { name: "Changed files 3" })).toHaveFocus(); // wraps to the last
    await user.keyboard("{Home}");
    expect(screen.getByRole("tab", { name: "Events" })).toHaveFocus();
  });

  it("activates a tab on click", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.click(screen.getByRole("tab", { name: "Raw" }));
    expect(screen.getByRole("tab", { name: "Raw" })).toHaveAttribute("aria-selected", "true");
  });
});
