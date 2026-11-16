// The Activity timeline: what the leader and the user did, from the leader's log (turns and the
// orchestrator's own records) and from the orchestration's rows (plans, questions, messages,
// checks, summaries, subtasks, workers). Pure; the wording is in messages.ts.

import type { DotKind } from "../../ui/Dot";
import type { DetailEntry } from "../../lib/appState";
import type { LogEntryView } from "../../bindings/LogEntryView";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { SubtaskView } from "../../bindings/SubtaskView";
import type { WorkerView } from "../../bindings/WorkerView";
import { formatClockShort, formatCostShort, formatDuration, formatNumber, formatTokensShort, oneLine, SEPARATOR, shortSha } from "../../lib/format";
import * as applyText from "../apply/messages";
import { cancelledText, FAILURE_TEXT } from "../worker/messages";
import * as t from "./messages";

export type ActivityKind = "start" | "leader" | "plan" | "question" | "message" | "check" | "worker" | "acceptance" | "apply" | "git";

export interface ActivityItem {
  key: string;
  ts: number;
  kind: ActivityKind;
  dot: DotKind;
  who: string;
  /** The who is the accent (the user is asked). */
  whoAccent?: boolean;
  /** The words after the who. */
  text: string | null;
  /** The words with monospace pieces inside (the first commit line); drawn instead of `text`. */
  segments?: readonly { text: string; mono?: true }[];
  /** Monospace after the words: a command, a commit, a model. */
  mono: string | null;
  /** The right side: cost and tokens, or a duration. */
  trailing: string | null;
  /** A paragraph. */
  body: string | null;
  /** The paragraph is a quoted question. */
  quote?: boolean;
  /** One line per tool call; hidden when tool calls are switched off. */
  tools: string[];
  /** A state line: delivery of a message, how long a question waits. */
  state: { tone: "ok" | "warn" | "wait" | "quiet"; text: string } | null;
  /** An open question for the user: drawn as a card. */
  highlight?: boolean;
  /** The suggestion of the leader on an open question. */
  suggestion?: string | null;
  /** The question still waits; the card counts how long. */
  waitingSince?: number;
  /** A leader turn was folded into this row (its tools and cost are the turn's). */
  leaderTurn?: boolean;
  /** A link button after the words: Undo on the latest apply. */
  action?: { label: string; applyId: string };
}

const item = (partial: Partial<ActivityItem> & Pick<ActivityItem, "key" | "ts" | "kind" | "dot" | "who">): ActivityItem => ({
  text: null,
  mono: null,
  trailing: null,
  body: null,
  tools: [],
  state: null,
  ...partial,
});

export interface ActivitySource {
  summary: OrchestrationSummary;
  detail: DetailEntry;
  workers: readonly WorkerView[];
  /** The leader's log entries, in `seq` order. */
  leaderEntries: readonly LogEntryView[];
}

const BRIAREU_TOOL = /^mcp__briareu__/;

/**
 * What a leader turn did, by the decision it made. `item` names the row a decision produced; the
 * row that exists adopts the turn (its tool calls and its cost). `accept` and `answer` carry a ref:
 * they have no record in the leader's log, so the row is found through the call's input.
 */
type Decision =
  | { kind: "item"; key: string }
  | { kind: "accept"; subtask: string }
  | { kind: "answer"; question: string };

interface Turn {
  seq: number;
  /** The time of the turn's first entry and of its last: the window a decision must fall in. */
  from: number;
  to: number;
  text: string | null;
  /** The tool calls and commands that are not Briareu's own, as one line each. */
  tools: string[];
  decisions: Decision[];
  trailing: string | null;
}

/** A turn while the log is being read. */
interface OpenTurn {
  seq: number;
  from: number;
  to: number;
  text: string | null;
  tools: string[];
  tokens: number;
  cost: number | null;
}

/** The first string among the usual keys of a tool's input: the thing it works on. */
function targetOf(input: unknown): string {
  if (typeof input === "object" && input !== null && !Array.isArray(input)) {
    const record = input as Record<string, unknown>;
    for (const key of ["file_path", "path", "pattern", "command", "url", "query", "description"]) {
      const value = record[key];
      if (typeof value === "string" && value !== "") {
        return value;
      }
    }
  }
  return "";
}

