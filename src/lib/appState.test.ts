import { describe, expect, it } from "vitest";

import {
  applyView,
  batch,
  check,
  emptyLeaderDetail,
  entry,
  leaderMessage,
  notice,
  planSubtask,
  planVersion,
  question,
  rawLine,
  reviewSummary,
  subtask,
  summary,
  worker,
} from "../test/fixtures";
import {
  applyBatch,
  applyDetail,
  applyLogPage,
  applyMessage,
  applyRawPage,
  emptyLog,
  emptyRawLines,
  patchRaw,
  initialState,
  mergeLeaderRow,
  type AppState,
} from "./appState";

const withLog = (state: AppState, workerId: string, lastSeq = 0): AppState => ({
  ...state,
  logs: new Map(state.logs).set(workerId, { ...emptyLog, lastSeq }),
});

describe("applyBatch rows", () => {
  it("a newer last_event_id replaces the stored worker, an older or equal one does not", () => {
    let state = applyBatch(initialState, batch({ workers: [worker("w1", "o1", { last_event_id: 5, state: "running" })] })).state;
    state = applyBatch(state, batch({ workers: [worker("w1", "o1", { last_event_id: 7, state: "succeeded" })] })).state;
    expect(state.workers.get("w1")?.state).toBe("succeeded");

    const stale = applyBatch(state, batch({ workers: [worker("w1", "o1", { last_event_id: 6, state: "failed" })] })).state;
    expect(stale.workers.get("w1")?.state).toBe("succeeded");
    const equal = applyBatch(state, batch({ workers: [worker("w1", "o1", { last_event_id: 7, state: "failed" })] })).state;
    expect(equal.workers.get("w1")?.state).toBe("succeeded");
  });

  it("gives the same result when a snapshot arrives before or after the stream row", () => {
    const old = worker("w1", "o1", { last_event_id: 3, state: "running" });
    const fresh = worker("w1", "o1", { last_event_id: 9, state: "succeeded" });
    const detail = (w: typeof old) => ({
      cursor: w.last_event_id,
      summary: summary("o1", { last_event_id: w.last_event_id }),
      tasks: [],
      ...emptyLeaderDetail,
      workers: [w],
    });

    // stream row first, then an older snapshot
    const a = applyDetail(applyBatch(initialState, batch({ workers: [fresh] })).state, detail(old));
    // older snapshot first, then the stream row
    const b = applyBatch(applyDetail(initialState, detail(old)), batch({ workers: [fresh] })).state;
    expect(a.workers.get("w1")).toEqual(fresh);
    expect(b.workers.get("w1")).toEqual(fresh);
    expect(a.orchestrations.get("o1")?.last_event_id).toBe(3);
  });

  it("a summary recomputed by the core replaces an older one, and an equal one refreshes it", () => {
    let state = applyBatch(initialState, batch({ orchestrations: [summary("o1", { last_event_id: 4, repo_missing: false })] })).state;
    state = applyBatch(state, batch({ orchestrations: [summary("o1", { last_event_id: 8, state: "finished" })] })).state;
    expect(state.orchestrations.get("o1")?.state).toBe("finished");
    state = applyBatch(state, batch({ orchestrations: [summary("o1", { last_event_id: 6, state: "running" })] })).state;
    expect(state.orchestrations.get("o1")?.state).toBe("finished");
    state = applyBatch(state, batch({ orchestrations: [summary("o1", { last_event_id: 8, state: "finished", repo_missing: true })] })).state;
    expect(state.orchestrations.get("o1")?.repo_missing).toBe(true);
  });

  it("advances the cursor and never moves it back", () => {
    const state = applyBatch(initialState, batch({ cursor: 10 })).state;
    expect(state.cursor).toBe(10);
    expect(applyBatch(state, batch({ cursor: 4 })).state.cursor).toBe(10);
  });

  it("keeps the state identity when nothing changes", () => {
    const state = applyBatch(initialState, batch({ cursor: 3, workers: [worker("w1", "o1")] })).state;
    expect(applyBatch(state, batch({ cursor: 3, workers: [worker("w1", "o1")] })).state).toBe(state);
  });
});

