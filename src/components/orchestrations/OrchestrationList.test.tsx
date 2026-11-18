import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { FakeTransport } from "../../test/fakeTransport";
import { summary } from "../../test/fixtures";
import { detail, renderWithStore } from "../../test/render";
import { OrchestrationList } from "./OrchestrationList";

const none = { queued: 0, starting: 0, running: 0, waiting: 0, succeeded: 0, failed: 0, cancelled: 0, interrupted: 0 };

describe("OrchestrationList", () => {
  it("shows a skeleton while the list loads", () => {
    const transport = new FakeTransport().on("list_orchestrations", () => new Promise(() => undefined));
    renderWithStore(<OrchestrationList />, transport);

    const loading = screen.getByRole("status", { name: "Loading orchestrations" });
    expect(loading).toHaveAttribute("aria-busy", "true");
  });

  it("says so when there are no orchestrations", async () => {
    renderWithStore(<OrchestrationList />);

    expect(await screen.findByText("None yet")).toBeInTheDocument();
    expect(screen.queryByRole("navigation")).not.toBeInTheDocument();
  });

  it("shows the error and the reason, and retries", async () => {
    let attempts = 0;
    const transport = new FakeTransport().on("list_orchestrations", () => {
      attempts += 1;
      if (attempts === 1) {
        throw new Error("database is locked");
      }
      return { cursor: 0, items: [summary("o1", { goal: "Ship it" })] };
    });
    const { user } = renderWithStore(<OrchestrationList />, transport);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not load orchestrations.");
    expect(alert).toHaveTextContent("database is locked");

    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("button", { name: /Ship it/ })).toBeInTheDocument();
  });

  it("lists orchestrations newest first, one line each: the goal, with the state said for assistive technology", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 3,
      items: [
        summary("old", { goal: "Older goal", created_at: 1000, state: "finished", worker_counts: { ...none, succeeded: 2, failed: 1 } }),
        summary("new", { goal: "Newer goal", created_at: 2000, worker_counts: { ...none, running: 2, queued: 1 } }),
      ],
    });
    renderWithStore(<OrchestrationList />, transport);

    const rows = await screen.findAllByRole("button");
    expect(rows.map((row) => row.querySelector("[title]")?.textContent)).toEqual(["Newer goal", "Older goal"]);
    const [newer, older] = rows;
    expect(newer).toHaveAccessibleName("Newer goal Status: running.");
    expect(older).toHaveAccessibleName("Older goal Status: finished.");
    // Nothing else of phase 1's second line: no counts, no cost.
    expect(newer).not.toHaveTextContent(/queued|\$/);
  });

  it("shows how many items wait for the user, as a count after the goal, in leader mode", async () => {
    const waiting = { plan_version: null, questions: ["q1", "q2"], review: null, leader_action: null, notices: 0 };
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 1,
      items: [summary("o1", { goal: "Ship it", mode: "leader", stage: "running", needs_user: waiting })],
    });
    renderWithStore(<OrchestrationList />, transport);

    const row = await screen.findByRole("button", { name: /Ship it/ });
    expect(row).toHaveAccessibleName("Ship it Status: question waiting. 2 items need you.");
    expect(row).toHaveTextContent("2");
  });

  it("says a completed orchestration is not merged yet, as completed.html's sidebar does", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 1,
      items: [summary("o1", { goal: "Ship it", mode: "leader", stage: "completed", base_ref: "main", merge: null })],
    });
    renderWithStore(<OrchestrationList />, transport);
    const row = await screen.findByRole("button", { name: /Ship it/ });
    expect(row).toHaveAccessibleName("Ship it Status: completed. not merged");
  });

  it("says a missing repository for assistive technology", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 1,
      items: [summary("o1", { goal: "Gone", repo_missing: true })],
    });
    renderWithStore(<OrchestrationList />, transport);
    expect(await screen.findByRole("button", { name: /Gone.*The repository is missing\./ })).toBeInTheDocument();
  });

  it("opens the orchestration that is selected and marks it", async () => {
    const items = [summary("a", { goal: "Alpha", created_at: 2 }), summary("b", { goal: "Beta", created_at: 1 })];
    const transport = new FakeTransport()
      .on("list_orchestrations", { cursor: 2, items })
      .on("get_orchestration", (request) => ({
        ...detail(request.params.id),
        summary: items.find((item) => item.id === request.params.id) ?? summary("none"),
      }));
    const { user, store } = renderWithStore(<OrchestrationList />, transport);

    await user.click(await screen.findByRole("button", { name: /Beta/ }));

    expect(store.getState().view).toEqual({ kind: "orchestration", id: "b" });
    expect(screen.getByRole("button", { name: /Beta/ })).toHaveAttribute("aria-current", "true");
    expect(screen.getByRole("button", { name: /Alpha/ })).not.toHaveAttribute("aria-current");
  });
});

describe("OrchestrationList, agent configuration", () => {
  it("says for assistive technology which roles load the user's configuration, and nothing for isolated", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 4,
      items: [
        summary("a", { goal: "Alpha", created_at: 4, mode: "leader", stage: "running", config: { leader: "mine", workers: "isolated" } }),
        summary("b", { goal: "Beta", created_at: 3, mode: "leader", stage: "running", config: { leader: "isolated", workers: "mine" } }),
        summary("c", { goal: "Gamma", created_at: 2, mode: "leader", stage: "running", config: { leader: "mine", workers: "mine" } }),
        summary("d", { goal: "Delta", created_at: 1, config: { leader: null, workers: "mine" } }),
        summary("e", { goal: "Epsilon", created_at: 0, config: { leader: null, workers: "isolated" } }),
      ],
    });
    renderWithStore(<OrchestrationList />, transport);

    expect(await screen.findByRole("button", { name: /Alpha/ })).toHaveAccessibleName(
      "Alpha Status: running. Leader: your configuration \u00b7 Workers: isolated",
    );
    expect(screen.getByRole("button", { name: /Beta/ })).toHaveAccessibleName("Beta Status: running. Leader: isolated \u00b7 Workers: your configuration");
    expect(screen.getByRole("button", { name: /Gamma/ })).toHaveAccessibleName(
      "Gamma Status: running. Leader: your configuration \u00b7 Workers: your configuration",
    );
    expect(screen.getByRole("button", { name: /Delta/ })).toHaveAccessibleName("Delta Status: running. Workers: your configuration");
    expect(screen.getByRole("button", { name: /Epsilon/ })).toHaveAccessibleName("Epsilon Status: running.");
    // Nothing changes on screen: the sentence is visually hidden.
    expect(screen.getByText("Workers: your configuration")).toHaveClass("visually-hidden");
  });
});

