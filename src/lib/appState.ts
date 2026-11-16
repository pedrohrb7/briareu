// The pure part of the store (spec 9.3): state shape and the functions that fold snapshots and
// stream messages into it. No timers, no transport, no React: tested directly.

import type { ApiError } from "../bindings/ApiError";
import type { ApplyView } from "../bindings/ApplyView";
import type { AppInfo } from "../bindings/AppInfo";
import type { CheckView } from "../bindings/CheckView";
import type { LeaderMessageView } from "../bindings/LeaderMessageView";
import type { LogBatch } from "../bindings/LogBatch";
import type { LogEntryView } from "../bindings/LogEntryView";
import type { LogPage } from "../bindings/LogPage";
import type { NoticeView } from "../bindings/NoticeView";
import type { OrchestrationDetail } from "../bindings/OrchestrationDetail";
import type { OrchestrationId } from "../bindings/OrchestrationId";
import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";
import type { PlanVersionView } from "../bindings/PlanVersionView";
import type { QuestionView } from "../bindings/QuestionView";
import type { RawLinePage } from "../bindings/RawLinePage";
import type { RawLineView } from "../bindings/RawLineView";
import type { ReviewSummaryView } from "../bindings/ReviewSummaryView";
import type { StreamMessage } from "../bindings/StreamMessage";
import type { SubtaskView } from "../bindings/SubtaskView";
import type { TaskView } from "../bindings/TaskView";
import type { WorkerId } from "../bindings/WorkerId";
import type { WorkerView } from "../bindings/WorkerView";

export type Connection = "connecting" | "catching_up" | "live" | "error";

export type View =
  | { kind: "home" }
  /** `mode: "manual"` opens the form with the subtasks written by hand (Home's second action). */
  | { kind: "new"; mode?: "manual" }
  | { kind: "orchestration"; id: OrchestrationId; workerId?: WorkerId }
  /** The app's settings: Appearance for now (theme plan rule 21). */
  | { kind: "settings" };

export interface DetailEntry {
  status: "loading" | "ready" | "not_found" | "error";
  /** The hand-written subtasks of a manual orchestration; empty in leader mode. */
  tasks: readonly TaskView[];
  workerIds: readonly WorkerId[];
  error: ApiError | null;
  /** Leader mode, by `position`; removed subtasks included (`status`). */
  subtasks: readonly SubtaskView[];
  /** Every plan version, by `version`. */
  plans: readonly PlanVersionView[];
  /** By creation time, oldest first. */
  questions: readonly QuestionView[];
  /** By request time, oldest first. */
  checks: readonly CheckView[];
  /** By `round`. */
  summaries: readonly ReviewSummaryView[];
  /** By `seq`: the order the leader receives them in. */
  leaderMessages: readonly LeaderMessageView[];
  /** Every apply and undo to the user's folder, in order (`seq`), the newest last. Both modes. */
  applies: readonly ApplyView[];
  /** The open notices and the last dismissed ones, oldest first. Both modes. */
  notices: readonly NoticeView[];
}

/** A detail entry with no rows, in the given status. */
export function emptyDetail(status: DetailEntry["status"], error: ApiError | null = null): DetailEntry {
  return {
    status,
    tasks: [],
    workerIds: [],
    error,
    subtasks: [],
    plans: [],
    questions: [],
    checks: [],
    summaries: [],
    leaderMessages: [],
    applies: [],
    notices: [],
  };
}

/**
 * The detail rows, as snapshots (`OrchestrationDetail`) and batches (`LogBatch`) carry them: the
 * leader-mode ones, and the applies and notices of both modes.
 */
