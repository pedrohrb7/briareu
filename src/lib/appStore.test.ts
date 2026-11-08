import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { FakeTransport } from "../test/fakeTransport";
import { batch, entry, summary, worker } from "../test/fixtures";
import { createAppStore, type AppStore } from "./appStore";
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
      workers: [worker("w7", "o7", { state: "queued", last_event_id: 40 })],
    }));
    transport.on("cancel_worker", worker("w7", "o7", { state: "cancelled", last_event_id: 45 }));
    transport.on("preflight_repository", { repo_root: "/r", head_commit: "abc", head_ref: "main", dirty_count: 0, dirty_paths: [] });
    transport.directory = "/picked";

    const detail = await store.createOrchestration({
      goal: "g",
      repo_path: "/r",
      tasks: [{ title: "t", brief: "b" }],
      allowed_commands: [],
      bypass_permissions: false,
      confirm_dirty: false,
    });
    expect(detail.summary.id).toBe("o7");
    expect(store.getState().workers.get("w7")?.state).toBe("queued");
    expect((await store.cancelWorker("w7")).state).toBe("cancelled");
    expect(store.getState().workers.get("w7")?.state).toBe("cancelled");
    expect((await store.preflightRepository("/r")).repo_root).toBe("/r");
    expect(await store.pickDirectory()).toBe("/picked");
  });

  it("surface the typed error to the caller", async () => {
    const { store, transport } = setup();
    transport.fail("create_orchestration", { code: "invalid_input", fields: [{ field: "goal", message: "must not be empty" }] });
    const error = await store
      .createOrchestration({ goal: "", repo_path: "/r", tasks: [], allowed_commands: [], bypass_permissions: false, confirm_dirty: false })
      .catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiCallError);
    expect((error as ApiCallError).error.fields[0]?.field).toBe("goal");
  });
});
