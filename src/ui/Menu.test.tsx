import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { Menu } from "./Menu";

function setup(disabled = false) {
  const onSelect = vi.fn();
  const user = userEvent.setup();
  render(
    <div>
      <button type="button">Elsewhere</button>
      <Menu label="More" icon={<span>...</span>} items={[{ id: "a", label: "Cancel it", tone: "danger", disabled, onSelect }]} />
    </div>,
  );
  return { onSelect, user, button: screen.getByRole("button", { name: "More" }) };
}

describe("Menu", () => {
  it("is a button that says it opens a menu, and whether it is open", async () => {
    const { button, user } = setup();
    expect(button).toHaveAttribute("aria-haspopup", "menu");
    expect(button).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("menu")).toBeNull();
    await user.click(button);
    expect(button).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("menu", { name: "More" })).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Cancel it" })).toHaveFocus();
  });

  it("selects an item and closes", async () => {
    const { button, user, onSelect } = setup();
    await user.click(button);
    await user.click(screen.getByRole("menuitem", { name: "Cancel it" }));
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("closes with Escape and gives focus back to the button", async () => {
    const { button, user } = setup();
    await user.click(button);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(button).toHaveFocus();
  });

  it("closes on a click outside", async () => {
    const { button, user } = setup();
    await user.click(button);
    await user.click(screen.getByRole("button", { name: "Elsewhere" }));
    expect(screen.queryByRole("menu")).toBeNull();
    expect(button).toHaveAttribute("aria-expanded", "false");
  });

  it("keeps an unavailable item in the menu, marked, and does nothing when it is chosen", async () => {
    const { button, user, onSelect } = setup(true);
    await user.click(button);
    const item = screen.getByRole("menuitem", { name: "Cancel it" });
    expect(item).toHaveAttribute("aria-disabled", "true");
    await user.click(item);
    expect(onSelect).not.toHaveBeenCalled();
    expect(screen.getByRole("menu")).toBeInTheDocument();
  });

  it("gives focus back to the button after a choice", async () => {
    const { button, user } = setup();
    await user.click(button);
    await user.click(screen.getByRole("menuitem", { name: "Cancel it" }));
    expect(button).toHaveFocus();
  });

  it("can be opened by words instead of an icon, and writes why an item is unavailable beside it", async () => {
    const user = userEvent.setup();
    render(
      <Menu
        label="Dependencies of subtask 1"
        linkText="Add a dependency"
        items={[
          { id: "a", label: "2 Two", onSelect: vi.fn() },
          { id: "b", label: "3 Three", disabled: true, reason: "would create a cycle", onSelect: vi.fn() },
        ]}
      />,
    );
    const trigger = screen.getByRole("button", { name: "Add a dependency" });
    expect(trigger).toHaveAttribute("aria-haspopup", "menu");
    await user.click(trigger);
    expect(screen.getByRole("menu", { name: "Dependencies of subtask 1" })).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "3 Three would create a cycle" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("menuitem", { name: "2 Two" })).toBeInTheDocument();
  });
});
