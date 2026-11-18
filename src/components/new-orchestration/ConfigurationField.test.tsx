import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import type { ConfigChoice, EffectiveSources } from "../../lib/newOrchestrationForm";
import { ConfigurationField } from "./ConfigurationField";

const ISOLATED: EffectiveSources = {
  leader: { source: "isolated", forcedIsolated: false },
  workers: { source: "isolated", forcedIsolated: false },
};
const JOINED: ConfigChoice = { leader: "isolated", workers: "isolated", separate: false };

type Props = Parameters<typeof ConfigurationField>[0];

function setup(overrides: Partial<Props> = {}) {
  const props: Props = {
    variant: "leader",
    config: JOINED,
    sources: ISOLATED,
    loading: false,
    cli: { leader: "Claude Code", workers: "Claude Code" },
    errors: {},
    notes: null,
    gitRemotes: false,
    onChange: vi.fn(),
    onSplit: vi.fn(),
    onJoin: vi.fn(),
    ...overrides,
  };
  const user = userEvent.setup();
  render(<ConfigurationField {...props} />);
  return { props, user };
}

const group = (name: string) => screen.getByRole("radiogroup", { name });

describe("ConfigurationField", () => {
  it("shows Isolated and Mine with both hints, the current one first in weight", () => {
    setup();
    expect(within(group("Agent configuration")).getAllByRole("radio").map((radio) => radio.textContent)).toEqual(["Isolated", "Mine"]);
    expect(group("Agent configuration")).toHaveAccessibleDescription(
      /Only the repository's own settings\. Nothing from your Claude Code configuration\..*Your skills, agents, CLAUDE\.md, plugins, hooks, MCP servers and settings, as in your terminal\./,
    );
    expect(screen.queryByText(/Your whole configuration loads/)).not.toBeInTheDocument();
  });

  it("is disabled while the app info loads, with nothing to split", () => {
    setup({ loading: true });
    for (const radio of within(group("Agent configuration")).getAllByRole("radio")) {
      expect(radio).toBeDisabled();
    }
    expect(within(group("Agent configuration")).getByRole("radio", { name: "Isolated" })).toHaveAttribute("aria-checked", "true");
    expect(screen.queryByRole("button", { name: "Choose separately" })).not.toBeInTheDocument();
  });

  it("reports the chosen source for both roles from the joined control", async () => {
    const { props, user } = setup();
    await user.click(screen.getByRole("radio", { name: "Mine" }));
    expect(props.onChange).toHaveBeenCalledWith("both", "mine");
  });

  it("moves with the arrow keys and selects as it goes", async () => {
    const { props, user } = setup();
    screen.getByRole("radio", { name: "Isolated" }).focus();
    await user.keyboard("{ArrowRight}");
    expect(props.onChange).toHaveBeenCalledWith("both", "mine");
  });

  it("shows the warning in a live region while a role is Mine", () => {
    setup({ sources: { ...ISOLATED, workers: { source: "mine", forcedIsolated: false } } });
    const title = screen.getByText("Your whole configuration loads with the same permissions as your terminal");
    expect(title.closest('[role="status"]')).not.toBeNull();
  });

  it("keeps the live region mounted without a warning, so the next one is announced", () => {
    setup();
    expect(screen.getByRole("status")).toBeEmptyDOMElement();
  });

  it("splits by keyboard into Leader and Workers rows", async () => {
    const { props, user } = setup();
    screen.getByRole("button", { name: "Choose separately" }).focus();
    await user.keyboard("{Enter}");
    expect(props.onSplit).toHaveBeenCalledTimes(1);
  });

  it("shows the two rows once split, and joins by keyboard", async () => {
    const { props, user } = setup({ config: { ...JOINED, separate: true } });
    expect(group("Leader")).toBeInTheDocument();
    expect(group("Workers")).toBeInTheDocument();
    await user.click(within(group("Workers")).getByRole("radio", { name: "Mine" }));
    expect(props.onChange).toHaveBeenCalledWith("workers", "mine");
    screen.getByRole("button", { name: "Use one for both" }).focus();
    await user.keyboard("{Enter}");
    expect(props.onJoin).toHaveBeenCalledTimes(1);
  });

  it("forces a role Isolated with Mine unavailable and the reason", async () => {
    const { props, user } = setup({
      config: { leader: "mine", workers: "isolated", separate: true },
      sources: { leader: { source: "isolated", forcedIsolated: true }, workers: ISOLATED.workers },
      cli: { leader: "Codex", workers: "Claude Code" },
    });
    const mine = within(group("Leader")).getByRole("radio", { name: "Mine" });
    expect(within(group("Leader")).getByRole("radio", { name: "Isolated" })).toHaveAttribute("aria-checked", "true");
    expect(mine).toBeDisabled();
    expect(screen.getByText("Codex cannot load your configuration yet, so this role runs isolated.")).toBeInTheDocument();
    expect(group("Leader")).toHaveAccessibleDescription(/Codex cannot load your configuration yet/);
    await user.click(mine);
    expect(props.onChange).not.toHaveBeenCalled();
    // The other role is not affected.
    expect(within(group("Workers")).getByRole("radio", { name: "Mine" })).toBeEnabled();
  });

  it("shows the rows when a role is forced even if the form is joined, and offers no split", () => {
    setup({
      sources: { leader: { source: "isolated", forcedIsolated: true }, workers: ISOLATED.workers },
      cli: { leader: "Codex", workers: "Claude Code" },
    });
    expect(group("Leader")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Choose separately" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Use one for both" })).not.toBeInTheDocument();
  });

  it("puts a field error under the joined control and links it", () => {
    setup({ errors: { workers: "Agent configuration is not supported" } });
    const error = screen.getByText("Agent configuration is not supported");
    expect(group("Agent configuration").getAttribute("aria-describedby")).toContain(error.closest("p")?.id);
  });

  it("puts a field error under its own row", () => {
    setup({ config: { ...JOINED, separate: true }, errors: { leader: "Agent configuration is not supported" } });
    expect(group("Leader")).toHaveAccessibleDescription(/Agent configuration is not supported/);
    expect(group("Workers")).not.toHaveAccessibleDescription(/is not supported/);
  });

  describe("manual", () => {
    it("has one control for the workers and no split", () => {
      setup({ variant: "manual", sources: { leader: null, workers: ISOLATED.workers } });
      expect(group("Agent configuration")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: /Choose separately|Use one for both/ })).not.toBeInTheDocument();
    });

    it("reports a change for the workers", async () => {
      const { props, user } = setup({ variant: "manual", sources: { leader: null, workers: ISOLATED.workers } });
      await user.click(screen.getByRole("radio", { name: "Mine" }));
      expect(props.onChange).toHaveBeenCalledWith("workers", "mine");
    });

    it("says why the workers run isolated when their CLI cannot load Mine", () => {
      setup({
        variant: "manual",
        sources: { leader: null, workers: { source: "isolated", forcedIsolated: true } },
        cli: { leader: "", workers: "Claude Code" },
      });
      expect(screen.getByRole("radio", { name: "Mine" })).toBeDisabled();
      expect(screen.getByText("Claude Code cannot load your configuration yet, so this role runs isolated.")).toBeInTheDocument();
    });
  });
});
