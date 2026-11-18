// How a log entry reads on screen: label, tone, a one-line headline and an optional body. Pure,
// so each kind is tested without rendering. The wording is English for now and lives here, in
// the component folder, never in lib/ or the store.

import type { AgentEvent } from "../../bindings/AgentEvent";
import type { CancelledBy } from "../../bindings/CancelledBy";
import type { LogEntryView } from "../../bindings/LogEntryView";
import type { OrchestratorRecord } from "../../bindings/OrchestratorRecord";
import type { RunnerRecord } from "../../bindings/RunnerRecord";
import type { WorkerFailureReason } from "../../bindings/WorkerFailureReason";
import { formatDuration, formatNumber, formatPlural, formatTokens, formatUsd, oneLine } from "../../lib/format";
import { headChangeLine, refChangeLine } from "../apply/messages";
import { visibleText } from "../diff/diffModel";
import * as m from "./messages";

export type RowTone = "default" | "muted" | "stderr" | "warning" | "error" | "denied" | "info";

export interface EntryDisplay {
  label: string;
  /** How the stream introduces the row in words (lower case); the label itself when it has no variant. */
  word: string;
  tone: RowTone;
  /** One line next to the label. */
  headline: string | null;
  headlineMono: boolean;
  /** A part of the headline drawn in monospace (a subagent's name); `null` when the headline has none. */
  mark: string | null;
  /** Longer content under the headline; collapsed in the stream, complete in the dialog. */
  body: string | null;
  bodyMono: boolean;
}

function display(
  label: string,
  tone: RowTone,
  parts: Partial<Pick<EntryDisplay, "word" | "headline" | "headlineMono" | "mark" | "body" | "bodyMono">> = {},
): EntryDisplay {
  return {
    label,
    word: parts.word ?? label,
    tone,
    headline: parts.headline ?? null,
    headlineMono: parts.headlineMono ?? false,
    mark: parts.mark ?? null,
    body: parts.body ?? null,
    bodyMono: parts.bodyMono ?? false,
  };
}

/** A subagent's description or failure is cut to one line this long in its row. */
const SUBAGENT_TEXT_MAX = 200;

const TARGET_KEYS = ["file_path", "path", "notebook_path", "pattern", "command", "url", "query", "description"] as const;

/** The thing a tool call works on, when its input names one ("file_path": "src/a.ts"). */
export function toolTarget(input: unknown): { key: string; value: string } | null {
  if (typeof input !== "object" || input === null || Array.isArray(input)) {
    return null;
  }
  const record = input as Record<string, unknown>;
  for (const key of TARGET_KEYS) {
    const value = record[key];
    if (typeof value === "string" && value !== "") {
      return { key, value };
    }
  }
  return null;
}

const MCP_TOOL = /^mcp__(.+?)__(.+)$/;

/** An MCP tool's server and tool ("mcp__github__list_issues"); `null` for any other tool. */
function mcpParts(tool: string): { server: string; tool: string } | null {
  const match = MCP_TOOL.exec(tool);
  return match?.[1] === undefined || match[2] === undefined ? null : { server: match[1], tool: match[2] };
}

/** A tool's name as the stream says it: an MCP tool without its server prefix ("mcp__briareu__ask_leader"). */
function toolName(tool: string): string {
  return mcpParts(tool)?.tool ?? tool;
}

const SEARCH_TOOLS = new Set(["grep", "glob"]);

/** `"showArchived" src/`: what a search tool looked for, and where. */
function searchHeadline(input: unknown): string | null {
  if (typeof input !== "object" || input === null || Array.isArray(input)) {
    return null;
  }
  const record = input as Record<string, unknown>;
  const pattern = record["pattern"];
  if (typeof pattern !== "string" || pattern === "") {
    return null;
  }
  const path = record["path"];
  return typeof path === "string" && path !== "" ? `"${pattern}" ${path}` : `"${pattern}"`;
}

function toolCall(event: Extract<AgentEvent, { kind: "tool_call" }>): EntryDisplay {
  const name = toolName(event.tool);
  if (name === "ask_leader") {
    // A worker asking the leader: the question reads as the prototype draws it, under "asked the leader".
    const question = typeof event.input === "object" && event.input !== null ? (event.input as Record<string, unknown>)["question"] : null;
    return display("Asked the leader", "info", {
      word: "asked the leader",
      body: typeof question === "string" ? question : JSON.stringify(event.input, null, 2),
    });
  }
  const mcp = mcpParts(event.tool);
  const search = mcp === null && SEARCH_TOOLS.has(name.toLowerCase()) ? searchHeadline(event.input) : null;
  const target = toolTarget(event.input);
  const keys = typeof event.input === "object" && event.input !== null ? Object.keys(event.input) : [];
  const json = JSON.stringify(event.input, null, 2);
  // A call whose whole input is its target needs no JSON under the headline.
  const onlyTarget = search !== null ? keys.every((key) => key === "pattern" || key === "path") : target !== null && keys.length === 1;
  return display(name, "default", {
    // An MCP tool reads "server · tool" (rule 22); the tool's own name keeps its case.
    word: mcp === null ? name.toLowerCase() : `${visibleText(mcp.server)} \u00b7 ${visibleText(mcp.tool)}`,
    headline: search ?? target?.value ?? null,
    headlineMono: true,
    body: onlyTarget || json === "{}" ? null : json,
    bodyMono: true,
  });
}