describe("applyBatch entries", () => {
  it("appends the next entries of an open log in order", () => {
    const state = withLog(initialState, "w1");
    const { state: next, refetch } = applyBatch(state, batch({ cursor: 2, entries: [entry(1, "w1", 1), entry(2, "w1", 2)] }));
    expect(next.logs.get("w1")?.entries.map((e) => e.seq)).toEqual([1, 2]);
    expect(next.logs.get("w1")?.lastSeq).toBe(2);
    expect(refetch).toEqual([]);
  });

  it("drops duplicate entries (seq <= lastSeq) and old ones (id <= cursor)", () => {
    let state = withLog({ ...initialState, cursor: 5 }, "w1", 3);
    state = applyBatch(state, batch({ cursor: 9, entries: [entry(4, "w1", 3), entry(6, "w1", 3), entry(7, "w1", 4)] })).state;
    expect(state.logs.get("w1")?.entries.map((e) => e.seq)).toEqual([4]);

    const old = applyBatch(withLog({ ...initialState, cursor: 8 }, "w1"), batch({ cursor: 9, entries: [entry(8, "w1", 1)] }));
    expect(old.state.logs.get("w1")?.entries).toEqual([]);
  });

  it("ignores entries of workers whose log is not open", () => {
    const { state } = applyBatch(initialState, batch({ cursor: 1, entries: [entry(1, "w9", 1)] }));
    expect(state.logs.size).toBe(0);
  });

  it("a seq gap is not appended and asks for a refetch of that worker once", () => {
    const state = withLog(initialState, "w1", 2);
    const { state: next, refetch } = applyBatch(
      state,
      batch({ cursor: 8, entries: [entry(5, "w1", 4), entry(6, "w1", 5), entry(7, "w2", 1)] }),
    );
    expect(refetch).toEqual(["w1"]);
    expect(next.logs.get("w1")?.lastSeq).toBe(2);
  });

  it("a page fills the hole and skips what the stream already appended", () => {
    let state = withLog(initialState, "w1");
    state = applyBatch(state, batch({ cursor: 1, entries: [entry(1, "w1", 1)] })).state;
    state = applyLogPage(state, "w1", {
      entries: [entry(1, "w1", 1), entry(2, "w1", 2), entry(3, "w1", 3)],
      last_seq: 3,
      more: false,
    });
    expect(state.logs.get("w1")?.entries.map((e) => e.seq)).toEqual([1, 2, 3]);
    expect(state.logs.get("w1")?.complete).toBe(true);
  });
});

describe("applyMessage", () => {
  it("caught_up sets the cursor and the connection to live", () => {
    const { state } = applyMessage({ ...initialState, connection: "catching_up" }, { type: "caught_up", cursor: 12 });
    expect(state.cursor).toBe(12);
    expect(state.connection).toBe("live");
  });
});

describe("raw lines", () => {
  const open = (lastLineSeq = 0): AppState => ({
    ...initialState,
    rawLines: new Map().set("w1", { ...emptyRawLines, lastLineSeq }),
  });

  it("appends a page, skips lines already held and records whether more follow", () => {
    const first = applyRawPage(open(), "w1", { lines: [rawLine("w1", 1), rawLine("w1", 2)], more: true });
    expect(first.rawLines.get("w1")).toMatchObject({ lastLineSeq: 2, complete: false });

    const next = applyRawPage(first, "w1", { lines: [rawLine("w1", 2), rawLine("w1", 3)], more: false });
    expect(next.rawLines.get("w1")?.lines.map((line) => line.line_seq)).toEqual([1, 2, 3]);
    expect(next.rawLines.get("w1")?.complete).toBe(true);
  });

  it("ignores a page for a worker whose raw lines are not open", () => {
    expect(applyRawPage(initialState, "w9", { lines: [rawLine("w9", 1)], more: false })).toBe(initialState);
    expect(patchRaw(initialState, "w9", { loading: true })).toBe(initialState);
  });
});

