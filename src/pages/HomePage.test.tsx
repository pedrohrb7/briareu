import { screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import symbolUrl from "../assets/brand/briareu-simbolo.svg";
import { FakeTransport } from "../test/fakeTransport";
import { appInfo, question, summary, zeroTotals } from "../test/fixtures";
import { detail, renderWithStore } from "../test/render";
import { AppShell } from "./AppShell";
import { HomePage } from "./HomePage";

function shell(transport: FakeTransport) {
  return renderWithStore(
    <AppShell>
      <HomePage />
    </AppShell>,
    transport,
  );
}

const none = { queued: 0, starting: 0, running: 0, waiting: 0, succeeded: 0, failed: 0, cancelled: 0, interrupted: 0 };

describe("HomePage, first run", () => {
  it("is the prototype's empty state: a title, one sentence and one call to action, no illustration", async () => {
    const { user, store } = renderWithStore(<HomePage />);

    expect(await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" })).toBeInTheDocument();
    expect(screen.getByText(/Give a goal to a leader agent, or write the subtasks yourself\. Nothing runs until you approve\./)).toBeInTheDocument();
    expect(document.querySelector("svg:not([aria-hidden])")).toBeNull();
    await user.click(screen.getByRole("button", { name: "New orchestration" }));
    expect(store.getState().view).toEqual({ kind: "new" });
  });

  it("lists what was found on this computer, from the tool check, and says what is missing", async () => {
    const transport = new FakeTransport()
      .on("list_orchestrations", { cursor: 0, items: [] })
      .on("app_info", appInfo({ tools: { git_version: "git version 2.47.0", claude_found: false, claude_version: null, sandbox: { kind: "available" } } }));
    renderWithStore(<HomePage />, transport);

    const found = await screen.findByRole("heading", { level: 2, name: "Found on this computer" });
    await screen.findByText("2.47.0");
    const section = found.parentElement as HTMLElement;
    expect(within(section).getByText("git")).toBeInTheDocument();
    expect(within(section).getByText("found")).toBeInTheDocument();
    expect(within(section).getByText("Claude Code")).toBeInTheDocument();
    expect(within(section).getByText("not found")).toBeInTheDocument();
    expect(screen.getByText("Everything stays on this computer.")).toBeInTheDocument();
  });
});

describe("HomePage", () => {
  it("lists the recent orchestrations with state words, cost and start, and opens one", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 2,
      items: [
        summary("a", { goal: "Alpha goal", created_at: Date.now(), totals: { ...zeroTotals, cost_usd: 0.5 } }),
        summary("b", { goal: "Beta goal", created_at: 1, state: "finished", worker_counts: { ...none, succeeded: 1 } }),
      ],
    });
    const { user, store } = renderWithStore(<HomePage />, transport);

    expect(await screen.findByRole("heading", { level: 1, name: "Home" })).toBeInTheDocument();
    expect(screen.getByText("1 orchestration running")).toBeInTheDocument();
    const alpha = screen.getByRole("button", { name: /Alpha goal/ });
    expect(alpha).toHaveTextContent("running");
    expect(alpha).toHaveTextContent("$0.50");
    expect(alpha).toHaveTextContent("manual");
    expect(alpha).toHaveTextContent(/started \d\d:\d\d/);
    expect(screen.getByRole("button", { name: /Beta goal/ })).toHaveTextContent("finished");

    await user.click(alpha);
    expect(store.getState().view).toEqual({ kind: "orchestration", id: "a" });
  });

  it("puts what needs the user first, and says how many orchestrations wait", async () => {
    const waiting = { plan_version: null, questions: ["q1"], review: null, leader_action: null, notices: 0 };
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 2,
      items: [
        summary("a", { goal: "Alpha goal", created_at: 2, mode: "leader", stage: "running", needs_user: waiting }),
        summary("b", { goal: "Beta goal", created_at: 1 }),
      ],
    });
    // Home is not subscribed to "a": it fetches its rows once to show the question.
    const alpha = summary("a", { goal: "Alpha goal", created_at: 2, mode: "leader", stage: "running", needs_user: waiting });
    transport.on("get_orchestration", {
      ...detail("a", "Alpha goal"),
      summary: alpha,
      questions: [
        question("a", "q1", {
          asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Export button" },
          question: "Should the export include archived sales?",
          created_at: Date.now() - 3 * 60_000,
        }),
      ],
    });
    const { user, store } = renderWithStore(<HomePage />, transport);

    expect(await screen.findByText("1 needs you")).toBeInTheDocument();
    const needs = screen.getByRole("heading", { level: 2, name: /^Needs you/ }).parentElement as HTMLElement;
    expect(await within(needs).findByText("Should the export include archived sales?")).toBeInTheDocument();
    expect(needs).toHaveTextContent(/Export button asks\s*\u00b7 Alpha goal/);
    expect(within(needs).getByText("waiting 3 min")).toBeInTheDocument();
    expect(transport.callsTo("get_orchestration")[0]).toEqual({ method: "get_orchestration", params: { id: "a" } });
    await user.click(within(needs).getByRole("button", { name: "Answer" }));
    expect(store.getState().view).toEqual({ kind: "orchestration", id: "a" });
    expect(within(screen.getByRole("button", { name: /Alpha goal.*question waiting/ })).getByText("question waiting")).toBeInTheDocument();
  });

  it("brings an interrupted leader back from Home, without opening the orchestration", async () => {
    const resume = { plan_version: null, questions: [], review: null, leader_action: "resume" as const, notices: 0 };
    const alpha = summary("a", { goal: "Alpha goal", created_at: 2, mode: "leader", stage: "interrupted", needs_user: resume });
    const transport = new FakeTransport()
      .on("list_orchestrations", { cursor: 2, items: [alpha] })
      .on("get_orchestration", { ...detail("a", "Alpha goal"), summary: alpha })
      .on("restart_leader", { ...detail("a", "Alpha goal"), summary: { ...alpha, stage: "running", needs_user: { ...resume, leader_action: null, notices: 0 } } });
    const { user, store } = renderWithStore(<HomePage />, transport);
    const needs = (await screen.findByRole("heading", { level: 2, name: /^Needs you/ })).parentElement as HTMLElement;
    expect(needs).toHaveTextContent("Interrupted when the app closed");
    await user.click(within(needs).getByRole("button", { name: "Resume" }));
    expect(transport.callsTo("restart_leader")).toEqual([{ method: "restart_leader", params: { orchestration_id: "a" } }]);
    expect(store.getState().view).toEqual({ kind: "home" });
  });

  it("agrees the count of orchestrations that need you, and formats it", async () => {
    const waiting = { plan_version: 1, questions: [], review: null, leader_action: null, notices: 0 };
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 2,
      items: [
        summary("a", { goal: "Alpha goal", created_at: 2, mode: "leader", stage: "awaiting_approval", needs_user: waiting }),
        summary("b", { goal: "Beta goal", created_at: 1, mode: "leader", stage: "awaiting_approval", needs_user: waiting }),
      ],
    });
    renderWithStore(<HomePage />, transport);
    expect(await screen.findByText("2 need you")).toBeInTheDocument();
  });

  it("draws a cost plain and says in a tooltip when it is not final", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 2,
      items: [
        summary("a", { goal: "Alpha goal", created_at: 2, totals: { ...zeroTotals, cost_usd: 0.43, cost_is_estimate: true } }),
        summary("b", { goal: "Beta goal", created_at: 1, totals: { ...zeroTotals, cost_usd: 0.1 } }),
      ],
    });
    renderWithStore(<HomePage />, transport);
    expect(await screen.findByText("$0.43")).toHaveAttribute("title", expect.stringMatching(/estimate/));
    expect(screen.getByText("$0.10")).not.toHaveAttribute("title");
    expect(screen.queryByText(/est\./)).toBeNull();
  });

  it("marks a manual orchestration with the mode chip", async () => {
    const transport = new FakeTransport().on("list_orchestrations", { cursor: 1, items: [summary("a", { goal: "Alpha goal" })] });
    renderWithStore(<HomePage />, transport);
    expect(await screen.findByText("manual")).toBeInTheDocument();
  });

  it("starts a leader orchestration or one written by hand from Start", async () => {
    const transport = new FakeTransport().on("list_orchestrations", { cursor: 1, items: [summary("a")] });
    const { user, store } = renderWithStore(<HomePage />, transport);

    await user.click(await screen.findByRole("button", { name: "New orchestration" }));
    expect(store.getState().view).toEqual({ kind: "new" });
    store.selectView({ kind: "home" });
    await user.click(screen.getByRole("button", { name: "Write the subtasks myself" }));
    expect(store.getState().view).toEqual({ kind: "new", mode: "manual" });
  });

  it("leaves out the usage and agent CLI panels, which the product does not have yet", async () => {
    const transport = new FakeTransport().on("list_orchestrations", { cursor: 1, items: [summary("a")] });
    renderWithStore(<HomePage />, transport);
    await screen.findByRole("heading", { level: 1, name: "Home" });
    expect(screen.queryByText("Last 7 days")).toBeNull();
    expect(screen.queryByText("Agent CLIs")).toBeNull();
  });
});

