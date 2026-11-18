// The one external store of the UI (spec 9.3): snapshots plus the subscription stream, read
// through useSyncExternalStore. It talks to the core only through the injected Transport.

import type { AgentDefaults } from "../bindings/AgentDefaults";
import type { AnswerQuestionParams } from "../bindings/AnswerQuestionParams";
import type { ApprovePlanParams } from "../bindings/ApprovePlanParams";
import type { ApplyOutcome } from "../bindings/ApplyOutcome";
import type { ApplyParams } from "../bindings/ApplyParams";
import type { ApplyPreview } from "../bindings/ApplyPreview";
import type { ApplyFileDiff } from "../bindings/ApplyFileDiff";
import type { ApplyView } from "../bindings/ApplyView";
import type { ApproveResultParams } from "../bindings/ApproveResultParams";
import type { CancelledPreview } from "../bindings/CancelledPreview";
import type { ChangeDiff } from "../bindings/ChangeDiff";
import type { FirstCommitEntries } from "../bindings/FirstCommitEntries";
import type { FirstCommitOutcome } from "../bindings/FirstCommitOutcome";
import type { FirstCommitPreview } from "../bindings/FirstCommitPreview";
import type { GetFirstCommitEntriesParams } from "../bindings/GetFirstCommitEntriesParams";
import type { MakeFirstCommitParams } from "../bindings/MakeFirstCommitParams";
import type { DismissNoticeParams } from "../bindings/DismissNoticeParams";
import type { GetApplyDiffParams } from "../bindings/GetApplyDiffParams";
import type { GetChangeDiffParams } from "../bindings/GetChangeDiffParams";
import type { NoticeView } from "../bindings/NoticeView";
import type { PreviewApplyParams } from "../bindings/PreviewApplyParams";
import type { UndoApplyParams } from "../bindings/UndoApplyParams";
import type { EntryScope } from "../bindings/EntryScope";
import type { LeaderMessageView } from "../bindings/LeaderMessageView";
import type { NewLeaderOrchestration } from "../bindings/NewLeaderOrchestration";
import type { NewOrchestration } from "../bindings/NewOrchestration";
import type { OrchestrationDetail } from "../bindings/OrchestrationDetail";
import type { OrchestrationId } from "../bindings/OrchestrationId";
import type { LogEntryView } from "../bindings/LogEntryView";
import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";
import type { PlanVersionView } from "../bindings/PlanVersionView";
import type { QuestionView } from "../bindings/QuestionView";
import type { RawLineView } from "../bindings/RawLineView";
import type { RejectPlanParams } from "../bindings/RejectPlanParams";
import type { RepoPreflight } from "../bindings/RepoPreflight";
import type { RequestChangesParams } from "../bindings/RequestChangesParams";
import type { SendLeaderMessageParams } from "../bindings/SendLeaderMessageParams";
import type { StreamMessage } from "../bindings/StreamMessage";
import type { WorkerId } from "../bindings/WorkerId";
import type { WorkerView } from "../bindings/WorkerView";
import { boardColumnsEqual, groupByColumn, subtaskCard, type BoardColumns, type SubtaskCard } from "./board";
import { createClock, type Clock } from "./clock";
import {
  applyDetail,
  applyLogPage,
  applyMessage,
  applyRawPage,
  emptyDetail,
  emptyLog,
  emptyRawLines,
  initialState,
  mergeLeaderRow,
  patchLog,
  patchComposer,
  patchRaw,
  upsertSummaries,
  upsertWorkers,
  type AppState,
  type View,
} from "./appState";
import { layoutGraph, type GraphLayout, type LayoutNode } from "./graphLayout";
import { needsKeys, type NeedsYouItem } from "./needsYou";
import { toApiCallError, type Method, type OpenFolderResult, type RequestOf, type ResultOf, type Transport } from "./transport";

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
  /** Fetches the orchestration again, for the Retry button of its error state. */
  reloadOrchestration(id: OrchestrationId): void;
  /**
   * Fetches an orchestration's rows once, without focusing or subscribing to it: Home shows the
   * question that waits in an orchestration that is not open. Errors are ignored; Home falls back
   * to the summary's words.
   */
  peekOrchestration(id: OrchestrationId): void;
  /**
   * Starts keeping the log of a worker without opening its inspector (the Activity view reads
   * the leader's). Kept until the focus moves to another orchestration.
   */
  watchWorkerLog(workerId: WorkerId): void;
  /** Pages the log of a worker again from the entries held, for the Retry of the Events tab. */
  reloadWorkerLog(workerId: WorkerId): void;
  /**
   * Asks for the next page of raw lines of a worker (the Raw tab; it creates the state on first
   * use). Raw lines are not streamed: the store asks again when the worker's log grows.
   */
  loadRawLines(workerId: WorkerId): void;
  /** One log entry in full (never truncated), for "Show full". Not kept in the state. */
  getFullEntry(workerId: WorkerId, seq: number): Promise<LogEntryView>;
  /** One raw line in full (never truncated), for "Show full". Not kept in the state. */
  getFullRawLine(workerId: WorkerId, lineSeq: number): Promise<RawLineView>;
  /** The shared clock of the elapsed times; ticks only while something is subscribed. */
  readonly clock: Clock;
  preflightRepository(path: string): Promise<RepoPreflight>;
  /**
   * Asks the core for its app info again (it looks for the agent CLIs on every call), for the
   * "Check again" of a leader that was not found. Rejects with an `ApiCallError`.
   */
  refreshAppInfo(): Promise<void>;
  /**
   * Stores the Settings defaults of the agent configuration and puts the stored value in
   * `appInfo.agent_defaults` (the one place they are read). Rejects with an `ApiCallError` and
   * leaves the state as it was. Without app info yet, the state is left alone.
   */
  setAgentDefaults(defaults: AgentDefaults): Promise<AgentDefaults>;
  pickDirectory(): Promise<string | null>;
  /** Opens a worker's worktree (or the orchestration's own) in the file manager. Never rejects. */
  openWorktree(orchestrationId: OrchestrationId, workerId?: WorkerId): Promise<OpenFolderResult>;
  /** Opens the user's own repository folder of an orchestration in the file manager. Never rejects. */
  openRepositoryFolder(orchestrationId: OrchestrationId): Promise<OpenFolderResult>;
  /** Asks the host to draw the user's attention (a notification, never a focus change). Best effort. */
  notifyUser(title: string, body: string): Promise<void>;

  // Leader orchestrations (spec 7). Each rejects with an `ApiCallError`; the detail results are
  // merged into the state before they return.
  createLeaderOrchestration(input: NewLeaderOrchestration): Promise<OrchestrationDetail>;
  /** One plan version with its briefs whole (the lists cut them); kept in the state. */
  getPlanVersion(orchestrationId: OrchestrationId, version: number): Promise<PlanVersionView>;
  approvePlan(params: ApprovePlanParams): Promise<OrchestrationDetail>;
  rejectPlan(params: RejectPlanParams): Promise<OrchestrationDetail>;
  answerQuestion(params: AnswerQuestionParams): Promise<QuestionView>;
  sendLeaderMessage(params: SendLeaderMessageParams): Promise<LeaderMessageView>;
  /** Keeps the text typed in the message box of an orchestration (per orchestration, in memory). */
  setMessageDraft(id: OrchestrationId, text: string): void;
  /**
   * Sends the draft of an orchestration. Pending, error and clearing the draft apply to that
   * orchestration only, wherever the user is by then. A second call during a send is ignored.
   */
  sendMessageDraft(id: OrchestrationId, text: string): Promise<void>;
  approveResult(params: ApproveResultParams): Promise<OrchestrationDetail>;
  requestChanges(params: RequestChangesParams): Promise<OrchestrationDetail>;

  // Apply to my folder (spec 4 and 16). Each rejects with an `ApiCallError` (`apply_blocked`,
  // `apply_failed`, `preview_expired`, `git_timeout`...). The dialog holds what these return: only
  // the rows an apply, an undo or a dismissal wrote go into the state, so the header, the activity
  // and Needs you show them before the stream does.
  /** What an apply would do now, with the token that confirms it. Not kept in the state. */
  previewApply(params: PreviewApplyParams): Promise<ApplyPreview>;
  /**
   * Applies the preview of `params.token`. `conflict_markers` is the user's confirmation of the
   * counts they reviewed (never a boolean). `changed` and `conflicts` are normal results carrying
   * a new preview, not errors; an `applied` outcome's row joins the orchestration's applies.
   */
  apply(params: ApplyParams): Promise<ApplyOutcome>;
  /** Reverts an apply; its row joins the orchestration's applies. */
  undoApply(params: UndoApplyParams): Promise<ApplyView>;
  /** Dismisses a notice of Needs you; its row joins the orchestration's notices. */
  dismissNotice(params: DismissNoticeParams): Promise<NoticeView>;
  /** The diff of one path of a preview on screen. Returned to the caller, never kept in the state. */
  getApplyDiff(params: GetApplyDiffParams): Promise<ApplyFileDiff>;
  /** The diff of one file of a worker's result or of the orchestration branch. Never kept in the state. */
  getChangeDiff(params: GetChangeDiffParams): Promise<ChangeDiff>;

  // The first commit of a folder with none (spec 17). Each rejects with an `ApiCallError`
  // (`first_commit_blocked`, `first_commit_failed`, `cancelled`, `preview_expired`, `invalid_input`...).
  // Everything is returned to the caller and nothing is kept in the state: the dialog holds the
  // preview, and the new orchestration carries `first_commit` once the stream delivers it.
  /** What the first commit of `folder` would hold, with the token that confirms it. */
  previewFirstCommit(folder: string): Promise<FirstCommitPreview>;
  /** One level (or every file) under `params.dir` of the preview of `params.token`. */
  getFirstCommitEntries(params: GetFirstCommitEntriesParams): Promise<FirstCommitEntries>;
  /** Cancels the running preview of `folder`; its own call then rejects with `cancelled`. */
  cancelFirstCommitPreview(folder: string): Promise<CancelledPreview>;
  /**
   * Makes the commit the user confirmed. `changed` and `already_has_commit` are normal results,
   * not errors; `changed` carries the new preview.
   */
  makeFirstCommit(params: MakeFirstCommitParams): Promise<FirstCommitOutcome>;
  restartLeader(id: OrchestrationId): Promise<OrchestrationDetail>;
  cancelOrchestration(id: OrchestrationId): Promise<OrchestrationDetail>;
}