function stringField(input: unknown, key: string): string | null {
  if (typeof input === "object" && input !== null && !Array.isArray(input)) {
    const value = (input as Record<string, unknown>)[key];
    return typeof value === "string" ? value : null;
  }
  return null;
}

/**
 * The leader's log as turns plus the standalone things the orchestrator wrote. A turn runs from the
 * first thing the leader does after the previous `completed` to its `completed` (or to an error, or
 * to the end of the log while it still runs).
 *
 * How a turn maps to what it produced, in the order the data allows:
 *  1. Records the orchestrator writes in the leader's log while the call is handled name the thing
 *     exactly: `plan_proposed` (version), `question_asked` (question id, forwarding or not),
 *     `summary_submitted` (summary id). They belong to the turn that is open when they are written;
 *     one written just before the turn's first agent event belongs to the turn that follows.
 *  2. `accept_result` and `answer_worker` leave no record in the leader's log (the acceptance is
 *     logged on the worker), so the call's input names the subtask or question, and the row is
 *     accepted only when its own time falls inside the turn's window.
 * The first decision with a row adopts the turn. A turn nothing adopted keeps a row of its own when
 * the leader said something or ran a non-Briareu tool; with neither it gets no row (its cost still
 * counts in the totals).
 */
function readLeaderLog(entries: readonly LogEntryView[]): { turns: Turn[]; standalone: ActivityItem[] } {
  const turns: Turn[] = [];
  const standalone: ActivityItem[] = [];
  let open = null as OpenTurn | null;
  let decisions: Decision[] = [];
  let previousCost: number | null = null;

  const begin = (entry: LogEntryView): OpenTurn => {
    open ??= { seq: entry.seq, from: entry.ts, to: entry.ts, text: null, tools: [], tokens: 0, cost: null };
    open.to = entry.ts;
    return open;
  };
  const flush = (): void => {
    const current = open;
    if (current !== null) {
      const costText = current.cost === null || current.cost <= 0 ? null : formatCostShort(current.cost);
      const tokenText = current.tokens > 0 ? t.tokens(formatTokensShort({ input: current.tokens, output: 0, cache_read: 0, cache_write: 0 })) : null;
      turns.push({
        seq: current.seq,
        from: current.from,
        to: current.to,
        text: current.text,
        tools: current.tools,
        decisions,
        trailing: [costText, tokenText].filter((part) => part !== null).join(SEPARATOR) || null,
      });
      decisions = [];
    }
    open = null;
  };
  const note = (entry: LogEntryView, partial: Partial<ActivityItem> & Pick<ActivityItem, "kind" | "dot" | "who">): void => {
    standalone.push(item({ key: `e-${String(entry.seq)}`, ts: entry.ts, ...partial }));
  };

  for (const entry of entries) {
    if (entry.body.source === "orchestrator") {
      const record = entry.body.record;
      switch (record.kind) {
        case "plan_proposed":
          decisions.push({ kind: "item", key: `plan-${String(record.version)}` });
          break;
        case "question_asked":
          decisions.push({ kind: "item", key: `fwd-${record.question_id}` });
          break;
        case "summary_submitted":
          decisions.push({ kind: "item", key: `s-${record.summary_id}` });
          break;
        case "plan_refused":
          note(entry, { kind: "plan", dot: "danger", who: t.WHO_LEADER, text: t.LEADER_OFF_PLAN, body: record.errors.map((error) => error.message).join(" ") });
          break;
        case "check_refused":
          note(entry, { kind: "check", dot: "danger", who: t.WHO_CHECK, mono: record.commands.join(", "), text: t.checkRefused(record.reasons.join(" ")) });
          break;
        case "tool_refused":
          note(entry, { kind: "leader", dot: "warning", who: t.WHO_LEADER, text: t.toolRefused(record.tool, record.message) });
          break;
        case "dispatch_halted":
          note(entry, { kind: "leader", dot: "warning", who: t.WHO_LEADER, text: t.dispatchHalted(record.message) });
          break;
        case "git_command_refused":
          note(entry, { kind: "git", dot: "warning", who: t.WHO_LEADER, text: t.GIT_REFUSED, mono: oneLine(record.command, 120), body: record.reason });
          break;
        case "merge_into_base":
          note(entry, { kind: "leader", dot: "success", who: t.WHO_YOU, text: t.mergedInto(record.branch), body: record.outcome });
          break;
        case "cleanup_finished":
          note(entry, { kind: "leader", dot: "idle", who: t.WHO_LEADER, text: t.CLEANED_UP });
          break;
        default:
          break;
      }
      continue;
    }
    if (entry.body.source !== "agent") {
      continue;
    }
    const event = entry.body.event;
    switch (event.kind) {
      case "message": {
        const turn = begin(entry);
        turn.text ??= event.text;
        break;
      }
      case "tool_call": {
        const turn = begin(entry);
        if (BRIAREU_TOOL.test(event.tool)) {
          const name = event.tool.replace(BRIAREU_TOOL, "");
          const subtask = stringField(event.input, "subtask");
          const question = stringField(event.input, "question");
          if (name === "accept_result" && subtask !== null) {
            decisions.push({ kind: "accept", subtask });
          } else if (name === "answer_worker" && question !== null) {
            decisions.push({ kind: "answer", question });
          }
        } else {
          turn.tools.push(`${event.tool.replace(/^mcp__[^_]+__/, "").toLowerCase()} ${oneLine(targetOf(event.input), 120)}`.trimEnd());
        }
        break;
      }
      case "command": {
        const turn = begin(entry);
        turn.tools.push(oneLine(event.command, 120));
        break;
      }
      case "usage": {
        const turn = open;
        if (turn !== null) {
          turn.tokens += event.usage.input + event.usage.output + event.usage.cache_read + event.usage.cache_write;
          turn.to = entry.ts;
        }
        break;
      }
      case "error":
        flush();
        note(entry, { kind: "leader", dot: "danger", who: t.WHO_LEADER, text: t.LEADER_ERROR, body: event.message });
        break;
      case "completed": {
        const turn = begin(entry);
        turn.text ??= event.text;
        if (event.cost_usd !== null) {
          // Rounded to the micro-dollar: the difference of two session totals carries float noise.
          turn.cost = previousCost === null || event.cost_usd < previousCost ? event.cost_usd : Math.round((event.cost_usd - previousCost) * 1e6) / 1e6;
          previousCost = event.cost_usd;
        }
        const run = event.usage.input + event.usage.output + event.usage.cache_read + event.usage.cache_write;
        if (run > 0) {
          turn.tokens = run;
        }
        flush();
        break;
      }
      default:
        break;
    }
  }
  flush();
  return { turns, standalone };
}

