import { describe, expect, it } from "vitest";

import { emptyDetail, type DetailEntry } from "../../lib/appState";
import {
  check,
  entryWith,
  firstCommitBrief,
  leaderMessage,
  leaderTurn,
  leaderWorker,
  applyView,
  notice,
  planSubtask,
  planVersion,
  question,
  reviewSummary,
  subtask,
  summary,
  worker,
} from "../../test/fixtures";
import { formatClockShort, SEPARATOR } from "../../lib/format";
import { buildActivity, matchesFilter, type ActivityItem } from "./activityModel";

const base = summary("o1", { mode: "leader", stage: "running", goal: "Add a CSV export", created_at: 1_000 });

function build(detail: Partial<DetailEntry> = {}, leaderEntries = [] as ReturnType<typeof entryWith>[], workers = [] as ReturnType<typeof worker>[], of = base) {
  return buildActivity({ summary: of, detail: { ...emptyDetail("ready"), ...detail }, workers, leaderEntries });
}

const whoAndText = (items: ActivityItem[]) => items.map((item) => `${item.who} ${item.text ?? ""}`.trim());
const agent = (seq: number, event: Extract<ReturnType<typeof entryWith>["body"], { source: "agent" }>["event"], ts = 2_000 + seq) =>
  entryWith(seq, { source: "agent", event }, { ts }, "leader-w");
const record = (seq: number, body: Extract<ReturnType<typeof entryWith>["body"], { source: "orchestrator" }>["record"], ts = 2_000 + seq) =>
  entryWith(seq, { source: "orchestrator", record: body }, { ts }, "leader-w");