export interface StoreOptions {
  /** Delay before reconnect attempt `n` (1-based) in ms. */
  backoff?: (attempt: number) => number;
  /** Tick of the shared clock in ms; the elapsed times show seconds. */
  clockIntervalMs?: number;
}

const PAGE_LIMIT = 1000;
/** A hidden window gets no animation frames; flush on a timer so the queue cannot grow unbounded. */
const HIDDEN_FLUSH_MS = 250;

const defaultBackoff = (attempt: number): number => Math.min(30_000, 1000 * 2 ** (attempt - 1));

export function scopeForView(view: View): EntryScope {
  return view.kind === "orchestration" ? { scope: "orchestration", id: view.id } : { scope: "none" };
}

const focusOf = (view: View): OrchestrationId | null => (view.kind === "orchestration" ? view.id : null);

const openWorkerOf = (view: View): WorkerId | undefined =>
  view.kind === "orchestration" ? view.workerId : undefined;

export function createAppStore(transport: Transport, options: StoreOptions = {}): AppStore {
  const backoff = options.backoff ?? defaultBackoff;
  const clock = createClock(options.clockIntervalMs ?? 1000);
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

  // Logs are dropped when the focus moves to another orchestration (`logsEpoch` moves with them). A
  // page requested before that must not land in the fresh, empty log of the same worker.
  let logsEpoch = 0;
  const loadingLogs = new Map<WorkerId, number>();
  const logAgain = new Set<WorkerId>();
  const loadingRaw = new Set<WorkerId>();
  const rawAgain = new Set<WorkerId>();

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
    const before = state;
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
    refreshRawLines(before);
  }

  /** Raw lines are not streamed: when the open worker grew or changed, ask for what is new. */
  function refreshRawLines(before: AppState): void {
    const open = openWorkerOf(state.view);
    if (open === undefined || !state.rawLines.has(open)) {
      return;
    }
    const grown = state.logs.get(open)?.lastSeq !== before.logs.get(open)?.lastSeq;
    if (grown || state.workers.get(open) !== before.workers.get(open)) {
      void loadRawLines(open, true);
    }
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

  /**
   * Pages a worker's log from the `lastSeq` held. Calls during a load ask for one more round. A
   * load started before the logs were dropped gives up at its next step and leaves the field to
   * the newer one.
   */
  async function loadLog(workerId: WorkerId): Promise<void> {
    const mine = logsEpoch;
    if (loadingLogs.get(workerId) === mine) {
      logAgain.add(workerId);
      return;
    }
    loadingLogs.set(workerId, mine);
    logAgain.delete(workerId);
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
          if (mine !== logsEpoch) {
            return;
          }
          set(applyLogPage(state, workerId, page));
          more = page.more;
        }
      } while (logAgain.has(workerId));
    } catch (error) {
      if (mine === logsEpoch) {
        set(patchLog(state, workerId, { error: toApiCallError(error).error }));
      }
    } finally {
      if (loadingLogs.get(workerId) === mine) {
        loadingLogs.delete(workerId);
        logAgain.delete(workerId);
        set(patchLog(state, workerId, { loading: false }));
      }
    }
  }

  /** One page of raw lines per call. A call during a load asks for one more page afterwards. */
  async function loadRawLines(workerId: WorkerId, fresh = false): Promise<void> {
    if (state.rawLines.get(workerId) === undefined) {
      set({ ...state, rawLines: new Map(state.rawLines).set(workerId, emptyRawLines) });
    }
    if (fresh) {
      set(patchRaw(state, workerId, { complete: false }));
    }
    if (loadingRaw.has(workerId)) {
      if (state.rawLines.get(workerId)?.complete !== true) {
        rawAgain.add(workerId);
      }
      return;
    }
    if (state.rawLines.get(workerId)?.complete === true) {
      return;
    }
    loadingRaw.add(workerId);
    set(patchRaw(state, workerId, { loading: true, error: null }));
    try {
      do {
        rawAgain.delete(workerId);
        const after = state.rawLines.get(workerId)?.lastLineSeq;
        if (after === undefined) {
          return; // dropped: the panel moved on
        }
        const page = await transport.call({
          method: "get_raw_lines",
          params: { worker_id: workerId, after_line_seq: after, limit: PAGE_LIMIT },
        });
        set(applyRawPage(state, workerId, page));
      } while (rawAgain.has(workerId));
    } catch (error) {
      set(patchRaw(state, workerId, { error: toApiCallError(error).error }));
    } finally {
      loadingRaw.delete(workerId);
      rawAgain.delete(workerId);
      set(patchRaw(state, workerId, { loading: false }));
    }
  }

  /** A call whose failure is always an `ApiCallError`. */
  async function request<M extends Method>(req: RequestOf<M>): Promise<ResultOf<M>> {
    try {
      return await transport.call(req);
    } catch (raw) {
      throw toApiCallError(raw);
    }
  }

  /** Merges a detail result into the state. */
  function takeDetail(detail: OrchestrationDetail): OrchestrationDetail {
    set(applyDetail(state, detail));
    return detail;
  }

  // --- Views ---------------------------------------------------------------------------------

  async function focusOrchestration(id: OrchestrationId): Promise<void> {
    const run = epoch;
    const stored = state.details.get(id) ?? emptyDetail("loading");
    const details = new Map(state.details);
    details.set(id, { ...stored, status: "loading", error: null });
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
      failed.set(id, emptyDetail(error.code === "not_found" ? "not_found" : "error", error));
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
    const changedWorker = openWorkerOf(state.view) !== openWorkerOf(view);
    if (changedFocus) {
      logsEpoch += 1;
    }
    set({
      ...state,
      view,
      logs: changedFocus ? new Map() : state.logs,
      // Raw lines are heavy and asked for on demand: only the open worker keeps them.
      rawLines: changedFocus || changedWorker ? new Map() : state.rawLines,
    });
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
    loadingRaw.clear();
    rawAgain.clear();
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
    clock,
    reloadOrchestration(id) {
      void focusOrchestration(id);
    },
    peekOrchestration(id) {
      const run = epoch;
      transport.call({ method: "get_orchestration", params: { id } }).then(
        (detail) => {
          // The focused orchestration keeps its own loading; only rows that are newer replace held ones.
          if (run === epoch && focusOf(state.view) !== id) {
            set(applyDetail(state, detail));
          }
        },
        () => undefined,
      );
    },
    watchWorkerLog(workerId) {
      if (!state.logs.has(workerId)) {
        set({ ...state, logs: new Map(state.logs).set(workerId, emptyLog) });
        void loadLog(workerId);
      }
    },
    reloadWorkerLog(workerId) {
      if (state.logs.has(workerId)) {
        void loadLog(workerId);
      }
    },
    loadRawLines(workerId) {
      void loadRawLines(workerId);
    },
    getFullEntry: (workerId, seq) =>
      transport.call({ method: "get_log_entry", params: { worker_id: workerId, seq } }),
    getFullRawLine: (workerId, lineSeq) =>
      transport.call({ method: "get_raw_line", params: { worker_id: workerId, line_seq: lineSeq } }),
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
    async refreshAppInfo() {
      const appInfo = await transport.call({ method: "app_info" });
      set({ ...state, appInfo });
    },
    async setAgentDefaults(defaults) {
      const stored = await transport.call({ method: "set_agent_defaults", params: defaults });
      if (state.appInfo !== null) {
        set({ ...state, appInfo: { ...state.appInfo, agent_defaults: stored } });
      }
      return stored;
    },
    pickDirectory: () => transport.pickDirectory(),
    openWorktree: (orchestrationId, workerId) => transport.openWorktree(orchestrationId, workerId),
    openRepositoryFolder: (orchestrationId) => transport.openRepositoryFolder(orchestrationId),
    notifyUser: async (title, body) => {
      try {
        await transport.notifyUser(title, body);
      } catch {
        // A notification is best effort; the inbox shows the item anyway.
      }
    },
    async createLeaderOrchestration(input) {
      return takeDetail(await request({ method: "create_leader_orchestration", params: input }));
    },
    async getPlanVersion(orchestrationId, version) {
      const plan = await request({
        method: "get_plan_version",
        params: { orchestration_id: orchestrationId, version },
      });
      set(mergeLeaderRow(state, orchestrationId, { plans: [plan] }));
      return plan;
    },
    async approvePlan(params) {
      return takeDetail(await request({ method: "approve_plan", params }));
    },
    async rejectPlan(params) {
      return takeDetail(await request({ method: "reject_plan", params }));
    },
    async answerQuestion(params) {
      const answered = await request({ method: "answer_question", params });
      set(mergeLeaderRow(state, answered.orchestration_id, { questions: [answered] }));
      return answered;
    },
    async sendLeaderMessage(params) {
      const message = await request({ method: "send_leader_message", params });
      set(mergeLeaderRow(state, message.orchestration_id, { leader_messages: [message] }));
      return message;
    },
    setMessageDraft(id, text) {
      set(patchComposer(state, id, { text }));
    },
    async sendMessageDraft(id, text) {
      if (state.composers.get(id)?.pending === true) {
        return;
      }
      set(patchComposer(state, id, { pending: true, error: null }));
      try {
        const message = await request({ method: "send_leader_message", params: { orchestration_id: id, text } });
        set(mergeLeaderRow(state, message.orchestration_id, { leader_messages: [message] }));
        // Typing on during the send keeps what was typed.
        const keep = (state.composers.get(id)?.text ?? "").trim() !== text;
        set(patchComposer(state, id, { pending: false, ...(keep ? {} : { text: "" }) }));
      } catch (raw) {
        set(patchComposer(state, id, { pending: false, error: toApiCallError(raw).error }));
      }
    },
    async approveResult(params) {
      return takeDetail(await request({ method: "approve_result", params }));
    },
    async requestChanges(params) {
      return takeDetail(await request({ method: "request_changes", params }));
    },
    previewApply(params) {
      return request({ method: "preview_apply", params });
    },
    async apply(params) {
      const outcome = await request({ method: "apply", params });
      if (outcome.outcome === "applied") {
        set(mergeLeaderRow(state, outcome.apply.orchestration_id, { applies: [outcome.apply] }));
      }
      return outcome;
    },
    async undoApply(params) {
      const undone = await request({ method: "undo_apply", params });
      set(mergeLeaderRow(state, undone.orchestration_id, { applies: [undone] }));
      return undone;
    },
    async dismissNotice(params) {
      const notice = await request({ method: "dismiss_notice", params });
      set(mergeLeaderRow(state, notice.orchestration_id, { notices: [notice] }));
      return notice;
    },
    getApplyDiff(params) {
      return request({ method: "get_apply_diff", params });
    },
    getChangeDiff(params) {
      return request({ method: "get_change_diff", params });
    },
    previewFirstCommit(folder) {
      return request({ method: "preview_first_commit", params: { folder } });
    },
    getFirstCommitEntries(params) {
      return request({ method: "get_first_commit_entries", params });
    },
    cancelFirstCommitPreview(folder) {
      return request({ method: "cancel_first_commit_preview", params: { folder } });
    },
    makeFirstCommit(params) {
      return request({ method: "make_first_commit", params });
    },
    async restartLeader(id) {
      return takeDetail(await request({ method: "restart_leader", params: { orchestration_id: id } }));
    },
    async cancelOrchestration(id) {
      return takeDetail(await request({ method: "cancel_orchestration", params: { orchestration_id: id } }));
    },
  };
}

