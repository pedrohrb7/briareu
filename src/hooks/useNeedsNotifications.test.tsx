import type { NeedsUser } from "../bindings/NeedsUser";
import { act } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AppStore } from "../lib/appStore";
import { batch, notice, planVersion, summary } from "../test/fixtures";
import { FakeTransport } from "../test/fakeTransport";
import { detail, renderWithStore } from "../test/render";
import { useNeedsNotifications } from "./useNeedsNotifications";

function Probe() {
  useNeedsNotifications();
  return null;
}

const idle: NeedsUser = { plan_version: null, questions: [], review: null, leader_action: null, notices: 0 };
const leader = { mode: "leader", stage: "running", goal: "Add a CSV export to the sales report" } as const;

function open() {
  const transport = new FakeTransport()
    .on("list_orchestrations", { cursor: 1, items: [summary("o1", { ...leader, needs_user: idle })] });
  const ui = renderWithStore(<Probe />, transport);
  return { ...ui, transport };
}

/** The detail of o1 is held, as when its page was opened: the plan rows are then known. */
async function focusO1(store: AppStore, transport: FakeTransport) {
  transport.on("get_orchestration", detail("o1"));
  store.selectView({ kind: "orchestration", id: "o1" });
  await expect.poll(() => store.getState().details.get("o1")?.status).toBe("ready");
  await expect.poll(() => transport.subscriptions.length).toBe(2);
}

async function ready(transport: FakeTransport) {
  await expect.poll(() => transport.subscriptions.length).toBe(1);
}

/**
 * Pushes a new reading of o1 and waits until the store applied it (the store applies a batch on
 * the next frame). The hook reacts inside that update, so the notifications are in by then.
 */
async function push(store: AppStore, transport: FakeTransport, needs: Partial<typeof idle>, id = 2, others: ReturnType<typeof summary>[] = [], plans: ReturnType<typeof planVersion>[] = [], notices: ReturnType<typeof notice>[] = []) {
  act(() => {
    transport.lastSubscription.push({
      type: "batch",
      ...batch({
        cursor: id * 10,
        plans,
        notices,
        orchestrations: [summary("o1", { ...leader, needs_user: { ...idle, ...needs }, last_event_id: id }), ...others],
      }),
    });
  });
  await expect.poll(() => store.getState().orchestrations.get("o1")?.last_event_id).toBe(id);
}

let focused = false;
beforeEach(() => {
  focused = false;
  vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
});
afterEach(() => {
  vi.restoreAllMocks();
});

