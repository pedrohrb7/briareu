// The views row's summary of the graph (running.html): "1 accepted · 1 running · 1 waiting · 1 blocked".

import type { CardState, SubtaskCard } from "../../lib/board";
import { formatNumber, joinFacts } from "../../lib/format";
import { COUNT_WORDS, countText } from "./messages";

type Group = keyof typeof COUNT_WORDS;

const GROUP_OF: Record<CardState, Group> = {
  accepted: "accepted",
  succeeded: "succeeded",
  starting: "running",
  running: "running",
  waiting: "waiting",
  ready: "queued",
  queued: "queued",
  blocked: "blocked",
  failed: "failed",
  conflict: "failed",
  cancelled: "stopped",
  interrupted: "stopped",
};

const ORDER: readonly Group[] = ["accepted", "succeeded", "running", "waiting", "queued", "blocked", "failed", "stopped"];

/** The groups that have subtasks, in a fixed order; empty when there are none. */
export function graphCounts(cards: readonly SubtaskCard[]): string {
  const counts = new Map<Group, number>();
  for (const card of cards) {
    const group = GROUP_OF[card.state];
    counts.set(group, (counts.get(group) ?? 0) + 1);
  }
  return joinFacts(
    ORDER.filter((group) => (counts.get(group) ?? 0) > 0).map((group) => countText(formatNumber(counts.get(group) ?? 0), COUNT_WORDS[group])),
  );
}