// --- Selectors (pure; the hook adds memoization) ---------------------------------------------

/** Newest first. */
export function selectOrchestrationList(state: AppState): OrchestrationSummary[] {
  return [...state.orchestrations.values()].sort((a, b) => b.created_at - a.created_at);
}

/** The workers of an orchestration in task order, grouped in the board's five columns. */
export function selectBoardColumns(state: AppState, id: OrchestrationId): BoardColumns {
  return groupByColumn(selectWorkersOf(state, id));
}

export { boardColumnsEqual };

/** The workers of an orchestration in task order. */
export function selectWorkersOf(state: AppState, id: OrchestrationId): WorkerView[] {
  return [...state.workers.values()]
    .filter((worker) => worker.orchestration_id === id)
    .sort((a, b) => (a.position ?? 0) - (b.position ?? 0));
}

// --- Leader selectors -------------------------------------------------------------------------

const NO_ITEMS: never[] = [];

/** The subtasks of the current plan (removed ones left out), in plan order. */
function currentSubtasks(state: AppState, id: OrchestrationId) {
  return (state.details.get(id)?.subtasks ?? NO_ITEMS).filter((subtask) => subtask.status !== "removed");
}

/** One card per subtask of the current plan, with its latest worker, in plan order. */
export function selectSubtaskCards(state: AppState, id: OrchestrationId): SubtaskCard[] {
  return currentSubtasks(state, id).map((subtask) =>
    subtaskCard(
      subtask,
      subtask.latest_worker_id === null ? null : (state.workers.get(subtask.latest_worker_id) ?? null),
    ),
  );
}

