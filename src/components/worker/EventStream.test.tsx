import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { AgentEvent } from "../../bindings/AgentEvent";
import type { LoadedConfig } from "../../bindings/LoadedConfig";
import type { LogEntryView } from "../../bindings/LogEntryView";
import type { RunnerRecord } from "../../bindings/RunnerRecord";
import type { WorkerView } from "../../bindings/WorkerView";
import { batch, entry, entryWith, worker } from "../../test/fixtures";
import { mockLayout } from "../../test/layout";
import { renderForWorker, serveWorker } from "../../test/workerPanel";
import { EventStream } from "./EventStream";

const usage = { input: 10, output: 5, cache_read: 0, cache_write: 0 };
const agent = (seq: number, event: AgentEvent, overrides: Partial<LogEntryView> = {}) =>
  entryWith(seq, { source: "agent", event }, overrides);
const runner = (seq: number, record: RunnerRecord, overrides: Partial<LogEntryView> = {}) =>
  entryWith(seq, { source: "runner", record }, overrides);

let restoreLayout: () => void;
beforeEach(() => {
  restoreLayout = mockLayout({ viewport: 4000, row: 40 });
});
afterEach(() => {
  restoreLayout();
});

function stream(entries: LogEntryView[], overrides: Partial<WorkerView> = {}) {
  const w = worker("w1", "o1", overrides);
  const transport = serveWorker(w, { entries });
  const ui = renderForWorker(<EventStreamOf id="w1" />, w, transport);
  return { ...ui, transport, worker: w };
}

/** The tab reads the worker from the store, like the panel does. */
import { useAppStore } from "../../hooks/useAppStore";
function EventStreamOf({ id }: { id: string }) {
  const w = useAppStore((state) => state.workers.get(id));
  return w === undefined ? null : <EventStream worker={w} />;
}

