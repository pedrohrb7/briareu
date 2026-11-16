import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import { Checkbox } from "./Checkbox";

function Harness({ onChange }: { onChange?: (checked: boolean) => void }) {
  const [checked, setChecked] = useState(false);
  return (
    <Checkbox
      label="I checked these files"
      checked={checked}
      onChange={(value) => {
        setChecked(value);
        onChange?.(value);
      }}
    />
  );
}

describe("Checkbox", () => {
  it("is a checkbox named by its label, unchecked at first", () => {
    render(<Harness />);
    expect(screen.getByRole("checkbox", { name: "I checked these files" })).not.toBeChecked();
  });

  it("toggles by a click on the box or on the words, and reports the new value", async () => {
    const onChange = vi.fn();
    const user = userEvent.setup();
    render(<Harness onChange={onChange} />);
    await user.click(screen.getByRole("checkbox"));
    expect(screen.getByRole("checkbox")).toBeChecked();
    await user.click(screen.getByText("I checked these files"));
    expect(screen.getByRole("checkbox")).not.toBeChecked();
    expect(onChange.mock.calls).toEqual([[true], [false]]);
  });

  it("toggles with Space when focused, and takes one tab stop", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.tab();
    expect(screen.getByRole("checkbox")).toHaveFocus();
    await user.keyboard(" ");
    expect(screen.getByRole("checkbox")).toBeChecked();
  });

  it("ignores everything while disabled", async () => {
    const onChange = vi.fn();
    const user = userEvent.setup();
    render(<Checkbox label="Sure" checked={false} onChange={onChange} disabled />);
    await user.click(screen.getByRole("checkbox"));
    expect(screen.getByRole("checkbox")).toBeDisabled();
    expect(onChange).not.toHaveBeenCalled();
  });
});
