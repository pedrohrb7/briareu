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
  it("has the four lanes with their counts, and no frame around a lane", () => {
    renderWithStore(<Board columns={groupByColumn(workers)} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    expect(screen.getByRole("group", { name: "Workers by state" })).toBeInTheDocument();
    const headings = screen.getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent);
    expect(headings).toEqual(["Queued1", "Running2", "Done1", "Problems3"]);
  });

  it("puts starting with running and failed, cancelled and interrupted with problems, cards in task order", () => {
    renderWithStore(<Board columns={groupByColumn(workers)} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    const titles = (name: string) =>
      within(column(name))
        .getAllByRole("button")
        .map((card) => card.getAttribute("aria-label"));
    expect(titles("Running")).toEqual(["Task A, Running", "Task B, Starting"]);
    expect(titles("Problems")).toEqual(["Task D, Failed", "Task E, Cancelled", "Task F, Interrupted"]);
    expect(titles("Queued")).toEqual(["Task G, Queued"]);
    expect(titles("Done")).toEqual(["Task C, Succeeded"]);
  });

  it("shows only the lanes that hold a worker", () => {
    renderWithStore(
      <Board
        columns={groupByColumn([workers[0] as (typeof workers)[number]])}
        selectedWorkerId={undefined}
        onToggleWorker={vi.fn()}
      />,
    );
    expect(screen.getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent)).toEqual(["Running1"]);
    expect(screen.queryByRole("region", { name: /^Queued/ })).toBeNull();
    expect(screen.queryByRole("region", { name: /^Problems/ })).toBeNull();
  });

  it("says so when there are no workers at all", () => {
    renderWithStore(<Board columns={groupByColumn([])} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    expect(screen.getByText("No workers yet.")).toBeInTheDocument();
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
    expect(screen.getByRole("button", { name: "Task G, Queued" })).toHaveFocus(); // Queued lane first
    await user.tab();
    expect(screen.getByRole("button", { name: "Task A, Running" })).toHaveFocus();
  });
});

describe("BoardSkeleton", () => {
  it("shows the usual lanes while the workers load, busy and with no cards", () => {
    renderWithStore(<BoardSkeleton />);
    expect(screen.getByRole("group", { name: "Workers by state" })).toHaveAttribute("aria-busy", "true");
    expect(screen.getAllByRole("heading", { level: 2 })).toHaveLength(2);
    expect(screen.queryByRole("button")).toBeNull();
  });
});