describe("buildActivity", () => {
  it("starts with the goal, as the user's first entry", () => {
    const [only] = build();
    expect(only).toMatchObject({ who: "You", text: "started the orchestration", body: "Add a CSV export", kind: "start" });
  });

  it("lists newest first, and keeps the order of entries with the same time", () => {
    const items = build({
      leaderMessages: [leaderMessage("o1", 1, { created_at: 5_000 }), leaderMessage("o1", 2, { created_at: 5_000 })],
    });
    expect(items.map((item) => item.key)).toEqual(["m-message-2", "m-message-1", "start"]);
  });

  it("keeps a row for a turn that said something and used tools but made no decision, with its tools and cost", () => {
    const items = build({}, leaderTurn(1, 2_000, [{ say: "I will read the repository first.\nThen plan." }, { tool: "Read", input: { file_path: "src/server/reports.ts" } }, { tool: "get_status", input: {}, briareu: true }], { session_cost: 0.09, tokens: 21_000 }));
    const turn = items.find((item) => item.kind === "leader");
    expect(turn).toMatchObject({ who: "Leader", dot: "idle", trailing: `$0.09${SEPARATOR}21k tokens` });
    expect(turn?.text).toBe("I will read the repository first....");
    // The orchestrator's own tool is not listed: only what the leader read or ran.
    expect(turn?.tools).toEqual(["read src/server/reports.ts"]);
  });

  it("shows a turn's own cost as the difference of the session total", () => {
    const items = build({}, [
      ...leaderTurn(1, 2_000, [{ say: "one" }], { session_cost: 0.1, tokens: 1_000 }),
      ...leaderTurn(10, 3_000, [{ say: "two" }], { session_cost: 0.15, tokens: 1_000 }),
    ]);
    const costs = items.filter((item) => item.kind === "leader").map((item) => item.trailing?.split(SEPARATOR)[0]);
    expect(costs.sort()).toEqual(["$0.05", "$0.10"]);
  });

  it("gives no row to a turn with no words, no tool of its own and no decision, and says a turn with only tools worked", () => {
    const quiet = leaderTurn(1, 2_000, [{ tool: "get_status", input: {}, briareu: true }], { session_cost: 0.01, tokens: 500 });
    expect(build({}, quiet).filter((item) => item.kind === "leader")).toEqual([]);
    const tools = leaderTurn(10, 3_000, [{ tool: "Grep", input: { pattern: "x" } }], { session_cost: 0.02, tokens: 500 });
    expect(build({}, [...quiet, ...tools]).find((item) => item.kind === "leader")).toMatchObject({ text: "worked", tools: ["grep x"] });
  });

  it("shows a leader error with its message", () => {
    const items = build({}, [agent(1, { kind: "error", message: "rate limited", category: "other" })]);
    expect(items.find((item) => item.dot === "danger")).toMatchObject({ who: "Leader", text: "hit an error", body: "rate limited" });
  });

  it("reports what the orchestrator refused or halted, from its records", () => {
    const items = build({}, [
      record(1, { kind: "plan_refused", errors: [{ field: "subtasks", message: "needs at least one subtask" }] }),
      record(2, { kind: "dispatch_halted", reason: "repo_missing", message: "the repository is gone" }),
      record(3, { kind: "tool_refused", tool: "start", message: "not now" }),
    ]);
    expect(whoAndText(items)).toEqual(expect.arrayContaining(["Leader refused a plan", "Leader stopped starting workers: the repository is gone", "Leader was refused start: not now"]));
  });

  it("lists plan versions with their subtasks, and the user's decisions", () => {
    const items = build({
      plans: [
        planVersion("o1", 1, [planSubtask("s1", { title: "Export endpoint" }), planSubtask("s2", { title: "CSV formatter" })], { status: "approved", created_at: 3_000, decided_at: 3_500 }),
        planVersion("o1", 2, [planSubtask("s1")], { status: "rejected", created_at: 4_000, decided_at: 4_500, feedback: "split it" }),
      ],
    });
    expect(items.find((item) => item.key === "plan-1")).toMatchObject({ who: "Leader", text: "proposed plan v1", body: "2 subtasks: Export endpoint, CSV formatter" });
    expect(items.find((item) => item.key === "plan-2")?.text).toBe("proposed a change, plan v2");
    expect(items.find((item) => item.key === "plan-ok-1")).toMatchObject({ who: "You", text: "approved plan v1" });
    expect(items.find((item) => item.key === "plan-no-2")).toMatchObject({ who: "You", text: "sent feedback on plan v2", body: "split it" });
  });

  it("shows the user's edit of a plan as the user's own version", () => {
    const [edited] = build({ plans: [planVersion("o1", 2, [], { author: "user", edits_version: 1, created_at: 9_000 })] });
    expect(edited).toMatchObject({ who: "You", text: "edited plan v1 into plan v2" });
  });

  it("draws an open question for the user as a card with the leader's suggestion", () => {
    const items = build({ questions: [question("o1", "q1", { question: "Archived too?", suggestion: "Follow the filters", created_at: 6_000 })] });
    const card = items.find((item) => item.highlight === true);
    expect(card).toMatchObject({ who: "The leader asked you", whoAccent: true, body: "Archived too?", suggestion: "Follow the filters", quote: true });
    expect(card?.waitingSince).toBe(6_000);
  });

  it("shows a worker's question to the leader and the answer", () => {
    const items = build({
      questions: [
        question("o1", "q1", {
          addressed_to: "leader",
          asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Export button" },
          question: "Archived too?",
          state: "answered",
          answer: "No",
          answered_by: "leader",
          created_at: 6_000,
          answered_at: 6_500,
        }),
      ],
    });
    expect(whoAndText(items)).toEqual(expect.arrayContaining(["s3 Export button asked the leader", "Leader answered q1"]));
    expect(items.some((item) => item.highlight === true)).toBe(false);
  });

  it("shows messages to the leader with their delivery: waiting, delivered, read", () => {
    const items = build({
      leaderMessages: [
        leaderMessage("o1", 1, { delivered_at: null }),
        leaderMessage("o1", 2, { delivered_at: 10 }),
        leaderMessage("o1", 3, { delivered_at: 10, settled_at: 11 }),
      ],
    });
    const states = items.filter((item) => item.kind === "message").map((item) => item.state?.tone).sort();
    expect(states).toEqual(["ok", "quiet", "warn"]);
  });

  it("shows a check per command, with its duration, and one still running", () => {
    const items = build({
      checks: [
        check("o1", "c1", {
          state: "finished",
          ended_at: 7_000,
          results: [
            { command: "npm test", exit_code: 0, signal: null, duration_ms: 12_400, timed_out: false, output: "", output_truncated: false, output_seq: null },
            { command: "npm run lint", exit_code: 2, signal: null, duration_ms: 900, timed_out: false, output: "", output_truncated: false, output_seq: null },
          ],
        }),
        check("o1", "c2", { state: "running", commands: ["cargo test"] }),
      ],
    });
    expect(items.find((item) => item.mono === "npm test")).toMatchObject({ who: "Check", text: "passed", dot: "success", trailing: "12.4s" });
    expect(items.find((item) => item.mono === "npm run lint")).toMatchObject({ text: "failed with exit code 2", dot: "danger" });
    expect(items.find((item) => item.mono === "cargo test")).toMatchObject({ text: "is running" });
  });

  it("shows the summary and the user's decision on it", () => {
    const items = build({
      summaries: [reviewSummary("o1", "r1", 1, { state: "changes_requested", decided_at: 9_000, feedback: "add tests", created_at: 8_000 })],
    });
    expect(whoAndText(items)).toEqual(expect.arrayContaining(["Leader finished and wrote the summary", "You asked for changes"]));
  });

  it("shows accepted subtasks with the commit, and the workers that started or failed", () => {
    const items = build(
      {
        subtasks: [
          subtask("s1", { id: "t1", title: "Export endpoint", status: "accepted", accepted: { worker_id: "w1", at: 5_000, commit: "4c1e0b2aaaa" } }),
          subtask("s2", { id: "t2", title: "CSV formatter", dependsOn: ["s1"] }),
        ],
      },
      [],
      [
        worker("w1", "o1", { task_id: "t1", started_at: 3_000, base_commit: "4f2a91caaa", model: "sonnet" }),
        worker("w2", "o1", { task_id: "t2", started_at: 4_000, ended_at: 4_500, state: "failed", failure: { reason: "exit_nonzero", message: null }, attempt: 2, base_commit: "4c1e0b2aaa" }),
        leaderWorker("lw", "o1", { started_at: 100 }),
      ],
    );
    expect(items.find((item) => item.kind === "acceptance")).toMatchObject({ who: "Leader", text: "accepted s1 Export endpoint", mono: "4c1e0b2" });
    expect(items.find((item) => item.key === "w-w1")).toMatchObject({ who: "s1 Export endpoint", text: "started, from 4f2a91c", mono: "sonnet" });
    expect(items.find((item) => item.key === "w-w2")?.text).toBe("started attempt 2 after s1, from 4c1e0b2");
    expect(items.find((item) => item.key === "wf-w2")).toMatchObject({ text: "failed", dot: "danger" });
    expect(items.some((item) => item.key === "w-lw")).toBe(false);
  });

  it("marks a cancelled worker's entry with the cancelled dot, not the idle one of queued", () => {
    const items = build(
      { subtasks: [subtask("s1", { id: "t1", title: "Export endpoint" })] },
      [],
      [worker("w1", "o1", { task_id: "t1", started_at: 3_000, ended_at: 3_500, state: "cancelled" })],
    );
    expect(items.find((item) => item.key === "wc-w1")).toMatchObject({ dot: "cancelled" });
  });
});