describe("EventStream, entry kinds (rule 14)", () => {
  it("renders every kind readably", async () => {
    stream([
      agent(1, { kind: "session_started", session_id: "s", model: "claude-haiku", tools: ["Bash", "Read"], cli_version: "2.1" }),
      agent(2, { kind: "message", text: "I will list the files." }),
      agent(3, { kind: "tool_call", call_id: "t1", tool: "Read", input: { file_path: "src/a.ts" } }),
      agent(4, { kind: "tool_result", call_id: "t1", is_error: false, output: "export const a = 1;" }),
      agent(5, { kind: "command", call_id: "c1", command: "npm test" }),
      agent(6, { kind: "tool_result", call_id: "c1", is_error: true, output: "npm ERR! missing script" }),
      agent(7, { kind: "file_changed", path: "src/b.ts", change: "created" }),
      agent(8, { kind: "usage", message_id: null, usage }),
      agent(9, { kind: "permission_denied", call_id: "c2", tool: "Bash", summary: "rm -rf build" }),
      agent(10, { kind: "error", message: "Not logged in", category: "authentication" }),
      runner(11, { kind: "stderr", text: "warning: deprecated flag" }),
      runner(12, { kind: "parse_error", message: "expected value at line 1" }, { raw_line_seq: 12 }),
      runner(13, { kind: "state_changed", state: "running", reason: null, message: null }),
      runner(14, { kind: "spawned", pid: 4242, program: "claude", args: ["--print"] }),
      runner(15, { kind: "exited", code: 3, signal: null }),
      runner(16, { kind: "changed_files", files: [{ path: "src/b.ts", status: "added" }], result_commit: null, uncommitted: false }),
      agent(17, {
        kind: "completed",
        is_error: false,
        text: "All done.",
        session_id: null,
        cost_usd: 0.01,
        usage,
        num_turns: 2,
        duration_ms: 4000,
        permission_denials: [],
        session_usage: null,
      }),
    ]);

    expect(await screen.findByText("I will list the files.")).toBeInTheDocument(); // message
    expect(screen.getByText("Session started (model claude-haiku, CLI 2.1, 2 tools)")).toBeInTheDocument();
    expect(screen.getByText("npm test")).toBeInTheDocument(); // command
    expect(screen.getByText("npm ERR! missing script")).toBeInTheDocument(); // its output
    expect(screen.getByText("read src/a.ts")).toBeInTheDocument(); // tool call, as the prototype draws it
    expect(screen.getByText("export const a = 1;")).toBeInTheDocument(); // tool result
    expect(screen.getByText("Created src/b.ts")).toBeInTheDocument(); // file change
    expect(screen.queryByText("in 10 / out 5")).toBeNull(); // usage-only entries stay in Raw
    expect(screen.getByText("Bash: rm -rf build")).toBeInTheDocument(); // denial
    expect(screen.getByText("authentication error")).toBeInTheDocument(); // provider error
    expect(screen.getByText("Not logged in")).toBeInTheDocument();
    expect(screen.getByText("warning: deprecated flag")).toBeInTheDocument(); // stderr
    expect(screen.getByText("stderr")).toBeInTheDocument();
    expect(screen.getByText("Raw line 12 could not be read")).toBeInTheDocument(); // parse warning
    expect(screen.getByText("expected value at line 1")).toBeInTheDocument();
    expect(screen.getByText("Now running.")).toBeInTheDocument(); // runner records
    expect(screen.getByText("Started with process id 4242")).toBeInTheDocument();
    expect(screen.getByText("Process exited with code 3")).toBeInTheDocument();
    expect(screen.getByText("1 file changed")).toBeInTheDocument();
    expect(screen.getByText("All done.")).toBeInTheDocument(); // final result
    expect(screen.getByText("$0.0100, 2 turns, 4.0s")).toBeInTheDocument();
  });

  it("reads tool calls as the prototype draws them", async () => {
    stream([
      agent(1, { kind: "tool_call", call_id: "t1", tool: "Read", input: { file_path: "src/client/SalesReport.tsx" } }),
      agent(2, { kind: "tool_call", call_id: "t2", tool: "Grep", input: { pattern: "showArchived", path: "src/" } }),
      agent(3, { kind: "tool_call", call_id: "t3", tool: "mcp__github__list_issues", input: { query: "bug" } }),
    ]);
    expect(await screen.findByText("read src/client/SalesReport.tsx")).toBeInTheDocument();
    expect(screen.getByText('grep "showArchived" src/')).toBeInTheDocument();
    expect(screen.getByText("github \u00b7 list_issues bug")).toBeInTheDocument();
    // The whole input is in the headline: no JSON under it.
    expect(screen.queryByText(/"pattern"/)).toBeNull();
  });

  it("shows a worker's call to ask_leader as the question under 'asked the leader', not as a tool call", async () => {
    stream([
      agent(1, {
        kind: "tool_call",
        call_id: "t1",
        tool: "mcp__briareu__ask_leader",
        input: { question: "Should the export include archived sales?" },
      }),
    ]);
    expect(await screen.findByText("asked the leader")).toBeInTheDocument();
    expect(screen.getByText("Should the export include archived sales?")).toBeInTheDocument();
    expect(screen.queryByText(/mcp__/)).toBeNull();
    expect(screen.queryByText(/"question"/)).toBeNull();
  });

  it("gives usage reports no row, and keeps the stderr lines", async () => {
    stream([agent(1, { kind: "usage", message_id: null, usage }), runner(2, { kind: "stderr", text: "careful" }), agent(3, { kind: "usage", message_id: null, usage })]);
    expect(await screen.findByText("careful")).toBeInTheDocument();
    expect(screen.getAllByRole("listitem")).toHaveLength(1);
  });

  it("shows a command with its output in one row, and the output as monospace", async () => {
    stream([
      agent(1, { kind: "command", call_id: "c1", command: "ls" }),
      agent(2, { kind: "tool_result", call_id: "c1", is_error: false, output: "a.txt\nb.txt" }),
    ]);
    const row = (await screen.findByText("ls")).closest("li") as HTMLElement;
    expect(within(row).getByText(/a\.txt/)).toBeInTheDocument();
    expect(within(row).getByText("Output")).toBeInTheDocument();
    expect(screen.getAllByRole("listitem")).toHaveLength(1); // the result did not get a row of its own
    expect(within(row).getByText(/a\.txt/).tagName).toBe("PRE");
  });

  it("marks a row as the n-th of the list for assistive technology", async () => {
    stream([agent(1, { kind: "message", text: "one" }), agent(2, { kind: "message", text: "two" })]);
    const items = await screen.findAllByRole("listitem");
    expect(items.map((item) => [item.getAttribute("aria-posinset"), item.getAttribute("aria-setsize")])).toEqual([
      ["1", "2"],
      ["2", "2"],
    ]);
    expect(screen.getByRole("region", { name: "Events" })).toHaveAttribute("tabindex", "0");
  });
});

