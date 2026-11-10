// Where an orchestration is, in the prototype's vocabulary: a dot and words. Copy lives here, in the
// component folder, never in lib/ (src/CLAUDE.md).

import type { OrchestrationStage } from "../../bindings/OrchestrationStage";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { hasProblems } from "../../lib/orchestrationState";
import { needsKeys } from "../../lib/needsYou";
import type { DotKind } from "../../ui/Dot";
import type { StatusTone } from "../../ui/StateText";
import { LIST_MERGED, LIST_QUESTION_WAITING, MANUAL_WORDS, STAGE_WORDS } from "./messages";

export interface OrchestrationStatus {
  /** The words of the header: the stage. */
  words: string;
  /** The dot and tone of the words. */
  dot: DotKind;
  tone: StatusTone;
  /** The dot of the sidebar: the accent while something waits for the user. */
  sideDot: DotKind;
  /** The dot of Home's list: a ring while a question waits, the accent for other items. */
  listDot: DotKind;
  /** The short words of the Home list. */
  listWords: string;
  listTone: StatusTone;
  /** How many items wait for the user. */
  needs: number;
  /** A completed leader orchestration whose branch is not merged into the user's branch yet. */
  notMerged: boolean;
}

const STAGES: Record<OrchestrationStage, { dot: DotKind; tone: StatusTone }> = {
  planning: { dot: "running", tone: "running" },
  awaiting_approval: { dot: "accent", tone: "accent" },
  running: { dot: "running", tone: "running" },
  reviewing: { dot: "running", tone: "running" },
  awaiting_review: { dot: "accent", tone: "accent" },
  completed: { dot: "success", tone: "success" },
  cancelled: { dot: "cancelled", tone: "quiet" },
  leader_stopped: { dot: "danger", tone: "danger" },
  interrupted: { dot: "warning", tone: "warning" },
};

export function orchestrationStatus(summary: OrchestrationSummary): OrchestrationStatus {
  const needs = needsKeys(summary.needs_user).length;
  const asking = summary.needs_user.questions.length > 0;
  if (summary.mode === "manual" || summary.stage === null) {
    const running = summary.state === "running";
    const { words, listWords } = running ? MANUAL_WORDS.running : MANUAL_WORDS.finished;
    const dot: DotKind = running ? "running" : hasProblems(summary) ? "warning" : "success";
    const tone: StatusTone = running ? "running" : hasProblems(summary) ? "warning" : "success";
    const shown: DotKind = summary.repo_missing ? "warning" : dot;
    return { words, dot, tone, sideDot: shown, listDot: shown, listWords, listTone: tone, needs, notMerged: false };
  }
  const stage = STAGES[summary.stage];
  const merged = summary.stage === "completed" && summary.merge !== null;
  const listWords = merged ? LIST_MERGED : asking && summary.stage === "running" ? LIST_QUESTION_WAITING : STAGE_WORDS[summary.stage].listWords;
  const listDot: DotKind = needs > 0 ? (asking && summary.stage === "running" ? "waiting" : "accent") : stage.dot;
  const listTone: StatusTone = needs > 0 ? (asking && summary.stage === "running" ? "info" : "accent") : stage.tone;
  const sideDot: DotKind = needs > 0 ? "accent" : stage.dot;
  return {
    words: STAGE_WORDS[summary.stage].words,
    dot: stage.dot,
    tone: stage.tone,
    sideDot: summary.repo_missing ? "warning" : sideDot,
    listDot: summary.repo_missing ? "warning" : listDot,
    listWords,
    listTone,
    needs,
    notMerged: summary.stage === "completed" && summary.merge === null && summary.base_ref !== null,
  };
}