function agent(event: AgentEvent): EntryDisplay {
  switch (event.kind) {
    case "session_started": {
      const parts = [
        event.model === null ? null : `model ${event.model}`,
        event.cli_version === null ? null : `CLI ${event.cli_version}`,
        formatPlural(event.tools.length, { one: "{count} tool", other: "{count} tools" }),
      ].filter((part) => part !== null);
      return display("Session", "muted", { headline: `Session started (${parts.join(", ")})` });
    }
    case "message":
      return display("Agent", "default", { body: event.text });
    case "tool_call":
      return toolCall(event);
    case "command":
      return display("Command", "default", { body: event.command, bodyMono: true });
    case "tool_result":
      return event.is_error
        ? display("Error output", "error", { word: "error output", body: event.output, bodyMono: true })
        : display("Output", "default", { body: event.output, bodyMono: true });
    case "file_changed":
      return display("File", "default", {
        headline: `${event.change === "created" ? "Created" : "Modified"} ${event.path}`,
        headlineMono: true,
      });
    case "usage":
      return display("Usage", "muted", { headline: formatTokens(event.usage) });
    case "permission_denied":
      return display("Denied", "denied", {
        word: "denied",
        headline: `${event.tool}: ${event.summary}`,
        headlineMono: true,
        body: "This needed approval, so it was denied and the worker went on.",
      });
    case "error": {
      const [label, word] =
        event.category === "authentication"
          ? (["Authentication error", "authentication error"] as const)
          : event.category === "model_unavailable"
            ? (["Model unavailable", "model unavailable"] as const)
            : (["Provider error", "provider error"] as const);
      return display(label, "error", { word, body: event.message });
    }
    case "config_loaded":
      return display("Loaded", "muted", { headline: m.configLoaded(event.config) });
    case "subagent": {
      const name = event.agent === null ? null : visibleText(event.agent);
      const description = event.description === null ? null : visibleText(oneLine(event.description, SUBAGENT_TEXT_MAX));
      const message = event.message === null ? null : visibleText(oneLine(event.message, SUBAGENT_TEXT_MAX));
      return display("Subagent", "default", {
        headline: m.subagentLine(event.status, name, description, message),
        ...(name === null ? {} : { mark: name }),
      });
    }
    case "completed": {
      const facts = [
        event.cost_usd === null ? null : formatUsd(event.cost_usd),
        event.num_turns === null ? null : formatPlural(event.num_turns, { one: "{count} turn", other: "{count} turns" }),
        event.duration_ms === null ? null : formatDuration(event.duration_ms),
      ].filter((fact) => fact !== null);
      return display(event.is_error ? "Finished with an error" : "Finished", event.is_error ? "error" : "default", {
        word: event.is_error ? "finished with an error" : "finished",
        headline: facts.length > 0 ? facts.join(", ") : null,
        body: event.text,
      });
    }
  }
}

