import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { NeedsUser } from "../bindings/NeedsUser";
import { FakeTransport } from "../test/fakeTransport";
import {
  batch,
  check,
  leaderMessage,
  leaderWorker,
  planSubtask,
  planVersion,
  question,
  reviewSummary,
  subtask,
  summary,
  worker,
} from "../test/fixtures";
import {
  createAppStore,
  graphEqual,
  needsYouEqual,
  selectGraph,
  selectNeedsYou,
  selectPendingPlan,
  selectSubtaskCards,
  type AppStore,
} from "./appStore";
import { ApiCallError } from "./transport";

const frame = () => vi.advanceTimersByTimeAsync(20);
const settle = () => vi.advanceTimersByTimeAsync(0);

const NEEDS: NeedsUser = { plan_version: null, questions: [], review: null, leader_action: null };

function detail(overrides: Record<string, unknown> = {}) {
  return {
    cursor: 12,
    summary: summary("o1", { mode: "leader", stage: "running", last_event_id: 9 }),
    tasks: [],
    workers: [leaderWorker("lw", "o1", { last_event_id: 9 }), worker("w1", "o1", { task_id: "task-s1", state: "running", last_event_id: 9 })],
    subtasks: [
      subtask("s1", { status: "active", latest_worker_id: "w1", last_event_id: 9 }),
      subtask("s2", { status: "planned", blocked_by: ["s1"], dependsOn: ["s1"], last_event_id: 9 }),
    ],
    plans: [planVersion("o1", 1, [planSubtask("s1"), planSubtask("s2", { depends_on: ["s1"] })], { status: "approved" })],
    questions: [],
    checks: [],
    summaries: [],
    leader_messages: [],
    ...overrides,
  };
}

function setup() {
  const transport = new FakeTransport()
    .on("list_orchestrations", { cursor: 10, items: [summary("o1", { mode: "leader", last_event_id: 4 })] })
    .on("get_orchestration", detail());
  const store = createAppStore(transport, { backoff: (attempt) => attempt * 1000 });
  return { transport, store };
}

async function focused(store: AppStore, transport: FakeTransport) {
  store.start();
  await settle();
  transport.lastSubscription.push({ type: "caught_up", cursor: 10 });
  await frame();
  store.selectView({ kind: "orchestration", id: "o1" });
  await settle();
}

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

describe("detail rows", () => {
  it("holds the snapshot rows and merges the stream's rows newer-wins", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    const entry = () => store.getState().details.get("o1");
    expect(entry()?.subtasks.map((s) => s.ref)).toEqual(["s1", "s2"]);

    transport.lastSubscription.push({
      type: "batch",
      ...batch({
        cursor: 20,
        subtasks: [subtask("s1", { status: "accepted", latest_worker_id: "w1", last_event_id: 15 })],
        questions: [question("o1", "q1", { last_event_id: 16 })],
        leader_messages: [leaderMessage("o1", 1, { last_event_id: 17 })],
        checks: [check("o1", "c1", { last_event_id: 18 })],
        summaries: [reviewSummary("o1", "sum1", 1, { last_event_id: 19 })],
      }),
    });
    await frame();
    expect(entry()?.subtasks[0]?.status).toBe("accepted");
    expect(entry()?.questions).toHaveLength(1);
    expect(entry()?.leaderMessages).toHaveLength(1);
    expect(entry()?.checks).toHaveLength(1);
    expect(entry()?.summaries).toHaveLength(1);
  });

  it("keeps the rows while an orchestration reloads", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    transport.on("get_orchestration", () => new Promise(() => undefined));
    store.reloadOrchestration("o1");
    await settle();
    expect(store.getState().details.get("o1")?.status).toBe("loading");
    expect(store.getState().details.get("o1")?.subtasks).toHaveLength(2);
  });
});