export interface LeaderRows {
  subtasks: readonly SubtaskView[];
  plans: readonly PlanVersionView[];
  questions: readonly QuestionView[];
  checks: readonly CheckView[];
  summaries: readonly ReviewSummaryView[];
  leader_messages: readonly LeaderMessageView[];
  applies: readonly ApplyView[];
  notices: readonly NoticeView[];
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

/**
 * The message box of one orchestration. It lives here, not in the component, so a draft survives
 * switching away and a send in flight stays with the orchestration that started it.
 */
export interface ComposerState {
  text: string;
  pending: boolean;
  error: ApiError | null;
}

export const emptyComposer: ComposerState = { text: "", pending: false, error: null };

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
  /** The message boxes by orchestration; an absent entry is an empty box. */
  composers: ReadonlyMap<OrchestrationId, ComposerState>;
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
  composers: new Map(),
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

/**
 * Merges rows into a sorted list. A stored row is replaced only when `replaces(stored, incoming)`;
 * the same array comes back when nothing changed.
 */
function mergeRows<T>(
  stored: readonly T[],
  incoming: readonly T[],
  keyOf: (row: T) => string | number,
  replaces: (stored: T, incoming: T) => boolean,
  compare: (a: T, b: T) => number,
): readonly T[] {
  if (incoming.length === 0) {
    return stored;
  }
  const byKey = new Map(stored.map((row) => [keyOf(row), row]));
  let changed = false;
  for (const row of incoming) {
    const held = byKey.get(keyOf(row));
    if (held === undefined || replaces(held, row)) {
      byKey.set(keyOf(row), row);
      changed = true;
    }
  }
  return changed ? [...byKey.values()].sort(compare) : stored;
}

const newer = (stored: { last_event_id: number }, row: { last_event_id: number }): boolean =>
  row.last_event_id > stored.last_event_id;

/**
 * The list reads cut long briefs; `get_plan_version` has them whole. The whole version replaces
 * the cut one at the same `last_event_id`, and a cut copy never replaces a whole one.
 */
const planReplaces = (stored: PlanVersionView, row: PlanVersionView): boolean =>
  newer(stored, row) ||
  (row.last_event_id === stored.last_event_id &&
    stored.subtasks.some((subtask) => subtask.brief_truncated) &&
    !row.subtasks.some((subtask) => subtask.brief_truncated));

/**
 * An apply row replaces the stored one when newer. `undoable` of the older applies depends on the
 * newest one, so the core sends all of an orchestration's applies when any changes, and an older
 * row can come with the same `last_event_id` and a new `undoable`: it replaces the stored one when
 * the group it comes in is at least as new as the stored group, never when an older snapshot
 * arrives after a batch.
 */
function appliesReplace(stored: ApplyView, row: ApplyView, incomingNewest: number, storedNewest: number): boolean {
  return newer(stored, row) || (row.last_event_id === stored.last_event_id && incomingNewest >= storedNewest);
}

const newestEvent = (rows: readonly { last_event_id: number }[]): number =>
  rows.reduce((newest, row) => Math.max(newest, row.last_event_id), 0);

const byNumber = (a: number, b: number): number => a - b;
const byText = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0);

/** Folds leader-mode rows into an entry, newer `last_event_id` wins; the same entry when nothing changed. */
export function mergeLeaderRows(entry: DetailEntry, rows: Partial<LeaderRows>): DetailEntry {
  const subtasks = mergeRows(entry.subtasks, rows.subtasks ?? [], (r) => r.id, newer, (a, b) => byNumber(a.position, b.position));
  const plans = mergeRows(entry.plans, rows.plans ?? [], (r) => r.version, planReplaces, (a, b) => byNumber(a.version, b.version));
  const questions = mergeRows(
    entry.questions,
    rows.questions ?? [],
    (r) => r.id,
    newer,
    (a, b) => byNumber(a.created_at, b.created_at) || byText(a.id, b.id),
  );
  const checks = mergeRows(
    entry.checks,
    rows.checks ?? [],
    (r) => r.id,
    newer,
    (a, b) => byNumber(a.requested_at, b.requested_at) || byText(a.id, b.id),
  );
  const summaries = mergeRows(entry.summaries, rows.summaries ?? [], (r) => r.id, newer, (a, b) => byNumber(a.round, b.round));
  const leaderMessages = mergeRows(
    entry.leaderMessages,
    rows.leader_messages ?? [],
    (r) => r.id,
    newer,
    (a, b) => byNumber(a.seq, b.seq),
  );
  const incomingApplies = rows.applies ?? [];
  const storedNewest = newestEvent(entry.applies);
  const incomingNewest = newestEvent(incomingApplies);
  const applies = mergeRows(
    entry.applies,
    incomingApplies,
    (r) => r.id,
    (stored, row) => appliesReplace(stored, row, incomingNewest, storedNewest),
    (a, b) => byNumber(a.seq, b.seq),
  );
  const notices = mergeRows(
    entry.notices,
    rows.notices ?? [],
    (r) => r.id,
    newer,
    (a, b) => byNumber(a.created_at, b.created_at) || byText(a.id, b.id),
  );
  if (
    subtasks === entry.subtasks &&
    plans === entry.plans &&
    questions === entry.questions &&
    checks === entry.checks &&
    summaries === entry.summaries &&
    leaderMessages === entry.leaderMessages &&
    applies === entry.applies &&
    notices === entry.notices
  ) {
    return entry;
  }
  return { ...entry, subtasks, plans, questions, checks, summaries, leaderMessages, applies, notices };
}