/**
 * The run of activity.html: the leader reads the repository, proposes plan v1, the user approves,
 * s1 and s2 start together, s3 asks the leader, the leader forwards the question, ... The ids and
 * times are what the core would write; every turn is a real shape of the leader's log.
 */
describe("buildActivity: leader turns folded into their decisions", () => {
  const run = summary("o1", { mode: "leader", stage: "running", goal: "Add a CSV export", created_at: 1_000, base_commit: "4f2a91c0000", base_ref: "main" });
  const S1 = subtask("s1", { id: "t1", title: "Export endpoint", status: "accepted", accepted: { worker_id: "w1", at: 5_020, commit: "4c1e0b2aaaa" } });
  const S2 = subtask("s2", { id: "t2", title: "CSV formatter", status: "active", latest_worker_id: "w2" });
  const S3 = subtask("s3", { id: "t3", title: "Export button", dependsOn: ["s1"], status: "active", latest_worker_id: "w3" });
  const S4 = subtask("s4", { id: "t4", title: "Endpoint tests", dependsOn: ["s1"], status: "planned" });
  const workers = [
    worker("w1", "o1", { task_id: "t1", started_at: 4_000, base_commit: "4f2a91c0000", model: "sonnet" }),
    worker("w2", "o1", { task_id: "t2", started_at: 4_400, base_commit: "4f2a91c0000", model: "haiku" }),
    worker("w3", "o1", { task_id: "t3", started_at: 60_000, base_commit: "4c1e0b2aaaa", model: "haiku" }),
  ];
  const plan = planVersion("o1", 1, [planSubtask("s1"), planSubtask("s2"), planSubtask("s3"), planSubtask("s4")], { status: "approved", created_at: 3_000, decided_at: 3_500 });
  const asked = question("o1", "q1", {
    id: "q-s3",
    addressed_to: "leader",
    asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Export button" },
    question: "Should the export include archived sales?",
    created_at: 6_500,
  });
  const forwarded = question("o1", "q2", { id: "q-fwd", forwards_question_id: "q-s3", question: "Should the export include archived sales?", created_at: 6_700 });

  const readRepo = leaderTurn(1, 2_000, [{ say: "Reading the repository." }, { tool: "Read", input: { file_path: "src/server/reports.ts" } }, { tool: "Grep", input: { pattern: "SalesQuery" } }], { session_cost: 0.09, tokens: 21_000 });
  const proposePlan = leaderTurn(10, 2_900, [{ tool: "propose_plan", input: {}, briareu: true }, { record: { kind: "plan_proposed", version: 1, replan: false } }], { session_cost: 0.18, tokens: 27_000 });
  const accept = leaderTurn(20, 5_000, [{ run: "git diff 4f2a91c..4c1e0b2" }, { run: "npm test" }, { tool: "accept_result", input: { subtask: "s1" }, briareu: true }], { session_cost: 0.2, tokens: 4_000 });
  const forward = leaderTurn(30, 6_650, [{ tool: "Read", input: { file_path: "src/client/SalesReport.tsx" } }, { tool: "ask_user", input: { question: "..." }, briareu: true }, { record: { kind: "question_asked", question_id: "q-fwd", ref: "q2", addressed_to: "user", forwards: "q-s3" } }], { session_cost: 0.21, tokens: 2_000 });
  const detailOf = (): Partial<DetailEntry> => ({ plans: [plan], subtasks: [S1, S2, S3, S4], questions: [asked, forwarded] });
  const everything = [...readRepo, ...proposePlan, ...accept, ...forward];
  const rows = () => build(detailOf(), everything, workers, run);
  const row = (key: string) => rows().find((item) => item.key === key);

  it("folds the turn that proposed the plan into the plan row, with its cost and no MCP tool names", () => {
    expect(row("plan-1")).toMatchObject({ who: "Leader", text: "proposed plan v1", trailing: `$0.09${SEPARATOR}27k tokens`, tools: [] });
    expect(rows().filter((item) => item.key.startsWith("turn-")).map((item) => item.text)).toEqual(["Reading the repository."]);
  });

  it("folds an acceptance into 'accepted s1 Export endpoint 4c1e0b2' with the tools it ran", () => {
    expect(row("a-t1")).toMatchObject({
      who: "Leader",
      text: "accepted s1 Export endpoint",
      mono: "4c1e0b2",
      tools: ["git diff 4f2a91c..4c1e0b2", "npm test"],
      trailing: `$0.02${SEPARATOR}4k tokens`,
    });
  });

  it("makes 'forwarded the question from s3' the headline of the turn that forwarded it", () => {
    expect(row("fwd-q-fwd")).toMatchObject({ who: "Leader", text: "forwarded the question from s3", tools: ["read src/client/SalesReport.tsx"], trailing: `$0.01${SEPARATOR}2k tokens` });
    // The question to the user is still its own card, and the worker's question its own row.
    expect(row("q-q-fwd")).toMatchObject({ highlight: true });
    expect(row("q-q-s3")).toMatchObject({ who: "s3 Export button", text: "asked the leader" });
  });

  it("starts together the workers started in one go, and says which subtasks wait", () => {
    expect(row("ws-w1")).toMatchObject({
      who: "Leader",
      text: "started s1 Export endpoint and s2 CSV formatter",
      body: "Both from main@4f2a91c, at once. s3 and s4 wait for s1.",
    });
    expect(row("w-w1")).toBeUndefined();
    // A worker that started alone, later, keeps its own row.
    expect(row("w-w3")).toMatchObject({ who: "s3 Export button", text: "started after s1, from 4c1e0b2", mono: "haiku" });
  });

  it("keeps a dependent apart even when it starts within the same moment as the others", () => {
    // A fast s1 (accepted in a few ms) lets s3 start right after s1 and s2: it is not part of their go.
    const fast = [workers[0], workers[1], { ...(workers[2] as (typeof workers)[number]), started_at: 4_600 }].filter((w) => w !== undefined);
    const items = build({ subtasks: [S1, S2, S3, S4] }, [], fast, run);
    expect(items.find((item) => item.key === "ws-w1")?.text).toBe("started s1 Export endpoint and s2 CSV formatter");
    expect(items.find((item) => item.key === "w-w3")).toMatchObject({ text: "started after s1, from 4c1e0b2" });
  });

  it("does not count a retry among the workers started together", () => {
    const retried = [workers[0] as (typeof workers)[number], { ...(workers[1] as (typeof workers)[number]), attempt: 2 }];
    const items = build({ subtasks: [S1, S2] }, [], retried, run);
    expect(items.some((item) => item.key.startsWith("ws-"))).toBe(false);
    expect(items.find((item) => item.key === "w-w2")?.text).toBe("started attempt 2, from 4f2a91c");
  });

  it("folds an answer the leader gave a worker into the 'answered' row, when the turn is the one that answered", () => {
    const answered = { ...asked, state: "answered" as const, answer: "No", answered_by: "leader" as const, answered_at: 7_005 };
    const turn = leaderTurn(40, 7_000, [{ tool: "Read", input: { file_path: "docs/api.md" } }, { tool: "answer_worker", input: { question: "q1", answer: "No" }, briareu: true }], { session_cost: 0.23, tokens: 1_000 });
    const items = build({ ...detailOf(), questions: [answered, forwarded] }, [...everything, ...turn], workers, run);
    expect(items.find((item) => item.key === "qa-q-s3")).toMatchObject({ who: "Leader", text: "answered q1", tools: ["read docs/api.md"], trailing: `$0.02${SEPARATOR}1k tokens` });
  });

  it("does not let a refused accept_result adopt the acceptance of an earlier turn", () => {
    const refused = leaderTurn(50, 9_000, [{ tool: "accept_result", input: { subtask: "s1" }, briareu: true }, { run: "npm test" }], { session_cost: 0.3, tokens: 500 });
    const items = build(detailOf(), [...everything, ...refused], workers, run);
    expect(items.find((item) => item.key === "a-t1")?.tools).toEqual(["git diff 4f2a91c..4c1e0b2", "npm test"]);
    expect(items.find((item) => item.key === "turn-50")).toMatchObject({ text: "worked", tools: ["npm test"] });
  });

  it("attaches a record written just before the first agent event of its turn to that turn", () => {
    const early = leaderTurn(10, 2_900, [{ record: { kind: "plan_proposed", version: 1, replan: false } }, { tool: "propose_plan", input: {}, briareu: true }], { session_cost: 0.18, tokens: 27_000 });
    expect(build({ plans: [plan] }, early, [], run).find((item) => item.key === "plan-1")?.trailing).toBe(`$0.18${SEPARATOR}27k tokens`);
  });

  it("says a message waits because the leader is stopped, when it is", () => {
    const waiting = { leaderMessages: [leaderMessage("o1", 1, { delivered_at: null })] };
    expect(build(waiting, [], [], run).find((item) => item.kind === "message")?.state?.text).toBe("waiting for the leader");
    const stopped = { ...run, stage: "leader_stopped" as const };
    expect(build(waiting, [], [], stopped).find((item) => item.kind === "message")?.state?.text).toBe("waiting, the leader is stopped");
    expect(build(waiting, [], [], { ...run, stage: "interrupted" }).find((item) => item.kind === "message")?.state?.text).toBe("waiting, the leader is stopped");
  });
});