/** The plan version waiting for approval (the newest one), `null` when none. */
export function selectPendingPlan(state: AppState, id: OrchestrationId): PlanVersionView | null {
  return state.details.get(id)?.plans.filter((plan) => plan.status === "pending").at(-1) ?? null;
}

/**
 * What waits for the user, in the order of the design review: leader stopped or interrupted,
 * plan or replan, questions oldest first, the final summary, then the notices oldest first. Taken
 * from `needs_user`, with the rows the store holds (`null` while one is not here yet).
 */
export function selectNeedsYou(state: AppState, id: OrchestrationId): NeedsYouItem[] {
  const needs = state.orchestrations.get(id)?.needs_user;
  if (needs === undefined) {
    return [];
  }
  const entry = state.details.get(id);
  return needsKeys(needs, entry?.plans, entry?.notices).map((item): NeedsYouItem => {
    switch (item.kind) {
      case "leader":
        return item;
      case "plan":
        return { ...item, plan: entry?.plans.find((candidate) => candidate.version === item.version) ?? null };
      case "question": {
        const question = entry?.questions.find((candidate) => candidate.ref === item.ref) ?? null;
        const forwarded = question?.forwards_question_id ?? null;
        return {
          ...item,
          question,
          // The worker's question this one forwards: it names who is really asking.
          origin: forwarded === null ? null : (entry?.questions.find((candidate) => candidate.id === forwarded) ?? null),
        };
      }
      case "summary":
        return { ...item, summary: entry?.summaries.find((candidate) => candidate.id === item.summaryId) ?? null };
      case "notice":
        return { kind: "notice", noticeId: item.noticeId, key: item.key, notice: entry?.notices.find((candidate) => candidate.id === item.noticeId) ?? null };
    }
  });
}

