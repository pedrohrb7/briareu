import { describe, expect, it } from "vitest";

import type { AgentEvent } from "../../bindings/AgentEvent";
import type { LoadedConfig } from "../../bindings/LoadedConfig";
import type { RunnerRecord } from "../../bindings/RunnerRecord";
import { entryWith } from "../../test/fixtures";
import { displayEntry, previewOf, toolTarget } from "./entryDisplay";

const agent = (event: AgentEvent, rawLineSeq: number | null = null) =>
  displayEntry(entryWith(1, { source: "agent", event }, { raw_line_seq: rawLineSeq }));
const runner = (record: RunnerRecord, rawLineSeq: number | null = null) =>
  displayEntry(entryWith(1, { source: "runner", record }, { raw_line_seq: rawLineSeq }));

const usage = { input: 1234, output: 56, cache_read: 0, cache_write: 0 };

describe("displayEntry, orchestrator records", () => {
  it("names the kind until the rows are designed", () => {
    const row = displayEntry(
      entryWith(1, { source: "orchestrator", record: { kind: "plan_proposed", version: 1, replan: false } }),
    );
    expect(row).toMatchObject({ label: "Orchestrator", tone: "muted", headline: "plan proposed" });
  });
});

describe("displayEntry, orchestrator records about the folder and git", () => {
  const orchestrator = (record: Extract<ReturnType<typeof entryWith>["body"], { source: "orchestrator" }>["record"]) =>
    displayEntry(entryWith(1, { source: "orchestrator", record }));

  it("says what an apply and an undo did", () => {
    expect(orchestrator({ kind: "applied", apply_id: "a1", seq: 1, folder_branch: "main", to_commit: null, changed: 3, combined: 1, with_markers: 1, kept_yours: 0, subtask_refs: ["s1"] })).toMatchObject({
      label: "Apply",
      headline: "Applied to your folder: 3 files changed, 1 with conflict markers",
    });
    expect(orchestrator({ kind: "apply_rolled_back", apply_id: "a1", reason: "io_error", message: "disk full", left: [] }).headline).toBe("Apply rolled back: disk full");
    expect(orchestrator({ kind: "undone", apply_id: "a1", restored: ["a"], left: [{ path: "b", reason: "staged" }] }).headline).toBe("Undone: 1 file restored, 1 left as they are");
    expect(orchestrator({ kind: "undo_started", apply_id: "a1" }).headline).toBe("Undo started");
    expect(orchestrator({ kind: "notice_dismissed", notice_id: "n1" }).headline).toBe("Notice dismissed");
  });

  it("shows a refused and an allowed git command with the command in monospace", () => {
    const reach = { kind: "remote", op: "push" } as const;
    expect(orchestrator({ kind: "git_command_refused", tool_use_id: "t", command: "git push", reach, reason: "Remotes are off." })).toMatchObject({
      tone: "denied",
      headline: "Git command refused",
      body: "git push\nRemotes are off.",
      bodyMono: true,
    });
    expect(orchestrator({ kind: "git_remote_command", tool_use_id: "t", command: "git push", reach, summary: "pushed" })).toMatchObject({
      tone: "info",
      headline: "Git command allowed",
      body: "git push",
    });
    expect(orchestrator({ kind: "guard_bypassed", tool_use_id: "t", tool: "Bash" })).toMatchObject({ tone: "error" });
  });

  it("lists what changed in the repository, and why it could not be checked", () => {
    expect(
      orchestrator({
        kind: "repository_changed",
        refs: [{ name: "refs/heads/main", change: "moved", from: "4f2a91c0", to: "9e01b7a0" }],
        head: { from: "refs/heads/main", to: "refs/heads/other" },
      }),
    ).toMatchObject({ headline: "Repository changed: 2 changes", body: "main moved 4f2a91c -> 9e01b7a\nHEAD now points at other (was main)" });
    expect(orchestrator({ kind: "repository_unchecked", reason: "git timed out" })).toMatchObject({ headline: "Repository not checked", body: "git timed out" });
  });
});

