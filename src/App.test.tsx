import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { App } from "./App";
import { createAppStore } from "./lib/appStore";
import { ApiCallError } from "./lib/transport";
import { FakeTransport } from "./test/fakeTransport";
import { leaderMessage, summary } from "./test/fixtures";
import { detail, readyTransport } from "./test/render";

describe("App", () => {
  it("shows the brand and the empty state when there are no orchestrations", async () => {
    render(<App store={createAppStore(readyTransport())} />);

    expect(screen.getByRole("button", { name: "Briareu" })).toBeInTheDocument();
    expect(
      await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" }),
    ).toBeInTheDocument();
    expect(screen.getByText("None yet")).toBeInTheDocument();
  });

  it("starts the store on mount and stops it on unmount", async () => {
    const transport = readyTransport();
    const { unmount } = render(<App store={createAppStore(transport)} />);

    await screen.findByRole("button", { name: "Briareu" });
    await expect.poll(() => transport.subscriptions.length).toBe(1);
    expect(transport.lastSubscription.request).toEqual({ from: 0, entries: { scope: "none" } });

    unmount();
    expect(transport.lastSubscription.stopped).toBe(true);
  });

  it("opens the form from the sidebar and from the empty state", async () => {
    const user = userEvent.setup();
    render(<App store={createAppStore(readyTransport())} />);

    await user.click(within(await screen.findByRole("main")).getByRole("button", { name: "New orchestration" }));
    expect(screen.getByRole("heading", { level: 1, name: "New orchestration" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Home" }));
    expect(await screen.findByRole("heading", { level: 1, name: "No orchestrations yet" })).toBeInTheDocument();

    await user.click(within(screen.getByRole("complementary")).getByRole("button", { name: "New orchestration" }));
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
    expect(within(page).getByText("main@0123456")).toBeInTheDocument();
    expect(within(page).getByRole("group", { name: "Workers by state" })).toBeInTheDocument();
  });
});

describe("the message box of each orchestration", () => {
  function twoLeaders() {
    const leader = { mode: "leader", stage: "running" } as const;
    const one = summary("o1", { ...leader, goal: "First goal" });
    const two = summary("o2", { ...leader, goal: "Second goal" });
    return new FakeTransport()
      .on("list_orchestrations", { cursor: 1, items: [one, two] })
      .on("get_orchestration", (request) => {
        const base = detail(request.params.id);
        return { ...base, summary: request.params.id === "o1" ? one : two };
      });
  }
  const box = () => screen.getByRole("textbox", { name: "Message the leader" });
  const open = async (user: ReturnType<typeof userEvent.setup>, goal: RegExp) => {
    await user.click(within(await screen.findByRole("navigation", { name: "Orchestrations" })).getByRole("button", { name: goal }));
    await screen.findByRole("region", { name: goal });
  };

  it("keeps the draft of each orchestration when switching, and sends to the one it was typed in", async () => {
    const user = userEvent.setup();
    const transport = twoLeaders().on("send_leader_message", (request) => leaderMessage(request.params.orchestration_id, 1, { text: request.params.text }));
    render(<App store={createAppStore(transport)} />);

    await open(user, /First goal/);
    await user.type(box(), "for the first");
    await open(user, /Second goal/);
    expect(box()).toHaveValue("");
    // Enter in the second box sends nothing: it is empty, whatever the first one holds.
    await user.type(box(), "{Enter}");
    expect(transport.callsTo("send_leader_message")).toHaveLength(0);
    await user.type(box(), "for the second");

    await open(user, /First goal/);
    expect(box()).toHaveValue("for the first");
    await open(user, /Second goal/);
    expect(box()).toHaveValue("for the second");
    await user.type(box(), "{Enter}");
    expect(transport.callsTo("send_leader_message")).toEqual([
      { method: "send_leader_message", params: { orchestration_id: "o2", text: "for the second" } },
    ]);
  });

  it("keeps a send in flight with the orchestration that sent it", async () => {
    const user = userEvent.setup();
    let release: () => void = () => undefined;
    const transport = twoLeaders().on(
      "send_leader_message",
      () =>
        new Promise((_, reject) => {
          release = () => {
            reject(new ApiCallError({ code: "conflict", message: "the orchestration ended", fields: [], details: null }));
          };
        }),
    );
    render(<App store={createAppStore(transport)} />);

    await open(user, /First goal/);
    await user.type(box(), "for the first{Enter}");
    await open(user, /Second goal/);
    expect(screen.getByRole("button", { name: "Send to the leader" })).toBeDisabled();
    expect(box()).toHaveValue("");
    release();
    await expect.poll(() => transport.callsTo("send_leader_message")).toHaveLength(1);
    // The failure is o1's: nothing under o2, and o1 shows it with its text when we are back.
    await new Promise((resolve) => setImmediate(resolve));
    expect(screen.queryByRole("alert")).toBeNull();
    await open(user, /First goal/);
    expect(await screen.findByRole("alert")).toHaveTextContent("the orchestration ended");
    expect(box()).toHaveValue("for the first");
  });

  it("clears the draft of the sender when its send succeeds after switching away", async () => {
    const user = userEvent.setup();
    let release: () => void = () => undefined;
    const transport = twoLeaders().on(
      "send_leader_message",
      (request) =>
        new Promise((resolve) => {
          release = () => {
            resolve(leaderMessage(request.params.orchestration_id, 1, { text: request.params.text }));
          };
        }),
    );
    render(<App store={createAppStore(transport)} />);

    await open(user, /First goal/);
    await user.type(box(), "for the first{Enter}");
    await open(user, /Second goal/);
    await user.type(box(), "for the second");
    release();
    await new Promise((resolve) => setImmediate(resolve));
    expect(box()).toHaveValue("for the second");
    await open(user, /First goal/);
    expect(box()).toHaveValue("");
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
