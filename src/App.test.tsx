import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { App } from "./App";
import { createAppStore } from "./lib/appStore";
import { FakeTransport } from "./test/fakeTransport";

describe("App", () => {
  it("shows the brand and the empty state when there are no orchestrations", () => {
    render(<App store={createAppStore(new FakeTransport())} />);

    expect(screen.getByText("Orquestra")).toBeInTheDocument();
    expect(
      screen.getByRole("heading", { level: 1, name: "No orchestrations yet" }),
    ).toBeInTheDocument();
  });

  it("starts the store on mount and stops it on unmount", async () => {
    const transport = new FakeTransport().on("list_orchestrations", { cursor: 0, items: [] });
    const { unmount } = render(<App store={createAppStore(transport)} />);

    await screen.findByText("Orquestra");
    await expect.poll(() => transport.subscriptions.length).toBe(1);
    expect(transport.lastSubscription.request).toEqual({ from: 0, entries: { scope: "none" } });

    unmount();
    expect(transport.lastSubscription.stopped).toBe(true);
  });
});
