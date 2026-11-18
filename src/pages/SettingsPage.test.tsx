import { act, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { APPEARANCE_KEY } from "../lib/appearance";
import { installMatchMedia, type FakeColorScheme } from "../test/matchMedia";
import { appInfo } from "../test/fixtures";
import { renderWithStore } from "../test/render";
import { SettingsPage } from "./SettingsPage";

const root = document.documentElement;
let scheme: FakeColorScheme;

beforeEach(() => {
  scheme = installMatchMedia(true);
});

afterEach(() => {
  scheme.restore();
  localStorage.clear();
  root.removeAttribute("data-theme");
  root.removeAttribute("data-mode");
  root.style.colorScheme = "";
});

describe("SettingsPage", () => {
  it("shows Appearance with the theme tiles and the mode control (rule 22)", () => {
    renderWithStore(<SettingsPage />);

    expect(screen.getByRole("heading", { level: 1, name: "Settings" })).toBeInTheDocument();
    const appearance = screen.getByRole("region", { name: "Appearance" });
    const themes = within(appearance).getByRole("radiogroup", { name: "Theme" });
    expect(within(themes).getByRole("radio", { name: "Briareu" })).toHaveAttribute("aria-checked", "true");
    expect(within(themes).getByRole("radio", { name: "Quiet" })).toHaveAttribute("aria-checked", "false");
    const mode = within(appearance).getByRole("radiogroup", { name: "Mode" });
    expect(mode).toHaveAccessibleDescription("System follows your operating system.");
    expect(within(mode).getAllByRole("radio").map((r) => r.textContent)).toEqual(["System", "Light", "Dark"]);
    expect(within(mode).getByRole("radio", { name: "System" })).toHaveAttribute("aria-checked", "true");
  });

  it("applies and keeps a choice at once, with nothing to save (rules 16 and 17)", async () => {
    const { user, transport } = renderWithStore(<SettingsPage />);

    await user.click(screen.getByRole("radio", { name: "Quiet" }));
    await user.click(screen.getByRole("radio", { name: "Light" }));

    expect(root).toHaveAttribute("data-theme", "quiet");
    expect(root).toHaveAttribute("data-mode", "light");
    expect(JSON.parse(localStorage.getItem(APPEARANCE_KEY) ?? "null")).toEqual({ v: 1, theme: "quiet", mode: "light" });
    expect(transport.windowThemes.at(-1)).toBe("light");
    expect(screen.queryByRole("button", { name: /save/i })).toBeNull();
  });

  it("shows the Agents section after Appearance with the stored defaults", async () => {
    const { store, transport } = renderWithStore(<SettingsPage />);
    transport.on("app_info", appInfo({ agent_defaults: { leader: "isolated", workers: "mine" } }));
    await act(() => store.refreshAppInfo());

    const agents = screen.getByRole("region", { name: "Agents" });
    expect(within(agents).getByRole("radio", { name: "Mine", checked: true })).toBeInTheDocument();
    expect(within(within(agents).getByRole("radiogroup", { name: "Leader" })).getByRole("radio", { name: "Isolated" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent)).toEqual(["Appearance", "Agents"]);
  });

  it("previews both palettes in the mode in effect", async () => {
    const { container, user } = renderWithStore(<SettingsPage />);
    const previewModes = () => [...container.querySelectorAll("[data-theme]")].map((p) => p.getAttribute("data-mode"));

    expect(previewModes()).toEqual(["dark", "dark"]);
    await user.click(screen.getByRole("radio", { name: "Light" }));
    expect(previewModes()).toEqual(["light", "light"]);
  });
});
