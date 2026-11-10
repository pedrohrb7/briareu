import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";

import type { ResolvedMode, ThemeName } from "../../lib/appearance";
import { ThemePicker } from "./ThemePicker";

function Harness({ mode = "dark" }: { mode?: ResolvedMode }) {
  const [theme, setTheme] = useState<ThemeName>("briareu");
  return (
    <>
      <span id="theme-label">Theme</span>
      <ThemePicker labelledBy="theme-label" theme={theme} mode={mode} onChange={setTheme} />
    </>
  );
}

const tile = (name: string) => screen.getByRole("radio", { name });

describe("ThemePicker", () => {
  it("offers the two themes as one radio group, each with its description (rule 22)", () => {
    render(<Harness />);

    expect(screen.getByRole("radiogroup", { name: "Theme" })).toBeInTheDocument();
    expect(tile("Briareu")).toHaveAttribute("aria-checked", "true");
    expect(tile("Briareu")).toHaveAccessibleDescription("Warm clay and marble, the brand palette.");
    expect(tile("Quiet")).toHaveAttribute("aria-checked", "false");
    expect(tile("Quiet")).toHaveAccessibleDescription("Neutral grays with an indigo accent.");
  });

  it("switches with the arrows and with a click (rule 23)", async () => {
    const user = userEvent.setup();
    render(<Harness />);

    await user.tab();
    expect(tile("Briareu")).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(tile("Quiet")).toHaveAttribute("aria-checked", "true");
    expect(tile("Quiet")).toHaveFocus();

    await user.click(tile("Briareu"));
    expect(tile("Briareu")).toHaveAttribute("aria-checked", "true");
  });

  it("draws each preview in its own theme and the current mode", () => {
    const { container } = render(<Harness mode="light" />);

    const previews = container.querySelectorAll("[data-theme]");
    expect([...previews].map((p) => [p.getAttribute("data-theme"), p.getAttribute("data-mode")])).toEqual([
      ["briareu", "light"],
      ["quiet", "light"],
    ]);
    for (const preview of previews) {
      expect(preview).toHaveAttribute("aria-hidden", "true");
    }
  });
});
