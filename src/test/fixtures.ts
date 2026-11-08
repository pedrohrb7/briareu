// Builders for the generated API types, shared by the tests of the store and of the screens.

import type { LogBatch } from "../bindings/LogBatch";
import type { LogEntryView } from "../bindings/LogEntryView";
import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";
import type { RawLineView } from "../bindings/RawLineView";
import type { Totals } from "../bindings/Totals";
import type { WorkerView } from "../bindings/WorkerView";

export const zeroUsage = { input: 0, output: 0, cache_read: 0, cache_write: 0 };

export const zeroTotals: Totals = {
  usage: zeroUsage,
  cost_usd: null,
  usage_is_estimate: false,
  cost_is_estimate: false,
  cost_partial: false,
};

/** The leader rows of an orchestration detail, empty as in manual mode. */
export const emptyLeaderDetail = {
  subtasks: [],
  plans: [],
  questions: [],
  checks: [],
  summaries: [],
  leader_messages: [],
};

export function summary(id: string, overrides: Partial<OrchestrationSummary> = {}): OrchestrationSummary {
  return {
    id,
    short_id: id.slice(0, 8),
    goal: `goal of ${id}`,
    repo_path: "/repo",
    repo_missing: false,
    base_commit: "0123456789abcdef",
    base_ref: "main",
    dirty_at_start: false,
    state: "running",
    permission_mode: "accept_edits",
    allowed_commands: [],
    concurrency: 4,
    model: null,
    created_at: 1_000,
    finished_at: null,
    worker_counts: { queued: 0, starting: 0, running: 1, waiting: 0, succeeded: 0, failed: 0, cancelled: 0, interrupted: 0 },
    totals: zeroTotals,
    last_event_id: 1,
    mode: "manual",
    stage: null,
    leader: null,
    needs_user: { plan_version: null, questions: [], review: null, leader_action: null },
    orchestration_branch: null,
    merge: null,
    cleanup: null,
    ...overrides,
  };
}

export function worker(id: string, orchestrationId: string, overrides: Partial<WorkerView> = {}): WorkerView {
  return {
    id,
    orchestration_id: orchestrationId,
    role: "worker",
    task_id: `task-${id}`,
    position: 0,
    title: `task ${id}`,
    provider: "claude_code",
    model: null,
    state: "running",
    failure: null,
    hints: [],
    branch: `orquestra/${orchestrationId.slice(0, 8)}/${id}`,
    worktree_path: `/data/worktrees/${id}`,
    pid: null,
    session_id: null,
    started_at: 1_000,
    ended_at: null,
    usage: zeroUsage,
    usage_final: false,
    cost_usd: null,
    cost_final: false,
    last_step: null,
    denials: [],
    changed_files: null,
    exit: null,
    bypass_permissions: false,
    last_event_id: 1,
    attempt: 1,
    base_commit: null,
    cancellation: null,
    waiting: null,
    leftover_commit: null,
    ...overrides,
  };
}

export function entry(id: number, workerId: string, seq: number, orchestrationId = "o1"): LogEntryView {
  return {
    id,
    orchestration_id: orchestrationId,
    worker_id: workerId,
    seq,
    ts: 1_000 + id,
    raw_line_seq: seq,
    body: { source: "agent", event: { kind: "message", text: `entry ${String(seq)}` } },
    truncated: false,
  };
}

export function batch(overrides: Partial<LogBatch> = {}): LogBatch {
  return {
    cursor: 0,
    entries: [],
    workers: [],
    orchestrations: [],
    subtasks: [],
    plans: [],
    questions: [],
    checks: [],
    summaries: [],
    leader_messages: [],
    ...overrides,
  };
}

/** An entry with any body, for the tests of the event stream. */
export function entryWith(
  seq: number,
  body: LogEntryView["body"],
  overrides: Partial<LogEntryView> = {},
  workerId = "w1",
): LogEntryView {
  return { ...entry(seq, workerId, seq), body, ...overrides };
}

export function rawLine(workerId: string, lineSeq: number, overrides: Partial<RawLineView> = {}): RawLineView {
  const text = `{"line":${String(lineSeq)}}`;
  return {
    worker_id: workerId,
    line_seq: lineSeq,
    received_at: 1_000 + lineSeq,
    byte_len: text.length,
    text,
    valid_utf8: true,
    truncated: false,
    ...overrides,
  };
}