describe("displayEntry, agent events", () => {
  it("reads every kind", () => {
    expect(agent({ kind: "session_started", session_id: "s", model: "claude-haiku", tools: ["Bash"], cli_version: "2.1" })).toMatchObject({
      label: "Session",
      tone: "muted",
      headline: "Session started (model claude-haiku, CLI 2.1, 1 tool)",
    });
    expect(agent({ kind: "message", text: "hello" })).toMatchObject({ label: "Agent", body: "hello", bodyMono: false });
    expect(agent({ kind: "command", call_id: "c", command: "npm test" })).toMatchObject({
      label: "Command",
      body: "npm test",
      bodyMono: true,
    });
    expect(agent({ kind: "tool_result", call_id: "c", is_error: false, output: "ok" })).toMatchObject({ label: "Output", tone: "default" });
    expect(agent({ kind: "tool_result", call_id: "c", is_error: true, output: "boom" })).toMatchObject({ label: "Error output", tone: "error" });
    expect(agent({ kind: "file_changed", path: "src/a.ts", change: "created" })).toMatchObject({ headline: "Created src/a.ts" });
    expect(agent({ kind: "file_changed", path: "src/a.ts", change: "modified" })).toMatchObject({ headline: "Modified src/a.ts" });
    expect(agent({ kind: "usage", message_id: null, usage })).toMatchObject({ label: "Usage", tone: "muted", headline: "in 1,234 / out 56" });
  });

  it("shows a denial with its tool and target, and says the worker went on", () => {
    expect(agent({ kind: "permission_denied", call_id: "c", tool: "Bash", summary: "python3 -c 'print(42)'" })).toMatchObject({
      label: "Denied",
      tone: "denied",
      headline: "Bash: python3 -c 'print(42)'",
      body: "This needed approval, so it was denied and the worker went on.",
    });
  });

  it("names the kind of provider error and keeps its message", () => {
    expect(agent({ kind: "error", message: "Not logged in", category: "authentication" })).toMatchObject({
      label: "Authentication error",
      tone: "error",
      body: "Not logged in",
    });
    expect(agent({ kind: "error", message: "gone", category: "model_unavailable" }).label).toBe("Model unavailable");
    expect(agent({ kind: "error", message: "?", category: "other" }).label).toBe("Provider error");
  });

  it("summarizes the final result, with its cost, turns and duration", () => {
    const completed = (is_error: boolean): AgentEvent => ({
      kind: "completed",
      is_error,
      text: "done",
      session_id: null,
      cost_usd: 0.0012,
      usage,
      num_turns: 1,
      duration_ms: 5000,
      permission_denials: [],
      session_usage: null,
    });
    expect(agent(completed(false))).toMatchObject({ label: "Finished", tone: "default", headline: "$0.0012, 1 turn, 5.0s", body: "done" });
    expect(agent(completed(true))).toMatchObject({ label: "Finished with an error", tone: "error" });
  });

  it("shows a tool call with its target as the headline and the rest of its input as JSON", () => {
    const read = agent({ kind: "tool_call", call_id: "c", tool: "Read", input: { file_path: "src/a.ts" } });
    expect(read).toMatchObject({ label: "Read", headline: "src/a.ts", body: null });

    const edit = agent({ kind: "tool_call", call_id: "c", tool: "Edit", input: { file_path: "a.ts", old_string: "x", new_string: "y" } });
    expect(edit.headline).toBe("a.ts");
    expect(edit.body).toContain('"old_string": "x"');

    const other = agent({ kind: "tool_call", call_id: "c", tool: "Mystery", input: { depth: 3 } });
    expect(other).toMatchObject({ headline: null });
    expect(other.body).toContain('"depth": 3');
  });

  it("finds the target of a tool call among the usual keys", () => {
    expect(toolTarget({ pattern: "*.ts" })).toEqual({ key: "pattern", value: "*.ts" });
    expect(toolTarget({ url: "https://x.test" })?.value).toBe("https://x.test");
    expect(toolTarget({ file_path: "" })).toBeNull();
    expect(toolTarget("text")).toBeNull();
    expect(toolTarget(["a"])).toBeNull();
    expect(toolTarget(null)).toBeNull();
  });
});

