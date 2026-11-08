import { describe, expect, it } from "vitest";

import { batch, entry, rawLine, summary, worker, emptyLeaderDetail } from "../test/fixtures";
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
