import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ChangeDiff } from "../bindings/ChangeDiff";
import type { FirstCommitOutcome } from "../bindings/FirstCommitOutcome";
import type { FirstCommitPreview } from "../bindings/FirstCommitPreview";
import { FakeTransport } from "../test/fakeTransport";
import {
  appInfo,
  applyConflict,
  applyPreview,
  applyView,
  batch,
  entry,
  entryWith,
  notice,
  rawLine,
  summary,
  worker,
  emptyLeaderDetail,
} from "../test/fixtures";
import {
  boardColumnsEqual,
  createAppStore,
  needsYouEqual,
  selectBoardColumns,
  selectNeedsYou,
  type AppStore,
} from "./appStore";
import { ApiCallError } from "./transport";

const frame = () => vi.advanceTimersByTimeAsync(20);
const settle = () => vi.advanceTimersByTimeAsync(0);

function setup() {
  const transport = new FakeTransport()
    .on("list_orchestrations", { cursor: 10, items: [summary("o1", { last_event_id: 4 })] })
    .on("get_orchestration", (request) => ({
      cursor: 12,
      summary: summary(request.params.id, { last_event_id: 9 }),
      tasks: [],
      ...emptyLeaderDetail,
      workers: [worker("w1", request.params.id, { last_event_id: 9 })],
    }))
    .on("get_worker_log", { entries: [entry(3, "w1", 1), entry(4, "w1", 2)], last_seq: 2, more: false });
  const store = createAppStore(transport, { backoff: (attempt) => attempt * 1000 });
  return { transport, store };
}

async function connected(store: AppStore, transport: FakeTransport) {
  store.start();
  await settle();
  transport.lastSubscription.push({ type: "caught_up", cursor: 10 });
  await frame();
}

describe("bootstrap", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("lists first, then subscribes from the list cursor with no entries", async () => {
    const { store, transport } = setup();
    expect(store.getState().connection).toBe("connecting");
    store.start();
    await settle();

    expect(transport.log.indexOf("call:list_orchestrations")).toBeLessThan(transport.log.indexOf("subscribe"));
    expect(transport.lastSubscription.request).toEqual({ from: 10, entries: { scope: "none" } });
    expect(store.getState().orchestrations.get("o1")?.last_event_id).toBe(4);
    expect(store.getState().connection).toBe("catching_up");

    transport.lastSubscription.push({ type: "caught_up", cursor: 10 });
    await frame();
    expect(store.getState().connection).toBe("live");
  });

  it("applies messages that arrive before subscribe resolves", async () => {
    const { store, transport } = setup();
    transport.holdSubscribe();
    store.start();
    await settle();
    transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 11, orchestrations: [summary("o2", { last_event_id: 11 })] }) });
    transport.releaseSubscribes();
    await frame();
    expect(store.getState().orchestrations.has("o2")).toBe(true);
    expect(store.getState().cursor).toBe(11);
  });

  it("fails into error state when the list fails, and retries with backoff", async () => {
    const { store, transport } = setup();
    transport.fail("list_orchestrations", { code: "shutting_down" });
    store.start();
    await settle();
    expect(store.getState().connection).toBe("error");
    expect(store.getState().error?.code).toBe("shutting_down");

    transport.on("list_orchestrations", { cursor: 1, items: [] });
    await vi.advanceTimersByTimeAsync(1000);
    expect(transport.subscriptions).toHaveLength(1);
    expect(store.getState().connection).toBe("catching_up");
  });
});

