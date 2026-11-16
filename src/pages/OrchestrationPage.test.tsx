import { act, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import {
  batch,
  emptyLeaderDetail,
  entry,
  entryWith,
  leaderMessage,
  applyPreview,
  applyView,
  leaderWorker,
  noApply,
  notice,
  planSubtask,
  planVersion,
  question,
  subtask,
  summary,
  worker,
  zeroUsage,
} from "../test/fixtures";
import { FakeTransport } from "../test/fakeTransport";
import { mockLayout, mockRects } from "../test/layout";
import { readyTransport, renderWithStore } from "../test/render";
import type { OrchestrationDetail } from "../bindings/OrchestrationDetail";
import type { NeedsUser } from "../bindings/NeedsUser";
import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";
import { OrchestrationPage } from "./OrchestrationPage";

let restoreLayout: () => void;
beforeEach(() => {
  restoreLayout = mockLayout({ viewport: 4000, row: 40 });
});
afterEach(() => {
  restoreLayout();
});

const workers = [
  worker("w1", "o1", { title: "Add paging", position: 0, state: "running" }),
  worker("w2", "o1", { title: "Fix tests", position: 1, state: "failed", failure: { reason: "exit_nonzero", message: null } }),
  worker("w3", "o1", { title: "Update docs", position: 2, state: "queued", started_at: null }),
];

function served(): FakeTransport {
  return readyTransport()
    .on("list_orchestrations", { cursor: 1, items: [summary("o1", { goal: "Ship the feature" })] })
    .on("get_orchestration", { cursor: 5, summary: summary("o1", { goal: "Ship the feature" }), tasks: [], workers, ...emptyLeaderDetail })
    .on("get_worker_log", { entries: [entry(1, "w1", 1)], last_seq: 1, more: false })
    .on("get_raw_lines", { lines: [], more: false });
}

function open(transport = served()) {
  const ui = renderWithStore(<OrchestrationPage id="o1" />, transport);
  ui.store.selectView({ kind: "orchestration", id: "o1" });
  return { ...ui, transport };
}

describe("OrchestrationPage", () => {
  it("shows the header and the board with the workers in their lanes", async () => {
    open();
    const page = await screen.findByRole("region", { name: "Ship the feature" });
    expect(within(page).getByRole("heading", { level: 1, name: "Ship the feature" })).toBeInTheDocument();

    const running = within(page).getByRole("region", { name: /^Running/ });
    expect(within(running).getByRole("button", { name: "m1 Add paging, running" })).toBeInTheDocument();
    expect(within(within(page).getByRole("region", { name: /^Problems/ })).getByRole("button", { name: "m2 Fix tests, failed" })).toBeInTheDocument();
    expect(within(within(page).getByRole("region", { name: /^Queued/ })).getByRole("button", { name: "m3 Update docs, queued, 4 at a time" })).toBeInTheDocument();
  });

  it("moves a card to another lane as the worker changes, in place", async () => {
    const { transport } = open();
    await screen.findByRole("button", { name: "m1 Add paging, running" });

    act(() => {
      transport.lastSubscription.push({
        type: "batch",
        ...batch({ cursor: 40, workers: [worker("w1", "o1", { title: "Add paging", position: 0, state: "succeeded", ended_at: 5_000, last_event_id: 40 })] }),
      });
    });

    const succeeded = await screen.findByRole("region", { name: /^Finished/ });
    expect(await within(succeeded).findByRole("button", { name: "m1 Add paging, finished, not in your folder" })).toBeInTheDocument();
    // The lane that emptied is gone, not shown empty.
    expect(screen.queryByRole("region", { name: /^Running/ })).toBeNull();
  });

  it("shows a skeleton of the board while the workers load", async () => {
    const transport = served();
    transport.on("get_orchestration", () => new Promise(() => undefined));
    transport.on("list_orchestrations", { cursor: 1, items: [summary("o1", { goal: "Ship the feature" })] });
    open(transport);
    expect(await screen.findByRole("group", { name: "Workers by state" })).toHaveAttribute("aria-busy", "true");
    expect(screen.getByRole("heading", { level: 1, name: "Ship the feature" })).toBeInTheDocument();
  });

  it("says the orchestration was not found", async () => {
    const transport = readyTransport().fail("get_orchestration", { code: "not_found" });
    open(transport);
    expect(await screen.findByRole("heading", { name: "Orchestration not found" })).toBeInTheDocument();
  });

  it("shows the error when it cannot be opened, and goes back to the list", async () => {
    const transport = readyTransport().fail("get_orchestration", { code: "internal", message: "database is locked" });
    const { user, store } = open(transport);
    expect(await screen.findByRole("alert")).toHaveTextContent("database is locked");

    await user.click(screen.getByRole("button", { name: "Back to the list" }));
    expect(store.getState().view.kind).toBe("home");
  });

  it("shows an error over the board when only the workers fail to load, and Retry loads them", async () => {
    const transport = served();
    transport.fail("get_orchestration", { code: "internal", message: "cannot read workers" });
    const { user } = open(transport);
    // The summary comes from the list; the workers from the detail that failed.
    await screen.findByRole("heading", { level: 1, name: "Ship the feature" });
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not load the workers.");
    expect(alert).toHaveTextContent("cannot read workers");

    transport.on("get_orchestration", { cursor: 5, summary: summary("o1", { goal: "Ship the feature" }), tasks: [], workers, ...emptyLeaderDetail });
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: "m1 Add paging, running" })).toBeInTheDocument();
  });
});