/** Same items by key and row identity: lets a selector keep its previous result. */
export function needsYouEqual(a: readonly NeedsYouItem[], b: readonly NeedsYouItem[]): boolean {
  return (
    a.length === b.length &&
    a.every((item, index) => {
      const other = b[index];
      if (other === undefined || item.key !== other.key) {
        return false;
      }
      switch (item.kind) {
        case "plan":
          return other.kind === "plan" && item.plan === other.plan && item.replan === other.replan;
        case "question":
          return other.kind === "question" && item.question === other.question && item.origin === other.origin;
        case "summary":
          return other.kind === "summary" && item.summary === other.summary;
        case "notice":
          return other.kind === "notice" && item.notice === other.notice;
        case "leader":
          return true;
      }
    })
  );
}

export interface GraphNodeModel {
  box: LayoutNode;
  ref: string;
  title: string;
  /** `null` for a node drawn from a pending plan (nothing runs yet). */
  card: SubtaskCard | null;
}

export interface GraphModel {
  /**
   * `plan`: the current plan's subtasks; `pending`: no plan approved yet, the pending plan's
   * structure to be drawn greyed; `empty`: nothing to draw.
   */
  source: "plan" | "pending" | "empty";
  layout: GraphLayout;
  /** The leader's row, when held. */
  leader: WorkerView | null;
  /** In keyboard order (by column, then by row). */
  nodes: GraphNodeModel[];
}

