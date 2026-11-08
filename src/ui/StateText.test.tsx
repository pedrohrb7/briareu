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

  it("gives every state a dot of its own shape", () => {
    const shapes = ALL.map((state) => {
      const { container, unmount } = render(<StateText state={state} />);
      const dot = container.querySelector("[aria-hidden='true']");
      const shape = dot?.className ?? "";
      unmount();
      return shape;
    });
    expect(new Set(shapes).size).toBe(ALL.length);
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