describe("OrchestrationPage worker panel", () => {
  it("opens the panel of a card, and a second click on the same card closes it", async () => {
    const { user } = open();
    const card = await screen.findByRole("button", { name: "m1 Add paging, running" });

    await user.click(card);
    const panel = await screen.findByRole("complementary", { name: "Add paging" });
    expect(card).toHaveAttribute("aria-pressed", "true");
    expect(within(panel).getByRole("tablist")).toBeInTheDocument();

    await user.click(card);
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(card).toHaveAttribute("aria-pressed", "false");
  });

  it("switches the panel when another card is chosen", async () => {
    const { user } = open();
    await user.click(await screen.findByRole("button", { name: "m1 Add paging, running" }));
    await screen.findByRole("complementary", { name: "Add paging" });

    await user.click(screen.getByRole("button", { name: "m2 Fix tests, failed" }));
    expect(await screen.findByRole("complementary", { name: "Fix tests" })).toBeInTheDocument();
    expect(screen.getAllByRole("complementary")).toHaveLength(1);
  });

  it("closes with Escape and returns focus to the card that opened it", async () => {
    const { user } = open();
    const card = await screen.findByRole("button", { name: "m1 Add paging, running" });
    card.focus();
    await user.keyboard("{Enter}");
    const title = await screen.findByRole("heading", { name: "Add paging" });
    expect(title).toHaveFocus(); // focus moved in

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(card).toHaveFocus();
  });

  it("closes with the close button and returns focus to the card", async () => {
    const { user } = open();
    const card = await screen.findByRole("button", { name: "m1 Add paging, running" });
    await user.click(card);
    await user.click(await screen.findByRole("button", { name: "Close worker panel" }));
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(card).toHaveFocus();
  });

  it("does not close the panel when Escape closes a dialog inside it", async () => {
    const { user } = open();
    await user.click(await screen.findByRole("button", { name: "m1 Add paging, running" }));
    await user.click(await screen.findByRole("button", { name: "Cancel worker" }));
    expect(screen.getByRole("dialog")).toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("complementary", { name: "Add paging" })).toBeInTheDocument();
  });

  it("keeps the panel open while events arrive and rows update", async () => {
    const { user, transport } = open();
    await user.click(await screen.findByRole("button", { name: "m1 Add paging, running" }));
    expect(await screen.findByText("entry 1")).toBeInTheDocument();

    act(() => {
      transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 60, entries: [entry(60, "w1", 2)] }) });
    });
    expect(await screen.findByText("entry 2")).toBeInTheDocument();
    expect(screen.getByRole("complementary", { name: "Add paging" })).toBeInTheDocument();
  });

  describe("keyboard focus under the overlaying inspector", () => {
    // jsdom has no layout. Board 0-712 wide (content 1000), panel overlaying 272-712, card A clear
    // of it (24-244), card B behind it (268-488).
    const PANEL_LEFT = 272;
    const boxes: Record<string, { left: number; right: number }> = {
      "m1 ": { left: 24, right: 244 },
      "m2 ": { left: 268, right: 488 },
    };

    let restoreRects: () => void = () => undefined;
    let board: HTMLElement;
    afterEach(() => {
      restoreRects();
      restoreRects = () => undefined;
    });

    async function openOverlay() {
      const ui = open();
      await ui.user.click(await screen.findByRole("button", { name: "m1 Add paging, running" }));
      await screen.findByRole("complementary", { name: "Add paging" });
      board = screen.getByRole("group", { name: "Workers by state" });
      // CSS modules do not apply in jsdom: give the board the scroller style the stylesheet gives it.
      board.style.overflowX = "auto";
      restoreRects = mockRects({
        scroller: { element: board, scrollWidth: 1000, clientWidth: 712 },
        rect: (element) => {
          if (element === board) {
            return { left: 0, right: 712 };
          }
          const isPanel = (el: Element) => el.tagName === "ASIDE" && el.hasAttribute("aria-labelledby");
          if (isPanel(element) || (element.firstElementChild !== null && isPanel(element.firstElementChild))) {
            return { left: PANEL_LEFT, right: 712 };
          }
          const label = element.getAttribute("aria-label") ?? "";
          const key = Object.keys(boxes).find((prefix) => label.startsWith(prefix));
          return key === undefined ? undefined : boxes[key];
        },
      });
      return ui;
    }

    // A frame or two, so a scroll scheduled with requestAnimationFrame has run.
    const flushFrames = () =>
      act(async () => {
        for (let i = 0; i < 2; i += 1) {
          await new Promise<void>((resolve) => {
            requestAnimationFrame(() => {
              resolve();
            });
          });
        }
      });

    async function tabTo(user: ReturnType<typeof open>["user"], name: string) {
      for (let i = 0; i < 40; i += 1) {
        await user.tab();
        if (document.activeElement?.getAttribute("aria-label") === name) {
          return;
        }
      }
      throw new Error(`Tab never reached ${name}`);
    }

    it("scrolls a card behind the panel clear of it when Tab focuses it", async () => {
      const { user } = await openOverlay();
      // Start from the top of the page, so the focus comes in by keyboard.
      (document.activeElement as HTMLElement | null)?.blur();

      await tabTo(user, "m2 Fix tests, failed");
      await flushFrames();

      // The card started at 268, under the panel (272 and up); once scrolled, it ends before it.
      expect(board.scrollLeft).toBeGreaterThan(0);
      expect(268 - board.scrollLeft).toBeLessThan(PANEL_LEFT);
      expect(488 - board.scrollLeft).toBeLessThanOrEqual(PANEL_LEFT);
    });

    it("does not scroll when Tab focuses a card the panel does not cover", async () => {
      const { user } = await openOverlay();
      (document.activeElement as HTMLElement | null)?.blur();

      await tabTo(user, "m1 Add paging, running");
      await flushFrames();

      expect(board.scrollLeft).toBe(0);
    });

    it("does not scroll when a covered card is focused by a pointer click", async () => {
      const { user } = await openOverlay();

      await user.click(screen.getByRole("button", { name: "m2 Fix tests, failed" }));
      await flushFrames();

      expect(board.scrollLeft).toBe(0);
    });
  });
});

