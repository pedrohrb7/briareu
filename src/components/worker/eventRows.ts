import type { LogEntryView } from "../../bindings/LogEntryView";

/** A row of the event stream: one entry, with the result that answers it when there is one. */
export interface EventRowModel {
  entry: LogEntryView;
  /** The `tool_result` of this command or tool call, shown under it. */
  result: LogEntryView | null;
}

function callIdOf(entry: LogEntryView): { call: string | null; result: string | null } {
  if (entry.body.source !== "agent") {
    return { call: null, result: null };
  }
  const { event } = entry.body;
  if (event.kind === "command" || event.kind === "tool_call") {
    return { call: event.call_id, result: null };
  }
  if (event.kind === "tool_result") {
    return { call: null, result: event.call_id };
  }
  return { call: null, result: null };
}

/** Usage reports are bookkeeping: they stay in the Raw tab and do not get a row of their own. */
function isUsageOnly(entry: LogEntryView): boolean {
  return entry.body.source === "agent" && entry.body.event.kind === "usage";
}

/**
 * Orchestrator records that add nothing to a worker's events: `worker_queued` comes with the
 * "Now queued" state change, `question_asked` with the `ask_leader` or `ask_user` call that is
 * shown as "asked the leader" (the prototype draws one row), and `leader_notified` is the
 * orchestrator's own bookkeeping. The Activity view tells what matters of them.
 */
const NOT_A_ROW = new Set(["worker_queued", "question_asked", "leader_notified"]);

function repeatsItsNeighbour(entry: LogEntryView): boolean {
  return entry.body.source === "orchestrator" && NOT_A_ROW.has(entry.body.record.kind);
}

/**
 * Entries in order, with each result folded into the command or tool call it answers (rule 14:
 * "commands with their output"). A result with no call before it keeps its own row.
 */
export function buildEventRows(entries: readonly LogEntryView[]): EventRowModel[] {
  const open = new Map<string, EventRowModel>();
  const rows: EventRowModel[] = [];
  for (const entry of entries) {
    if (isUsageOnly(entry) || repeatsItsNeighbour(entry)) {
      continue;
    }
    const ids = callIdOf(entry);
    if (ids.result !== null) {
      const call = open.get(ids.result);
      if (call !== undefined && call.result === null) {
        call.result = entry;
        continue;
      }
    }
    const row: EventRowModel = { entry, result: null };
    rows.push(row);
    if (ids.call !== null) {
      open.set(ids.call, row);
    }
  }
  return rows;
}