/** The leader's turns folded into the rows of the decisions they made (see `readLeaderLog`). */
function foldTurns(turns: readonly Turn[], rows: ReadonlyMap<string, ActivityItem>, detail: DetailEntry): ActivityItem[] {
  const own: ActivityItem[] = [];
  const subtaskByRef = new Map(detail.subtasks.map((subtask) => [subtask.ref, subtask]));
  const questionByRef = new Map(detail.questions.map((question) => [question.ref, question]));
  const inside = (turn: Turn, at: number | null | undefined): boolean => at !== null && at !== undefined && at >= turn.from && at <= turn.to;

  const rowOf = (turn: Turn, decision: Decision): ActivityItem | undefined => {
    switch (decision.kind) {
      case "item":
        return rows.get(decision.key);
      case "accept": {
        const subtask = subtaskByRef.get(decision.subtask);
        return subtask !== undefined && inside(turn, subtask.accepted?.at) ? rows.get(`a-${subtask.id}`) : undefined;
      }
      case "answer": {
        const question = questionByRef.get(decision.question);
        return question !== undefined && question.answered_by === "leader" && inside(turn, question.answered_at)
          ? rows.get(`qa-${question.id}`)
          : undefined;
      }
    }
  };

  for (const turn of turns) {
    let adopted: ActivityItem | undefined;
    for (const decision of turn.decisions) {
      const row = rowOf(turn, decision);
      if (row !== undefined && row.leaderTurn !== true) {
        adopted = row;
        break;
      }
    }
    if (adopted !== undefined) {
      adopted.leaderTurn = true;
      adopted.tools = turn.tools;
      adopted.trailing = turn.trailing;
      continue;
    }
    const said = turn.text !== null && turn.text.trim() !== "";
    if (said || turn.tools.length > 0) {
      own.push(
        item({
          key: `turn-${String(turn.seq)}`,
          ts: turn.from,
          kind: "leader",
          dot: "idle",
          who: t.WHO_LEADER,
          text: said && turn.text !== null ? oneLine(turn.text, 140) : t.LEADER_TOOK_TURN,
          trailing: turn.trailing,
          tools: turn.tools,
        }),
      );
    }
  }
  return own;
}

