import { screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { groupByColumn } from "../../lib/board";
import { worker } from "../../test/fixtures";
import { renderWithStore } from "../../test/render";
import { Board, BoardSkeleton } from "./Board";

const workers = [
  worker("a", "o1", { title: "Task A", position: 0, state: "running" }),
  worker("b", "o1", { title: "Task B", position: 1, state: "starting" }),
  worker("c", "o1", { title: "Task C", position: 2, state: "succeeded" }),
  worker("d", "o1", { title: "Task D", position: 3, state: "failed", failure: { reason: "exit_nonzero", message: null } }),
  worker("e", "o1", { title: "Task E", position: 4, state: "cancelled" }),
  worker("f", "o1", { title: "Task F", position: 5, state: "interrupted" }),
  worker("g", "o1", { title: "Task G", position: 6, state: "queued" }),
];

function column(name: string) {
  return screen.getByRole("region", { name: new RegExp(`^${name}`) });
}

describe("Board", () => {
  it("has the five columns of the plan with their counts", () => {
    renderWithStore(<Board columns={groupByColumn(workers)} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    expect(screen.getByRole("group", { name: "Workers by state" })).toBeInTheDocument();
    const headings = screen.getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent);
    expect(headings).toEqual(["Queued1", "Running2", "Succeeded1", "Failed1", "Stopped2"]);
  });

  it("puts starting with running and cancelled with interrupted, cards in task order", () => {
    renderWithStore(<Board columns={groupByColumn(workers)} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    const titles = (name: string) =>
      within(column(name))
        .getAllByRole("button")
        .map((card) => card.getAttribute("aria-label"));
    expect(titles("Running")).toEqual(["Task A, Running", "Task B, Starting"]);
    expect(titles("Stopped")).toEqual(["Task E, Cancelled", "Task F, Interrupted"]);
    expect(titles("Queued")).toEqual(["Task G, Queued"]);
    expect(titles("Failed")).toEqual(["Task D, Failed"]);
    expect(titles("Succeeded")).toEqual(["Task C, Succeeded"]);
  });

  it("says what an empty column is empty of", () => {
    renderWithStore(<Board columns={groupByColumn([workers[0] as (typeof workers)[number]])} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    expect(within(column("Queued")).getByText("No worker is waiting.")).toBeInTheDocument();
    expect(within(column("Succeeded")).getByText("No worker has succeeded.")).toBeInTheDocument();
    expect(within(column("Failed")).getByText("No worker has failed.")).toBeInTheDocument();
    expect(within(column("Stopped")).getByText("No worker was cancelled or interrupted.")).toBeInTheDocument();
  });

  it("marks the card whose panel is open and reports a click on a card", async () => {
    const onToggle = vi.fn();
    const { user } = renderWithStore(<Board columns={groupByColumn(workers)} selectedWorkerId="c" onToggleWorker={onToggle} />);
    expect(screen.getByRole("button", { name: "Task C, Succeeded" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Task A, Running" })).toHaveAttribute("aria-pressed", "false");

    await user.click(screen.getByRole("button", { name: "Task A, Running" }));
    expect(onToggle).toHaveBeenCalledWith("a");
  });

  it("makes every card a tab stop, reached in visual order", async () => {
    const { user } = renderWithStore(<Board columns={groupByColumn(workers)} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    await user.tab();
    expect(screen.getByRole("button", { name: "Task G, Queued" })).toHaveFocus(); // Queued column first
    await user.tab();
    expect(screen.getByRole("button", { name: "Task A, Running" })).toHaveFocus();
  });
});

describe("BoardSkeleton", () => {
  it("shows the columns while the workers load, busy and with no cards", () => {
    renderWithStore(<BoardSkeleton />);
    expect(screen.getByRole("group", { name: "Workers by state" })).toHaveAttribute("aria-busy", "true");
    expect(screen.getAllByRole("heading", { level: 2 })).toHaveLength(5);
    expect(screen.queryByRole("button")).toBeNull();
  });
});
