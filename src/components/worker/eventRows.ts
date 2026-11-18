import type { AgentEvent } from "../../bindings/AgentEvent";
import type { ConfigSource } from "../../bindings/ConfigSource";
import type { LogEntryView } from "../../bindings/LogEntryView";

/** A row of the event stream: one entry, with the result that answers it when there is one. */
export interface EventRowModel {
  entry: LogEntryView;
  /** The `tool_result` of this command or tool call, shown under it. */
  result: LogEntryView | null;
  /** Set when a subagent produced this entry: the subagent's name when the log tells it. */
  subagent: { name: string | null } | null;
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
 * What an Isolated agent's session listed is the CLI's own built-in items, not the user's: its
 * stream has no "loaded" row (rule 21), as its Loaded section lists nothing.
 */
function isConfigLoaded(entry: LogEntryView): boolean {
  return entry.body.source === "agent" && entry.body.event.kind === "config_loaded";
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

/** The `Agent` call of the subagent that produced an event, for the kinds that carry one. */
function parentOf(event: AgentEvent): string | null {
  switch (event.kind) {
    case "message":
    case "tool_call":
    case "command":
    case "tool_result":
    case "file_changed":
      return event.parent_call_id ?? null;
    default:
      return null;
  }
}

const SUBAGENT_CALLS = new Set(["Agent", "Task"]);

/**
 * The name of each subagent by its `Agent` call id: the `subagent` event's own, else the
 * `subagent_type` the call asked for.
 */
function subagentNames(entries: readonly LogEntryView[]): Map<string, string> {
  const named = new Map<string, string>();
  const asked = new Map<string, string>();
  for (const entry of entries) {
    if (entry.body.source !== "agent") {
      continue;
    }
    const { event } = entry.body;
    if (event.kind === "subagent" && event.agent !== null && event.agent !== "") {
      named.set(event.call_id, event.agent);
    } else if (event.kind === "tool_call" && SUBAGENT_CALLS.has(event.tool)) {
      const type = typeof event.input === "object" && event.input !== null && !Array.isArray(event.input) ? event.input["subagent_type"] : undefined;
      if (typeof type === "string" && type !== "") {
        asked.set(event.call_id, type);
      }
    }
  }
  return new Map([...asked, ...named]);
}

/**
 * Entries in order, with each result folded into the command or tool call it answers (rule 14:
 * "commands with their output"). A result with no call before it keeps its own row. An Isolated
 * agent's `config_loaded` has no row; `config` defaults to Mine, which shows it.
 */
export function buildEventRows(entries: readonly LogEntryView[], config: ConfigSource = "mine"): EventRowModel[] {
  const open = new Map<string, EventRowModel>();
  const rows: EventRowModel[] = [];
  const names = subagentNames(entries);
  for (const entry of entries) {
    if (isUsageOnly(entry) || repeatsItsNeighbour(entry) || (config === "isolated" && isConfigLoaded(entry))) {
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
    const parent = entry.body.source === "agent" ? parentOf(entry.body.event) : null;
    const row: EventRowModel = { entry, result: null, subagent: parent === null ? null : { name: names.get(parent) ?? null } };
    rows.push(row);
    if (ids.call !== null) {
      open.set(ids.call, row);
    }
  }
  return rows;
}
