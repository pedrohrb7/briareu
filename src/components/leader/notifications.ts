// The words of the system notifications for what needs the user (spec 15 and the design review).
// Whole sentences: the title says what is waiting, the body names the orchestration by its goal.

import type { NeedsKey } from "../../lib/needsYou";
import { noticeNotificationTitle } from "../apply/noticeContent";

export function notificationTitle(item: NeedsKey): string {
  switch (item.kind) {
    case "plan":
      return item.replan ? "Change to approve" : "Plan to approve";
    case "question":
      return "Question to answer";
    case "summary":
      return "Result to approve";
    case "leader":
      return item.action === "resume" ? "Orchestration interrupted" : "The leader stopped";
    case "notice":
      return noticeNotificationTitle(item.noticeKind);
  }
}
