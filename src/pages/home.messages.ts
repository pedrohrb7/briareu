// Copy of Home: whole sentences, one place (src/CLAUDE.md).

import type { NeedsKey } from "../lib/needsYou";

export const HOME_TITLE = "Home";
export const HOME_NOTHING_RUNNING = "Nothing is running";
export const HOME_RUNNING = { one: "{count} orchestration running", other: "{count} orchestrations running" } as const;
export const HOME_NEEDS = { one: "{count} needs you", other: "{count} need you" } as const;
export const HOME_NEEDS_HEADING = "Needs you";
export const HOME_START_HEADING = "Start";
export const HOME_RECENT_HEADING = "Recent";
export const HOME_NEW = "New orchestration";
export const HOME_NEW_MANUAL = "Write the subtasks myself";
export const HOME_OPEN = "Open the orchestration";

export const EMPTY_TITLE = "No orchestrations yet";
export const EMPTY_TEXT = "Give a goal to a leader agent, or write the subtasks yourself. Nothing runs until you approve.";
export const EMPTY_FOUND_HEADING = "Found on this computer";
export const EMPTY_LOCAL = "Everything stays on this computer.";
export const TOOL_GIT = "git";
export const TOOL_CLAUDE = "Claude Code";
export const TOOL_FOUND = "found";
export const TOOL_MISSING = "not found";

export const startedText = (when: string): string => `started ${when}`;

/** What waits for the user in an orchestration, one sentence per item. */
export function needsText(item: NeedsKey): string {
  switch (item.kind) {
    case "leader":
      return item.action === "resume" ? "Interrupted when the app closed" : "The leader stopped";
    case "plan":
      return "A plan to approve";
    case "question":
      return "A question is waiting";
    case "summary":
      return "The result to approve";
  }
}
