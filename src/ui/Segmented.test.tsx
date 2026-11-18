import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";

import { Segmented } from "./Segmented";

type Size = "small" | "medium" | "large";

function Harness({ initial = "medium" }: { initial?: Size }) {
  const [value, setValue] = useState<Size>(initial);
  return (
    <>
      <span id="size-label">Size</span>
      <Segmented
        labelledBy="size-label"
        value={value}
        onChange={setValue}
        options={[
          { value: "small", label: "Small" },
          { value: "medium", label: "Medium" },
          { value: "large", label: "Large" },
        ]}
      />
      <button type="button">after</button>
    </>
  );
}

const radio = (name: string) => screen.getByRole("radio", { name });

describe("Segmented", () => {
  it("is a named radio group with the value checked", () => {
    render(<Harness />);

    expect(screen.getByRole("radiogroup", { name: "Size" })).toBeInTheDocument();
    expect(radio("Medium")).toHaveAttribute("aria-checked", "true");
    expect(radio("Small")).toHaveAttribute("aria-checked", "false");
  });

  it("is one tab stop, on the checked option", async () => {
    const user = userEvent.setup();
    render(<Harness />);

    await user.tab();
    expect(radio("Medium")).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "after" })).toHaveFocus();
  });

  it("moves and selects with the arrows, wrapping at the ends", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.tab();

    await user.keyboard("{ArrowRight}");
    expect(radio("Large")).toHaveFocus();
    expect(radio("Large")).toHaveAttribute("aria-checked", "true");
    await user.keyboard("{ArrowDown}");
    expect(radio("Small")).toHaveAttribute("aria-checked", "true");
    await user.keyboard("{ArrowLeft}");
    expect(radio("Large")).toHaveAttribute("aria-checked", "true");
    await user.keyboard("{ArrowUp}");
    expect(radio("Medium")).toHaveAttribute("aria-checked", "true");
    expect(radio("Medium")).toHaveFocus();
  });

  it("jumps to the ends with Home and End", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.tab();

    await user.keyboard("{End}");
    expect(radio("Large")).toHaveAttribute("aria-checked", "true");
    await user.keyboard("{Home}");
    expect(radio("Small")).toHaveAttribute("aria-checked", "true");
    expect(radio("Small")).toHaveFocus();
  });

  it("selects with a click", async () => {
    const user = userEvent.setup();
    render(<Harness />);

    await user.click(radio("Small"));
    expect(radio("Small")).toHaveAttribute("aria-checked", "true");
    expect(radio("Medium")).toHaveAttribute("aria-checked", "false");
  });

  describe("with a disabled option", () => {
    function WithDisabled({ onChange = () => undefined }: { onChange?: (value: Size) => void }) {
      const [value, setValue] = useState<Size>("small");
      return (
        <Segmented
          labelledBy="x"
          value={value}
          onChange={(next) => {
            setValue(next);
            onChange(next);
          }}
          options={[
            { value: "small", label: "Small" },
            { value: "medium", label: "Medium", disabled: true },
            { value: "large", label: "Large" },
          ]}
        />
      );
    }

    it("exposes it as disabled and unchecked, and ignores a click", async () => {
      const user = userEvent.setup();
      const changes: Size[] = [];
      render(<WithDisabled onChange={(value) => changes.push(value)} />);
      expect(radio("Medium")).toBeDisabled();
      expect(radio("Medium")).toHaveAttribute("aria-checked", "false");
      await user.click(radio("Medium"));
      expect(changes).toEqual([]);
    });

    it("is skipped by the arrows, which wrap over the enabled options", async () => {
      const user = userEvent.setup();
      render(<WithDisabled />);
      await user.tab();
      await user.keyboard("{ArrowRight}");
      expect(radio("Large")).toHaveFocus();
      expect(radio("Large")).toHaveAttribute("aria-checked", "true");
      await user.keyboard("{ArrowRight}");
      expect(radio("Small")).toHaveAttribute("aria-checked", "true");
      await user.keyboard("{ArrowLeft}");
      expect(radio("Large")).toHaveAttribute("aria-checked", "true");
    });

    it("leaves Home and End on the nearest enabled option", async () => {
      const user = userEvent.setup();
      render(<WithDisabled />);
      await user.tab();
      await user.keyboard("{End}");
      expect(radio("Large")).toHaveAttribute("aria-checked", "true");
      await user.keyboard("{Home}");
      expect(radio("Small")).toHaveAttribute("aria-checked", "true");
    });
  });
});
