// The pure part of the store (spec 9.3): state shape and the functions that fold snapshots and
// stream messages into it. No timers, no transport, no React: tested directly.

import type { ApiError } from "../bindings/ApiError";
import type { AppInfo } from "../bindings/AppInfo";
import type { LogBatch } from "../bindings/LogBatch";
import type { LogEntryView } from "../bindings/LogEntryView";
import type { LogPage } from "../bindings/LogPage";
import type { OrchestrationDetail } from "../bindings/OrchestrationDetail";
import type { OrchestrationId } from "../bindings/OrchestrationId";
import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";
import type { RawLinePage } from "../bindings/RawLinePage";
import type { RawLineView } from "../bindings/RawLineView";
import type { StreamMessage } from "../bindings/StreamMessage";
import type { TaskView } from "../bindings/TaskView";
import type { WorkerId } from "../bindings/WorkerId";
import type { WorkerView } from "../bindings/WorkerView";

export type Connection = "connecting" | "catching_up" | "live" | "error";

export type View =
  | { kind: "home" }
  | { kind: "new" }
  | { kind: "orchestration"; id: OrchestrationId; workerId?: WorkerId };

export interface DetailEntry {
  status: "loading" | "ready" | "not_found" | "error";
  tasks: readonly TaskView[];
  workerIds: readonly WorkerId[];
  error: ApiError | null;
}

export interface LogState {
  /** In `seq` order, gapless from 1. */
  entries: readonly LogEntryView[];
  /** `seq` of the last entry held; 0 when empty. */
  lastSeq: number;
  /** The history has been paged to its end (live entries append from there). */
  complete: boolean;
  /** A page request is in flight. */
  loading: boolean;
  error: ApiError | null;
}

export interface RawLinesState {
  /** In `line_seq` order. Only what was asked for so far: raw lines are paged on demand. */
  lines: readonly RawLineView[];
  /** `line_seq` of the last line held; 0 when empty. */
  lastLineSeq: number;
  /** The lines were paged to their end (new ones are asked for when the log grows). */
  complete: boolean;
  loading: boolean;
  error: ApiError | null;
}

export interface AppState {
  /** Everything with an id up to here is reflected in the state. Never moved by a detail snapshot. */
  cursor: number;
  connection: Connection;
  /** Why the connection is in `error`. */
  error: ApiError | null;
  /** The orchestration list was loaded once. */
  loaded: boolean;
  appInfo: AppInfo | null;
  orchestrations: ReadonlyMap<OrchestrationId, OrchestrationSummary>;
  details: ReadonlyMap<OrchestrationId, DetailEntry>;
  workers: ReadonlyMap<WorkerId, WorkerView>;
  logs: ReadonlyMap<WorkerId, LogState>;
  /** Raw stdout lines of the worker whose panel is open (the Raw tab asks for them). */
  rawLines: ReadonlyMap<WorkerId, RawLinesState>;
  view: View;
}

export const initialState: AppState = {
  cursor: 0,
  connection: "connecting",
  error: null,
  loaded: false,
  appInfo: null,
  orchestrations: new Map(),
  details: new Map(),
  workers: new Map(),
  logs: new Map(),
  rawLines: new Map(),
  view: { kind: "home" },
};

export const emptyLog: LogState = {
  entries: [],
  lastSeq: 0,
  complete: false,
  loading: false,
  error: null,
};

export const emptyRawLines: RawLinesState = {
  lines: [],
  lastLineSeq: 0,
  complete: false,
  loading: false,
  error: null,
};

/**
 * Adds or replaces rows by id. A stored row is replaced only when `replaces(stored, incoming)`;
 * the same map comes back when nothing changed, so unchanged state keeps its identity.
 */
function upsert<K, V extends { id: K }>(
  rows: ReadonlyMap<K, V>,
  incoming: readonly V[],
  replaces: (stored: V, incoming: V) => boolean,
): ReadonlyMap<K, V> {
  let next: Map<K, V> | null = null;
  for (const row of incoming) {
    const stored = (next ?? rows).get(row.id);
    if (stored === undefined || replaces(stored, row)) {
      next ??= new Map(rows);
      next.set(row.id, row);
    }
  }
  return next ?? rows;
}

/** A worker row replaces the stored one only when newer. */
export function upsertWorkers(
  workers: ReadonlyMap<WorkerId, WorkerView>,
  incoming: readonly WorkerView[],
): ReadonlyMap<WorkerId, WorkerView> {
  return upsert(workers, incoming, (stored, row) => row.last_event_id > stored.last_event_id);
}

/**
 * A summary replaces the stored one when not older: the core reads `repo_missing` on every
 * read, so an equal `last_event_id` may carry a fresher value.
 */
export function upsertSummaries(
  summaries: ReadonlyMap<OrchestrationId, OrchestrationSummary>,
  incoming: readonly OrchestrationSummary[],
): ReadonlyMap<OrchestrationId, OrchestrationSummary> {
  return upsert(summaries, incoming, (stored, row) => row.last_event_id >= stored.last_event_id);
}

