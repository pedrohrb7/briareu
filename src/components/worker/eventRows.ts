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

/**
 * Entries in order, with each result folded into the command or tool call it answers (rule 14:
 * "commands with their output"). A result with no call before it keeps its own row.
 */
export function buildEventRows(entries: readonly LogEntryView[]): EventRowModel[] {
  const open = new Map<string, EventRowModel>();
  const rows: EventRowModel[] = [];
  for (const entry of entries) {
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
