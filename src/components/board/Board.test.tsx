import { screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { WorkerState } from "../../bindings/WorkerState";
import { worker } from "../../test/fixtures";
import { renderWithStore } from "../../test/render";
import { Board, BoardSkeleton, type Lane } from "./Board";
import { workerCard } from "./cardModel";

const card = (id: string, title: string, state: WorkerState) =>
  workerCard(worker(id, "o1", { title, state, position: 0 }), 2, []);

const lanes: Lane[] = [
  { id: "queued", title: "Queued", cards: [card("g", "Task G", "queued")] },
  { id: "running", title: "Running", cards: [card("a", "Task A", "running"), card("b", "Task B", "starting")] },
  { id: "done", title: "Done", cards: [card("c", "Task C", "succeeded")] },
];

describe("Board", () => {
  it("has a lane per group with its count, and no frame around a lane", () => {
    renderWithStore(<Board lanes={lanes} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    expect(screen.getByRole("group", { name: "Workers by state" })).toBeInTheDocument();
    expect(screen.getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent)).toEqual(["Queued 1", "Running 2", "Done 1"]);
  });

  it("keeps the cards of a lane in the order given", () => {
    renderWithStore(<Board lanes={lanes} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    const running = screen.getByRole("region", { name: /^Running/ });
    expect(within(running).getAllByRole("button").map((button) => button.getAttribute("aria-label"))).toEqual([
      "m1 Task A, running",
      "m1 Task B, starting",
    ]);
  });

  it("says so when there is nothing to show, in the words of the caller", () => {
    const { unmount } = renderWithStore(<Board lanes={[]} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    expect(screen.getByText("No workers yet.")).toBeInTheDocument();
    unmount();
    renderWithStore(<Board lanes={[]} selectedWorkerId={undefined} onToggleWorker={vi.fn()} emptyText="No subtasks yet." />);
    expect(screen.getByText("No subtasks yet.")).toBeInTheDocument();
  });

  it("marks the card whose inspector is open and reports a click on a card", async () => {
    const onToggle = vi.fn();
    const { user } = renderWithStore(<Board lanes={lanes} selectedWorkerId="c" onToggleWorker={onToggle} />);
    expect(screen.getByRole("button", { name: "m1 Task C, finished, not in your folder" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "m1 Task A, running" })).toHaveAttribute("aria-pressed", "false");

    await user.click(screen.getByRole("button", { name: "m1 Task A, running" }));
    expect(onToggle).toHaveBeenCalledWith("a");
  });

  it("makes every card a tab stop, reached in visual order", async () => {
    const { user } = renderWithStore(<Board lanes={lanes} selectedWorkerId={undefined} onToggleWorker={vi.fn()} />);
    await user.tab();
    expect(screen.getByRole("button", { name: "m1 Task G, queued, 2 at a time" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "m1 Task A, running" })).toHaveFocus();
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