describe("matchesFilter", () => {
  const items = build(
    {
      plans: [planVersion("o1", 1, [])],
      questions: [question("o1", "q1")],
      leaderMessages: [leaderMessage("o1", 1)],
      checks: [check("o1", "c1")],
      subtasks: [subtask("s1", { status: "accepted", accepted: { worker_id: "w", at: 5, commit: null } })],
    },
    [agent(1, { kind: "message", text: "hi" })],
    [worker("w", "o1", { task_id: "task-s1", started_at: 4 })],
  );
  const kinds = (filter: Parameters<typeof matchesFilter>[1]) => [...new Set(items.filter((item) => matchesFilter(item, filter)).map((item) => item.kind))].sort();

  it("shows everything under All", () => {
    expect(items.filter((item) => matchesFilter(item, "all"))).toHaveLength(items.length);
  });

  it("narrows to one kind per filter, with acceptances under Leader and Workers", () => {
    expect(kinds("plans")).toEqual(["plan"]);
    expect(kinds("questions")).toEqual(["question"]);
    expect(kinds("messages")).toEqual(["message"]);
    expect(kinds("checks")).toEqual(["check"]);
    expect(kinds("leader")).toEqual(["acceptance", "leader"]);
    expect(kinds("workers")).toEqual(["acceptance", "worker"]);
  });
});

