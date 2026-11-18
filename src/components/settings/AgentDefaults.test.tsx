import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { renderWithStore } from "../../test/render";
import { appInfo } from "../../test/fixtures";
import type { AppInfo } from "../../bindings/AppInfo";
import { AgentDefaults } from "./AgentDefaults";

async function setup(defaults: AppInfo["agent_defaults"] = { leader: "isolated", workers: "isolated" }) {
  const rendered = renderWithStore(<AgentDefaults />);
  rendered.transport.on("app_info", appInfo({ agent_defaults: defaults }));
  await rendered.store.refreshAppInfo();
  return rendered;
}

const group = (name: string) => screen.getByRole("radiogroup", { name });
const checked = (name: string) =>
  within(group(name))
    .getAllByRole("radio")
    .filter((radio) => radio.getAttribute("aria-checked") === "true")
    .map((radio) => radio.textContent);

describe("AgentDefaults", () => {
  it("reads the stored defaults, Isolated at first", async () => {
    await setup();
    expect(screen.getByRole("region", { name: "Agents" })).toBeInTheDocument();
    expect(checked("Leader")).toEqual(["Isolated"]);
    expect(checked("Workers")).toEqual(["Isolated"]);
    expect(screen.getByText("New orchestrations start from these. You can change them on the form.")).toBeInTheDocument();
  });

  it("reads defaults that differ per role", async () => {
    await setup({ leader: "isolated", workers: "mine" });
    expect(checked("Leader")).toEqual(["Isolated"]);
    expect(checked("Workers")).toEqual(["Mine"]);
  });

  it("saves a change at once, keeping the other role, with no Save button", async () => {
    const { user, transport, store } = await setup();
    transport.on("set_agent_defaults", (request) => request.params);

    await user.click(within(group("Workers")).getByRole("radio", { name: "Mine" }));

    expect(transport.callsTo("set_agent_defaults")).toEqual([
      { method: "set_agent_defaults", params: { leader: "isolated", workers: "mine" } },
    ]);
    await waitFor(() => {
      expect(store.getState().appInfo?.agent_defaults).toEqual({ leader: "isolated", workers: "mine" });
    });
    expect(checked("Workers")).toEqual(["Mine"]);
    expect(screen.queryByRole("button", { name: /save/i })).toBeNull();
  });

  it("shows the choice while it saves", async () => {
    const { user, transport } = await setup();
    let release: () => void = () => undefined;
    transport.on("set_agent_defaults", async (request) => {
      await new Promise<void>((resolve) => {
        release = resolve;
      });
      return request.params;
    });

    await user.click(within(group("Leader")).getByRole("radio", { name: "Mine" }));

    expect(checked("Leader")).toEqual(["Mine"]);
    release();
    await waitFor(() => {
      expect(checked("Leader")).toEqual(["Mine"]);
    });
  });

  it("goes back to the stored value and toasts when saving fails", async () => {
    const { user, transport, store } = await setup({ leader: "isolated", workers: "mine" });
    transport.fail("set_agent_defaults", { code: "internal" });

    await user.click(within(group("Workers")).getByRole("radio", { name: "Isolated" }));

    expect(await screen.findByText("Could not save the default. Try again.")).toBeInTheDocument();
    expect(checked("Workers")).toEqual(["Mine"]);
    expect(store.getState().appInfo?.agent_defaults).toEqual({ leader: "isolated", workers: "mine" });
  });

  it("says it is loading until the app info arrives", () => {
    renderWithStore(<AgentDefaults />);
    expect(screen.getByText("Loading the defaults.")).toBeInTheDocument();
    expect(screen.queryByRole("radiogroup")).toBeNull();
  });
});