describe("reconnect", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("resubscribes from the store cursor with growing delays after the subscription ends", async () => {
    const { store, transport } = setup();
    await connected(store, transport);
    transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 15 }) });
    await frame();

    transport.lastSubscription.end(new ApiCallError({ code: "internal", message: "gone", fields: [], details: null }));
    expect(store.getState().connection).toBe("error");
    await vi.advanceTimersByTimeAsync(999);
    expect(transport.subscriptions).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(transport.subscriptions).toHaveLength(2);
    expect(transport.lastSubscription.request).toEqual({ from: 15, entries: { scope: "none" } });

    transport.lastSubscription.end();
    await vi.advanceTimersByTimeAsync(1999);
    expect(transport.subscriptions).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(transport.subscriptions).toHaveLength(3);

    transport.lastSubscription.push({ type: "caught_up", cursor: 15 });
    await frame();
    expect(store.getState().connection).toBe("live");
    expect(transport.callsTo("list_orchestrations")).toHaveLength(1);
  });

  it("stop cancels a pending reconnect and unsubscribes", async () => {
    const { store, transport } = setup();
    await connected(store, transport);
    const sub = transport.lastSubscription;
    sub.end();
    store.stop();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(transport.subscriptions).toHaveLength(1);
    store.start();
    await settle();
    expect(transport.subscriptions).toHaveLength(2);
    store.stop();
    expect(transport.lastSubscription.stopped).toBe(true);
  });
});

describe("batching", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("applies several messages in one frame with one notification", async () => {
    const { store, transport } = setup();
    await connected(store, transport);
    const listener = vi.fn();
    store.subscribe(listener);

    for (let id = 11; id <= 15; id += 1) {
      transport.lastSubscription.push({ type: "batch", ...batch({ cursor: id }) });
    }
    expect(listener).not.toHaveBeenCalled();
    expect(store.getState().cursor).toBe(10);
    await frame();
    expect(listener).toHaveBeenCalledTimes(1);
    expect(store.getState().cursor).toBe(15);
  });
});

describe("focus", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("opening an orchestration loads it, then resubscribes from the store cursor with its scope", async () => {
    const { store, transport } = setup();
    await connected(store, transport);
    transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 20 }) });
    await frame();
    const first = transport.lastSubscription;

    store.selectView({ kind: "orchestration", id: "o1" });
    await settle();

    expect(store.getState().details.get("o1")?.status).toBe("ready");
    expect(store.getState().cursor).toBe(20); // a detail snapshot never moves the cursor
    expect(transport.log.lastIndexOf("call:get_orchestration")).toBeLessThan(transport.log.lastIndexOf("subscribe"));
    expect(transport.lastSubscription.request).toEqual({ from: 20, entries: { scope: "orchestration", id: "o1" } });
    expect(first.stopped).toBe(true);
    expect(store.getState().connection).toBe("live");
  });

  it("going home resubscribes with no entries; a missing orchestration is not_found", async () => {
    const { store, transport } = setup();
    await connected(store, transport);
    transport.fail("get_orchestration", { code: "not_found" });
    store.selectView({ kind: "orchestration", id: "gone" });
    await settle();
    expect(store.getState().details.get("gone")?.status).toBe("not_found");
    expect(transport.subscriptions).toHaveLength(1);

    transport.on("get_orchestration", (request) => ({
      cursor: 12,
      summary: summary(request.params.id),
      tasks: [],
      ...emptyLeaderDetail,
      workers: [],
    }));
    store.selectView({ kind: "orchestration", id: "o1" });
    await settle();
    store.selectView({ kind: "home" });
    await settle();
    expect(transport.lastSubscription.request.entries).toEqual({ scope: "none" });
  });

  it("opening a worker pages its log from 0, then live entries append and a gap refetches", async () => {
    const { store, transport } = setup();
    await connected(store, transport);
    store.selectView({ kind: "orchestration", id: "o1", workerId: "w1" });
    await settle();

    expect(transport.callsTo("get_worker_log")[0]).toEqual({
      method: "get_worker_log",
      params: { worker_id: "w1", after_seq: 0, limit: 1000 },
    });
    expect(store.getState().logs.get("w1")?.lastSeq).toBe(2);
    expect(store.getState().logs.get("w1")?.complete).toBe(true);

    const sub = transport.lastSubscription;
    sub.push({ type: "batch", ...batch({ cursor: 31, entries: [entry(31, "w1", 3)] }) });
    await frame();
    expect(store.getState().logs.get("w1")?.lastSeq).toBe(3);

    transport.on("get_worker_log", { entries: [entry(32, "w1", 4), entry(33, "w1", 5), entry(34, "w1", 6)], last_seq: 6, more: false });
    sub.push({ type: "batch", ...batch({ cursor: 34, entries: [entry(34, "w1", 6)] }) });
    await frame();
    await settle();
    const requests = transport.callsTo("get_worker_log");
    expect(requests.at(-1)).toEqual({ method: "get_worker_log", params: { worker_id: "w1", after_seq: 3, limit: 1000 } });
    expect(store.getState().logs.get("w1")?.entries.map((e) => e.seq)).toEqual([1, 2, 3, 4, 5, 6]);
  });

  it("drops the logs when another orchestration takes focus", async () => {
    const { store, transport } = setup();
    await connected(store, transport);
    store.selectView({ kind: "orchestration", id: "o1", workerId: "w1" });
    await settle();
    store.selectView({ kind: "orchestration", id: "o2" });
    expect(store.getState().logs.size).toBe(0);
  });
});