// --- Leader mode ------------------------------------------------------------------------------

const waiting: NeedsUser = { plan_version: null, questions: ["q1"], review: null, leader_action: null, notices: 0 };
const nothing: NeedsUser = { plan_version: null, questions: [], review: null, leader_action: null, notices: 0 };
const leaderSummary = summary("o1", {
  goal: "Add a CSV export",
  mode: "leader",
  stage: "running",
  orchestration_branch: "briareu/add-csv-1a2b3c4d",
  leader: { worker_id: "lw", provider: "claude_code", model: "opus", state: "idle", usage: zeroUsage, usage_final: false, cost_usd: null, cost_final: false },
  needs_user: waiting,
});
const leaderRows = [
  leaderWorker("lw", "o1"),
  worker("w1", "o1", { task_id: "task-s1", title: "Export endpoint", state: "succeeded", position: 0 }),
  worker("w2", "o1", { task_id: "task-s2", title: "CSV formatter", state: "running", position: 1 }),
  worker("w3", "o1", { task_id: "task-s3", title: "Export button", state: "waiting", position: 2, waiting: { question_id: "question-q1", since: 1_000 } }),
];
const leaderDetail = {
  cursor: 5,
  summary: leaderSummary,
  tasks: [],
  workers: leaderRows,
  subtasks: [
    subtask("s1", { title: "Export endpoint", status: "accepted", latest_worker_id: "w1", accepted: { worker_id: "w1", at: 5, commit: "4c1e0b2aaaa" } }),
    subtask("s2", { title: "CSV formatter", status: "active", latest_worker_id: "w2" }),
    subtask("s3", { title: "Export button", status: "active", latest_worker_id: "w3", dependsOn: ["s1"] }),
    subtask("s4", { title: "Endpoint tests", status: "planned", blocked_by: ["s3"], dependsOn: ["s3"] }),
  ],
  plans: [planVersion("o1", 1, [planSubtask("s1")], { status: "approved" })],
  questions: [
    question("o1", "q1", {
      asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Export button" },
      question: "Should the export include archived sales?",
    }),
  ],
  checks: [],
  summaries: [],
  leader_messages: [],
  applies: [],
  notices: [],
};