describe("leader rows", () => {
  const readyState = (rows: Partial<Parameters<typeof applyDetail>[1]> = {}) =>
    applyDetail(
      { ...initialState, view: { kind: "orchestration", id: "o1" } },
      {
        cursor: 5,
        summary: summary("o1", { mode: "leader", last_event_id: 5 }),
        tasks: [],
        ...emptyLeaderDetail,
        workers: [],
        ...rows,
      },
    );

  it("keeps snapshot rows in order and merges a newer row over a stored one only", () => {
    let state = readyState({
      subtasks: [subtask("s2", { last_event_id: 4 }), subtask("s1", { last_event_id: 3 })],
      plans: [planVersion("o1", 2, [planSubtask("s1")]), planVersion("o1", 1, [planSubtask("s1")])],
    });
    const entry = state.details.get("o1");
    expect(entry?.subtasks.map((s) => s.ref)).toEqual(["s1", "s2"]);
    expect(entry?.plans.map((p) => p.version)).toEqual([1, 2]);

    state = applyBatch(
      state,
      batch({
        cursor: 6,
        subtasks: [subtask("s1", { last_event_id: 6, status: "accepted" }), subtask("s2", { last_event_id: 1, status: "failed" })],
      }),
    ).state;
    const rows = state.details.get("o1")?.subtasks;
    expect(rows?.map((s) => s.status)).toEqual(["accepted", "ready"]);
  });

  it("gives the same result when a snapshot arrives before or after the stream row", () => {
    const fresh = subtask("s1", { last_event_id: 9, status: "accepted" });
    const old = subtask("s1", { last_event_id: 3 });
    const streamFirst = applyDetail(
      applyBatch(readyState({ subtasks: [] }), batch({ subtasks: [fresh] })).state,
      { cursor: 3, summary: summary("o1", { last_event_id: 3 }), tasks: [], ...emptyLeaderDetail, workers: [], subtasks: [old] },
    );
    const snapshotFirst = applyBatch(readyState({ subtasks: [old] }), batch({ subtasks: [fresh] })).state;
    expect(streamFirst.details.get("o1")?.subtasks).toEqual(snapshotFirst.details.get("o1")?.subtasks);
    expect(streamFirst.details.get("o1")?.subtasks[0]?.status).toBe("accepted");
  });

  it("routes plans, questions, checks, summaries and messages by orchestration and drops unknown ones", () => {
    const state = applyBatch(
      readyState(),
      batch({
        plans: [planVersion("o1", 1, []), planVersion("other", 1, [])],
        questions: [question("o1", "q2"), question("o1", "q1")],
        checks: [check("o1", "c1")],
        summaries: [reviewSummary("o1", "sum2", 2), reviewSummary("o1", "sum1", 1)],
        leader_messages: [leaderMessage("o1", 2), leaderMessage("o1", 1)],
      }),
    ).state;
    const entry = state.details.get("o1");
    expect(entry?.plans).toHaveLength(1);
    expect(entry?.questions.map((q) => q.ref)).toEqual(["q1", "q2"]);
    expect(entry?.checks).toHaveLength(1);
    expect(entry?.summaries.map((s) => s.round)).toEqual([1, 2]);
    expect(entry?.leaderMessages.map((m) => m.seq)).toEqual([1, 2]);
    expect(state.details.has("other")).toBe(false);
  });

  it("drops subtask rows when no orchestration is in focus and keeps state identity when nothing changed", () => {
    const state = readyState({ subtasks: [subtask("s1", { last_event_id: 4 })] });
    const home = { ...state, view: { kind: "home" } as const };
    expect(applyBatch(home, batch({ subtasks: [subtask("s1", { last_event_id: 9 })] })).state).toBe(home);
    const same = applyBatch(state, batch({ subtasks: [subtask("s1", { last_event_id: 4 })] })).state;
    expect(same).toBe(state);
  });

  it("replaces a plan cut by the list with the whole one at the same event id, never the reverse", () => {
    const cut = planVersion("o1", 1, [planSubtask("s1", { brief: "cut", brief_truncated: true })], { last_event_id: 5 });
    const whole = planVersion("o1", 1, [planSubtask("s1", { brief: "whole" })], { last_event_id: 5 });
    let state = readyState({ plans: [cut] });
    state = mergeLeaderRow(state, "o1", { plans: [whole] });
    expect(state.details.get("o1")?.plans[0]?.subtasks[0]?.brief).toBe("whole");
    state = applyBatch(state, batch({ plans: [cut] })).state;
    expect(state.details.get("o1")?.plans[0]?.subtasks[0]?.brief).toBe("whole");
  });
});