describe("actions", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("go only through the transport and merge their results", async () => {
    const { store, transport } = setup();
    transport.on("create_orchestration", (request) => ({
      cursor: 40,
      summary: summary("o7", { goal: request.params.goal, last_event_id: 40 }),
      tasks: [],
      ...emptyLeaderDetail,
      workers: [worker("w7", "o7", { state: "queued", last_event_id: 40 })],
    }));
    transport.on("cancel_worker", worker("w7", "o7", { state: "cancelled", last_event_id: 45 }));
    transport.on("preflight_repository", { repo_root: "/r", head_commit: "abc", head_ref: "main", dirty_count: 0, dirty_paths: [], user_config: { left_out: [], left_out_more: 0, local_settings_load: false, isolated_agents: [], isolated_agents_more: 0 } });
    transport.directory = "/picked";

    const detail = await store.createOrchestration({
      goal: "g",
      repo_path: "/r",
      tasks: [{ title: "t", brief: "b" }],
      allowed_commands: [],
      bypass_permissions: false,
      allow_git_remotes: false,
      confirm_dirty: false,
      workers_config: "isolated",
    });
    expect(detail.summary.id).toBe("o7");
    expect(store.getState().workers.get("w7")?.state).toBe("queued");
    expect((await store.cancelWorker("w7")).state).toBe("cancelled");
    expect(store.getState().workers.get("w7")?.state).toBe("cancelled");
    expect((await store.preflightRepository("/r")).repo_root).toBe("/r");
    expect(await store.pickDirectory()).toBe("/picked");
  });

  it("opens folders through the transport and passes its refusal on as a result", async () => {
    const { store, transport } = setup();
    expect(await store.openWorktree("o1", "w1")).toEqual({ ok: true });
    expect(await store.openWorktree("o1")).toEqual({ ok: true });
    transport.openFolderResult = { ok: false, code: "missing", message: "gone" };
    expect(await store.openRepositoryFolder("o1")).toEqual({ ok: false, code: "missing", message: "gone" });
    expect(transport.opened).toEqual([
      { kind: "worktree", orchestrationId: "o1", workerId: "w1" },
      { kind: "worktree", orchestrationId: "o1", workerId: null },
      { kind: "repository", orchestrationId: "o1" },
    ]);
  });

  it("surface the typed error to the caller", async () => {
    const { store, transport } = setup();
    transport.fail("create_orchestration", { code: "invalid_input", fields: [{ field: "goal", message: "must not be empty" }] });
    const error = await store
      .createOrchestration({ goal: "", repo_path: "/r", tasks: [], allowed_commands: [], bypass_permissions: false, allow_git_remotes: false, confirm_dirty: false, workers_config: "isolated" })
      .catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiCallError);
    expect((error as ApiCallError).error.fields[0]?.field).toBe("goal");
  });
});