function runner(record: RunnerRecord, rawLineSeq: number | null): EntryDisplay {
  switch (record.kind) {
    case "state_changed": {
      const reason =
        record.reason === null
          ? null
          : record.reason === "app_closed"
            ? m.INTERRUPTED_TEXT
            : record.reason in m.CANCEL_TEXT
              ? m.CANCEL_TEXT[record.reason as CancelledBy]
              : m.FAILURE_TEXT[record.reason as WorkerFailureReason];
      // "Now failed. The process exited with an error." with the core's detail (an exit code, or the
      // agent's own error, which can be several sentences) on its own line below.
      return display("State", "muted", {
        headline: [m.nowState(record.state), reason].filter((part) => part !== null).join(" "),
        body: record.message,
      });
    }
    case "spawned":
      return display("Process", "muted", {
        headline: `Started with process id ${String(record.pid)}`,
        body: [record.program, ...record.args].join(" "),
        bodyMono: true,
      });
    case "stderr":
      return display("stderr", "stderr", { word: "stderr", body: record.text, bodyMono: true });
    case "parse_error":
      return display("warning", "warning", {
        word: "warning",
        headline: rawLineSeq === null ? null : `Raw line ${formatNumber(rawLineSeq)} could not be read`,
        body: record.message,
        bodyMono: true,
      });
    case "cancel_requested":
      return display("Cancel", "muted", { headline: "Cancel requested" });
    case "exited": {
      const how =
        record.code !== null
          ? `Process exited with code ${String(record.code)}`
          : record.signal !== null
            ? `Process stopped by signal ${String(record.signal)}`
            : "Process ended";
      return display("Process", "muted", { headline: how });
    }
    case "changed_files":
      return display("Changed files", "muted", {
        headline: formatPlural(record.files.length, { one: "{count} file changed", other: "{count} files changed" }),
        body: record.files.length === 0 ? null : record.files.map((file) => (file.old_path === undefined ? `${file.status} ${file.path}` : `${file.status} ${file.old_path} -> ${file.path}`)).join("\n"),
        bodyMono: true,
      });
    case "changed_files_error":
      return display("warning", "warning", {
        word: "warning",
        headline: "Could not list the changed files",
        body: record.message,
        bodyMono: true,
      });
    case "orphan_terminated":
      return display("Process", "muted", {
        headline: `A leftover process from an earlier run (id ${String(record.pid)}) was stopped`,
      });
    case "orphan_unverified":
      return display("warning", "warning", {
        word: "warning",
        headline: `A process from an earlier run (id ${String(record.pid)}) may still be running`,
      });
    case "internal_error":
      return display("Internal error", "error", { word: "internal error", body: record.message, bodyMono: true });
  }
}

/** The orchestrator's own records: the ones about the user's folder and git commands have rows; the rest read as their kind. */
function orchestrator(record: OrchestratorRecord): EntryDisplay {
  switch (record.kind) {
    case "apply_prepared":
      return display("Apply", "muted", { headline: m.applyPrepared(record.files.length) });
    case "applied":
      return display("Apply", "info", { headline: m.applied(record.changed, record.with_markers) });
    case "apply_rolled_back":
      return display("Apply", "warning", { headline: m.applyRolledBack(record.message) });
    case "undo_started":
      return display("Undo", "muted", { headline: m.UNDO_STARTED });
    case "undone":
      return display("Undo", "info", { headline: m.undone(record.restored.length, record.left.length) });
    case "notice_dismissed":
      return display("Notice", "muted", { headline: m.NOTICE_DISMISSED });
    case "git_command_refused":
      return display("Git", "denied", { headline: m.GIT_REFUSED, body: `${record.command}\n${record.reason}`, bodyMono: true });
    case "git_remote_command":
      return display("Git", "info", { headline: m.GIT_REMOTE, body: record.command, bodyMono: true });
    case "guard_bypassed":
      return display("Git", "error", { headline: m.GUARD_BYPASSED });
    case "repository_changed": {
      const lines = [...record.refs.map(refChangeLine), ...(record.head === null ? [] : [headChangeLine(record.head)])];
      return display("Repository", "warning", { headline: m.repositoryChanged(lines.length), body: lines.join("\n"), bodyMono: true });
    }
    case "repository_unchecked":
      return display("Repository", "warning", { headline: m.REPOSITORY_UNCHECKED, body: record.reason });
    case "subagent_refused": {
      const name = visibleText(record.agent);
      return display("Subagent", "denied", { headline: m.subagentRefused(name, record.reason), mark: name });
    }
    default:
      return display("Orchestrator", "muted", { headline: record.kind.replaceAll("_", " ") });
  }
}

export function displayEntry(entry: LogEntryView): EntryDisplay {
  switch (entry.body.source) {
    case "agent":
      return agent(entry.body.event);
    case "runner":
      return runner(entry.body.record, entry.raw_line_seq);
    case "orchestrator":
      return orchestrator(entry.body.record);
  }
}

// --- Collapsing long content --------------------------------------------------------------

export const PREVIEW_MAX_LINES = 8;
export const PREVIEW_MAX_CHARS = 480;

export interface Preview {
  /** The start of the text; it ends in "..." when it was cut. */
  text: string;
  /** The text was cut: offer "Show full". */
  cut: boolean;
}

/** The first lines of a text, at most `maxLines` lines and `maxChars` characters. */
export function previewOf(text: string, maxLines = PREVIEW_MAX_LINES, maxChars = PREVIEW_MAX_CHARS): Preview {
  let end = 0;
  let lines = 0;
  while (end < text.length && lines < maxLines && end < maxChars) {
    const next = text.indexOf("\n", end);
    if (next === -1) {
      end = text.length;
      break;
    }
    end = next + 1;
    lines += 1;
  }
  if (end >= text.length) {
    return text.length > maxChars ? { text: `${text.slice(0, maxChars)}...`, cut: true } : { text, cut: false };
  }
  return { text: `${text.slice(0, Math.min(end, maxChars)).trimEnd()}...`, cut: true };
}
