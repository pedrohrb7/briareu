import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { WorkerState } from "../bindings/WorkerState";
import { NoteText, StateText } from "./StateText";

const ALL: WorkerState[] = [
  "queued",
  "starting",
  "running",
  "waiting",
  "succeeded",
  "failed",
  "cancelled",
  "interrupted",
];

describe("StateText", () => {
  it("always has the words, so state is never color alone", () => {
    render(<StateText state="interrupted" />);
    expect(screen.getByText("Interrupted")).toBeInTheDocument();
  });

  it("draws the prototype's dots: one per kind of state, a ring for a worker that has not run", () => {
    const shapeOf = (state: WorkerState): string => {
      const { container, unmount } = render(<StateText state={state} />);
      const shape = container.querySelector("[aria-hidden='true']")?.className ?? "";
      unmount();
      return shape;
    };
    const kinds = ["running", "waiting", "succeeded", "failed", "interrupted", "queued"] as const;
    expect(new Set(kinds.map(shapeOf)).size).toBe(kinds.length);
    // Queued and cancelled are both the quiet ring; the words tell them apart.
    expect(shapeOf("cancelled")).toBe(shapeOf("queued"));
    expect(shapeOf("starting")).toBe(shapeOf("running"));
    expect(ALL.every((state) => shapeOf(state) !== "")).toBe(true);
  });

  it("takes other words for the same state", () => {
    render(<StateText state="succeeded" label="Finished" />);
    expect(screen.getByText("Finished")).toBeInTheDocument();
  });
});

describe("NoteText", () => {
  it("is a dot plus words", () => {
    render(<NoteText tone="warning">2 denials</NoteText>);
    expect(screen.getByText("2 denials")).toBeInTheDocument();
  });
});