/** Workers that start within this long of each other were started in one go. */
const TOGETHER_MS = 3000;

/** "main@4f2a91c" when a commit is the base of the orchestration, else the short hash. */
function commitText(summary: OrchestrationSummary, sha: string): string {
  const short = shortSha(sha);
  return sha === summary.base_commit && summary.base_ref !== null ? `${summary.base_ref}@${short}` : short;
}

interface Started {
  worker: WorkerView;
  subtask: SubtaskView | undefined;
  label: string;
}

/** The rows for the workers that started: one per worker, or one for those the leader started in one go. */
function startRows(started: readonly Started[], subtasks: readonly SubtaskView[], summary: OrchestrationSummary): ActivityItem[] {
  const rows: ActivityItem[] = [];
  const sorted = [...started].sort((a, b) => (a.worker.started_at ?? 0) - (b.worker.started_at ?? 0));
  const groups: Started[][] = [];
  for (const entry of sorted) {
    const group = groups.at(-1);
    const first = group?.[0];
    // Started in one go: close in time, first attempts, from the same commit, and none waiting on
    // another of the group (a dependent starts from its dependency's result, even a few ms later).
    const groupRefs = new Set(group?.flatMap(({ subtask }) => (subtask === undefined ? [] : [subtask.ref])) ?? []);
    const together =
      group !== undefined &&
      first !== undefined &&
      entry.worker.attempt === 1 &&
      first.worker.attempt === 1 &&
      entry.worker.base_commit === first.worker.base_commit &&
      !(entry.subtask?.depends_on.some((link) => groupRefs.has(link.ref)) ?? false) &&
      (entry.worker.started_at ?? 0) - (first.worker.started_at ?? 0) <= TOGETHER_MS;
    if (together) {
      group.push(entry);
    } else {
      groups.push([entry]);
    }
  }
  const startOf = new Map<string, number>();
  for (const { worker, subtask } of started) {
    if (subtask !== undefined && worker.started_at !== null) {
      startOf.set(subtask.ref, Math.min(startOf.get(subtask.ref) ?? Infinity, worker.started_at));
    }
  }
  for (const group of groups) {
    const [first] = group;
    if (first === undefined) {
      continue;
    }
    const ts = first.worker.started_at ?? 0;
    if (group.length === 1) {
      const { worker, subtask, label } = first;
      rows.push(
        item({
          key: `w-${worker.id}`,
          ts,
          kind: "worker",
          dot: "idle",
          who: label,
          text: t.startedWorker(
            subtask?.depends_on.map((link) => link.ref) ?? [],
            worker.base_commit === null ? null : shortSha(worker.base_commit),
            worker.attempt,
            formatNumber(worker.attempt),
          ),
          mono: worker.model ?? subtask?.model ?? null,
        }),
      );
      continue;
    }
    const refs = group.flatMap(({ subtask }) => (subtask === undefined ? [] : [subtask.ref]));
    const commits = new Set(group.map(({ worker }) => worker.base_commit));
    const base = [...commits][0];
    // The subtasks that depend on these and have not started by then wait for them.
    const waiting = subtasks.filter(
      (subtask) =>
        subtask.status !== "removed" &&
        (startOf.get(subtask.ref) ?? Infinity) > ts + TOGETHER_MS &&
        subtask.depends_on.some((link) => refs.includes(link.ref)),
    );
    const blockers = refs.filter((ref) => waiting.some((subtask) => subtask.depends_on.some((link) => link.ref === ref)));
    const sentence = [
      t.startedAtOnce(group.length, commits.size === 1 && base !== undefined && base !== null ? commitText(summary, base) : null),
      waiting.length > 0 ? t.waitFor(waiting.map((subtask) => subtask.ref), blockers) : null,
    ]
      .filter((part) => part !== null)
      .join(" ");
    rows.push(
      item({
        key: `ws-${first.worker.id}`,
        ts,
        kind: "worker",
        dot: "idle",
        who: t.WHO_LEADER,
        text: t.startedTogether(group.map(({ label }) => label)),
        body: sentence,
      }),
    );
  }
  return rows;
}

