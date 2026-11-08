import { describe, expect, it } from "vitest";

import type { WorkerState } from "../bindings/WorkerState";
import { worker } from "../test/fixtures";
import { BOARD_COLUMNS, boardColumnOf, boardColumnsEqual, groupByColumn, isCancellable, isTicking } from "./board";

const ALL: WorkerState[] = ["queued", "starting", "running", "succeeded", "failed", "cancelled", "interrupted"];

describe("board columns", () => {
  it("has the five columns of the plan, in order", () => {
    expect(BOARD_COLUMNS).toEqual(["queued", "running", "succeeded", "failed", "stopped"]);
  });

  it("maps every state: starting joins running, cancelled and interrupted join stopped", () => {
    expect(ALL.map((state) => [state, boardColumnOf(state)])).toEqual([
      ["queued", "queued"],
      ["starting", "running"],
      ["running", "running"],
      ["succeeded", "succeeded"],
      ["failed", "failed"],
      ["cancelled", "stopped"],
      ["interrupted", "stopped"],
    ]);
  });

  it("shows the leader states with the visuals of the existing columns until step 18 designs them", () => {
    expect(boardColumnOf("waiting")).toBe("running");
    expect(boardColumnOf("idle")).toBe("running");
    expect(boardColumnOf("dormant")).toBe("stopped");
    expect(isTicking("waiting")).toBe(true);
    expect(isTicking("idle")).toBe(true);
    expect(isTicking("dormant")).toBe(false);
  });

  it("groups workers and keeps the order they came in within each column", () => {
    const columns = groupByColumn([
      worker("a", "o1", { state: "running", position: 0 }),
      worker("b", "o1", { state: "failed", position: 1 }),
      worker("c", "o1", { state: "starting", position: 2 }),
      worker("d", "o1", { state: "interrupted", position: 3 }),
      worker("e", "o1", { state: "cancelled", position: 4 }),
      worker("f", "o1", { state: "queued", position: 5 }),
    ]);
    expect(columns.running.map((w) => w.id)).toEqual(["a", "c"]);
    expect(columns.stopped.map((w) => w.id)).toEqual(["d", "e"]);
    expect(columns.failed.map((w) => w.id)).toEqual(["b"]);
    expect(columns.queued.map((w) => w.id)).toEqual(["f"]);
    expect(columns.succeeded).toEqual([]);
  });

  it("knows which states tick and which can be cancelled (rule 17)", () => {
    expect(ALL.filter(isTicking)).toEqual(["starting", "running"]);
    expect(ALL.filter(isCancellable)).toEqual(["queued", "starting", "running"]);
  });

  it("compares columns by the identity of their workers", () => {
    const a = worker("a", "o1");
    const b = worker("b", "o1", { state: "failed" });
    expect(boardColumnsEqual(groupByColumn([a, b]), groupByColumn([a, b]))).toBe(true);
    expect(boardColumnsEqual(groupByColumn([a, b]), groupByColumn([{ ...a }, b]))).toBe(false);
    expect(boardColumnsEqual(groupByColumn([a, b]), groupByColumn([a]))).toBe(false);
  });
});