describe("displayEntry, runner records", () => {
  it("reads state changes with the reason in words", () => {
    expect(runner({ kind: "state_changed", state: "running", reason: null, message: null }).headline).toBe("Now running.");
    const failed = runner({ kind: "state_changed", state: "failed", reason: "exit_nonzero", message: "exited with code 3" });
    expect(failed.body).toBe("exited with code 3");
    expect(failed.headline).toBe(
      "Now failed. The process exited with an error.",
    );
    expect(runner({ kind: "state_changed", state: "interrupted", reason: "app_closed", message: null }).headline).toBe(
      "Now interrupted. The app closed before this worker finished.",
    );
    expect(runner({ kind: "state_changed", state: "cancelled", reason: "leader", message: "not needed" }).headline).toBe(
      "Now cancelled. The leader cancelled it.",
    );
    expect(runner({ kind: "state_changed", state: "failed", reason: "commit_failed", message: null }).headline).toBe(
      "Now failed. The changes the worker left behind could not be committed.",
    );
    expect(runner({ kind: "state_changed", state: "waiting", reason: null, message: null }).headline).toBe("Now waiting.");
    const plain = runner({ kind: "state_changed", state: "failed", reason: null, message: "plain" });
    expect(plain.headline).toBe("Now failed.");
    expect(plain.body).toBe("plain");
  });

  it("reads process facts", () => {
    expect(runner({ kind: "spawned", pid: 42, program: "claude", args: ["--print", "-x"] })).toMatchObject({
      headline: "Started with process id 42",
      body: "claude --print -x",
      bodyMono: true,
    });
    expect(runner({ kind: "exited", code: 0, signal: null }).headline).toBe("Process exited with code 0");
    expect(runner({ kind: "exited", code: null, signal: 15 }).headline).toBe("Process stopped by signal 15");
    expect(runner({ kind: "exited", code: null, signal: null }).headline).toBe("Process ended");
    expect(runner({ kind: "cancel_requested" }).headline).toBe("Cancel requested");
    expect(runner({ kind: "orphan_terminated", pid: 9 }).headline).toContain("id 9");
    expect(runner({ kind: "orphan_unverified", pid: 9 })).toMatchObject({ tone: "warning" });
    expect(runner({ kind: "internal_error", message: "oops" })).toMatchObject({ label: "Internal error", tone: "error", body: "oops" });
  });

  it("marks stderr and parse warnings with their labels and tones", () => {
    expect(runner({ kind: "stderr", text: "warning: x" })).toMatchObject({ label: "stderr", tone: "stderr", body: "warning: x", bodyMono: true });
    expect(runner({ kind: "parse_error", message: "expected value" }, 12)).toMatchObject({
      label: "warning",
      tone: "warning",
      headline: "Raw line 12 could not be read",
      body: "expected value",
    });
    expect(runner({ kind: "parse_error", message: "bad" }).headline).toBeNull();
  });

  it("lists the changed files with their status, and reports a git error", () => {
    expect(runner({ kind: "changed_files", files: [{ path: "a.ts", status: "added" }, { path: "b.ts", status: "modified" }], result_commit: null, uncommitted: false })).toMatchObject({
      headline: "2 files changed",
      body: "added a.ts\nmodified b.ts",
    });
    expect(runner({ kind: "changed_files", files: [{ path: "new.ts", status: "renamed", old_path: "old.ts" }], result_commit: null, uncommitted: false }).body).toBe("renamed old.ts -> new.ts");
    expect(runner({ kind: "changed_files", files: [], result_commit: null, uncommitted: false })).toMatchObject({ headline: "0 files changed", body: null });
    expect(runner({ kind: "changed_files", files: [{ path: "a", status: "added" }], result_commit: null, uncommitted: false }).headline).toBe("1 file changed");
    expect(runner({ kind: "changed_files_error", message: "no worktree", result_commit: null, uncommitted: false })).toMatchObject({ tone: "warning", body: "no worktree" });
  });
});

describe("previewOf", () => {
  it("leaves a short text alone", () => {
    expect(previewOf("one\ntwo")).toEqual({ text: "one\ntwo", cut: false });
  });

  it("cuts after the line limit and marks the cut", () => {
    const text = Array.from({ length: 20 }, (_, i) => `line ${String(i + 1)}`).join("\n");
    const preview = previewOf(text, 3, 1000);
    expect(preview.cut).toBe(true);
    expect(preview.text).toBe("line 1\nline 2\nline 3...");
  });

  it("cuts a long single line at the character limit", () => {
    const preview = previewOf("x".repeat(1000), 8, 100);
    expect(preview.cut).toBe(true);
    expect(preview.text).toBe(`${"x".repeat(100)}...`);
  });

  it("does not cut a text that fits exactly", () => {
    expect(previewOf("a\nb\nc\n", 3, 100).cut).toBe(false);
  });
});