describe("buildActivity: applies, notices and git commands", () => {
  const applied = applyView("a1", "o1", {
    folder: "/home/user/sales",
    applied_at: 3_000,
    to_commit: "4c1e0b2aaaa",
    subtasks: [{ task_id: "t1", ref: "s1", title: "Export endpoint", accept_commit: "4c1e0b2aaaa" }],
    files: [
      { path: "a.ts", old_path: null, change: "added", outcome: "written", agent_version: null },
      { path: "b.ts", old_path: null, change: "modified", outcome: "combined", agent_version: null },
    ],
  });

  it("says what an apply brought, with Undo on the one that can be undone", () => {
    const row = build({ applies: [applied] }).find((entry) => entry.key === "apply-a1");
    expect(row).toMatchObject({
      kind: "apply",
      dot: "success",
      who: "Applied 1 subtask to sales (main)",
      text: "2 files changed",
      body: "s1 Export endpoint, up to 4c1e0b2. Nothing was committed.",
      action: { label: "Undo", applyId: "a1" },
    });
  });

  it("counts the files with conflict markers and says when they were confirmed", () => {
    const markers = applyView("a1", "o1", {
      ...applied,
      conflicts_confirmed_at: 1_700_000_000_000,
      files: [{ path: "a.ts", old_path: null, change: "modified", outcome: "conflict_markers", agent_version: null }],
    });
    const row = build({ applies: [markers] }).find((entry) => entry.key === "apply-a1");
    expect(row?.text).toBe("1 file changed, 1 with conflict markers");
    expect(row?.body).toMatch(/You confirmed the conflict markers at \d\d:\d\d\./);
  });

  it("marks an undone apply as undone and adds the line of the undo with the files left and why", () => {
    const undone = applyView("a1", "o1", {
      ...applied,
      state: "undone",
      undoable: false,
      undone_at: 4_000,
      undo: { restored: ["a.ts"], left: [{ path: "src/server/routes.ts", reason: "changed_after" }] },
    });
    const items = build({ applies: [undone] });
    const first = items.find((entry) => entry.key === "apply-a1");
    expect(first).toMatchObject({ dot: "idle", state: { tone: "quiet" } });
    expect(first?.state?.text).toMatch(/^undone \d\d:\d\d$/);
    expect(first?.action).toBeUndefined();
    const undo = items.find((entry) => entry.key === "undo-a1");
    expect(undo).toMatchObject({
      who: "Undid the apply of 1 subtask",
      text: "1 file restored",
      body: "1 file left as it is: src/server/routes.ts, you changed it after the apply.",
    });
    expect(items.indexOf(undo as ActivityItem)).toBeLessThan(items.indexOf(first as ActivityItem));
  });

  it("tells a rolled back apply, and one that is running", () => {
    const rolled = applyView("a2", "o1", { state: "rolled_back", applied_at: null, rollback: { reason: "io_error", message: "disk full", left: [] } });
    const running = applyView("a3", "o1", { state: "applying", applied_at: null });
    const items = build({ applies: [rolled, running] });
    expect(items.find((entry) => entry.key === "apply-a2")).toMatchObject({ dot: "danger", who: "The apply of 1 subtask was rolled back", body: "disk full Your folder was put back as it was." });
    expect(items.find((entry) => entry.key === "apply-a3")).toMatchObject({ dot: "running", who: "Applying 1 subtask to your folder" });
  });

  it("names a manual result by its worker", () => {
    const manual = applyView("a1", "o1", { ...applied, worker_id: "w1", subtasks: [{ task_id: "t1", ref: null, title: "YAML fixtures", accept_commit: null }], to_commit: null });
    const row = build({ applies: [manual] }, [], [worker("w1", "o1", { title: "Update the YAML fixtures" })]).find((entry) => entry.key === "apply-a1");
    expect(row?.body).toBe("Update the YAML fixtures. Nothing was committed.");
  });

  it("lists the git remote commands that ran, with a pointer to Needs you while the notice is open", () => {
    const items = build(
      { notices: [notice("n1", "o1", { kind: "git_remote_command", worker_id: "w1", command: "git push origin x", created_at: 3_500, files: [] })], subtasks: [subtask("s1")] },
      [],
      [worker("w1", "o1", { task_id: "task-s1", title: "ignored" })],
    );
    const row = items.find((entry) => entry.key === "notice-n1");
    expect(row).toMatchObject({ kind: "git", mono: "git push origin x", text: "ran a git command that reached beyond its folder" });
    expect(row?.body).toBe("Allowed because git remotes are on for this orchestration. Also in Needs you.");
    expect(row?.who).toMatch(/^s1 /);
  });

  it("says the repository changed or was not checked, with the worker's ref", () => {
    const items = build(
      {
        notices: [
          notice("n2", "o1", {
            kind: "repository_changed",
            worker_id: "w1",
            created_at: 3_600,
            files: [],
            refs: [{ name: "refs/heads/main", change: "moved", from: "4f2a91c0", to: "9e01b7a0" }],
            head: { from: "refs/heads/main", to: "refs/heads/other" },
          }),
          notice("n3", "o1", { kind: "repository_unchecked", worker_id: "w1", created_at: 3_700, files: [], message: "git timed out" }),
        ],
        subtasks: [subtask("s2")],
      },
      [],
      [worker("w1", "o1", { task_id: "task-s2" })],
    );
    expect(items.find((entry) => entry.key === "notice-n2")).toMatchObject({
      who: "Repository changed while s2 was running: 2 refs",
      body: "main moved 4f2a91c -> 9e01b7a; HEAD now points at other (was main)",
    });
    expect(items.find((entry) => entry.key === "notice-n3")?.who).toBe("Repository not checked after s2: git timed out");
  });

  it("has no line for a notice of conflict markers: the apply line says it", () => {
    expect(build({ notices: [notice("n4", "o1")] }).some((entry) => entry.key === "notice-n4")).toBe(false);
  });

  it("shows a git command the orchestrator refused to the leader", () => {
    const items = build({}, [record(1, { kind: "git_command_refused", tool_use_id: "t", command: "git -C /other push", reach: { kind: "other_repository", path: "/other" }, reason: "It points at another folder." })]);
    expect(items.find((entry) => entry.kind === "git")).toMatchObject({ who: "Leader", text: "was refused a git command", mono: "git -C /other push", body: "It points at another folder." });
  });

  it("keeps the apply lines under All and the Leader filter", () => {
    const row = build({ applies: [applied] }).find((entry) => entry.kind === "apply") as ActivityItem;
    expect(matchesFilter(row, "all")).toBe(true);
    expect(matchesFilter(row, "leader")).toBe(true);
    expect(matchesFilter(row, "checks")).toBe(false);
  });
});