export function selectGraph(state: AppState, id: OrchestrationId): GraphModel {
  const leader = [...state.workers.values()].find((w) => w.orchestration_id === id && w.role === "leader") ?? null;
  const cards = selectSubtaskCards(state, id);
  const pending = cards.length === 0 ? selectPendingPlan(state, id) : null;
  const source = cards.length > 0 ? "plan" : pending !== null ? "pending" : "empty";
  const inputs =
    source === "plan"
      ? cards.map((card) => ({ ref: card.subtask.ref, dependsOn: card.subtask.depends_on.map((link) => link.ref) }))
      : (pending?.subtasks ?? []).map((subtask) => ({ ref: subtask.ref, dependsOn: subtask.depends_on }));
  const layout = layoutGraph(inputs);
  const cardOf = new Map(cards.map((card) => [card.subtask.ref, card]));
  const titleOf = new Map((pending?.subtasks ?? []).map((subtask) => [subtask.ref, subtask.title]));
  const nodes = layout.nodes.map((box) => {
    const card = cardOf.get(box.ref) ?? null;
    return { box, ref: box.ref, title: card?.subtask.title ?? titleOf.get(box.ref) ?? box.ref, card };
  });
  return { source, layout, leader, nodes };
}

export function graphEqual(a: GraphModel, b: GraphModel): boolean {
  return (
    a.source === b.source &&
    a.layout === b.layout &&
    a.leader === b.leader &&
    a.nodes.length === b.nodes.length &&
    a.nodes.every((node, index) => {
      const other = b.nodes[index];
      return (
        other !== undefined &&
        node.box === other.box &&
        node.title === other.title &&
        node.card?.subtask === other.card?.subtask &&
        node.card?.worker === other.card?.worker
      );
    })
  );
}