export interface BatchResult {
  state: AppState;
  /** Workers whose log has a hole: fetch it again from `lastSeq`. */
  refetch: WorkerId[];
}

/** Folds one `LogBatch` of the stream into the state. Order of arrival against snapshots is free. */
export function applyBatch(state: AppState, batch: LogBatch): BatchResult {
  const orchestrations = upsertSummaries(state.orchestrations, batch.orchestrations);
  const workers = upsertWorkers(state.workers, batch.workers);

  let logs = state.logs;
  const refetch = new Set<WorkerId>();
  const appended = new Map<WorkerId, LogEntryView[]>();
  for (const entry of batch.entries) {
    const log = state.logs.get(entry.worker_id);
    if (log === undefined || entry.id <= state.cursor || refetch.has(entry.worker_id)) {
      continue;
    }
    const last = appended.get(entry.worker_id)?.at(-1)?.seq ?? log.lastSeq;
    if (entry.seq <= last) {
      continue;
    }
    if (entry.seq > last + 1) {
      refetch.add(entry.worker_id);
      continue;
    }
    const list = appended.get(entry.worker_id) ?? [];
    list.push(entry);
    appended.set(entry.worker_id, list);
  }
  if (appended.size > 0) {
    const grown = new Map(state.logs);
    for (const [workerId, entries] of appended) {
      const log = state.logs.get(workerId) ?? emptyLog;
      grown.set(workerId, {
        ...log,
        entries: log.entries.concat(entries),
        lastSeq: entries[entries.length - 1]?.seq ?? log.lastSeq,
      });
    }
    logs = grown;
  }

  const cursor = Math.max(state.cursor, batch.cursor);
  const changed = orchestrations !== state.orchestrations || workers !== state.workers;
  if (!changed && logs === state.logs && cursor === state.cursor) {
    return { state, refetch: [...refetch] };
  }
  return { state: { ...state, cursor, orchestrations, workers, logs }, refetch: [...refetch] };
}

/** Folds a stream message: a batch, or the end of a catch-up phase. */
export function applyMessage(state: AppState, message: StreamMessage): BatchResult {
  if (message.type === "batch") {
    return applyBatch(state, message);
  }
  return {
    state: { ...state, cursor: Math.max(state.cursor, message.cursor), connection: "live", error: null },
    refetch: [],
  };
}

/** Appends a page of `get_worker_log`; entries already held (by `seq`) are skipped. */
export function applyLogPage(state: AppState, workerId: WorkerId, page: LogPage): AppState {
  const log = state.logs.get(workerId);
  if (log === undefined) {
    return state;
  }
  const fresh = page.entries.filter((entry) => entry.seq > log.lastSeq);
  const logs = new Map(state.logs);
  logs.set(workerId, {
    ...log,
    entries: fresh.length > 0 ? log.entries.concat(fresh) : log.entries,
    lastSeq: fresh[fresh.length - 1]?.seq ?? log.lastSeq,
    complete: !page.more,
    error: null,
  });
  return { ...state, logs };
}

export function patchLog(state: AppState, workerId: WorkerId, patch: Partial<LogState>): AppState {
  const log = state.logs.get(workerId);
  if (log === undefined) {
    return state;
  }
  return { ...state, logs: new Map(state.logs).set(workerId, { ...log, ...patch }) };
}

/** Stores a detail snapshot. Rows are merged newer-wins; the cursor is deliberately not taken. */
export function applyDetail(state: AppState, detail: OrchestrationDetail): AppState {
  const details = new Map(state.details);
  details.set(detail.summary.id, {
    status: "ready",
    tasks: detail.tasks,
    workerIds: detail.workers.map((worker) => worker.id),
    error: null,
  });
  return {
    ...state,
    details,
    orchestrations: upsertSummaries(state.orchestrations, [detail.summary]),
    workers: upsertWorkers(state.workers, detail.workers),
  };
}

/** Appends a page of `get_raw_lines`; lines already held (by `line_seq`) are skipped. */
export function applyRawPage(state: AppState, workerId: WorkerId, page: RawLinePage): AppState {
  const raw = state.rawLines.get(workerId);
  if (raw === undefined) {
    return state;
  }
  const fresh = page.lines.filter((line) => line.line_seq > raw.lastLineSeq);
  const rawLines = new Map(state.rawLines);
  rawLines.set(workerId, {
    ...raw,
    lines: fresh.length > 0 ? raw.lines.concat(fresh) : raw.lines,
    lastLineSeq: fresh[fresh.length - 1]?.line_seq ?? raw.lastLineSeq,
    complete: !page.more,
    error: null,
  });
  return { ...state, rawLines };
}

export function patchRaw(state: AppState, workerId: WorkerId, patch: Partial<RawLinesState>): AppState {
  const raw = state.rawLines.get(workerId);
  if (raw === undefined) {
    return state;
  }
  return { ...state, rawLines: new Map(state.rawLines).set(workerId, { ...raw, ...patch }) };
}