/** How a worker is named in a sentence: "s2 CSV formatter", or "The leader". */
function labelsOf(detail: DetailEntry, workers: readonly WorkerView[]): { full: (workerId: string) => string; short: (workerId: string) => string } {
  const subtaskOf = new Map(detail.subtasks.map((subtask) => [subtask.id, subtask]));
  const byId = new Map(workers.map((worker) => [worker.id, worker]));
  const find = (workerId: string): { role: "leader" | "worker"; ref: string | null; title: string } => {
    const worker = byId.get(workerId);
    if (worker === undefined) {
      return { role: "worker", ref: null, title: applyText.A_WORKER };
    }
    const subtask = worker.task_id === null ? undefined : subtaskOf.get(worker.task_id);
    return { role: worker.role === "leader" ? "leader" : "worker", ref: subtask?.ref ?? null, title: subtask?.title ?? worker.title };
  };
  return {
    full: (workerId) => {
      const found = find(workerId);
      return found.role === "leader" ? t.WHO_LEADER : found.ref === null ? found.title : `${found.ref} ${found.title}`;
    },
    short: (workerId) => {
      const found = find(workerId);
      return found.role === "leader" ? applyText.THE_LEADER : (found.ref ?? found.title);
    },
  };
}

/** The applies: when they reached the folder, when they were undone, and a roll back. */
function applyRows(detail: DetailEntry, workers: readonly WorkerView[]): ActivityItem[] {
  const rows: ActivityItem[] = [];
  const workerTitle = new Map(workers.map((worker) => [worker.id, worker.title]));
  for (const apply of detail.applies) {
    const names = apply.subtasks.map((subtask) => (subtask.ref === null ? (apply.worker_id === null ? subtask.title : (workerTitle.get(apply.worker_id) ?? subtask.title)) : `${subtask.ref} ${subtask.title}`));
    if (apply.state === "rolled_back") {
      rows.push(
        item({
          key: `apply-${apply.id}`,
          ts: apply.created_at,
          kind: "apply",
          dot: "danger",
          who: t.applyRolledBack(apply.subtasks.length),
          body: [apply.rollback?.message, t.ROLLED_BACK_BODY].filter((part) => part !== undefined && part !== "").join(" "),
        }),
      );
      continue;
    }
    if (apply.state === "applying") {
      rows.push(item({ key: `apply-${apply.id}`, ts: apply.created_at, kind: "apply", dot: "running", who: t.applyingNow(apply.subtasks.length) }));
      continue;
    }
    const body = [
      t.appliedBody(names, apply.to_commit === null ? null : shortSha(apply.to_commit)),
      apply.conflicts_confirmed_at === null ? null : t.markersConfirmedAt(formatClockShort(apply.conflicts_confirmed_at)),
    ]
      .filter((part) => part !== null)
      .join(" ");
    const undone = apply.state === "undone" && apply.undone_at !== null;
    rows.push(
      item({
        key: `apply-${apply.id}`,
        ts: apply.applied_at ?? apply.created_at,
        kind: "apply",
        dot: undone ? "idle" : "success",
        who: applyText.appliedHeadline(apply),
        text: applyText.appliedDetail(apply),
        body: undone ? null : body,
        state: undone && apply.undone_at !== null ? { tone: "quiet", text: t.undoneAt(formatClockShort(apply.undone_at)) } : null,
        ...(apply.undoable ? { action: { label: t.UNDO, applyId: apply.id } } : {}),
      }),
    );
    if (undone && apply.undone_at !== null) {
      const left = apply.undo?.left ?? [];
      rows.push(
        item({
          key: `undo-${apply.id}`,
          ts: apply.undone_at,
          kind: "apply",
          dot: "success",
          who: applyText.undidHeadline(apply),
          text: applyText.undidRestored(apply),
          body:
            left.length === 0
              ? null
              : t.leftBody(
                  left.length,
                  left.map((file) => ({ path: file.path, reason: applyText.LEFT_REASON_INLINE[file.reason] })),
                ),
        }),
      );
    }
  }
  return rows;
}