describe("agent defaults", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("stores them and puts the stored value in appInfo", async () => {
    const { store, transport } = setup();
    transport.on("app_info", appInfo()).on("set_agent_defaults", (request) => request.params);
    await connected(store, transport);
    await settle();
    expect(store.getState().appInfo?.agent_defaults).toEqual({ leader: "isolated", workers: "isolated" });

    const stored = await store.setAgentDefaults({ leader: "isolated", workers: "mine" });
    expect(stored).toEqual({ leader: "isolated", workers: "mine" });
    expect(store.getState().appInfo?.agent_defaults).toEqual({ leader: "isolated", workers: "mine" });
    expect(transport.callsTo("set_agent_defaults")[0]).toEqual({
      method: "set_agent_defaults",
      params: { leader: "isolated", workers: "mine" },
    });
  });

  it("leaves appInfo as it was when the core refuses, and surfaces the error", async () => {
    const { store, transport } = setup();
    transport.on("app_info", appInfo());
    transport.fail("set_agent_defaults", { code: "internal" });
    await connected(store, transport);
    await settle();
    const before = store.getState().appInfo;

    const error = await store.setAgentDefaults({ leader: "mine", workers: "mine" }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiCallError);
    expect(store.getState().appInfo).toBe(before);
  });
});

describe("raw lines", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  async function openWorker() {
    const ctx = setup();
    ctx.transport.on("get_raw_lines", { lines: [rawLine("w1", 1), rawLine("w1", 2)], more: false });
    await connected(ctx.store, ctx.transport);
    ctx.store.selectView({ kind: "orchestration", id: "o1", workerId: "w1" });
    await settle();
    return ctx;
  }

  it("pages on demand: nothing is asked for until the Raw tab asks, then one page per call", async () => {
    const { store, transport } = await openWorker();
    expect(transport.callsTo("get_raw_lines")).toHaveLength(0);
    expect(store.getState().rawLines.size).toBe(0);

    transport.on("get_raw_lines", { lines: [rawLine("w1", 1), rawLine("w1", 2)], more: true });
    store.loadRawLines("w1");
    await settle();
    expect(transport.callsTo("get_raw_lines")[0]).toEqual({
      method: "get_raw_lines",
      params: { worker_id: "w1", after_line_seq: 0, limit: 1000 },
    });
    expect(store.getState().rawLines.get("w1")).toMatchObject({ lastLineSeq: 2, complete: false, loading: false });

    transport.on("get_raw_lines", { lines: [rawLine("w1", 3)], more: false });
    store.loadRawLines("w1");
    await settle();
    expect(transport.callsTo("get_raw_lines")[1]).toMatchObject({ params: { after_line_seq: 2 } });
    expect(store.getState().rawLines.get("w1")).toMatchObject({ lastLineSeq: 3, complete: true });

    store.loadRawLines("w1"); // complete: nothing more to ask
    await settle();
    expect(transport.callsTo("get_raw_lines")).toHaveLength(2);
  });

  it("asks again when the log of the open worker grows, since raw lines are not streamed", async () => {
    const { store, transport } = await openWorker();
    store.loadRawLines("w1");
    await settle();
    expect(store.getState().rawLines.get("w1")?.complete).toBe(true);

    transport.on("get_raw_lines", { lines: [rawLine("w1", 3)], more: false });
    transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 40, entries: [entry(40, "w1", 3)] }) });
    await frame();
    await settle();
    expect(transport.callsTo("get_raw_lines")).toHaveLength(2);
    expect(store.getState().rawLines.get("w1")?.lines.map((line) => line.line_seq)).toEqual([1, 2, 3]);
  });

  it("keeps the error for the Retry and drops the lines when another worker opens", async () => {
    const { store, transport } = await openWorker();
    transport.fail("get_raw_lines", { code: "internal", message: "disk error" });
    store.loadRawLines("w1");
    await settle();
    expect(store.getState().rawLines.get("w1")?.error?.message).toBe("disk error");
    expect(store.getState().rawLines.get("w1")?.loading).toBe(false);

    store.selectView({ kind: "orchestration", id: "o1", workerId: "w2" });
    expect(store.getState().rawLines.size).toBe(0);
  });
});