describe("buildActivity: the first commit Briareu made", () => {
  const withFirst = (overrides = {}) => ({ ...base, first_commit: firstCommitBrief(overrides) });

  it("is the oldest entry, below the start, and reads as the line of rule 76", () => {
    const first = buildActivity({ summary: withFirst(), detail: emptyDetail("ready"), workers: [], leaderEntries: [] });
    const last = first[first.length - 1];
    expect(last?.who).toBe("First commit");
    expect(last?.kind).toBe("start");
    expect(last?.ts).toBeLessThanOrEqual(base.created_at);
    expect(first.map((entry) => entry.key).slice(-2)).toEqual(["start", "first-commit"]);
    const line = last?.segments?.map((segment) => segment.text).join("");
    expect(line).toBe(`1a2b3c4 made at your request on main at ${formatClockShort(1_714_572_180_000)}: 128 files`);
    expect(last?.segments?.filter((segment) => segment.mono === true).map((segment) => segment.text)).toEqual(["1a2b3c4", "main"]);
  });

  it("stays below the start even when both happened at the same moment", () => {
    const items = buildActivity({ summary: withFirst({ made_at: base.created_at }), detail: emptyDetail("ready"), workers: [], leaderEntries: [] });
    expect(items.map((entry) => entry.key)).toEqual(["start", "first-commit"]);
  });

  it("says file for one file", () => {
    const items = buildActivity({ summary: withFirst({ files: 1 }), detail: emptyDetail("ready"), workers: [], leaderEntries: [] });
    expect(items[items.length - 1]?.segments?.at(-1)?.text).toMatch(/: 1 file$/);
  });

  it("adds nothing without first_commit", () => {
    expect(build().map((entry) => entry.key)).toEqual(["start"]);
  });
});