describe("useNeedsNotifications", () => {
  it("notifies with the item and the goal when a plan arrives and the window is not focused", async () => {
    const { store, transport } = open();
    store.start();
    await ready(transport);
    await push(store, transport, { plan_version: 1 });
    expect(transport.notifications).toEqual([{ title: "Plan to approve", body: "Add a CSV export to the sales report" }]);
  });

  it("says a question, a summary and a stopped leader in their own words", async () => {
    const { store, transport } = open();
    store.start();
    await ready(transport);
    await push(store, transport, { questions: ["q1"] }, 2);
    await push(store, transport, { questions: ["q1"], review: "r1" }, 3);
    await push(store, transport, { questions: ["q1"], review: "r1", leader_action: "restart", notices: 0 }, 4);
    expect(transport.notifications.map((entry) => entry.title).sort()).toEqual([
      "Question to answer",
      "Result to approve",
      "The leader stopped",
    ]);
  });

  it("calls a plan that changes an approved one a change to approve, by the same rule as the inbox", async () => {
    const { store, transport } = open();
    store.start();
    await ready(transport);
    await focusO1(store, transport);
    const approved = planVersion("o1", 1, [], { status: "approved" });
    await push(store, transport, { plan_version: 2 }, 2, [], [approved, planVersion("o1", 2, [])]);
    expect(transport.notifications[0]?.title).toBe("Change to approve");
  });

  it("calls a second plan after a rejected first one a plan to approve", async () => {
    const { store, transport } = open();
    store.start();
    await ready(transport);
    await focusO1(store, transport);
    const rejected = planVersion("o1", 1, [], { status: "rejected" });
    await push(store, transport, { plan_version: 2 }, 2, [], [rejected, planVersion("o1", 2, [], { based_on: null })]);
    expect(transport.notifications[0]?.title).toBe("Plan to approve");
  });

  it("titles a notice by its kind once its row is held, and a notice whose row is not held by the generic title", async () => {
    const { store, transport } = open();
    store.start();
    await ready(transport);
    await focusO1(store, transport);
    await push(store, transport, { notices: 1 }, 2, [], [], [notice("n1", "o1", { kind: "repository_changed" })]);
    await push(store, transport, { notices: 2 }, 3, [], [], [notice("n1", "o1", { kind: "repository_changed" }), notice("n2", "o1", { kind: "conflict_markers" })]);
    expect(transport.notifications.map((entry) => entry.title)).toEqual(["Your repository changed", "Conflict markers to resolve"]);
  });

  it("notifies a new notice that arrives in the same update as a dismissal", async () => {
    const { store, transport } = open();
    store.start();
    await ready(transport);
    await focusO1(store, transport);
    await push(store, transport, { notices: 2 }, 2, [], [], [notice("n1", "o1", { kind: "repository_changed" }), notice("n2", "o1", { kind: "repository_changed" })]);
    transport.notifications.length = 0;
    // n1 is dismissed and n3 arrives: the count stays at 2, so only the ids tell.
    await push(
      store,
      transport,
      { notices: 2 },
      3,
      [],
      [],
      [notice("n1", "o1", { kind: "repository_changed", dismissed_at: 5_000, last_event_id: 12 }), notice("n3", "o1", { kind: "conflict_markers" })],
    );
    expect(transport.notifications.map((entry) => entry.title)).toEqual(["Conflict markers to resolve"]);
  });

  it("falls back to the generic title for a notice whose row has not arrived", async () => {
    const { store, transport } = open();
    store.start();
    await ready(transport);
    await push(store, transport, { notices: 1 });
    expect(transport.notifications.map((entry) => entry.title)).toEqual(["Needs your attention"]);
  });

  it("does not notify while the window is focused", async () => {
    focused = true;
    const { store, transport } = open();
    store.start();
    await ready(transport);
    await push(store, transport, { plan_version: 1 });
    expect(transport.notifications).toEqual([]);
  });

  it("notifies once per new item, not again for what already waited", async () => {
    const { store, transport } = open();
    store.start();
    await ready(transport);
    await push(store, transport, { questions: ["q1"] }, 2);
    await push(store, transport, { questions: ["q1", "q2"] }, 3);
    await push(store, transport, { questions: ["q1", "q2"] }, 4);
    expect(transport.notifications).toHaveLength(2);
  });

  it("does not notify for what was already waiting when the list loaded", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 1,
      items: [summary("o1", { ...leader, needs_user: { ...idle, plan_version: 1 } })],
    });
    const { store } = renderWithStore(<Probe />, transport);
    store.start();
    await ready(transport);
    await expect.poll(() => store.getState().loaded).toBe(true);
    expect(transport.notifications).toEqual([]);
  });

  it("notifies for an orchestration that appears later with something waiting", async () => {
    const { store, transport } = open();
    store.start();
    await ready(transport);
    const created = summary("o2", { ...leader, goal: "Paginate the API", needs_user: { ...idle, plan_version: 1 }, last_event_id: 3 });
    await push(store, transport, {}, 2, [created]);
    expect(transport.notifications).toEqual([{ title: "Plan to approve", body: "Paginate the API" }]);
  });

  it("keeps working when the host cannot notify", async () => {
    const { store, transport } = open();
    const refused = vi.spyOn(transport, "notifyUser").mockRejectedValue(new Error("no notification service"));
    const unhandled: unknown[] = [];
    const collect = (reason: unknown) => unhandled.push(reason);
    process.on("unhandledRejection", collect);
    try {
      store.start();
      await ready(transport);
      await push(store, transport, { plan_version: 1 });
      expect(refused).toHaveBeenCalledTimes(1);
      // Rejections are reported once the microtasks have drained.
      await new Promise((resolve) => setImmediate(resolve));
      expect(unhandled).toEqual([]);
      // And the next item still reaches the host.
      await push(store, transport, { plan_version: 1, questions: ["q1"] }, 3);
      expect(refused).toHaveBeenCalledTimes(2);
    } finally {
      process.off("unhandledRejection", collect);
    }
  });
});