describe("AppShell", () => {
  it("has the brand and New in the sidebar and no header strip", async () => {
    const { container } = shell(new FakeTransport().on("list_orchestrations", { cursor: 0, items: [] }));

    await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" });
    expect(container.querySelector("header")).toBeNull();
    const side = screen.getByRole("complementary", { name: "Briareu" });
    expect(within(side).getByRole("button", { name: "New orchestration" })).toHaveTextContent("New");
  });

  it("shows the brand symbol alone, named Briareu, as the button to Home (rule 2)", async () => {
    shell(new FakeTransport().on("list_orchestrations", { cursor: 0, items: [] }));
    await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" });

    const brand = within(screen.getByRole("complementary", { name: "Briareu" })).getByRole("button", { name: "Briareu" });
    const symbol = brand.querySelector("img");
    expect(symbol).toHaveAttribute("src", symbolUrl);
    expect(symbol).toHaveAttribute("alt", "");
    expect(brand).toHaveTextContent(/^$/);
  });

  it("marks Home and the New form as the current page, and the brand goes home", async () => {
    const { user, store } = shell(new FakeTransport().on("list_orchestrations", { cursor: 0, items: [] }));
    await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" });
    const side = within(screen.getByRole("complementary", { name: "Briareu" }));
    expect(side.getByRole("button", { name: "Home" })).toHaveAttribute("aria-current", "page");

    await user.click(side.getByRole("button", { name: "New orchestration" }));
    expect(side.getByRole("button", { name: "New orchestration" })).toHaveAttribute("aria-current", "page");
    expect(side.getByRole("button", { name: "Home" })).not.toHaveAttribute("aria-current");

    await user.click(side.getByRole("button", { name: "Briareu" }));
    expect(store.getState().view).toEqual({ kind: "home" });
  });

  it("ends the sidebar with a line of how many workers run, and leaves it out when none do", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 2,
      items: [
        summary("a", { created_at: 2, worker_counts: { ...none, running: 2, starting: 1, queued: 3 } }),
        summary("b", { created_at: 1, worker_counts: { ...none, running: 1 } }),
      ],
    });
    shell(transport);
    expect(await screen.findByText("4 workers running")).toBeInTheDocument();
  });

  it("says one worker in the singular and shows no line at all for none", async () => {
    const one = new FakeTransport().on("list_orchestrations", { cursor: 1, items: [summary("a", { worker_counts: { ...none, running: 1 } })] });
    const { unmount } = shell(one);
    expect(await screen.findByText("1 worker running")).toBeInTheDocument();
    unmount();

    const idle = new FakeTransport().on("list_orchestrations", { cursor: 1, items: [summary("a", { worker_counts: { ...none, succeeded: 1 } })] });
    shell(idle);
    await screen.findByRole("heading", { level: 1, name: "Home" });
    expect(screen.queryByText(/workers? running/)).toBeNull();
  });

  it("has a Settings row at the bottom that opens Settings and shows as current there (rule 21)", async () => {
    const { user, store } = shell(new FakeTransport().on("list_orchestrations", { cursor: 0, items: [] }));
    await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" });
    const side = within(screen.getByRole("complementary", { name: "Briareu" }));
    const settings = side.getByRole("button", { name: "Settings" });
    expect(settings).toHaveAttribute("aria-keyshortcuts", "Control+Comma");

    await user.click(settings);
    expect(store.getState().view).toEqual({ kind: "settings" });
    expect(settings).toHaveAttribute("aria-current", "page");
    expect(side.getByRole("button", { name: "Home" })).not.toHaveAttribute("aria-current");
  });

  it("opens Settings with Ctrl+comma, and not while a dialog is open (rule 21)", async () => {
    const { user, store } = shell(new FakeTransport().on("list_orchestrations", { cursor: 0, items: [] }));
    await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" });

    const modal = document.body.appendChild(document.createElement("div"));
    modal.setAttribute("aria-modal", "true");
    await user.keyboard("{Control>},{/Control}");
    expect(store.getState().view).toEqual({ kind: "home" });
    modal.remove();

    await user.keyboard("{Meta>},{/Meta}");
    expect(store.getState().view).toEqual({ kind: "home" });
    await user.keyboard("{Control>},{/Control}");
    expect(store.getState().view).toEqual({ kind: "settings" });
  });

  it("uses Cmd+comma on macOS (rule 21)", async () => {
    const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0)");
    try {
      const { user, store } = shell(new FakeTransport().on("list_orchestrations", { cursor: 0, items: [] }));
      await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" });
      expect(screen.getByRole("button", { name: "Settings" })).toHaveAttribute("aria-keyshortcuts", "Meta+Comma");

      await user.keyboard("{Control>},{/Control}");
      expect(store.getState().view).toEqual({ kind: "home" });
      await user.keyboard("{Meta>},{/Meta}");
      expect(store.getState().view).toEqual({ kind: "settings" });
    } finally {
      agent.mockRestore();
    }
  });
});