describe("EventStream, long content", () => {
  it("collapses long output and shows it in full in a dialog, without asking the core when it was not cut", async () => {
    const output = Array.from({ length: 40 }, (_, i) => `output line ${String(i + 1)}`).join("\n");
    const { user, transport } = stream([agent(1, { kind: "tool_result", call_id: "x", is_error: false, output })]);

    expect(await screen.findByText(/output line 1\b/)).toBeInTheDocument();
    expect(screen.queryByText(/output line 40/)).toBeNull(); // collapsed in the stream

    const open = screen.getByRole("button", { name: "Show full: Output" });
    await user.click(open);
    const dialog = await screen.findByRole("dialog", { name: "Full entry" });
    expect(within(dialog).getByText(/output line 40/)).toBeInTheDocument();
    expect(transport.callsTo("get_log_entry")).toHaveLength(0);
  });

  it("asks the core for the whole entry when it was cut at 16 KiB, then shows it", async () => {
    const full = "z".repeat(40_000);
    const cut = agent(3, { kind: "tool_result", call_id: "x", is_error: false, output: "z".repeat(16_384) }, { truncated: true });
    const { user, transport } = stream([cut]);
    transport.on("get_log_entry", agent(3, { kind: "tool_result", call_id: "x", is_error: false, output: full }));

    await user.click(await screen.findByRole("button", { name: "Show full: Output" }));

    const dialog = await screen.findByRole("dialog", { name: "Full entry" });
    await waitFor(() => {
      expect(within(dialog).getByText(full)).toBeInTheDocument();
    });
    expect(transport.callsTo("get_log_entry")[0]).toEqual({ method: "get_log_entry", params: { worker_id: "w1", seq: 3 } });
  });

  it("shows the progress, the failure with Retry, and the text after a retry", async () => {
    const cut = agent(1, { kind: "message", text: "short" }, { truncated: true });
    const { user, transport } = stream([cut]);
    transport.fail("get_log_entry", { code: "internal", message: "database is locked" });

    await user.click(await screen.findByRole("button", { name: "Show full: Agent" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("database is locked");

    transport.on("get_log_entry", agent(1, { kind: "message", text: "the full message" }));
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("the full message")).toBeInTheDocument();
  });

  it("closes the dialog with Escape and puts focus back on Show full", async () => {
    const long = "word ".repeat(300);
    const { user } = stream([agent(1, { kind: "message", text: long })]);
    const open = await screen.findByRole("button", { name: "Show full: Agent" });
    open.focus();
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("dialog")).toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(open).toHaveFocus();
  });
});

/** Scrolled as far as it goes (the mock clamps `scrollTop` like a browser). */
const atTheEnd = (element: HTMLElement): boolean => element.scrollTop === element.scrollHeight - element.clientHeight;

describe("EventStream, virtualization and the tail", () => {
  const many = (count: number) => Array.from({ length: count }, (_, i) => entry(i + 1, "w1", i + 1));

  it("renders a window of rows, not all of them, starting at the tail", async () => {
    restoreLayout();
    restoreLayout = mockLayout({ viewport: 400, row: 40 });
    stream(many(500));

    expect(await screen.findByText("entry 500")).toBeInTheDocument();
    const rows = screen.getAllByRole("listitem");
    expect(rows.length).toBeGreaterThanOrEqual(10);
    expect(rows.length).toBeLessThan(60); // about 10 visible plus the overscan of 10, not 500
    expect(screen.queryByText("entry 1")).toBeNull();
    expect(screen.getByRole("region", { name: "Events" })).toHaveAttribute("aria-label", "Events");
  });

  it("follows the tail while the user is at the bottom: live entries arrive in view", async () => {
    restoreLayout();
    restoreLayout = mockLayout({ viewport: 400, row: 40 });
    const { transport } = stream(many(100));
    await screen.findByText("entry 100");
    const scroller = screen.getByRole("region", { name: "Events" });
    fireEvent.scroll(scroller); // the user is at the bottom

    act(() => {
      transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 200, entries: [entry(200, "w1", 101), entry(201, "w1", 102)] }) });
    });

    expect(await screen.findByText("entry 102")).toBeInTheDocument();
    expect(atTheEnd(scroller)).toBe(true); // still pinned to the end
    expect(screen.queryByRole("button", { name: "Jump to latest" })).toBeNull();
  });

  it("stops following when the user scrolls up, offers Jump to latest, and follows again after it", async () => {
    restoreLayout();
    restoreLayout = mockLayout({ viewport: 400, row: 40 });
    const { transport, user } = stream(many(100));
    await screen.findByText("entry 100");
    const scroller = screen.getByRole("region", { name: "Events" });
    fireEvent.scroll(scroller); // at the bottom: this is where the user starts

    scroller.scrollTop = 1000; // scrolls up
    fireEvent.scroll(scroller);
    const jump = await screen.findByRole("button", { name: "Jump to latest" });

    act(() => {
      transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 200, entries: [entry(200, "w1", 101)] }) });
    });
    await waitFor(() => {
      expect(screen.getAllByRole("listitem").length).toBeGreaterThan(0);
    });
    expect(scroller.scrollTop).toBe(1000); // the view stayed where the user put it

    await user.click(jump);
    expect(atTheEnd(scroller)).toBe(true);
    expect(screen.queryByRole("button", { name: "Jump to latest" })).toBeNull();
  });

  it("keeps following when the user scrolls to the bottom again by hand", async () => {
    restoreLayout();
    restoreLayout = mockLayout({ viewport: 400, row: 40 });
    stream(many(100));
    await screen.findByText("entry 100");
    const scroller = screen.getByRole("region", { name: "Events" });
    fireEvent.scroll(scroller);
    scroller.scrollTop = 1000;
    fireEvent.scroll(scroller);
    await screen.findByRole("button", { name: "Jump to latest" });

    scroller.scrollTop = scroller.scrollHeight; // the browser clamps it to the end
    fireEvent.scroll(scroller);
    await waitFor(() => {
      expect(screen.queryByRole("button", { name: "Jump to latest" })).toBeNull();
    });
  });
});

