// The one external store of the UI (spec 9.3): snapshots plus the subscription stream, read
// through useSyncExternalStore. It talks to the core only through the injected Transport.

import type { EntryScope } from "../bindings/EntryScope";
import type { NewOrchestration } from "../bindings/NewOrchestration";
import type { OrchestrationDetail } from "../bindings/OrchestrationDetail";
import type { OrchestrationId } from "../bindings/OrchestrationId";
import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";
import type { RepoPreflight } from "../bindings/RepoPreflight";
import type { StreamMessage } from "../bindings/StreamMessage";
import type { WorkerId } from "../bindings/WorkerId";
import type { WorkerView } from "../bindings/WorkerView";
import {
  applyDetail,
  applyLogPage,
  applyMessage,
  emptyLog,
  initialState,
  patchLog,
  upsertSummaries,
  upsertWorkers,
  type AppState,
  type View,
} from "./appState";
import { toApiCallError, type Transport } from "./transport";

export { applyBatch } from "./appState";

export interface AppStore {
  getState: () => AppState;
  subscribe: (listener: () => void) => () => void;
  /** Connects: list, then subscribe from its cursor. Safe to call again after `stop`. */
  start(): void;
  stop(): void;
  /** Reconnects now instead of waiting for the backoff. */
  retry(): void;
  selectView(view: View): void;
  createOrchestration(input: NewOrchestration): Promise<OrchestrationDetail>;
  cancelWorker(workerId: WorkerId): Promise<WorkerView>;
  preflightRepository(path: string): Promise<RepoPreflight>;
  pickDirectory(): Promise<string | null>;
}

export interface StoreOptions {
  /** Delay before reconnect attempt `n` (1-based) in ms. */
  backoff?: (attempt: number) => number;
}

const PAGE_LIMIT = 1000;
/** A hidden window gets no animation frames; flush on a timer so the queue cannot grow unbounded. */
const HIDDEN_FLUSH_MS = 250;

const defaultBackoff = (attempt: number): number => Math.min(30_000, 1000 * 2 ** (attempt - 1));

export function scopeForView(view: View): EntryScope {
  return view.kind === "orchestration" ? { scope: "orchestration", id: view.id } : { scope: "none" };
}

const focusOf = (view: View): OrchestrationId | null => (view.kind === "orchestration" ? view.id : null);

