// Builders for the generated API types, shared by the tests of the store and of the screens.

import type { AppInfo } from "../bindings/AppInfo";
import type { ApplyConflict } from "../bindings/ApplyConflict";
import type { ApplyPreview } from "../bindings/ApplyPreview";
import type { ApplyStatus } from "../bindings/ApplyStatus";
import type { ApplyView } from "../bindings/ApplyView";
import type { CheckView } from "../bindings/CheckView";
import type { FirstCommitBrief } from "../bindings/FirstCommitBrief";
import type { LeaderMessageView } from "../bindings/LeaderMessageView";
import type { LogBatch } from "../bindings/LogBatch";
import type { LogEntryView } from "../bindings/LogEntryView";
import type { NoticeView } from "../bindings/NoticeView";
import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";
import type { OrchestratorRecord } from "../bindings/OrchestratorRecord";
import type { JsonValue } from "../bindings/serde_json/JsonValue";
import type { PlanSubtaskView } from "../bindings/PlanSubtaskView";
import type { PlanVersionView } from "../bindings/PlanVersionView";
import type { QuestionView } from "../bindings/QuestionView";
import type { RawLineView } from "../bindings/RawLineView";
import type { ReviewSummaryView } from "../bindings/ReviewSummaryView";
import type { SubtaskView } from "../bindings/SubtaskView";
import type { Totals } from "../bindings/Totals";
import { DEFAULT_LIMITS } from "../lib/validation";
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
  applies: [],
  notices: [],
};

/** What an orchestration that was never applied reports. */
export const noApply: ApplyStatus = {
  pending_subtasks: 0,
  pending_results: 0,
  in_flight: false,
  last: null,
  undoable_apply_id: null,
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
    needs_user: { plan_version: null, questions: [], review: null, leader_action: null, notices: 0 },
    orchestration_branch: null,
    merge: null,
    first_commit: null,
    cleanup: null,
    orchestration_worktree: null,
    allow_git_remotes: false,
    apply: noApply,
    config: { leader: null, workers: "isolated" },
    ...overrides,
  };
}