describe("EventStream, loading, empty and error", () => {
  it("shows a loading state while the first page loads", async () => {
    const w = worker("w1", "o1");
    const transport = serveWorker(w);
    let release: () => void = () => undefined;
    transport.on("get_worker_log", () => new Promise((resolve) => {
      release = () => {
        resolve({ entries: [entry(1, "w1", 1)], last_seq: 1, more: false });
      };
    }));
    renderForWorker(<EventStreamOf id="w1" />, w, transport);

    expect(await screen.findByText("Loading events...")).toBeInTheDocument();
    expect(screen.getByText("Loading events...").closest("[aria-busy]")).toHaveAttribute("aria-busy", "true");
    release();
    expect(await screen.findByText("entry 1")).toBeInTheDocument();
  });

  it("says what an empty log means for a queued, a running and an ended worker", async () => {
    for (const [state, text] of [
      ["queued", "This worker has not started yet. Events appear here once it does."],
      ["running", "Waiting for the first event..."],
      ["succeeded", "This worker recorded no events."],
    ] as const) {
      const { unmount } = stream([], { state });
      expect(await screen.findByText(text)).toBeInTheDocument();
      unmount();
    }
  });

  it("keeps the rows on screen when a later page fails, with the error above them and Retry", async () => {
    const w = worker("w1", "o1");
    const transport = serveWorker(w, { entries: [entry(1, "w1", 1)] });
    renderForWorker(<EventStreamOf id="w1" />, w, transport);
    await screen.findByText("entry 1");

    transport.fail("get_worker_log", { code: "internal", message: "page failed" });
    act(() => {
      transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 90, entries: [entry(90, "w1", 5)] }) }); // a gap: refetch
    });

    expect(await screen.findByRole("alert")).toHaveTextContent("page failed");
    expect(screen.getByText("entry 1")).toBeInTheDocument();
  });

  it("shows the error with the core's reason, and Retry loads the log", async () => {
    const w = worker("w1", "o1");
    const transport = serveWorker(w);
    transport.fail("get_worker_log", { code: "internal", message: "cannot read the log" });
    const { user } = renderForWorker(<EventStreamOf id="w1" />, w, transport);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not load the events.");
    expect(alert).toHaveTextContent("cannot read the log");

    transport.on("get_worker_log", { entries: [entry(1, "w1", 1)], last_seq: 1, more: false });
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("entry 1")).toBeInTheDocument();
  });
});

