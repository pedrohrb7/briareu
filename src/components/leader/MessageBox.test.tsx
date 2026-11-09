import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { LeaderMessageView } from "../../bindings/LeaderMessageView";
import { leaderMessage } from "../../test/fixtures";
import { readyTransport, renderWithStore } from "../../test/render";
import { MessageBox } from "./MessageBox";

function show(messages: LeaderMessageView[] = [], leaderStopped = false, transport = readyTransport()) {
  return renderWithStore(<MessageBox orchestrationId="o1" messages={messages} leaderStopped={leaderStopped} />, transport);
}

const sent = (text: string) => leaderMessage("o1", 1, { text, created_at: 5 });

describe("MessageBox", () => {
  it("is a labelled form whose send button waits for some text", async () => {
    const { user } = show();
    const send = screen.getByRole("button", { name: "Send to the leader" });
    expect(send).toBeDisabled();
    await user.type(screen.getByRole("textbox", { name: "Message the leader" }), "Use SalesQuery");
    expect(send).toBeEnabled();
  });

  it("sends the trimmed message, clears the box and keeps it for the next one", async () => {
    const transport = readyTransport().on("send_leader_message", sent("Use SalesQuery"));
    const { user } = show([], false, transport);
    const box = screen.getByRole("textbox", { name: "Message the leader" });
    await user.type(box, "  Use SalesQuery  ");
    await user.click(screen.getByRole("button", { name: "Send to the leader" }));

    expect(transport.callsTo("send_leader_message")[0]).toEqual({
      method: "send_leader_message",
      params: { orchestration_id: "o1", text: "Use SalesQuery" },
    });
    await expect.poll(() => (box as HTMLInputElement).value).toBe("");
  });

  it("sends with Enter and with Ctrl+Enter", async () => {
    const transport = readyTransport().on("send_leader_message", sent("a"));
    const { user } = show([], false, transport);
    await user.type(screen.getByRole("textbox", { name: "Message the leader" }), "one{Enter}");
    await expect.poll(() => transport.callsTo("send_leader_message")).toHaveLength(1);
    await user.type(screen.getByRole("textbox", { name: "Message the leader" }), "two{Control>}{Enter}{/Control}");
    await expect.poll(() => transport.callsTo("send_leader_message")).toHaveLength(2);
  });

  it("does not send twice while one send is in flight", async () => {
    let release: () => void = () => undefined;
    const transport = readyTransport().on(
      "send_leader_message",
      () =>
        new Promise((resolve) => {
          release = () => {
            resolve(sent("x"));
          };
        }),
    );
    const { user } = show([], false, transport);
    await user.type(screen.getByRole("textbox", { name: "Message the leader" }), "x{Enter}{Enter}");
    expect(transport.callsTo("send_leader_message")).toHaveLength(1);
    release();
  });

  it("keeps the text and says why when the message could not be sent", async () => {
    const transport = readyTransport().fail("send_leader_message", { code: "conflict", message: "the orchestration ended" });
    const { user } = show([], false, transport);
    const box = screen.getByRole("textbox", { name: "Message the leader" });
    await user.type(box, "hello{Enter}");
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not send the message.");
    expect(alert).toHaveTextContent("the orchestration ended");
    expect((box as HTMLInputElement).value).toBe("hello");
    expect(box).toHaveAccessibleDescription(/the orchestration ended/);
  });

  it("does not send a message longer than the limit", async () => {
    const { user } = show();
    const box = screen.getByRole("textbox", { name: "Message the leader" });
    await user.click(box);
    await user.paste("x".repeat(20_001));
    expect(screen.getByRole("button", { name: "Send to the leader" })).toBeDisabled();
    expect(box).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByText("The message is too long: at most 20,000 characters.")).toBeVisible();
    expect(box).toHaveAccessibleDescription("The message is too long: at most 20,000 characters.");
  });

  it("shows a message the leader has not read yet with its delivery state", () => {
    show([
      leaderMessage("o1", 1, { text: "Waiting one", delivered_at: null }),
      leaderMessage("o1", 2, { text: "Delivered one", delivered_at: 10, settled_at: null }),
    ]);
    const list = screen.getByRole("list", { name: "Messages to the leader" });
    expect(list).toHaveTextContent("Waiting one");
    expect(list).toHaveTextContent("waiting for the leader");
    expect(list).toHaveTextContent("Delivered one");
    expect(list).toHaveTextContent(/delivered \d\d:\d\d/);
  });

  it("says a message waits because the leader is stopped, as states.html draws it", () => {
    show([leaderMessage("o1", 1, { text: "The CSV must open in Excel", delivered_at: null })], true);
    expect(screen.getByText("waiting, the leader is stopped")).toBeInTheDocument();
  });

  it("leaves a read message to Activity", () => {
    show([leaderMessage("o1", 1, { text: "Already read", delivered_at: 10, settled_at: 11 })]);
    expect(screen.queryByText("Already read")).toBeNull();
    expect(screen.queryByRole("list")).toBeNull();
  });
});