/** The notices that are lines of the timeline too: git commands that ran, and the repository check. */
function noticeRows(detail: DetailEntry, workers: readonly WorkerView[]): ActivityItem[] {
  const labels = labelsOf(detail, workers);
  const rows: ActivityItem[] = [];
  for (const notice of detail.notices) {
    switch (notice.kind) {
      case "git_remote_command":
        rows.push(
          item({
            key: `notice-${notice.id}`,
            ts: notice.created_at,
            kind: "git",
            dot: "info",
            who: labels.full(notice.worker_id),
            text: t.GIT_REMOTE_RAN,
            mono: notice.command === null ? null : oneLine(notice.command, 120),
            body: notice.dismissed_at === null ? `${applyText.REMOTE_TEXT} ${t.ALSO_IN_NEEDS_YOU}` : applyText.REMOTE_TEXT,
          }),
        );
        break;
      case "repository_changed":
        rows.push(
          item({
            key: `notice-${notice.id}`,
            ts: notice.created_at,
            kind: "git",
            dot: "warning",
            who: applyText.repositoryChangedActivity(labels.short(notice.worker_id), notice.refs.length, notice.head !== null),
            body: [...notice.refs.map(applyText.refChangeLine), ...(notice.head === null ? [] : [applyText.headChangeLine(notice.head)])].join("; "),
          }),
        );
        break;
      case "repository_unchecked":
        rows.push(
          item({
            key: `notice-${notice.id}`,
            ts: notice.created_at,
            kind: "git",
            dot: "warning",
            who: applyText.repositoryUncheckedActivity(labels.short(notice.worker_id), notice.message),
          }),
        );
        break;
      case "conflict_markers":
        break;
    }
  }
  return rows;
}