export function createAppStore(transport: Transport, options: StoreOptions = {}): AppStore {
  const backoff = options.backoff ?? defaultBackoff;
  let state: AppState = initialState;
  const listeners = new Set<() => void>();

  let running = false;
  let epoch = 0; // bumped by stop(): async work from an older run is abandoned
  let generation = 0; // bumped per subscription: messages of older ones are dropped
  let unsubscribe: (() => Promise<void>) | null = null;
  let attempt = 0;
  let reconnectTimer: ReturnType<typeof setTimeout> | undefined;

  let queue: StreamMessage[] = [];
  let frame: number | undefined;
  let frameTimer: ReturnType<typeof setTimeout> | undefined;

  const loadingLogs = new Set<WorkerId>();
  const logAgain = new Set<WorkerId>();

  function set(next: AppState): void {
    if (next === state) {
      return;
    }
    state = next;
    listeners.forEach((listener) => {
      listener();
    });
  }

  // --- Queue: stream messages are applied once per animation frame ---------------------------

  function flush(): void {
    if (frame !== undefined) {
      cancelAnimationFrame(frame);
    }
    clearTimeout(frameTimer);
    frame = undefined;
    frameTimer = undefined;
    if (queue.length === 0) {
      return;
    }
    const messages = queue;
    queue = [];
    let next = state;
    const refetch = new Set<WorkerId>();
    for (const message of messages) {
      const result = applyMessage(next, message);
      next = result.state;
      result.refetch.forEach((id) => refetch.add(id));
      if (message.type === "caught_up") {
        attempt = 0;
        const open = next.view.kind === "orchestration" ? next.view.workerId : undefined;
        if (open !== undefined) {
          refetch.add(open);
        }
      }
    }
    set(next);
    refetch.forEach((id) => {
      if (state.logs.has(id)) {
        void loadLog(id);
      }
    });
  }

  function enqueue(message: StreamMessage): void {
    queue.push(message);
    if (frame === undefined) {
      frame = requestAnimationFrame(flush);
      frameTimer = setTimeout(flush, HIDDEN_FLUSH_MS);
    }
  }

  // --- Connection ----------------------------------------------------------------------------

  function fail(raw: unknown): void {
    const { error } = toApiCallError(raw);
    set({ ...state, connection: "error", error });
    attempt += 1;
    clearTimeout(reconnectTimer);
    const run = epoch;
    reconnectTimer = setTimeout(() => {
      if (run === epoch) {
        void connect();
      }
    }, backoff(attempt));
  }

  async function openSubscription(scope: EntryScope): Promise<void> {
    flush(); // the cursor below must include what already arrived
    clearTimeout(reconnectTimer);
    const mine = ++generation;
    const previous = unsubscribe;
    unsubscribe = null;
    void previous?.();
    try {
      const stop = await transport.subscribe(
        { from: state.cursor, entries: scope },
        (message) => {
          if (mine === generation) {
            enqueue(message);
          }
        },
        (error) => {
          if (mine === generation) {
            unsubscribe = null;
            fail(error ?? "the subscription ended");
          }
        },
      );
      if (mine === generation) {
        unsubscribe = stop;
      } else {
        void stop();
      }
    } catch (error) {
      if (mine === generation) {
        fail(error);
      }
    }
  }

  async function connect(): Promise<void> {
    const run = epoch;
    clearTimeout(reconnectTimer);
    set({ ...state, connection: state.loaded ? "catching_up" : "connecting" });
    try {
      if (!state.loaded) {
        const list = await transport.call({ method: "list_orchestrations" });
        if (run !== epoch) {
          return;
        }
        set({
          ...state,
          loaded: true,
          cursor: Math.max(state.cursor, list.cursor),
          orchestrations: upsertSummaries(state.orchestrations, list.items),
        });
      }
    } catch (error) {
      if (run === epoch) {
        fail(error);
      }
      return;
    }
    set({ ...state, connection: "catching_up" });
    void loadAppInfo(run);
    await openSubscription(scopeForView(state.view));
  }

  async function loadAppInfo(run: number): Promise<void> {
    if (state.appInfo !== null) {
      return;
    }
    try {
      const appInfo = await transport.call({ method: "app_info" });
      if (run === epoch) {
        set({ ...state, appInfo });
      }
    } catch {
      // Validation falls back to the default limits; the next reconnect tries again.
    }
  }

  // --- Logs ----------------------------------------------------------------------------------

  /** Pages a worker's log from the `lastSeq` held. Calls during a load ask for one more round. */
  async function loadLog(workerId: WorkerId): Promise<void> {
    if (loadingLogs.has(workerId)) {
      logAgain.add(workerId);
      return;
    }
    loadingLogs.add(workerId);
    set(patchLog(state, workerId, { loading: true, error: null }));
    try {
      do {
        logAgain.delete(workerId);
        let more = true;
        while (more) {
          const after = state.logs.get(workerId)?.lastSeq;
          if (after === undefined) {
            return; // the log was dropped (another orchestration is in focus)
          }
          const page = await transport.call({
            method: "get_worker_log",
            params: { worker_id: workerId, after_seq: after, limit: PAGE_LIMIT },
          });
          set(applyLogPage(state, workerId, page));
          more = page.more;
        }
      } while (logAgain.has(workerId));
    } catch (error) {
      set(patchLog(state, workerId, { error: toApiCallError(error).error }));
    } finally {
      loadingLogs.delete(workerId);
      logAgain.delete(workerId);
      set(patchLog(state, workerId, { loading: false }));
    }
  }

  // --- Views ---------------------------------------------------------------------------------

  async function focusOrchestration(id: OrchestrationId): Promise<void> {
    const run = epoch;
    const stored = state.details.get(id);
    const details = new Map(state.details);
    details.set(id, {
      status: "loading",
      tasks: stored?.tasks ?? [],
      workerIds: stored?.workerIds ?? [],
      error: null,
    });
    set({ ...state, details });
    try {
      const detail = await transport.call({ method: "get_orchestration", params: { id } });
      if (run !== epoch) {
        return;
      }
      set(applyDetail(state, detail));
    } catch (raw) {
      if (run !== epoch) {
        return;
      }
      const { error } = toApiCallError(raw);
      const failed = new Map(state.details);
      failed.set(id, {
        status: error.code === "not_found" ? "not_found" : "error",
        tasks: [],
        workerIds: [],
        error,
      });
      set({ ...state, details: failed });
      return;
    }
    // Before the first connect finished, connect() subscribes with the scope of the view.
    if (state.loaded && focusOf(state.view) === id) {
      await openSubscription({ scope: "orchestration", id });
    }
  }

  function selectView(view: View): void {
    const changedFocus = focusOf(state.view) !== focusOf(view);
    set({ ...state, view, logs: changedFocus ? new Map() : state.logs });
    if (view.kind === "orchestration") {
      if (changedFocus) {
        void focusOrchestration(view.id);
      }
      const { workerId } = view;
      if (workerId !== undefined) {
        if (!state.logs.has(workerId)) {
          set({ ...state, logs: new Map(state.logs).set(workerId, emptyLog) });
        }
        void loadLog(workerId);
      }
    } else if (changedFocus && state.loaded) {
      void openSubscription({ scope: "none" });
    }
  }

  // --- Lifecycle and actions -----------------------------------------------------------------

  function stop(): void {
    running = false;
    epoch += 1;
    generation += 1;
    clearTimeout(reconnectTimer);
    clearTimeout(frameTimer);
    if (frame !== undefined) {
      cancelAnimationFrame(frame);
    }
    frame = undefined;
    frameTimer = undefined;
    queue = [];
    loadingLogs.clear();
    logAgain.clear();
    const previous = unsubscribe;
    unsubscribe = null;
    void previous?.();
  }

  return {
    getState: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    start() {
      if (running) {
        return;
      }
      running = true;
      attempt = 0;
      void connect();
    },
    stop,
    retry() {
      if (running) {
        void connect();
      }
    },
    selectView,
    async createOrchestration(input) {
      const detail = await transport.call({ method: "create_orchestration", params: input });
      set(applyDetail(state, detail));
      return detail;
    },
    async cancelWorker(workerId) {
      const worker = await transport.call({ method: "cancel_worker", params: { worker_id: workerId } });
      set({ ...state, workers: upsertWorkers(state.workers, [worker]) });
      return worker;
    },
    preflightRepository: (path) => transport.call({ method: "preflight_repository", params: { path } }),
    pickDirectory: () => transport.pickDirectory(),
  };
}

// --- Selectors (pure; the hook adds memoization) ---------------------------------------------

/** Newest first. */
export function selectOrchestrationList(state: AppState): OrchestrationSummary[] {
  return [...state.orchestrations.values()].sort((a, b) => b.created_at - a.created_at);
}

/** The workers of an orchestration in task order. */
export function selectWorkersOf(state: AppState, id: OrchestrationId): WorkerView[] {
  return [...state.workers.values()]
    .filter((worker) => worker.orchestration_id === id)
    .sort((a, b) => a.position - b.position);
}
