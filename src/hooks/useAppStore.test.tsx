import { Profiler } from "react";
import { act, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { createAppStore, selectOrchestrationList } from "../lib/appStore";
import { FakeTransport } from "../test/fakeTransport";
import { summary } from "../test/fixtures";
import { AppStoreProvider } from "./AppStoreProvider";
import { shallowArrayEqual, useAppStore } from "./useAppStore";

function Goals() {
  const items = useAppStore(selectOrchestrationList, shallowArrayEqual);
  return <p>{items.map((item) => item.goal).join(",") || "none"}</p>;
}

describe("useAppStore", () => {
  it("re-renders on a changed selection only, even when the selector builds a new array", async () => {
    const transport = new FakeTransport().on("list_orchestrations", { cursor: 5, items: [summary("o1")] });
    const store = createAppStore(transport);
    let renders = 0;
    render(
      <AppStoreProvider store={store}>
        <Profiler
          id="goals"
          onRender={() => {
            renders += 1;
          }}
        >
          <Goals />
        </Profiler>
      </AppStoreProvider>,
    );
    await screen.findByText("goal of o1");
    await expect.poll(() => transport.subscriptions.length).toBe(1);
    const before = renders;

    // An unrelated change (the cursor) does not re-render this component.
    await act(async () => {
      transport.lastSubscription.push({ type: "caught_up", cursor: 9 });
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    expect(store.getState().cursor).toBe(9);
    expect(renders).toBe(before);
  });
});
