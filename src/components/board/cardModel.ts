// What a board card shows, for both modes, in the prototype's vocabulary: a dot, the title, the ref,
// the model, time and cost, and one line of state words or the last step. Provider, tokens and the
// rest are in the inspector. Pure; the wording is the component folder's (src/CLAUDE.md).

import type { QuestionView } from "../../bindings/QuestionView";
import type { WorkerView } from "../../bindings/WorkerView";
import type { CardState, SubtaskCard } from "../../lib/board";
import { forwardOf } from "../../lib/needsYou";
import { formatList, formatNumber, oneLine } from "../../lib/format";
import type { DotKind } from "../../ui/Dot";
import type { StatusTone } from "../../ui/StateText";
import {
  CARD_ACCEPTED,
  CARD_APPLIED,
  CARD_CANCELLED,
  CARD_CONFLICT,
  CARD_FAILED,
  CARD_FINISHED,
  CARD_IN_FOLDER,
  CARD_INTERRUPTED,
  CARD_NOT_IN_FOLDER,
  CARD_QUEUED,
  CARD_RUNNING,
  CARD_STARTING,
  CARD_SUCCEEDED,
  CARD_WAITING_LEADER,
  CARD_WAITING_YOU,
  blockedBy,
  cardHeld,
  deniedText,
  queuedAt,
} from "./messages";

export interface CardNote {
  tone: StatusTone;
  text: string;
  /**
   * `words` is a state in words; `step` a command or tool call (monospace, accent); `prose` is what
   * the agent said (regular face, secondary color). All of them take one line.
   */
  style: "words" | "step" | "prose";
  /** Quiet words after the note ("Applied"). */
  extra: string | null;
  /** `extra` leads with a check mark (the Applied mark of a manual worker). */
  extraCheck?: boolean;
  /** `extra` is a commit or a path, in the monospace face (a graph node's "accepted 4c1e0b2"). */
  extraMono?: boolean;
}

export interface CardModel {
  key: string;
  /** The worker the inspector opens for; `null` before the subtask has one. */
  workerId: string | null;
  title: string;
  ref: string;
  dot: DotKind;
  dimmed: boolean;
  /** The worker that supplies time and cost; `null` shows the model only. */
  worker: WorkerView | null;
  /** `null` when none is set: the card leaves it out, it does not name a default. */
  model: string | null;
  note: CardNote;
  bypass: boolean;
  /** Title, ref and the words of the note, for assistive technology. */
  label: string;
  /**
   * A finished manual worker's result: `available` offers Apply this result, `applied` is in the
   * user's folder (the Applied mark); `null` for every other card.
   */
  apply?: "available" | "applied" | null;
}

const note = (tone: StatusTone, text: string, extra: string | null = null): CardNote => ({
  tone,
  text,
  style: "words",
  extra,
});

function lastStep(worker: WorkerView): CardNote | null {
  const step = worker.last_step;
  if (step === null) {
    return null;
  }
  switch (step.kind) {
    case "message":
      return { tone: "quiet", text: oneLine(step.text, 100), style: "prose", extra: null };
    case "command":
      return { tone: "running", text: oneLine(step.command, 100), style: "step", extra: null };
    case "tool_call":
      return { tone: "running", text: `${step.tool} ${oneLine(step.target, 100)}`.trimEnd(), style: "step", extra: null };
  }
}

/**
 * A worker waits for the leader, or for the user: a worker that asked the leader waits for the user
 * once the leader forwarded the question and it is still open.
 */
function waitingNote(worker: WorkerView, questions: readonly QuestionView[]): CardNote {
  const asked = questions.find((question) => question.id === worker.waiting?.question_id);
  const forUser = asked === undefined || asked.addressed_to !== "leader" || forwardOf(questions, asked.id) !== null;
  return note("info", forUser ? CARD_WAITING_YOU : CARD_WAITING_LEADER);
}

/** The note of a running worker: a denial first, then its last step. */
function runningNote(worker: WorkerView): CardNote {
  if (worker.denials.length > 0) {
    return note("warning", deniedText(worker.denials.length));
  }
  return lastStep(worker) ?? note("running", CARD_RUNNING);
}

