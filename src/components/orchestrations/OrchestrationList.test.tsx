import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { FakeTransport } from "../../test/fakeTransport";
import { summary, zeroTotals } from "../../test/fixtures";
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

    expect(await screen.findByText("Your orchestrations will appear here.")).toBeInTheDocument();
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

  it("lists orchestrations newest first with state, worker counts and cost", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 3,
      items: [
        summary("old", {
          goal: "Older goal",
          created_at: 1000,
          state: "finished",
          worker_counts: { ...none, succeeded: 2, failed: 1 },
          totals: { ...zeroTotals, cost_usd: 1.5 },
        }),
        summary("new", {
          goal: "Newer goal",
          created_at: 2000,
          worker_counts: { ...none, running: 2, queued: 1 },
          totals: { ...zeroTotals, cost_usd: 0.0123, cost_is_estimate: true },
        }),
      ],
    });
    renderWithStore(<OrchestrationList />, transport);

    const rows = await screen.findAllByRole("button");
    expect(rows.map((row) => row.querySelector("[title]")?.textContent)).toEqual(["Newer goal", "Older goal"]);

    const [newer, older] = rows;
    expect(newer).toHaveTextContent("Running");
    expect(newer).toHaveTextContent("2 running, 1 queued");
    expect(newer).toHaveTextContent("Cost $0.0123 (est.)");
    expect(older).toHaveTextContent("Finished");
    expect(older).toHaveTextContent("2 succeeded, 1 failed");
    expect(older).toHaveTextContent("Cost $1.50");
  });

  it("marks partial and estimated costs and a missing repository", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 1,
      items: [
        summary("o1", {
          repo_missing: true,
          totals: { ...zeroTotals, cost_usd: 0.4, cost_is_estimate: true, cost_partial: true },
        }),
        summary("o2", { created_at: 0, totals: { ...zeroTotals, cost_usd: 0.2, cost_partial: true } }),
      ],
    });
    renderWithStore(<OrchestrationList />, transport);

    const [first, second] = await screen.findAllByRole("button");
    expect(first).toHaveTextContent("Cost $0.4000 (est., partial)");
    expect(first).toHaveTextContent("Repository missing");
    expect(second).toHaveTextContent("Cost $0.2000 (partial)");
    expect(second).not.toHaveTextContent("Repository missing");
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
