import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { App } from "./App";
import { createAppStore } from "./lib/appStore";
import { FakeTransport } from "./test/fakeTransport";
import { detail, readyTransport } from "./test/render";

describe("App", () => {
  it("shows the brand and the empty state when there are no orchestrations", async () => {
    render(<App store={createAppStore(readyTransport())} />);

    expect(screen.getByText("Orquestra")).toBeInTheDocument();
    expect(
      await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" }),
    ).toBeInTheDocument();
    expect(screen.getByText("Your orchestrations will appear here.")).toBeInTheDocument();
  });

  it("starts the store on mount and stops it on unmount", async () => {
    const transport = readyTransport();
    const { unmount } = render(<App store={createAppStore(transport)} />);

    await screen.findByText("Orquestra");
    await expect.poll(() => transport.subscriptions.length).toBe(1);
    expect(transport.lastSubscription.request).toEqual({ from: 0, entries: { scope: "none" } });

    unmount();
    expect(transport.lastSubscription.stopped).toBe(true);
  });

  it("opens the form from the sidebar and from the empty state", async () => {
    const user = userEvent.setup();
    render(<App store={createAppStore(readyTransport())} />);

    await user.click(await screen.findByRole("button", { name: "Start your first orchestration" }));
    expect(screen.getByRole("heading", { level: 1, name: "New orchestration" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "New orchestration" }));
    expect(screen.getByRole("heading", { level: 1, name: "New orchestration" })).toBeInTheDocument();
  });

  it("opens an orchestration from the list and shows its goal, state and totals", async () => {
    const user = userEvent.setup();
    const transport = new FakeTransport()
      .on("list_orchestrations", { cursor: 1, items: [detail("o1", "Fix the login bug").summary] })
      .on("get_orchestration", detail("o1", "Fix the login bug"));
    render(<App store={createAppStore(transport)} />);

    expect(await screen.findByRole("heading", { level: 1, name: "Home" })).toBeInTheDocument();
    await user.click(
      within(await screen.findByRole("navigation", { name: "Orchestrations" })).getByRole("button", { name: /Fix the login bug/ }),
    );

    const page = await screen.findByRole("region", { name: "Fix the login bug" });
    expect(within(page).getAllByText("Running").length).toBeGreaterThan(0); // the state words
    expect(within(page).getByText("0123456 on main")).toBeInTheDocument();
    expect(within(page).getByRole("group", { name: "Workers by state" })).toBeInTheDocument();
  });
});

describe("connection banner", () => {
  it("shows while connecting and goes away once connected", async () => {
    let release: () => void = () => undefined;
    const transport = new FakeTransport().on(
      "list_orchestrations",
      () =>
        new Promise((resolve) => {
          release = () => {
            resolve({ cursor: 0, items: [] });
          };
        }),
    );
    render(<App store={createAppStore(transport)} />);

    expect(await screen.findByText("Connecting to the core...")).toBeInTheDocument();
    release();
    await expect.poll(() => screen.queryByText("Connecting to the core...")).toBeNull();
  });

  it("shows the reason on error and retries on demand", async () => {
    const user = userEvent.setup();
    let attempts = 0;
    const transport = new FakeTransport().on("list_orchestrations", () => {
      attempts += 1;
      if (attempts === 1) {
        throw new Error("core is down");
      }
      return { cursor: 0, items: [] };
    });
    // A long backoff: only the button can trigger the second attempt.
    const store = createAppStore(transport, { backoff: () => 60_000 });
    render(<App store={store} />);

    const banner = await screen.findByText("Cannot reach the core. Trying again automatically.");
    expect(banner.closest("[role=alert]")).toHaveTextContent("core is down");

    await user.click(screen.getByRole("button", { name: "Retry now" }));
    await expect.poll(() => screen.queryByText(/Cannot reach the core/)).toBeNull();
    expect(attempts).toBe(2);
    expect(await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" })).toBeInTheDocument();
  });
});