describe("applies and notices", () => {
  const ready = () =>
    applyDetail(
      { ...initialState, view: { kind: "orchestration", id: "o1" } },
      { cursor: 5, summary: summary("o1", { last_event_id: 5 }), tasks: [], ...emptyLeaderDetail, workers: [] },
    );

  it("keeps the applies of a snapshot by seq and the notices oldest first", () => {
    const state = applyDetail(ready(), {
      cursor: 6,
      summary: summary("o1", { last_event_id: 6 }),
      tasks: [],
      ...emptyLeaderDetail,
      workers: [],
      applies: [applyView("a2", "o1", { seq: 2 }), applyView("a1", "o1", { seq: 1 })],
      notices: [notice("n2", "o1", { created_at: 30 }), notice("n1", "o1", { created_at: 20 })],
    });
    const entry = state.details.get("o1");
    expect(entry?.applies.map((a) => a.id)).toEqual(["a1", "a2"]);
    expect(entry?.notices.map((n) => n.id)).toEqual(["n1", "n2"]);
  });

  it("routes the applies and notices of a batch by orchestration, in manual mode too, and drops unknown ones", () => {
    const state = applyBatch(
      ready(),
      batch({
        applies: [applyView("a1", "o1"), applyView("x", "other")],
        notices: [notice("n1", "o1"), notice("y", "other")],
      }),
    ).state;
    const entry = state.details.get("o1");
    expect(entry?.applies.map((a) => a.id)).toEqual(["a1"]);
    expect(entry?.notices.map((n) => n.id)).toEqual(["n1"]);
    expect(state.details.has("other")).toBe(false);
  });

  it("replaces a notice with its dismissed row, never with an older one", () => {
    let state = applyBatch(ready(), batch({ notices: [notice("n1", "o1", { last_event_id: 11 })] })).state;
    state = applyBatch(state, batch({ notices: [notice("n1", "o1", { last_event_id: 15, dismissed_at: 99 })] })).state;
    expect(state.details.get("o1")?.notices[0]?.dismissed_at).toBe(99);
    state = applyBatch(state, batch({ notices: [notice("n1", "o1", { last_event_id: 11 })] })).state;
    expect(state.details.get("o1")?.notices[0]?.dismissed_at).toBe(99);
  });

  it("takes the undoable flag of an older apply when the core sends the group again at the same event", () => {
    let state = applyBatch(
      ready(),
      batch({ applies: [applyView("a1", "o1", { seq: 1, last_event_id: 10, undoable: true })] }),
    ).state;
    // The second apply lands: the first is no longer the latest, its own row did not change.
    state = applyBatch(
      state,
      batch({
        applies: [
          applyView("a1", "o1", { seq: 1, last_event_id: 10, undoable: false }),
          applyView("a2", "o1", { seq: 2, last_event_id: 20, undoable: true }),
        ],
      }),
    ).state;
    expect(state.details.get("o1")?.applies.map((a) => [a.id, a.undoable])).toEqual([
      ["a1", false],
      ["a2", true],
    ]);
  });

  it("does not let an older snapshot of the group undo a newer one", () => {
    let state = applyBatch(
      ready(),
      batch({
        applies: [
          applyView("a1", "o1", { seq: 1, last_event_id: 10, undoable: false }),
          applyView("a2", "o1", { seq: 2, last_event_id: 20, undoable: true }),
        ],
      }),
    ).state;
    // A snapshot read before the second apply, delivered after the batch that carried it.
    state = applyDetail(state, {
      cursor: 3,
      summary: summary("o1", { last_event_id: 3 }),
      tasks: [],
      ...emptyLeaderDetail,
      workers: [],
      applies: [applyView("a1", "o1", { seq: 1, last_event_id: 10, undoable: true })],
    });
    expect(state.details.get("o1")?.applies.map((a) => [a.id, a.undoable])).toEqual([
      ["a1", false],
      ["a2", true],
    ]);
  });

  it("keeps the same entry when the rows brought are older than the held ones", () => {
    const state = applyBatch(ready(), batch({ applies: [applyView("a1", "o1", { last_event_id: 10 })] })).state;
    const again = applyBatch(state, batch({ applies: [applyView("a1", "o1", { last_event_id: 9, state: "undone" })] })).state;
    expect(again.details).toBe(state.details);
  });

  it("folds one row of an action's result into its orchestration", () => {
    const state = mergeLeaderRow(ready(), "o1", { applies: [applyView("a1", "o1")], notices: [notice("n1", "o1")] });
    expect(state.details.get("o1")?.applies).toHaveLength(1);
    expect(state.details.get("o1")?.notices).toHaveLength(1);
  });
});