/** The first commit Briareu made on the folder; `made_at` is 2024-05-01 14:03 UTC. */
export function firstCommitBrief(overrides: Partial<FirstCommitBrief> = {}): FirstCommitBrief {
  return { commit: "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b", branch: "main", files: 128, made_at: 1_714_572_180_000, ...overrides };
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
    branch: `briareu/${orchestrationId.slice(0, 8)}/${id}`,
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
    applied_by: null,
    worktree_exists: true,
    config_source: "isolated",
    loaded: null,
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
    applies: [],
    notices: [],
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

// --- Leader mode ------------------------------------------------------------------------------

/** A subtask of a leader orchestration; `ref` is `s1`, `s2`, ... and `dependsOn` lists refs. */
export function subtask(
  ref: string,
  overrides: Partial<SubtaskView> & { dependsOn?: readonly string[] } = {},
): SubtaskView {
  const { dependsOn = [], ...rest } = overrides;
  const position = Number(ref.slice(1)) - 1;
  return {
    id: `task-${ref}`,
    ref,
    position,
    title: `Title of ${ref}`,
    slug: `title-of-${ref}`,
    brief: `Brief of ${ref}`,
    brief_truncated: false,
    provider: "claude_code",
    model: null,
    depends_on: dependsOn.map((dep) => ({ id: `task-${dep}`, ref: dep })),
    status: "ready",
    blocked_by: [],
    held_by_version: null,
    latest_worker_id: null,
    attempts: 0,
    accepted: null,
    conflict: null,
    last_event_id: 1,
    ...rest,
  };
}

export function planSubtask(ref: string, overrides: Partial<PlanSubtaskView> = {}): PlanSubtaskView {
  return {
    ref,
    title: `Title of ${ref}`,
    brief: `Brief of ${ref}`,
    brief_truncated: false,
    provider: "claude_code",
    model: null,
    depends_on: [],
    rerun: false,
    ...overrides,
  };
}

export function planVersion(
  orchestrationId: string,
  version: number,
  subtasks: PlanSubtaskView[],
  overrides: Partial<PlanVersionView> = {},
): PlanVersionView {
  return {
    orchestration_id: orchestrationId,
    version,
    author: "leader",
    based_on: version === 1 ? null : version - 1,
    edits_version: null,
    rationale: `rationale of v${String(version)}`,
    status: "pending",
    feedback: null,
    created_at: 1_000 + version,
    decided_at: null,
    subtasks,
    diff: null,
    last_event_id: version,
    ...overrides,
  };
}

export function question(
  orchestrationId: string,
  ref: string,
  overrides: Partial<QuestionView> = {},
): QuestionView {
  return {
    id: `question-${ref}`,
    orchestration_id: orchestrationId,
    ref,
    asked_by: { worker_id: "leader-w", role: "leader", subtask_ref: null, subtask_title: null },
    addressed_to: "user",
    forwards_question_id: null,
    question: `question ${ref}`,
    context: null,
    suggestion: null,
    state: "open",
    answer: null,
    answered_by: null,
    close_reason: null,
    created_at: 1_000 + Number(ref.slice(1)),
    answered_at: null,
    last_event_id: 1,
    ...overrides,
  };
}

export function check(orchestrationId: string, ref: string, overrides: Partial<CheckView> = {}): CheckView {
  return {
    id: `check-${ref}`,
    orchestration_id: orchestrationId,
    ref,
    commands: ["npm test"],
    state: "running",
    results: [],
    requested_at: 1_000 + Number(ref.slice(1)),
    ended_at: null,
    last_event_id: 1,
    ...overrides,
  };
}

export function reviewSummary(
  orchestrationId: string,
  id: string,
  round = 1,
  overrides: Partial<ReviewSummaryView> = {},
): ReviewSummaryView {
  return {
    id,
    orchestration_id: orchestrationId,
    round,
    plan_version: 1,
    body: { subtasks: [], checks: [], known_issues: "", verdict: "ready", recommendation: "Merge it." },
    changed_files: [],
    branch_commit: "abcdef0",
    state: "pending",
    feedback: null,
    created_at: 2_000 + round,
    decided_at: null,
    last_event_id: 1,
    ...overrides,
  };
}

export function leaderMessage(
  orchestrationId: string,
  seq: number,
  overrides: Partial<LeaderMessageView> = {},
): LeaderMessageView {
  return {
    id: `message-${String(seq)}`,
    orchestration_id: orchestrationId,
    seq,
    text: `message ${String(seq)}`,
    created_at: 3_000 + seq,
    delivered_at: null,
    settled_at: null,
    last_event_id: 1,
    ...overrides,
  };
}

/** The leader's worker row. */
export function leaderWorker(id: string, orchestrationId: string, overrides: Partial<WorkerView> = {}): WorkerView {
  return worker(id, orchestrationId, {
    role: "leader",
    task_id: null,
    position: null,
    title: "Leader",
    state: "idle",
    ...overrides,
  });
}

// --- App info ----------------------------------------------------------------------------------

/** What `app_info` answers: Claude Code installed, Codex listed but not installed, no previous leader. */
export function appInfo(overrides: Partial<AppInfo> = {}): AppInfo {
  return {
    version: "0.0.0",
    host: { os: "linux", hostname: "test", data_dir: "/data", worktrees_dir: "/data/worktrees" },
    limits: DEFAULT_LIMITS,
    tools: {
      git_version: "git version 2.50.0",
      claude_found: true,
      claude_version: "2.1.0",
      sandbox: { kind: "available" },
    },
    leaders: [
      { provider: "claude_code", label: "Claude Code", installed: true, supports_tools: true },
      { provider: "codex", label: "Codex", installed: false, supports_tools: false },
    ],
    last_leader: null,
    agent_defaults: { leader: "isolated", workers: "isolated" },
    user_config: [
      { provider: "claude_code", supported: true },
      { provider: "codex", supported: false },
    ],
    ...overrides,
  };
}

// --- The leader's log ---------------------------------------------------------------------------

/** One step of a leader turn, in the order the leader's log holds them. */
export type TurnStep =
  | { say: string }
  /** A tool call; `mcp__briareu__` is added to the name of the orchestrator's own tools. */
  | { tool: string; input: unknown; briareu?: boolean }
  | { run: string }
  | { record: OrchestratorRecord };

/**
 * The entries of one leader turn as the core writes them: the agent's events and the orchestrator's
 * records in order, then a `completed` with the cost so far of the session (`session_cost`) and the
 * tokens of the turn. Entries are 10 ms apart from `ts`; the first has the `seq` given.
 */
export function leaderTurn(
  firstSeq: number,
  ts: number,
  steps: readonly TurnStep[],
  done: { session_cost: number; tokens: number; text?: string | null },
  workerId = "leader-w",
): LogEntryView[] {
  const entries: LogEntryView[] = [];
  const add = (body: LogEntryView["body"]): void => {
    const seq = firstSeq + entries.length;
    entries.push(entryWith(seq, body, { ts: ts + entries.length * 10 }, workerId));
  };
  steps.forEach((step, index) => {
    if ("say" in step) {
      add({ source: "agent", event: { kind: "message", text: step.say } });
    } else if ("tool" in step) {
      const tool = step.briareu === true ? `mcp__briareu__${step.tool}` : step.tool;
      add({ source: "agent", event: { kind: "tool_call", call_id: `call-${String(firstSeq)}-${String(index)}`, tool, input: step.input as JsonValue } });
    } else if ("run" in step) {
      add({ source: "agent", event: { kind: "command", call_id: `call-${String(firstSeq)}-${String(index)}`, command: step.run } });
    } else {
      add({ source: "orchestrator", record: step.record });
    }
  });
  const usage = { input: done.tokens, output: 0, cache_read: 0, cache_write: 0 };
  add({ source: "agent", event: { kind: "usage", message_id: null, usage } });
  add({
    source: "agent",
    event: {
      kind: "completed",
      is_error: false,
      text: done.text ?? null,
      session_id: null,
      cost_usd: done.session_cost,
      usage,
      num_turns: 1,
      duration_ms: 1,
      permission_denials: [],
      session_usage: null,
    },
  });
  return entries;
}

// --- Apply to my folder -------------------------------------------------------------------------

/** One apply of the orchestration `orchestrationId`, `applied` with one subtask and one written file. */
export function applyView(id: string, orchestrationId: string, overrides: Partial<ApplyView> = {}): ApplyView {
  return {
    id,
    orchestration_id: orchestrationId,
    seq: 1,
    source: "orchestration",
    worker_id: null,
    state: "applied",
    mode: "clean",
    folder: "/repo",
    folder_branch: "main",
    folder_head: "0123456789abcdef",
    from_commit: "0123456789abcdef",
    to_commit: "fedcba9876543210",
    included_uncommitted: false,
    subtasks: [{ task_id: "task-1", ref: "t1", title: "Add the form", accept_commit: "fedcba9876543210" }],
    files: [{ path: "src/form.ts", old_path: null, change: "added", outcome: "written", agent_version: null }],
    rollback: null,
    undo: null,
    created_at: 2_000,
    applied_at: 2_001,
    undone_at: null,
    conflicts_confirmed_at: null,
    undoable: true,
    last_event_id: 10,
    ...overrides,
  };
}

/** A notice of conflict markers (the default), or of the kind given in `overrides`. */
export function notice(id: string, orchestrationId: string, overrides: Partial<NoticeView> = {}): NoticeView {
  return {
    id,
    orchestration_id: orchestrationId,
    kind: "conflict_markers",
    worker_id: "leader",
    apply_id: null,
    files: ["src/form.ts"],
    command: null,
    reach: null,
    refs: [],
    head: null,
    message: null,
    created_at: 3_000,
    dismissed_at: null,
    last_event_id: 11,
    ...overrides,
  };
}

/** A path where both sides changed the same lines. */
export function applyConflict(path: string, overrides: Partial<ApplyConflict> = {}): ApplyConflict {
  return {
    path,
    old_path: null,
    kind: "same_lines",
    yours: { action: "modified", to: null },
    agent: { action: "modified", to: null },
    resolution: "markers",
    agent_version: null,
    ...overrides,
  };
}

/** What an apply of one subtask with one written file would do, without conflicts. */
export function applyPreview(overrides: Partial<ApplyPreview> = {}): ApplyPreview {
  return {
    token: "token-1",
    source: "orchestration",
    folder: "/repo",
    folder_branch: "main",
    folder_head: "0123456789abcdef",
    start_branch: "main",
    branch_differs: false,
    included_uncommitted: false,
    subtasks: [{ task_id: "task-1", ref: "t1", title: "Add the form", accept_commit: "fedcba9876543210" }],
    files: [{ path: "src/form.ts", old_path: null, change: "added", combined: false }],
    unchanged: [],
    conflicts: [],
    as_of: 5_000,
    ...overrides,
  };
}