describe("selectors", () => {
  it("selectSubtaskCards: one card per subtask of the current plan with its latest worker, removed ones left out", async () => {
    const { store, transport } = setup();
    transport.on("get_orchestration", detail({ subtasks: [...detail().subtasks, subtask("s3", { status: "removed" })] }));
    await focused(store, transport);
    const cards = selectSubtaskCards(store.getState(), "o1");
    expect(cards.map((c) => [c.subtask.ref, c.state, c.column, c.worker?.id ?? null])).toEqual([
      ["s1", "running", "running", "w1"],
      ["s2", "blocked", "queued", null],
    ]);
    expect(selectSubtaskCards(store.getState(), "unknown")).toEqual([]);
  });

  it("selectPendingPlan: the newest pending version, else null", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    expect(selectPendingPlan(store.getState(), "o1")).toBeNull();
    transport.lastSubscription.push({
      type: "batch",
      ...batch({ cursor: 21, plans: [planVersion("o1", 2, [planSubtask("s1")], { last_event_id: 20 })] }),
    });
    await frame();
    expect(selectPendingPlan(store.getState(), "o1")?.version).toBe(2);
  });

  it("selectNeedsYou: leader, plan, questions oldest first, summary; rows filled in when held", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    transport.lastSubscription.push({
      type: "batch",
      ...batch({
        cursor: 30,
        orchestrations: [
          summary("o1", {
            mode: "leader",
            last_event_id: 25,
            needs_user: { plan_version: 2, questions: ["q1", "q2"], review: "sum1", leader_action: "restart" },
          }),
        ],
        plans: [planVersion("o1", 2, [planSubtask("s1")], { last_event_id: 22 })],
        questions: [question("o1", "q2", { last_event_id: 23 }), question("o1", "q1", { last_event_id: 24 })],
      }),
    });
    await frame();
    const items = selectNeedsYou(store.getState(), "o1");
    expect(items.map((i) => i.key)).toEqual(["leader:restart", "plan:2", "question:q1", "question:q2", "summary:sum1"]);
    const plan = items[1];
    expect(plan?.kind === "plan" && plan.plan?.version).toBe(2);
    expect(plan?.kind === "plan" && plan.replan).toBe(true);
    const summaryItem = items[4];
    expect(summaryItem?.kind === "summary" && summaryItem.summary).toBeNull();
    expect(needsYouEqual(items, selectNeedsYou(store.getState(), "o1"))).toBe(true);
    expect(selectNeedsYou(store.getState(), "none")).toEqual([]);
  });

  it("selectGraph: layout on the current plan; states change, positions do not", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    const before = selectGraph(store.getState(), "o1");
    expect(before.source).toBe("plan");
    expect(before.leader?.id).toBe("lw");
    expect(before.nodes.map((n) => [n.ref, n.card?.state])).toEqual([["s1", "running"], ["s2", "blocked"]]);

    transport.lastSubscription.push({
      type: "batch",
      ...batch({
        cursor: 40,
        subtasks: [subtask("s1", { status: "accepted", latest_worker_id: "w1", last_event_id: 30 }), subtask("s2", { status: "ready", dependsOn: ["s1"], last_event_id: 30 })],
      }),
    });
    await frame();
    const after = selectGraph(store.getState(), "o1");
    expect(after.layout).toBe(before.layout);
    expect(after.nodes.map((n) => n.box)).toEqual(before.nodes.map((n) => n.box));
    expect(after.nodes.map((n) => n.card?.state)).toEqual(["accepted", "ready"]);
    expect(graphEqual(after, selectGraph(store.getState(), "o1"))).toBe(true);
    expect(graphEqual(after, before)).toBe(false);
  });

  it("selectGraph: before the first approved plan, the pending plan's structure; with none, empty", async () => {
    const { store, transport } = setup();
    transport.on(
      "get_orchestration",
      detail({
        subtasks: [],
        plans: [planVersion("o1", 1, [planSubtask("s1", { title: "First" }), planSubtask("s2", { depends_on: ["s1"] })], { status: "pending" })],
      }),
    );
    await focused(store, transport);
    const graph = selectGraph(store.getState(), "o1");
    expect(graph.source).toBe("pending");
    expect(graph.nodes.map((n) => [n.ref, n.title, n.card])).toEqual([["s1", "First", null], ["s2", "Title of s2", null]]);
    expect(selectGraph(store.getState(), "none").source).toBe("empty");
  });
});