describe("EventStream, agent configuration", () => {
  const config: LoadedConfig = {
    skills: ["deploy", "review-pr", "changelog"],
    agents: ["reviewer", "db-expert"],
    plugins: [{ name: "team-tools", builtin: false, path: null }],
    mcp_servers: [
      { name: "github", origin: "user", state: "connected", status: "connected" },
      { name: "sentry", origin: "user", state: "failed", status: "failed" },
      { name: "linear", origin: "account", state: "needs_auth", status: "needs-auth" },
      { name: "briareu", origin: "launch", state: "connected", status: "connected" },
    ],
  };
  const loaded = agent(1, { kind: "config_loaded", config });

  it("shows what a Mine agent loaded as one quiet row", async () => {
    stream([loaded], { config_source: "mine" });
    expect(await screen.findByText("Loaded 3 skills, 2 agents, 1 plugin and 4 MCP servers, 1 failed")).toBeInTheDocument();
  });

  it("has no Loaded row for an Isolated worker, whatever its session listed", async () => {
    stream([loaded, agent(2, { kind: "message", text: "Working." })], { config_source: "isolated" });
    expect(await screen.findByText("Working.")).toBeInTheDocument();
    expect(screen.queryByText(/^Loaded /)).toBeNull();
  });

  it("shows the subagent's start and end, and tags what it did with its name", async () => {
    stream([
      agent(1, { kind: "subagent", call_id: "ag1", agent: "reviewer", description: "Check the quoting rules", status: "started", message: null }),
      agent(2, { kind: "tool_call", call_id: "t1", tool: "Read", input: { file_path: "src/a.ts" }, parent_call_id: "ag1" }),
      agent(3, { kind: "tool_result", call_id: "t1", is_error: false, output: "export const a = 1;", parent_call_id: "ag1" }),
      agent(4, { kind: "tool_call", call_id: "t2", tool: "mcp__github__search_issues", input: {}, parent_call_id: "ag1" }),
      agent(5, { kind: "subagent", call_id: "ag1", agent: "reviewer", description: null, status: "failed", message: "ran out of turns" }),
      agent(6, { kind: "message", text: "Back to me." }),
    ]);
    const start = (await screen.findByText(/Check the quoting rules/)).closest("li");
    expect(start).toHaveTextContent("Subagent reviewer started: Check the quoting rules");
    expect(within(start as HTMLElement).getByText("reviewer")).toHaveClass("mono");
    expect(start).not.toHaveTextContent("subagent reviewer");

    const read = screen.getByText("read src/a.ts").closest("li") as HTMLElement;
    expect(within(read).getByText("subagent")).toBeInTheDocument();
    expect(within(read).getByText("reviewer")).toBeInTheDocument();
    expect(within(read).getByText("export const a = 1;")).toBeInTheDocument();

    const call = screen.getByText("github \u00b7 search_issues").closest("li") as HTMLElement;
    expect(within(call).getByText("subagent")).toBeInTheDocument();
    expect(screen.getAllByRole("listitem").some((item) => item.textContent.includes("Subagent reviewer failed: ran out of turns"))).toBe(true);
    const own = screen.getByText("Back to me.").closest("li") as HTMLElement;
    expect(within(own).queryByText("subagent")).toBeNull();
  });

  it("tags a subagent's event without a name when the log never named it", async () => {
    stream([agent(1, { kind: "message", text: "Working.", parent_call_id: "unknown" })]);
    const row = (await screen.findByText("Working.")).closest("li") as HTMLElement;
    expect(within(row).getByText("subagent")).toBeInTheDocument();
  });

  it("says a subagent the guard refused, for the two reasons", async () => {
    stream([
      entryWith(1, { source: "orchestrator", record: { kind: "subagent_refused", tool_use_id: "tu1", agent: "builder", reason: "worktree" } }),
      entryWith(2, { source: "orchestrator", record: { kind: "subagent_refused", tool_use_id: "tu1", agent: "ghost", reason: "unknown_definition" } }),
    ]);
    const items = await screen.findAllByRole("listitem");
    expect(items.map((item) => item.textContent)).toEqual([
      expect.stringContaining("Refused subagent builder: it asks for its own worktree."),
      expect.stringContaining("Refused subagent ghost: its definition could not be read."),
    ]);
  });
});