/** Folds a single plan, question, message... into the entry of its orchestration (an action's result). */
export function mergeLeaderRow(state: AppState, id: OrchestrationId, rows: Partial<LeaderRows>): AppState {
  const entry = state.details.get(id);
  if (entry === undefined) {
    return state;
  }
  const merged = mergeLeaderRows(entry, rows);
  return merged === entry ? state : { ...state, details: new Map(state.details).set(id, merged) };
}

/**
 * Routes the detail rows of a batch to the entries they belong to. Rows are sent only for the
 * orchestration in the subscription's scope, which is the one in focus: subtask rows carry no
 * orchestration id, so they go to the focused entry. Rows for an orchestration whose snapshot
 * was not read yet are dropped; the snapshot has them.
 */
function applyLeaderRows(state: AppState, batch: LogBatch): AppState["details"] {
  const focused = state.view.kind === "orchestration" ? state.view.id : null;
  const perOrchestration = new Map<OrchestrationId, Partial<Record<keyof LeaderRows, unknown[]>>>();
  const route = (id: OrchestrationId | null, key: keyof LeaderRows, row: unknown): void => {
    if (id === null || !state.details.has(id)) {
      return;
    }
    const rows = perOrchestration.get(id) ?? {};
    (rows[key] ??= []).push(row);
    perOrchestration.set(id, rows);
  };
  batch.subtasks.forEach((row) => {
    route(focused, "subtasks", row);
  });
  batch.plans.forEach((row) => {
    route(row.orchestration_id, "plans", row);
  });
  batch.questions.forEach((row) => {
    route(row.orchestration_id, "questions", row);
  });
  batch.checks.forEach((row) => {
    route(row.orchestration_id, "checks", row);
  });
  batch.summaries.forEach((row) => {
    route(row.orchestration_id, "summaries", row);
  });
  batch.leader_messages.forEach((row) => {
    route(row.orchestration_id, "leader_messages", row);
  });
  batch.applies.forEach((row) => {
    route(row.orchestration_id, "applies", row);
  });
  batch.notices.forEach((row) => {
    route(row.orchestration_id, "notices", row);
  });

  let details: Map<OrchestrationId, DetailEntry> | null = null;
  for (const [id, rows] of perOrchestration) {
    const entry = state.details.get(id);
    if (entry === undefined) {
      continue;
    }
    const merged = mergeLeaderRows(entry, rows as Partial<LeaderRows>);
    if (merged !== entry) {
      details ??= new Map(state.details);
      details.set(id, merged);
    }
  }
  return details ?? state.details;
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

  const details = applyLeaderRows(state, batch);

  const cursor = Math.max(state.cursor, batch.cursor);
  const changed =
    orchestrations !== state.orchestrations || workers !== state.workers || details !== state.details;
  if (!changed && logs === state.logs && cursor === state.cursor) {
    return { state, refetch: [...refetch] };
  }
  return { state: { ...state, cursor, orchestrations, workers, logs, details }, refetch: [...refetch] };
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

/** Stores a detail snapshot. Rows are merged newer-wins (leader rows too); the cursor is deliberately not taken. */
export function applyDetail(state: AppState, detail: OrchestrationDetail): AppState {
  const stored = state.details.get(detail.summary.id) ?? emptyDetail("ready");
  const details = new Map(state.details);
  details.set(detail.summary.id, {
    ...mergeLeaderRows(stored, detail),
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

/** Changes the message box of an orchestration; an entry that returns to empty is dropped. */
export function patchComposer(state: AppState, id: OrchestrationId, patch: Partial<ComposerState>): AppState {
  const next = { ...(state.composers.get(id) ?? emptyComposer), ...patch };
  const composers = new Map(state.composers);
  if (next.text === "" && !next.pending && next.error === null) {
    composers.delete(id);
  } else {
    composers.set(id, next);
  }
  return { ...state, composers };
}
