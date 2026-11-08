import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { FakeTransport } from "../test/fakeTransport";
import { summary, zeroTotals } from "../test/fixtures";
import { renderWithStore } from "../test/render";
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

describe("HomePage", () => {
  it("is a first-run empty state with one call to action and no illustration", async () => {
    const { user, store } = renderWithStore(<HomePage />);

    expect(await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" })).toBeInTheDocument();
    expect(document.querySelector("svg:not([aria-hidden])")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Start your first orchestration" }));
    expect(store.getState().view).toEqual({ kind: "new" });
  });

  it("lists the recent orchestrations with state words and cost, and opens one", async () => {
    const transport = new FakeTransport().on("list_orchestrations", {
      cursor: 2,
      items: [
        summary("a", { goal: "Alpha goal", created_at: 2, totals: { ...zeroTotals, cost_usd: 0.5 } }),
        summary("b", { goal: "Beta goal", created_at: 1, state: "finished" }),
      ],
    });
    const { user, store } = renderWithStore(<HomePage />, transport);

    expect(await screen.findByRole("heading", { level: 1, name: "Home" })).toBeInTheDocument();
    expect(screen.getByText("1 orchestration running")).toBeInTheDocument();
    const alpha = screen.getByRole("button", { name: /Alpha goal/ });
    expect(alpha).toHaveTextContent("Running");
    expect(alpha).toHaveTextContent("$0.5000");
    expect(screen.getByRole("button", { name: /Beta goal/ })).toHaveTextContent("Finished");

    await user.click(alpha);
    expect(store.getState().view).toEqual({ kind: "orchestration", id: "a" });
  });
});

describe("AppShell", () => {
  it("has the brand and New in the sidebar and no header strip", async () => {
    const { container } = shell(new FakeTransport().on("list_orchestrations", { cursor: 0, items: [] }));

    await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" });
    expect(container.querySelector("header")).toBeNull();
    const side = screen.getByRole("complementary", { name: "Orquestra" });
    expect(within(side).getByRole("button", { name: "Orquestra" })).toBeInTheDocument();
    expect(within(side).getByRole("button", { name: "New orchestration" })).toHaveTextContent("New");
  });

  it("marks Home and the New form as the current page, and the brand goes home", async () => {
    const { user, store } = shell(new FakeTransport().on("list_orchestrations", { cursor: 0, items: [] }));
    await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" });
    expect(screen.getByRole("button", { name: "Home" })).toHaveAttribute("aria-current", "page");

    await user.click(screen.getByRole("button", { name: "New orchestration" }));
    expect(screen.getByRole("button", { name: "New orchestration" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("button", { name: "Home" })).not.toHaveAttribute("aria-current");

    await user.click(screen.getByRole("button", { name: "Orquestra" }));
    expect(store.getState().view).toEqual({ kind: "home" });
  });
});