/** Everything that happened, newest first. */
export function buildActivity({ summary, detail, workers, leaderEntries }: ActivitySource): ActivityItem[] {
  const leaderStopped = summary.stage === "leader_stopped" || summary.stage === "interrupted";
  const first = summary.first_commit;
  const items: ActivityItem[] = [
    // The oldest entry: listed first, so that a tie in time still sorts it below the start.
    ...(first === null
      ? []
      : [
          item({
            key: "first-commit",
            ts: Math.min(first.made_at, summary.created_at),
            kind: "start",
            dot: "success",
            who: t.FIRST_COMMIT_WHO,
            text: null,
            segments: t.firstCommitSegments(shortSha(first.commit), first.branch, formatClockShort(first.made_at), first.files),
          }),
        ]),
    item({ key: "start", ts: summary.created_at, kind: "start", dot: "idle", who: t.WHO_YOU, text: t.STARTED, body: summary.goal }),
  ];

  // Plans and the user's decisions on them.
  for (const plan of detail.plans) {
    const titles = plan.subtasks.map((subtask) => subtask.title).join(", ");
    const summaryLine = t.planSubtasks(plan.subtasks.length, titles);
    if (plan.author === "user") {
      items.push(
        item({
          key: `plan-${String(plan.version)}`,
          ts: plan.created_at,
          kind: "plan",
          dot: "accent",
          who: t.WHO_YOU,
          text: t.editedPlan(formatNumber(plan.edits_version ?? plan.based_on ?? plan.version), formatNumber(plan.version)),
        }),
      );
    } else {
      items.push(
        item({
          key: `plan-${String(plan.version)}`,
          ts: plan.created_at,
          kind: "plan",
          dot: "accent",
          who: t.WHO_LEADER,
          text: t.proposedPlan(formatNumber(plan.version), plan.based_on !== null),
          body: summaryLine,
        }),
      );
    }
    if (plan.decided_at !== null && plan.status === "approved") {
      items.push(item({ key: `plan-ok-${String(plan.version)}`, ts: plan.decided_at, kind: "plan", dot: "accent", who: t.WHO_YOU, text: t.approvedPlan(formatNumber(plan.version)), body: plan.feedback }));
    }
    if (plan.decided_at !== null && plan.status === "rejected") {
      items.push(item({ key: `plan-no-${String(plan.version)}`, ts: plan.decided_at, kind: "plan", dot: "accent", who: t.WHO_YOU, text: t.rejectedPlan(formatNumber(plan.version)), body: plan.feedback }));
    }
  }

  // Questions: asked, forwarded by the leader, and answered.
  const questionById = new Map(detail.questions.map((question) => [question.id, question]));
  for (const question of detail.questions) {
    const asker = question.asked_by;
    const fromWorker = asker.role === "worker";
    const label = fromWorker ? [asker.subtask_ref, asker.subtask_title].filter((part) => part !== null).join(" ") : t.WHO_THE_LEADER;
    const open = question.state === "open" && question.addressed_to === "user";
    if (question.forwards_question_id !== null) {
      const origin = questionById.get(question.forwards_question_id)?.asked_by.subtask_ref ?? null;
      items.push(
        item({
          key: `fwd-${question.id}`,
          ts: question.created_at,
          kind: "leader",
          dot: "idle",
          who: t.WHO_LEADER,
          text: origin === null ? t.FORWARDED_WORKER : t.forwardedFrom(origin),
        }),
      );
    }
    if (open) {
      items.push(
        item({
          key: `q-${question.id}`,
          ts: question.created_at,
          kind: "question",
          dot: "accent",
          who: fromWorker ? t.askedYou(label) : t.LEADER_ASKED_YOU,
          whoAccent: true,
          body: question.question,
          quote: true,
          highlight: true,
          suggestion: question.suggestion,
          waitingSince: question.created_at,
          state: { tone: "wait", text: "" },
        }),
      );
    } else {
      items.push(
        item({
          key: `q-${question.id}`,
          ts: question.created_at,
          kind: "question",
          dot: fromWorker ? "waiting" : "accent",
          who: label,
          text: question.addressed_to === "leader" ? t.ASKED_LEADER : t.ASKED_YOU,
          body: question.question,
        }),
      );
    }
    if (question.answered_at !== null && question.answer !== null) {
      items.push(
        item({
          key: `qa-${question.id}`,
          ts: question.answered_at,
          kind: "question",
          dot: "idle",
          who: question.answered_by === "user" ? t.WHO_YOU : t.WHO_LEADER,
          text: t.answeredQuestion(question.ref),
          body: question.answer,
        }),
      );
    }
  }

  // Messages to the leader, with their delivery.
  for (const message of detail.leaderMessages) {
    const state: ActivityItem["state"] =
      message.settled_at !== null
        ? { tone: "ok", text: t.readAt(formatClockShort(message.settled_at)) }
        : message.delivered_at !== null
          ? { tone: "quiet", text: t.deliveredAt(formatClockShort(message.delivered_at)) }
          : { tone: "warn", text: leaderStopped ? t.WAITING_STOPPED : t.WAITING_LEADER };
    items.push(item({ key: `m-${message.id}`, ts: message.created_at, kind: "message", dot: "idle", who: t.WHO_YOU, text: t.MESSAGED, body: message.text, state }));
  }

  // Checks, one line per command.
  for (const check of detail.checks) {
    if (check.results.length === 0) {
      items.push(
        item({
          key: `c-${check.id}`,
          ts: check.ended_at ?? check.requested_at,
          kind: "check",
          dot: check.state === "running" ? "running" : "idle",
          who: t.WHO_CHECK,
          mono: check.commands.join(", "),
          text: check.state === "running" ? t.checkRunning : t.CHECK_STOPPED,
        }),
      );
      continue;
    }
    check.results.forEach((result, index) => {
      const passed = result.exit_code === 0 && !result.timed_out;
      items.push(
        item({
          key: `c-${check.id}-${String(index)}`,
          ts: check.ended_at ?? check.requested_at,
          kind: "check",
          dot: passed ? "success" : "danger",
          who: t.WHO_CHECK,
          mono: result.command,
          text: passed
            ? t.checkPassed
            : t.checkFailed(result.exit_code === null ? null : formatNumber(result.exit_code), result.signal === null ? null : formatNumber(result.signal), result.timed_out),
          trailing: formatDuration(result.duration_ms),
        }),
      );
    });
  }

  // The final summary and what the user decided.
  for (const result of detail.summaries) {
    items.push(item({ key: `s-${result.id}`, ts: result.created_at, kind: "leader", dot: "accent", who: t.WHO_LEADER, text: t.SUMMARY_WRITTEN, body: result.body.recommendation }));
    if (result.decided_at !== null && result.state !== "pending") {
      items.push(
        item({
          key: `sd-${result.id}`,
          ts: result.decided_at,
          kind: "leader",
          dot: "accent",
          who: t.WHO_YOU,
          text: result.state === "approved" ? t.APPROVED_RESULT : t.CHANGES_REQUESTED,
          body: result.feedback,
        }),
      );
    }
  }

  // Subtasks accepted, and the workers that ran.
  const subtaskOf = new Map(detail.subtasks.map((subtask) => [subtask.id, subtask]));
  for (const subtask of detail.subtasks) {
    if (subtask.accepted !== null) {
      items.push(
        item({
          key: `a-${subtask.id}`,
          ts: subtask.accepted.at,
          kind: "acceptance",
          dot: "success",
          who: t.WHO_LEADER,
          text: t.acceptedSubtask(subtask.ref, subtask.title),
          mono: subtask.accepted.commit === null ? null : shortSha(subtask.accepted.commit),
        }),
      );
    }
  }
  const started: Started[] = [];
  for (const worker of workers) {
    if (worker.role === "leader") {
      continue;
    }
    const subtask = worker.task_id === null ? undefined : subtaskOf.get(worker.task_id);
    const label = subtask === undefined ? worker.title : `${subtask.ref} ${subtask.title}`;
    if (worker.started_at !== null) {
      started.push({ worker, subtask, label });
    }
    if (worker.ended_at !== null && worker.state === "failed") {
      items.push(
        item({
          key: `wf-${worker.id}`,
          ts: worker.ended_at,
          kind: "worker",
          dot: "danger",
          who: label,
          text: t.WORKER_FAILED,
          body: worker.failure === null ? null : FAILURE_TEXT[worker.failure.reason],
        }),
      );
    }
    if (worker.ended_at !== null && worker.state === "cancelled" && worker.started_at !== null) {
      items.push(
        item({
          key: `wc-${worker.id}`,
          ts: worker.ended_at,
          kind: "worker",
          dot: "cancelled",
          who: label,
          text: t.WORKER_CANCELLED,
          body: worker.cancellation === null ? null : cancelledText(worker.cancellation.by, worker.cancellation.message),
        }),
      );
    }
  }
  items.push(...startRows(started, detail.subtasks, summary));

  items.push(...applyRows(detail, workers));
  items.push(...noticeRows(detail, workers));

  // The leader's log: its turns fold into the rows above, and what the orchestrator refused stands alone.
  const log = readLeaderLog(leaderEntries);
  items.push(...log.standalone);
  items.push(...foldTurns(log.turns, new Map(items.map((row) => [row.key, row])), detail));

  return items
    .map((entry, index) => ({ entry, index }))
    .sort((a, b) => b.entry.ts - a.entry.ts || b.index - a.index)
    .map(({ entry }) => entry);
}

export type ActivityFilter = "all" | "leader" | "plans" | "questions" | "messages" | "checks" | "workers";

export function matchesFilter(entry: ActivityItem, filter: ActivityFilter): boolean {
  switch (filter) {
    case "all":
      return true;
    case "leader":
      return entry.kind === "leader" || entry.kind === "acceptance" || entry.kind === "apply";
    case "plans":
      return entry.kind === "plan";
    case "questions":
      return entry.kind === "question";
    case "messages":
      return entry.kind === "message";
    case "checks":
      return entry.kind === "check";
    case "workers":
      return entry.kind === "worker" || entry.kind === "acceptance";
  }
}