/** A worker of a manual orchestration. */
export function workerCard(worker: WorkerView, concurrency: number, questions: readonly QuestionView[]): CardModel {
  let words: CardNote;
  let dot: DotKind = worker.state;
  let apply: CardModel["apply"] = null;
  switch (worker.state) {
    case "queued":
      words = note("quiet", queuedAt(formatNumber(concurrency)));
      break;
    case "starting":
      words = note("running", CARD_STARTING);
      break;
    case "running":
    case "idle":
      words = runningNote(worker);
      dot = worker.denials.length > 0 ? "warning" : "running";
      break;
    case "waiting":
      words = waitingNote(worker, questions);
      break;
    case "succeeded":
      apply = worker.applied_by === null ? "available" : "applied";
      words = apply === "applied" ? { ...note("success", CARD_FINISHED, CARD_APPLIED), extraCheck: true } : note("success", CARD_FINISHED);
      break;
    case "failed":
      words = note("danger", CARD_FAILED);
      break;
    case "cancelled":
    case "dormant":
      words = note("quiet", CARD_CANCELLED);
      break;
    case "interrupted":
      words = note("warning", CARD_INTERRUPTED);
      break;
  }
  const ref = worker.position === null ? "" : `m${String(worker.position + 1)}`;
  return {
    key: worker.id,
    workerId: worker.id,
    title: worker.title,
    ref,
    dot,
    dimmed: worker.state === "queued",
    worker,
    model: worker.model,
    note: words,
    bypass: worker.bypass_permissions,
    label:
      [ref, worker.title].filter((part) => part !== "").join(" ") +
      `, ${words.text}` +
      (apply === null ? "" : `, ${apply === "applied" ? CARD_IN_FOLDER : CARD_NOT_IN_FOLDER}`),
    apply,
  };
}

const CARD_DOT: Record<CardState, DotKind> = {
  blocked: "queued",
  ready: "queued",
  queued: "queued",
  starting: "starting",
  running: "running",
  waiting: "waiting",
  succeeded: "succeeded",
  accepted: "succeeded",
  conflict: "failed",
  failed: "failed",
  cancelled: "cancelled",
  interrupted: "interrupted",
};

/**
 * A subtask of a leader orchestration, with its latest worker. `bypass`: the orchestration runs
 * with bypassPermissions (rule 9), which every subtask shows, a worker or not.
 */
export function subtaskCardModel(card: SubtaskCard, questions: readonly QuestionView[], bypass: boolean): CardModel {
  const { subtask, worker } = card;
  let words: CardNote;
  let dot = CARD_DOT[card.state];
  switch (card.state) {
    case "blocked":
      words = note("quiet", blockedBy(formatList(subtask.blocked_by)));
      break;
    case "ready":
    case "queued":
      words =
        subtask.held_by_version === null
          ? note("quiet", CARD_QUEUED)
          : note("quiet", cardHeld(formatNumber(subtask.held_by_version)));
      break;
    case "starting":
      words = note("running", CARD_STARTING);
      break;
    case "running":
      words = worker === null ? note("running", CARD_RUNNING) : runningNote(worker);
      if (worker !== null && worker.denials.length > 0) {
        dot = "warning";
      }
      break;
    case "waiting":
      words = worker === null ? note("info", CARD_WAITING_YOU) : waitingNote(worker, questions);
      break;
    case "succeeded":
      words = note("success", CARD_SUCCEEDED);
      break;
    case "accepted":
      words = note("success", CARD_ACCEPTED);
      break;
    case "conflict":
      words = note("danger", CARD_CONFLICT);
      break;
    case "failed":
      words = note("danger", CARD_FAILED);
      break;
    case "cancelled":
      words = note("quiet", CARD_CANCELLED);
      break;
    case "interrupted":
      words = note("warning", CARD_INTERRUPTED);
      break;
  }
  return {
    key: subtask.id,
    workerId: worker?.id ?? null,
    title: subtask.title,
    ref: subtask.ref,
    dot,
    dimmed: card.state === "blocked",
    worker: card.state === "blocked" || card.state === "ready" || card.state === "queued" ? null : worker,
    model: worker?.model ?? subtask.model,
    note: words,
    bypass: bypass || (worker?.bypass_permissions ?? false),
    label: `${subtask.ref} ${subtask.title}, ${words.text}`,
    apply: null,
  };
}