describe("full content", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("fetches one entry and one raw line in full through the transport, without keeping them", async () => {
    const { store, transport } = setup();
    const full = entryWith(7, { source: "agent", event: { kind: "message", text: "x".repeat(40_000) } });
    transport.on("get_log_entry", full);
    transport.on("get_raw_line", rawLine("w1", 4, { text: "y".repeat(40_000) }));

    expect(await store.getFullEntry("w1", 7)).toBe(full);
    expect(transport.callsTo("get_log_entry")[0]).toEqual({ method: "get_log_entry", params: { worker_id: "w1", seq: 7 } });
    expect((await store.getFullRawLine("w1", 4)).text).toHaveLength(40_000);
    expect(transport.callsTo("get_raw_line")[0]).toEqual({ method: "get_raw_line", params: { worker_id: "w1", line_seq: 4 } });
  });

  it("surfaces a failure to the caller", async () => {
    const { store, transport } = setup();
    transport.fail("get_log_entry", { code: "not_found" });
    await expect(store.getFullEntry("w1", 1)).rejects.toBeInstanceOf(ApiCallError);
  });
});

describe("board selectors and reloads", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("groups the workers of one orchestration in task order and keeps the result when nothing changed", async () => {
    const { store, transport } = setup();
    transport.on("get_orchestration", (request) => ({
      cursor: 12,
      summary: summary(request.params.id),
      tasks: [],
      ...emptyLeaderDetail,
      workers: [
        worker("w3", "o1", { position: 2, state: "failed" }),
        worker("w1", "o1", { position: 0, state: "running" }),
        worker("w2", "o1", { position: 1, state: "starting" }),
        worker("x", "other", { position: 0, state: "running" }),
      ],
    }));
    store.selectView({ kind: "orchestration", id: "o1" });
    await settle();

    const first = selectBoardColumns(store.getState(), "o1");
    expect(first.running.map((w) => w.id)).toEqual(["w1", "w2"]);
    expect(first.problems.map((w) => w.id)).toEqual(["w3"]);
    expect(first.queued).toEqual([]);
    expect(boardColumnsEqual(first, selectBoardColumns(store.getState(), "o1"))).toBe(true);
  });

  it("reloads an orchestration and a worker log on request", async () => {
    const { store, transport } = setup();
    await connected(store, transport);
    store.selectView({ kind: "orchestration", id: "o1", workerId: "w1" });
    await settle();
    const orchestrations = transport.callsTo("get_orchestration").length;
    const logs = transport.callsTo("get_worker_log").length;

    store.reloadOrchestration("o1");
    store.reloadWorkerLog("w1");
    await settle();
    expect(transport.callsTo("get_orchestration")).toHaveLength(orchestrations + 1);
    expect(transport.callsTo("get_worker_log")).toHaveLength(logs + 1);
  });

  it("offers the shared clock, which ticks only while it has a subscriber", () => {
    const { store } = setup();
    expect(vi.getTimerCount()).toBe(0);
    const stop = store.clock.subscribe(() => undefined);
    expect(vi.getTimerCount()).toBe(1);
    stop();
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("apply to my folder", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  async function focusedOnO1() {
    const { store, transport } = setup();
    await connected(store, transport);
    store.selectView({ kind: "orchestration", id: "o1" });
    await settle();
    expect(store.getState().details.get("o1")?.status).toBe("ready");
    return { store, transport };
  }

  it("asks for a preview through the transport and keeps nothing of it", async () => {
    const { store, transport } = await focusedOnO1();
    const before = store.getState();
    transport.on("preview_apply", applyPreview({ token: "t-7" }));

    const preview = await store.previewApply({ orchestration_id: "o1", worker_id: "w1" });

    expect(preview.token).toBe("t-7");
    expect(transport.callsTo("preview_apply")).toEqual([
      { method: "preview_apply", params: { orchestration_id: "o1", worker_id: "w1" } },
    ]);
    expect(store.getState()).toBe(before);
  });

  it("sends the token and the confirmation of the counts, never a boolean", async () => {
    const { store, transport } = await focusedOnO1();
    transport.on("apply", { outcome: "changed", preview: applyPreview({ token: "t-8" }) });

    await store.apply({ orchestration_id: "o1", token: "t-7", conflict_markers: { with_markers: 2, keep_yours: 1 } });
    await store.apply({ orchestration_id: "o1", token: "t-8" });

    expect(transport.callsTo("apply")).toEqual([
      { method: "apply", params: { orchestration_id: "o1", token: "t-7", conflict_markers: { with_markers: 2, keep_yours: 1 } } },
      { method: "apply", params: { orchestration_id: "o1", token: "t-8" } },
    ]);
  });

  it("returns changed and conflicts as results, without touching the state", async () => {
    const { store, transport } = await focusedOnO1();
    const before = store.getState();
    const changed = applyPreview({ token: "t-9" });
    transport.on("apply", { outcome: "changed", preview: changed });
    expect(await store.apply({ orchestration_id: "o1", token: "t-1" })).toEqual({ outcome: "changed", preview: changed });

    const conflicting = applyPreview({ token: "t-10", conflicts: [applyConflict("src/a.ts")] });
    transport.on("apply", { outcome: "conflicts", preview: conflicting });
    const outcome = await store.apply({ orchestration_id: "o1", token: "t-9" });
    expect(outcome.outcome).toBe("conflicts");
    expect(store.getState()).toBe(before);
  });

  it("puts the row of an applied outcome into the applies of its orchestration at once", async () => {
    const { store, transport } = await focusedOnO1();
    transport.on("apply", { outcome: "applied", apply: applyView("a1", "o1") });

    await store.apply({ orchestration_id: "o1", token: "t-1" });

    expect(store.getState().details.get("o1")?.applies.map((a) => a.id)).toEqual(["a1"]);
  });

  it("rejects with the typed error of a blocked or expired apply and changes nothing", async () => {
    const { store, transport } = await focusedOnO1();
    const before = store.getState();
    transport.fail("apply", { code: "apply_blocked", details: { kind: "apply_blocked", blocker: { kind: "operation_in_progress", operation: "rebase" } } });
    const blocked = await store.apply({ orchestration_id: "o1", token: "t" }).catch((e: unknown) => e);
    expect(blocked).toBeInstanceOf(ApiCallError);
    expect((blocked as ApiCallError).error.code).toBe("apply_blocked");
    expect((blocked as ApiCallError).error.details).toEqual({
      kind: "apply_blocked",
      blocker: { kind: "operation_in_progress", operation: "rebase" },
    });

    transport.fail("get_apply_diff", { code: "preview_expired" });
    const expired = await store
      .getApplyDiff({ orchestration_id: "o1", token: "t", path: "a.ts" })
      .catch((e: unknown) => e);
    expect((expired as ApiCallError).error.code).toBe("preview_expired");
    expect(store.getState()).toBe(before);
  });

  it("undoes an apply and shows the undone row", async () => {
    const { store, transport } = await focusedOnO1();
    transport.on("apply", { outcome: "applied", apply: applyView("a1", "o1", { last_event_id: 10 }) });
    await store.apply({ orchestration_id: "o1", token: "t" });
    transport.on("undo_apply", applyView("a1", "o1", { state: "undone", undoable: false, undone_at: 5, last_event_id: 14 }));

    const undone = await store.undoApply({ orchestration_id: "o1", apply_id: "a1" });

    expect(undone.state).toBe("undone");
    expect(transport.callsTo("undo_apply")).toEqual([
      { method: "undo_apply", params: { orchestration_id: "o1", apply_id: "a1" } },
    ]);
    expect(store.getState().details.get("o1")?.applies[0]).toMatchObject({ state: "undone", undoable: false });
  });

  it("dismisses a notice and takes it out of Needs you", async () => {
    const { store, transport } = await focusedOnO1();
    transport.lastSubscription.push({
      type: "batch",
      ...batch({
        cursor: 20,
        orchestrations: [
          summary("o1", { last_event_id: 20, needs_user: { plan_version: null, questions: [], review: null, leader_action: null, notices: 1 } }),
        ],
        notices: [notice("n1", "o1", { last_event_id: 19 })],
      }),
    });
    await frame();
    expect(selectNeedsYou(store.getState(), "o1").map((item) => item.key)).toEqual(["notice:n1"]);

    transport.on("dismiss_notice", notice("n1", "o1", { dismissed_at: 50, last_event_id: 21 }));
    const dismissed = await store.dismissNotice({ orchestration_id: "o1", notice_id: "n1" });
    expect(dismissed.dismissed_at).toBe(50);
    expect(transport.callsTo("dismiss_notice")).toEqual([
      { method: "dismiss_notice", params: { orchestration_id: "o1", notice_id: "n1" } },
    ]);
    expect(store.getState().details.get("o1")?.notices[0]?.dismissed_at).toBe(50);

    // The summary follows through the stream: the count drops and the row is gone from Needs you.
    transport.lastSubscription.push({
      type: "batch",
      ...batch({ cursor: 22, orchestrations: [summary("o1", { last_event_id: 21 })] }),
    });
    await frame();
    expect(selectNeedsYou(store.getState(), "o1")).toEqual([]);
  });

  it("returns the diffs to the caller and never keeps them in the state", async () => {
    const { store, transport } = await focusedOnO1();
    const before = store.getState();
    const applyDiff = { path: "a.ts", as_of: 1, view: { kind: "already_in_folder" } } as const;
    const changeDiff: ChangeDiff = {
      diff: {
        path: "a.ts",
        old_path: null,
        change: "modified",
        old: null,
        new: null,
        mode: null,
        added: 1,
        removed: 0,
        body: { kind: "no_text_change" },
      },
      read_from: { kind: "worktree" },
      uncommitted_unavailable: false,
    };
    transport.on("get_apply_diff", applyDiff);
    transport.on("get_change_diff", changeDiff);

    expect(await store.getApplyDiff({ orchestration_id: "o1", token: "t", path: "a.ts", whole_file: "markers" })).toEqual(applyDiff);
    expect(
      await store.getChangeDiff({ orchestration_id: "o1", source: { kind: "worker", worker_id: "w1" }, path: "a.ts", whole_file: false }),
    ).toEqual(changeDiff);

    expect(transport.callsTo("get_apply_diff")[0]).toEqual({
      method: "get_apply_diff",
      params: { orchestration_id: "o1", token: "t", path: "a.ts", whole_file: "markers" },
    });
    expect(store.getState()).toBe(before);
  });

  it("builds Needs you from the summary's count with the notice rows the detail holds", async () => {
    const { store, transport } = await focusedOnO1();
    transport.lastSubscription.push({
      type: "batch",
      ...batch({
        cursor: 20,
        orchestrations: [
          summary("o1", { last_event_id: 20, needs_user: { plan_version: null, questions: [], review: null, leader_action: null, notices: 2 } }),
        ],
        notices: [
          notice("n2", "o1", { kind: "repository_changed", created_at: 40, last_event_id: 19 }),
          notice("n1", "o1", { kind: "git_remote_command", created_at: 30, last_event_id: 18 }),
          notice("old", "o1", { created_at: 10, dismissed_at: 12, last_event_id: 17 }),
        ],
      }),
    });
    await frame();

    const items = selectNeedsYou(store.getState(), "o1");
    expect(items.map((item) => item.key)).toEqual(["notice:n1", "notice:n2"]);
    expect(items[0]).toMatchObject({ kind: "notice", notice: { kind: "git_remote_command" } });
    expect(needsYouEqual(items, selectNeedsYou(store.getState(), "o1"))).toBe(true);
  });

  it("shows placeholder notice items for an orchestration whose detail was never loaded", async () => {
    const { store, transport } = setup();
    transport.on("list_orchestrations", {
      cursor: 10,
      items: [summary("o1", { needs_user: { plan_version: null, questions: [], review: null, leader_action: null, notices: 1 } })],
    });
    await connected(store, transport);
    const items = selectNeedsYou(store.getState(), "o1");
    expect(items).toEqual([{ kind: "notice", noticeId: null, notice: null, key: "notice:unread:1" }]);
  });

  it("forgets nothing of the applies when another orchestration takes focus and comes back", async () => {
    const { store, transport } = await focusedOnO1();
    transport.on("apply", { outcome: "applied", apply: applyView("a1", "o1") });
    await store.apply({ orchestration_id: "o1", token: "t" });
    store.selectView({ kind: "home" });
    await settle();
    expect(store.getState().details.get("o1")?.applies).toHaveLength(1);
  });
});

describe("first commit", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  const preview: FirstCommitPreview = {
    token: "t-1",
    folder: "/work/new",
    as_of: 1_000,
    action: "init_and_commit",
    branch: "main",
    message: "Initial commit",
    identity: { name: null, email: null },
    files: 2,
    bytes: 20,
    staged: 0,
    top_gitignore: false,
    folder_empty: false,
    nested_repositories: [],
    top: [],
    flagged: [],
    flagged_omitted: 0,
  };

  async function connectedStore() {
    const { store, transport } = setup();
    await connected(store, transport);
    return { store, transport, before: store.getState() };
  }

  it("previews a folder and keeps nothing of it", async () => {
    const { store, transport, before } = await connectedStore();
    transport.on("preview_first_commit", preview);

    await expect(store.previewFirstCommit("/work/new")).resolves.toEqual(preview);

    expect(transport.callsTo("preview_first_commit")).toEqual([
      { method: "preview_first_commit", params: { folder: "/work/new" } },
    ]);
    expect(store.getState()).toBe(before);
  });

  it("reads the entries of a folder of the preview, without keeping them", async () => {
    const { store, transport, before } = await connectedStore();
    const entries = { dir: "src", entries: [] };
    transport.on("get_first_commit_entries", entries);

    const params = { folder: "/work/new", token: "t-1", dir: "src", recursive: false };
    await expect(store.getFirstCommitEntries(params)).resolves.toEqual(entries);

    expect(transport.callsTo("get_first_commit_entries")).toEqual([{ method: "get_first_commit_entries", params }]);
    expect(store.getState()).toBe(before);
  });

  it("cancels the running preview of a folder", async () => {
    const { store, transport } = await connectedStore();
    transport.on("cancel_first_commit_preview", { cancelled: true });

    await expect(store.cancelFirstCommitPreview("/work/new")).resolves.toEqual({ cancelled: true });

    expect(transport.callsTo("cancel_first_commit_preview")).toEqual([
      { method: "cancel_first_commit_preview", params: { folder: "/work/new" } },
    ]);
  });

  it("sends the confirmation as given and returns each outcome, changing nothing in the state", async () => {
    const { store, transport, before } = await connectedStore();
    const params = { folder: "/work/new", token: "t-1", name: "Ada", email: "ada@example.com", files_checked: true };
    const outcomes: FirstCommitOutcome[] = [
      { outcome: "committed", first_commit: { commit: "1a2b3c4", branch: "main", files: 2, made_at: 5 } },
      { outcome: "changed", preview: { ...preview, token: "t-2" } },
      { outcome: "already_has_commit", head_ref: "main", head_commit: "1a2b3c4" },
    ];
    for (const outcome of outcomes) {
      transport.on("make_first_commit", outcome);
      await expect(store.makeFirstCommit(params)).resolves.toEqual(outcome);
    }

    expect(transport.callsTo("make_first_commit")).toEqual(
      outcomes.map(() => ({ method: "make_first_commit", params })),
    );
    expect(store.getState()).toBe(before);
  });

  it.each(["first_commit_blocked", "first_commit_failed", "cancelled", "preview_expired"] as const)(
    "rejects with the typed %s error",
    async (code) => {
      const { store, transport } = await connectedStore();
      transport.fail("preview_first_commit", { code });

      await expect(store.previewFirstCommit("/work/new")).rejects.toMatchObject({
        name: "ApiCallError",
        error: { code },
      });
    },
  );
});