describe("actions", () => {
  it("send the params, merge the detail result and return it", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    const newer = detail({
      summary: summary("o1", { mode: "leader", stage: "running", last_event_id: 50, needs_user: NEEDS }),
      subtasks: [subtask("s1", { status: "accepted", latest_worker_id: "w1", last_event_id: 50 })],
    });
    transport.on("approve_plan", newer).on("reject_plan", newer).on("approve_result", newer).on("request_changes", newer).on("restart_leader", newer).on("cancel_orchestration", newer);

    await store.approvePlan({ orchestration_id: "o1", version: 1 });
    expect(store.getState().orchestrations.get("o1")?.last_event_id).toBe(50);
    expect(store.getState().details.get("o1")?.subtasks[0]?.status).toBe("accepted");
    await store.rejectPlan({ orchestration_id: "o1", version: 1, feedback: "no" });
    await store.approveResult({ orchestration_id: "o1", summary_id: "sum1" });
    await store.requestChanges({ orchestration_id: "o1", summary_id: "sum1", feedback: "more" });
    await store.restartLeader("o1");
    await store.cancelOrchestration("o1");
    expect(transport.calls.map((c) => c.method).slice(-6)).toEqual([
      "approve_plan",
      "reject_plan",
      "approve_result",
      "request_changes",
      "restart_leader",
      "cancel_orchestration",
    ]);
    expect(transport.callsTo("restart_leader")[0]).toEqual({ method: "restart_leader", params: { orchestration_id: "o1" } });
  });

  it("answers a question and sends a message, keeping the returned rows", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    transport
      .on("answer_question", question("o1", "q1", { state: "answered", answer: "yes", last_event_id: 60 }))
      .on("send_leader_message", leaderMessage("o1", 1, { last_event_id: 61 }));
    expect((await store.answerQuestion({ question_id: "question-q1", answer: "yes" })).state).toBe("answered");
    await store.sendLeaderMessage({ orchestration_id: "o1", text: "hi" });
    expect(store.getState().details.get("o1")?.questions[0]?.answer).toBe("yes");
    expect(store.getState().details.get("o1")?.leaderMessages).toHaveLength(1);
  });

  it("fetches a plan version whole and keeps it", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    transport.on("get_plan_version", planVersion("o1", 1, [planSubtask("s1", { brief: "whole" })], { status: "approved", last_event_id: 1 }));
    const plan = await store.getPlanVersion("o1", 1);
    expect(plan.subtasks[0]?.brief).toBe("whole");
    expect(transport.callsTo("get_plan_version")[0]).toEqual({ method: "get_plan_version", params: { orchestration_id: "o1", version: 1 } });
  });

  it("creates a leader orchestration", async () => {
    const { store, transport } = setup();
    transport.on("create_leader_orchestration", detail({ summary: summary("o9", { mode: "leader", last_event_id: 70 }) }));
    const created = await store.createLeaderOrchestration({
      goal: "g",
      repo_path: "/r",
      leader: { provider: "claude_code" },
      allowed_commands: [],
      bypass_permissions: false,
      confirm_dirty: false,
    });
    expect(created.summary.id).toBe("o9");
    expect(store.getState().details.get("o9")?.status).toBe("ready");
  });

  it("surfaces typed errors, and wraps anything else as one", async () => {
    const { store, transport } = setup();
    transport.fail("approve_plan", { code: "conflict", message: "stale" });
    const typed = await store.approvePlan({ orchestration_id: "o1", version: 1 }).catch((e: unknown) => e);
    expect(typed).toBeInstanceOf(ApiCallError);
    expect((typed as ApiCallError).error.code).toBe("conflict");
    transport.on("answer_question", () => {
      throw new Error("boom");
    });
    const wrapped = await store.answerQuestion({ question_id: "x", answer: "y" }).catch((e: unknown) => e);
    expect(wrapped).toBeInstanceOf(ApiCallError);
    expect((wrapped as ApiCallError).error.code).toBe("internal");
  });
});

describe("merge status", () => {
  const status = (available: boolean) => ({
    target_branch: "main",
    orchestration_branch: "orquestra/o1",
    available,
    blocker: available ? null : ({ kind: "not_completed" } as const),
    merged_at: null,
    merge_commit: null,
  });

  it("is fetched when asked, kept with its error, and fetched again after each change of the orchestration", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    expect(store.getState().mergeStatus.size).toBe(0);

    transport.on("get_merge_status", status(false));
    store.loadMergeStatus("o1");
    await settle();
    expect(store.getState().mergeStatus.get("o1")?.status?.available).toBe(false);
    expect(transport.callsTo("get_merge_status")).toHaveLength(1);

    transport.on("get_merge_status", status(true));
    transport.lastSubscription.push({
      type: "batch",
      ...batch({ cursor: 50, orchestrations: [summary("o1", { mode: "leader", last_event_id: 45 })] }),
    });
    await frame();
    expect(store.getState().mergeStatus.get("o1")?.status?.available).toBe(true);
    expect(transport.callsTo("get_merge_status")).toHaveLength(2);

    // A message that changes nothing of the orchestration does not ask again.
    transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 51 }) });
    await frame();
    expect(transport.callsTo("get_merge_status")).toHaveLength(2);

    transport.fail("get_merge_status", { code: "internal" });
    store.loadMergeStatus("o1");
    await settle();
    expect(store.getState().mergeStatus.get("o1")?.error?.code).toBe("internal");
    expect(store.getState().mergeStatus.get("o1")?.status?.available).toBe(true);
  });

  it("refreshes after approving the result and after merging; a blocker is a normal result", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    transport.on("get_merge_status", status(false));
    store.loadMergeStatus("o1");
    await settle();
    transport.on("approve_result", detail({ summary: summary("o1", { mode: "leader", last_event_id: 60 }) }));
    await store.approveResult({ orchestration_id: "o1", summary_id: "sum1" });
    await settle();
    expect(transport.callsTo("get_merge_status")).toHaveLength(2);

    transport.on("merge_into_base", { merged: false, commit: null, blocker: { kind: "dirty_tree", count: 1, paths: ["a"] }, conflicts: null });
    const outcome = await store.mergeIntoBase("o1");
    await settle();
    expect(outcome.blocker?.kind).toBe("dirty_tree");
    expect(transport.callsTo("get_merge_status")).toHaveLength(3);
  });

  it("is forgotten when another orchestration takes focus", async () => {
    const { store, transport } = setup();
    await focused(store, transport);
    transport.on("get_merge_status", status(true));
    store.loadMergeStatus("o1");
    await settle();
    store.selectView({ kind: "home" });
    expect(store.getState().mergeStatus.size).toBe(0);
  });
});