describe("displayEntry, agent configuration", () => {
  const config: LoadedConfig = {
    skills: ["a", "b", "c"],
    agents: ["reviewer", "db-expert"],
    plugins: [{ name: "team-tools", builtin: false, path: null }],
    mcp_servers: [
      { name: "github", origin: "user", state: "connected", status: "connected" },
      { name: "sentry", origin: "user", state: "failed", status: "failed" },
      { name: "linear", origin: "account", state: "needs_auth", status: "needs-auth" },
      { name: "briareu", origin: "launch", state: "connected", status: "connected" },
    ],
  };

  it("reads config_loaded as one quiet row with plural forms and the failed servers", () => {
    expect(agent({ kind: "config_loaded", config })).toMatchObject({
      label: "Loaded",
      tone: "muted",
      headline: "Loaded 3 skills, 2 agents, 1 plugin and 4 MCP servers, 1 failed",
    });
    expect(
      agent({ kind: "config_loaded", config: { skills: ["a"], agents: ["b"], plugins: [], mcp_servers: [{ name: "x", origin: "user", state: "connected", status: "connected" }] } }).headline,
    ).toBe("Loaded 1 skill, 1 agent, 0 plugins and 1 MCP server");
  });

  it("says a subagent started, finished or failed, with its name marked for monospace", () => {
    expect(agent({ kind: "subagent", call_id: "c", agent: "reviewer", description: "Check the quoting rules", status: "started", message: null })).toMatchObject({
      headline: "Subagent reviewer started: Check the quoting rules",
      mark: "reviewer",
      tone: "default",
    });
    expect(agent({ kind: "subagent", call_id: "c", agent: "reviewer", description: null, status: "finished", message: null }).headline).toBe("Subagent reviewer finished");
    expect(agent({ kind: "subagent", call_id: "c", agent: "reviewer", description: null, status: "failed", message: "out of turns" }).headline).toBe(
      "Subagent reviewer failed: out of turns",
    );
    expect(agent({ kind: "subagent", call_id: "c", agent: null, description: "Look around", status: "started", message: null })).toMatchObject({
      headline: "Subagent started: Look around",
      mark: null,
    });
  });

  it("makes control characters in a subagent's name visible and keeps its description to one line", () => {
    const row = agent({ kind: "subagent", call_id: "c", agent: "bad\u001b[31mname", description: "first\nsecond", status: "started", message: null });
    expect(row.headline).toBe("Subagent bad\u241b[31mname started: first...");
    expect(row.mark).toBe("bad\u241b[31mname");
  });

  it("reads an MCP tool call as server and tool", () => {
    expect(agent({ kind: "tool_call", call_id: "t", tool: "mcp__github__search_issues", input: { query: "bug" } })).toMatchObject({
      label: "search_issues",
      word: "github \u00b7 search_issues",
      headline: "bug",
    });
    // The tool keeps its case, and a server name with a single underscore is not cut.
    expect(agent({ kind: "tool_call", call_id: "t", tool: "mcp__plugin_team_tools__ListThings", input: {} }).word).toBe("plugin_team_tools \u00b7 ListThings");
    expect(agent({ kind: "tool_call", call_id: "t", tool: "Read", input: { file_path: "a.ts" } }).word).toBe("read");
  });

  it("says a refused subagent and why", () => {
    const refused = (reason: "worktree" | "unknown_definition") =>
      displayEntry(entryWith(1, { source: "orchestrator", record: { kind: "subagent_refused", tool_use_id: "tu1", agent: "builder", reason } }));
    expect(refused("worktree")).toMatchObject({
      tone: "denied",
      headline: "Refused subagent builder: it asks for its own worktree.",
      mark: "builder",
    });
    expect(refused("unknown_definition").headline).toBe("Refused subagent builder: its definition could not be read.");
  });
});
