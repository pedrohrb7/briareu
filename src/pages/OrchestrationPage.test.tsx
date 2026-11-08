import { act, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { batch, entry, summary, worker, emptyLeaderDetail } from "../test/fixtures";
import { FakeTransport } from "../test/fakeTransport";
import { mockLayout } from "../test/layout";
import { readyTransport, renderWithStore } from "../test/render";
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
    expect(within(running).getByRole("button", { name: "Add paging, Running" })).toBeInTheDocument();
    expect(within(within(page).getByRole("region", { name: /^Problems/ })).getByRole("button", { name: "Fix tests, Failed" })).toBeInTheDocument();
    expect(within(within(page).getByRole("region", { name: /^Queued/ })).getByRole("button", { name: "Update docs, Queued" })).toBeInTheDocument();
  });

  it("moves a card to another lane as the worker changes, in place", async () => {
    const { transport } = open();
    await screen.findByRole("button", { name: "Add paging, Running" });

    act(() => {
      transport.lastSubscription.push({
        type: "batch",
        ...batch({ cursor: 40, workers: [worker("w1", "o1", { title: "Add paging", position: 0, state: "succeeded", ended_at: 5_000, last_event_id: 40 })] }),
      });
    });

    const succeeded = await screen.findByRole("region", { name: /^Done/ });
    expect(await within(succeeded).findByRole("button", { name: "Add paging, Succeeded" })).toBeInTheDocument();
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
    expect(await screen.findByRole("button", { name: "Add paging, Running" })).toBeInTheDocument();
  });
});

describe("OrchestrationPage worker panel", () => {
  it("opens the panel of a card, and a second click on the same card closes it", async () => {
    const { user } = open();
    const card = await screen.findByRole("button", { name: "Add paging, Running" });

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
    await user.click(await screen.findByRole("button", { name: "Add paging, Running" }));
    await screen.findByRole("complementary", { name: "Add paging" });

    await user.click(screen.getByRole("button", { name: "Fix tests, Failed" }));
    expect(await screen.findByRole("complementary", { name: "Fix tests" })).toBeInTheDocument();
    expect(screen.getAllByRole("complementary")).toHaveLength(1);
  });

  it("closes with Escape and returns focus to the card that opened it", async () => {
    const { user } = open();
    const card = await screen.findByRole("button", { name: "Add paging, Running" });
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
    const card = await screen.findByRole("button", { name: "Add paging, Running" });
    await user.click(card);
    await user.click(await screen.findByRole("button", { name: "Close worker panel" }));
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(card).toHaveFocus();
  });

  it("does not close the panel when Escape closes a dialog inside it", async () => {
    const { user } = open();
    await user.click(await screen.findByRole("button", { name: "Add paging, Running" }));
    await user.click(await screen.findByRole("button", { name: "Cancel worker" }));
    expect(screen.getByRole("dialog")).toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("complementary", { name: "Add paging" })).toBeInTheDocument();
  });

  it("keeps the panel open while events arrive and rows update", async () => {
    const { user, transport } = open();
    await user.click(await screen.findByRole("button", { name: "Add paging, Running" }));
    expect(await screen.findByText("entry 1")).toBeInTheDocument();

    act(() => {
      transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 60, entries: [entry(60, "w1", 2)] }) });
    });
    expect(await screen.findByText("entry 2")).toBeInTheDocument();
    expect(screen.getByRole("complementary", { name: "Add paging" })).toBeInTheDocument();
  });
});
