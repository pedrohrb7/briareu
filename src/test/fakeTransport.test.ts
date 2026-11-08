import { describe, expect, it } from "vitest";

import { FakeTransport } from "./fakeTransport";

describe("FakeTransport.notifyUser", () => {
  it("records the notifications in order", async () => {
    const transport = new FakeTransport();
    await transport.notifyUser("Plan ready", "Review it");
    await transport.notifyUser("Question", "");
    expect(transport.notifications).toEqual([
      { title: "Plan ready", body: "Review it" },
      { title: "Question", body: "" },
    ]);
    expect(transport.log).toEqual(["notify", "notify"]);
  });
});