function servedLeader(): FakeTransport {
  return readyTransport()
    .on("list_orchestrations", { cursor: 1, items: [leaderSummary] })
    .on("get_orchestration", leaderDetail)
    .on("get_worker_log", { entries: [], last_seq: 0, more: false })
    .on("get_raw_lines", { lines: [], more: false });
}

describe("OrchestrationPage, leader mode", () => {
  it("shows the header with the branch and plan version, Needs you, the views and the composer", async () => {
    open(servedLeader());
    const page = await screen.findByRole("region", { name: "Add a CSV export" });
    expect(within(page).getByText("briareu/add-csv-1a2b3c4d")).toBeInTheDocument();
    expect(within(page).getByText("plan v1")).toBeInTheDocument();
    // A single question opens in place, as running.html draws it.
    const needs = within(page).getByRole("region", { name: "Needs you" });
    expect(needs).toHaveTextContent("Export button asks");
    expect(within(needs).getByText("Should the export include archived sales?")).toBeInTheDocument();
    expect(within(needs).getByRole("textbox", { name: "Your answer" })).toBeInTheDocument();
    expect(within(page).getByRole("navigation", { name: "Views" })).toBeInTheDocument();
    expect(within(page).getByRole("button", { name: "Graph" })).toHaveAttribute("aria-current", "page");
    expect(within(page).getByRole("group", { name: "Delegation graph" })).toBeInTheDocument();
    expect(within(page).getByRole("form", { name: "Message the leader" })).toBeInTheDocument();
  });

  it("shows one card per subtask in its lane, in the prototype's words", async () => {
    const { user } = open(servedLeader());
    await user.click(await screen.findByRole("button", { name: "Board" }));
    const queued = await screen.findByRole("region", { name: /^Queued/ });
    expect(within(queued).getByText("Endpoint tests")).toBeInTheDocument();
    expect(within(queued).getByText("blocked by s3")).toBeInTheDocument();
    expect(within(queued).queryByRole("button")).toBeNull(); // nothing to inspect before a worker exists
    const running = screen.getByRole("region", { name: /^Running/ });
    expect(within(running).getByRole("button", { name: "s2 CSV formatter, running" })).toBeInTheDocument();
    expect(within(running).getByRole("button", { name: "s3 Export button, waiting for your answer" })).toBeInTheDocument();
    const done = screen.getByRole("region", { name: /^Done/ });
    expect(within(done).getByRole("button", { name: "s1 Export endpoint, accepted" })).toBeInTheDocument();
  });

  it("collapses Needs you to one line while an inspector is open, and opens the inspector of a card", async () => {
    const { user } = open(servedLeader());
    await user.click(await screen.findByRole("button", { name: "s3 Export button, waiting for your answer" }));
    expect(await screen.findByRole("complementary", { name: "Export button" })).toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "Needs you" })).getAllByRole("button")).toHaveLength(1);
  });

  it("opens on the Graph, and opens Activity from its tab and from the header's icon", async () => {
    const { user } = open(servedLeader());
    await screen.findByRole("button", { name: "s2 CSV formatter, running" });
    expect(screen.getByRole("button", { name: "Graph" })).toHaveAttribute("aria-current", "page");

    await user.click(screen.getByRole("button", { name: "Activity" }));
    expect(await screen.findByRole("region", { name: "Activity, newest first" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Activity" })).toHaveAttribute("aria-current", "page");

    await user.click(screen.getByRole("button", { name: "Board" }));
    expect(screen.queryByRole("region", { name: "Activity, newest first" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Leader activity" }));
    expect(await screen.findByRole("region", { name: "Activity, newest first" })).toBeInTheDocument();
  });

  it("pages in the leader's log when Activity opens, and shows what it holds", async () => {
    const transport = servedLeader().on("get_worker_log", {
      entries: [entryWith(1, { source: "agent", event: { kind: "message", text: "I will read the repository." } }, { ts: 9_000 }, "lw")],
      last_seq: 1,
      more: false,
    });
    const { user } = open(transport);
    await screen.findByRole("button", { name: "s2 CSV formatter, running" });
    expect(transport.callsTo("get_worker_log")).toHaveLength(0);

    await user.click(screen.getByRole("button", { name: "Activity" }));
    expect(await screen.findByText("I will read the repository.")).toBeInTheDocument();
    expect(transport.callsTo("get_worker_log")[0]).toMatchObject({ params: { worker_id: "lw" } });
  });

  it("sends a message to the leader from the composer", async () => {
    const transport = servedLeader().on("send_leader_message", leaderMessage("o1", 1, { text: "Use SalesQuery" }));
    const { user } = open(transport);
    await user.type(await screen.findByRole("textbox", { name: "Message the leader" }), "Use SalesQuery{Enter}");
    await expect.poll(() => transport.callsTo("send_leader_message")).toHaveLength(1);
  });

  it("opens a completed orchestration on its result, without a composer, and goes to the board and back", async () => {
    const done: OrchestrationSummary = { ...leaderSummary, stage: "completed", state: "finished", needs_user: nothing, cleanup: null };
    const transport = servedLeader()
      .on("get_orchestration", { ...leaderDetail, summary: done })
      .on("list_orchestrations", { cursor: 1, items: [done] });
    const { user } = open(transport);
    expect(await screen.findByRole("heading", { name: "What happened" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Merge into/ })).toBeNull();
    expect(screen.queryByRole("form", { name: "Message the leader" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Needs you" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Open the graph and every event" }));
    expect(await screen.findByRole("button", { name: "Activity" })).toHaveAttribute("aria-current", "page");
    await user.click(screen.getByRole("button", { name: "Board" }));
    expect(await screen.findByRole("button", { name: "s2 CSV formatter, running" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Back to the result" }));
    expect(await screen.findByRole("heading", { name: "What happened" })).toBeInTheDocument();
  });

  it("has no composer once the orchestration was cancelled", async () => {
    const cancelled: OrchestrationSummary = { ...leaderSummary, stage: "cancelled", state: "finished", needs_user: nothing };
    const transport = servedLeader().on("get_orchestration", { ...leaderDetail, summary: cancelled }).on("list_orchestrations", { cursor: 1, items: [cancelled] });
    open(transport);
    await screen.findByRole("button", { name: "s2 CSV formatter, running" });
    expect(screen.queryByRole("form", { name: "Message the leader" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Needs you" })).toBeNull();
  });

  it("says there are no subtasks before the first plan is approved", async () => {
    const planning: OrchestrationSummary = { ...leaderSummary, stage: "planning", needs_user: nothing };
    const transport = servedLeader()
      .on("get_orchestration", { ...leaderDetail, summary: planning, subtasks: [], plans: [], questions: [], workers: [leaderWorker("lw", "o1")] })
      .on("list_orchestrations", { cursor: 1, items: [planning] });
    open(transport);
    expect(await screen.findByText("No subtasks yet.")).toBeInTheDocument();
    expect(screen.getByText("Planning")).toBeInTheDocument();
  });

  it("warns about bypass permissions on the orchestration and on every card (rule 9)", async () => {
    const bypass: OrchestrationSummary = { ...leaderSummary, permission_mode: "bypass_permissions" };
    const transport = servedLeader()
      .on("get_orchestration", { ...leaderDetail, summary: bypass, workers: leaderRows.map((row) => ({ ...row, bypass_permissions: true })) })
      .on("list_orchestrations", { cursor: 1, items: [bypass] });
    const { user } = open(transport);
    await user.click(await screen.findByRole("button", { name: "Board" }));
    await screen.findByRole("button", { name: "s2 CSV formatter, running" });
    expect(screen.getByText("Bypass permissions is on")).toBeInTheDocument();
    expect(screen.getAllByText("Bypass permissions").length).toBeGreaterThanOrEqual(3);
    // A subtask that has no worker yet shows it too: the orchestration decides, not the worker.
    expect(within(screen.getByRole("region", { name: /^Queued/ })).getByText("Bypass permissions")).toBeInTheDocument();
  });

  it("has a More menu after the activity icon, which cancels the orchestration after asking", async () => {
    const transport = servedLeader().on("cancel_orchestration", { ...leaderDetail, summary: { ...leaderSummary, stage: "cancelled", needs_user: nothing } });
    const { user } = open(transport);
    const header = (await screen.findByRole("region", { name: "Add a CSV export" })).querySelector("header") as HTMLElement;
    const buttons = within(header).getAllByRole("button");
    expect(buttons.map((button) => button.getAttribute("aria-label"))).toEqual(["Leader activity", "More"]);
    await user.click(buttons[1] as HTMLElement);
    await user.click(screen.getByRole("menuitem", { name: "Cancel orchestration" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel orchestration" }));
    expect(transport.callsTo("cancel_orchestration")).toEqual([{ method: "cancel_orchestration", params: { orchestration_id: "o1" } }]);
  });

  it("says a worker waits for your answer once the leader forwarded its question, in the card, the inbox and the inspector", async () => {
    const asked = question("o1", "q1", {
      id: "question-q1",
      addressed_to: "leader",
      asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Export button" },
      question: "Should the export include archived sales?",
    });
    const forward = question("o1", "q2", { id: "question-q2", forwards_question_id: "question-q1", question: "Should the export include archived sales?" });
    const forwarding = { ...leaderSummary, needs_user: { ...waiting, questions: ["q2"] } };
    const transport = servedLeader()
      .on("get_orchestration", { ...leaderDetail, summary: forwarding, questions: [asked, forward] })
      .on("list_orchestrations", { cursor: 1, items: [forwarding] });
    const { user } = open(transport);
    const card = await screen.findByRole("button", { name: "s3 Export button, waiting for your answer" });
    expect(screen.getByRole("region", { name: "Needs you" })).toHaveTextContent("Export button asks, through the leader");
    await user.click(card);
    const inspector = await screen.findByRole("complementary", { name: "Export button" });
    expect(within(inspector).getByText(/^waiting for your answer/)).toBeInTheDocument();
    // Beside the inspector the inbox is one line, and Answer above moves to its Answer.
    expect(screen.getByRole("region", { name: "Needs you" })).toHaveTextContent("Export button asks: Should the export include archived sales?");
    await user.click(within(inspector).getByRole("button", { name: "Answer above" }));
    expect(document.activeElement).toHaveAttribute("data-needs-action", "question:q2");
    // Answer leaves the inspector and opens the question in place.
    await user.click(document.activeElement as HTMLElement);
    expect(await screen.findByRole("textbox", { name: "Your answer" })).toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "Export button" })).toBeNull();
  });
});

describe("OrchestrationPage, manual mode", () => {
  it("has no inbox, no view tabs and no composer: just the Board with its summary line", async () => {
    open();
    await screen.findByRole("button", { name: "m1 Add paging, running" });
    expect(screen.queryByRole("region", { name: "Needs you" })).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Views" })).toBeNull();
    expect(screen.queryByRole("form", { name: "Message the leader" })).toBeNull();
    expect(screen.getByRole("heading", { level: 2, name: "Board" })).toBeInTheDocument();
    expect(screen.getByText("4 at a time · 1 queued · 1 running · 1 finished")).toBeInTheDocument();
    // The core refuses to cancel a manual orchestration, so there is no menu for it.
    expect(screen.queryByRole("button", { name: "More" })).toBeNull();
  });
});

describe("OrchestrationPage, apply to my folder", () => {
  const applied = applyView("a1", "o1", { undoable: true });
  const withApply: OrchestrationSummary = {
    ...leaderSummary,
    needs_user: nothing,
    orchestration_worktree: "/data/o1",
    apply: { ...noApply, pending_subtasks: 2, undoable_apply_id: "a1", last: { id: "a1", seq: 1, state: "applied", subtasks: 1, files: 1, with_markers: 0, applied_at: 2_001, undone_at: null } },
  };
  const served2 = (extra: Partial<OrchestrationDetail> = {}) =>
    servedLeader()
      .on("list_orchestrations", { cursor: 1, items: [withApply] })
      .on("get_orchestration", { ...leaderDetail, summary: withApply, applies: [applied], ...extra });

  it("shows the folder line in the header: what is not applied, Apply to my folder, Undo last apply, Open folder", async () => {
    const { user, transport } = open(served2());
    const bar = await screen.findByRole("group", { name: "Your folder" });
    expect(bar).toHaveTextContent("2 accepted subtasks not applied");
    expect(within(bar).getByRole("button", { name: "Undo last apply" })).toBeInTheDocument();
    await user.click(within(bar).getByRole("button", { name: "Open folder, the orchestration worktree" }));
    expect(transport.opened).toEqual([{ kind: "worktree", orchestrationId: "o1", workerId: null }]);
  });

  it("opens the apply dialog from Apply to my folder", async () => {
    const transport = served2().on("preview_apply", applyPreview());
    const { user } = open(transport);
    await user.click(await screen.findByRole("button", { name: "Apply to my folder" }));
    expect(await screen.findByRole("dialog", { name: "Apply to my folder" })).toBeInTheDocument();
    expect(transport.callsTo("preview_apply")[0]).toMatchObject({ params: { orchestration_id: "o1" } });
  });

  it("undoes the last apply from the header and says so", async () => {
    const transport = served2().on("undo_apply", { ...applied, state: "undone", undone_at: 9_000, undoable: false, undo: { restored: ["src/form.ts"], left: [] } });
    const { user } = open(transport);
    await user.click(await screen.findByRole("button", { name: "Undo last apply" }));
    expect(await screen.findByText("Undid the apply of 1 subtask: 1 file restored.")).toBeInTheDocument();
    expect(transport.callsTo("undo_apply")[0]).toMatchObject({ params: { orchestration_id: "o1", apply_id: "a1" } });
  });

  it("puts a notice of conflict markers in Needs you with Dismiss and Undo last apply", async () => {
    const withNotice: OrchestrationSummary = { ...withApply, needs_user: { ...nothing, notices: 1 } };
    const transport = served2({ notices: [notice("n1", "o1", { files: ["src/a.ts"], apply_id: "a1" })], summary: withNotice }).on("list_orchestrations", { cursor: 1, items: [withNotice] });
    open(transport);
    const needs = await screen.findByRole("region", { name: "Needs you" });
    expect(await within(needs).findByText(/Conflict markers in 1 file from the apply at/)).toBeInTheDocument();
    expect(within(needs).getByRole("button", { name: "Dismiss" })).toBeInTheDocument();
    expect(within(needs).getByRole("button", { name: "Undo last apply" })).toBeInTheDocument();
  });

  it("shows the Undo link of the latest apply in the activity", async () => {
    const { user } = open(served2());
    await user.click(await screen.findByRole("button", { name: "Leader activity" }));
    const timeline = await screen.findByRole("region", { name: "Activity, newest first" });
    expect(within(timeline).getByText("Applied 1 subtask to repo (main)")).toBeInTheDocument();
    expect(within(timeline).getByRole("button", { name: "Undo" })).toBeInTheDocument();
  });

  it("shows the notices of a manual orchestration too", async () => {
    const manual = summary("o1", { goal: "Rename the keys", needs_user: { ...nothing, notices: 1 } });
    const transport = readyTransport()
      .on("list_orchestrations", { cursor: 1, items: [manual] })
      .on("get_orchestration", { cursor: 5, summary: manual, tasks: [], workers, ...emptyLeaderDetail, notices: [notice("n1", "o1", { files: ["src/config/load.ts"] })] })
      .on("get_worker_log", { entries: [], last_seq: 0, more: false })
      .on("get_raw_lines", { lines: [], more: false });
    open(transport);
    const needs = await screen.findByRole("region", { name: "Needs you" });
    expect(await within(needs).findByText(/Conflict markers in 1 file/)).toBeInTheDocument();
    expect(within(needs).getByRole("button", { name: "Dismiss" })).toBeInTheDocument();
  });
});
