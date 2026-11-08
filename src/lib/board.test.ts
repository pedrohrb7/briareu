import { describe, expect, it } from "vitest";

import type { SubtaskView } from "../bindings/SubtaskView";
import type { WorkerState } from "../bindings/WorkerState";
import { subtask, worker } from "../test/fixtures";
import {
  BOARD_COLUMNS,
  boardColumnOf,
  boardColumnsEqual,
  cardsEqual,
  groupByColumn,
  groupCards,
  isCancellable,
  isTicking,
  subtaskCard,
} from "./board";

const ALL: WorkerState[] = ["queued", "starting", "running", "succeeded", "failed", "cancelled", "interrupted"];

describe("board columns", () => {
  it("has the four lanes of direction 2, in order", () => {
    expect(BOARD_COLUMNS).toEqual(["queued", "running", "done", "problems"]);
  });

  it("maps every state: starting joins running, failed, cancelled and interrupted join problems", () => {
    expect(ALL.map((state) => [state, boardColumnOf(state)])).toEqual([
      ["queued", "queued"],
      ["starting", "running"],
      ["running", "running"],
      ["succeeded", "done"],
      ["failed", "problems"],
      ["cancelled", "problems"],
      ["interrupted", "problems"],
    ]);
  });

  it("shows the leader states with the visuals of the existing columns until step 18 designs them", () => {
    expect(boardColumnOf("waiting")).toBe("running");
    expect(boardColumnOf("idle")).toBe("running");
    expect(boardColumnOf("dormant")).toBe("problems");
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
    expect(columns.problems.map((w) => w.id)).toEqual(["b", "d", "e"]);
    expect(columns.queued.map((w) => w.id)).toEqual(["f"]);
    expect(columns.done).toEqual([]);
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

describe("subtask cards (leader mode)", () => {
  const lane = (status: SubtaskView["status"], workerState?: WorkerState, blockedBy: string[] = []) =>
    subtaskCard(
      subtask("s1", { status, blocked_by: blockedBy }),
      workerState === undefined ? null : worker("w1", "o1", { state: workerState }),
    );

  it("puts planned, ready and queued in Queued; a planned one is blocked", () => {
    expect(lane("planned", undefined, ["s0"])).toMatchObject({ state: "blocked", column: "queued" });
    expect(lane("ready")).toMatchObject({ state: "ready", column: "queued" });
    expect(lane("active", "queued")).toMatchObject({ state: "queued", column: "queued" });
    expect(lane("active")).toMatchObject({ state: "queued", column: "queued" });
  });

  it("puts starting, running and waiting in Running", () => {
    expect(lane("active", "starting")).toMatchObject({ state: "starting", column: "running" });
    expect(lane("active", "running")).toMatchObject({ state: "running", column: "running" });
    expect(lane("active", "waiting")).toMatchObject({ state: "waiting", column: "running" });
  });

  it("puts succeeded and accepted in Done and the rest in Problems", () => {
    expect(lane("succeeded", "succeeded")).toMatchObject({ state: "succeeded", column: "done" });
    expect(lane("accepted", "succeeded")).toMatchObject({ state: "accepted", column: "done" });
    for (const status of ["failed", "conflict", "cancelled", "interrupted"] as const) {
      expect(lane(status, "failed")).toMatchObject({ state: status, column: "problems" });
    }
  });

  it("groups in plan order and compares by row identity", () => {
    const a = subtaskCard(subtask("s1", { status: "accepted" }), null);
    const b = subtaskCard(subtask("s2"), null);
    const c = subtaskCard(subtask("s3", { status: "accepted" }), null);
    const columns = groupCards([a, b, c]);
    expect(columns.done.map((card) => card.subtask.ref)).toEqual(["s1", "s3"]);
    expect(columns.queued).toEqual([b]);
    expect(cardsEqual([a, b], [subtaskCard(a.subtask, null), subtaskCard(b.subtask, null)])).toBe(true);
    expect(cardsEqual([a], [b])).toBe(false);
  });
});
