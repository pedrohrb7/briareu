import { screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { renderWithStore } from "../../test/render";
import { ViewTabs } from "./ViewTabs";

describe("ViewTabs", () => {
  it("has Graph, Board and Activity, with the current view marked", () => {
    renderWithStore(<ViewTabs value="board" onChange={vi.fn()} />);
    const nav = screen.getByRole("navigation", { name: "Views" });
    expect(nav).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Board" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("button", { name: "Activity" })).not.toHaveAttribute("aria-current");
  });

  it("opens the Graph, and marks the view that is shown", async () => {
    const onChange = vi.fn();
    const { user } = renderWithStore(<ViewTabs value="graph" onChange={onChange} />);
    expect(screen.getByRole("button", { name: "Graph" })).toHaveAttribute("aria-current", "page");
    await user.click(screen.getByRole("button", { name: "Board" }));
    expect(onChange).toHaveBeenCalledWith("board");
    await user.click(screen.getByRole("button", { name: "Graph" }));
    expect(onChange).toHaveBeenLastCalledWith("graph");
  });

  it("switches between Board and Activity", async () => {
    const onChange = vi.fn();
    const { user } = renderWithStore(<ViewTabs value="board" onChange={onChange} />);
    await user.click(screen.getByRole("button", { name: "Activity" }));
    expect(onChange).toHaveBeenCalledWith("activity");
    await user.click(screen.getByRole("button", { name: "Board" }));
    expect(onChange).toHaveBeenLastCalledWith("board");
  });
});
