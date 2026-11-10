import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { APPEARANCE_KEY } from "../lib/appearance";
import { FakeTransport } from "../test/fakeTransport";
import { installMatchMedia, type FakeColorScheme } from "../test/matchMedia";
import { AppearanceProvider } from "./AppearanceProvider";
import { useAppearance } from "./useAppearance";

function Probe() {
  const { appearance, resolved, setTheme, setMode } = useAppearance();
  return (
    <div>
      <output aria-label="state">{`${appearance.theme} ${appearance.mode} ${resolved}`}</output>
      <button type="button" onClick={() => { setTheme("quiet"); }}>quiet</button>
      <button type="button" onClick={() => { setTheme("briareu"); }}>briareu</button>
      <button type="button" onClick={() => { setMode("light"); }}>light</button>
      <button type="button" onClick={() => { setMode("dark"); }}>dark</button>
      <button type="button" onClick={() => { setMode("system"); }}>system</button>
    </div>
  );
}

function setup(stored: string | null, systemDark: boolean) {
  if (stored !== null) {
    localStorage.setItem(APPEARANCE_KEY, stored);
  }
  scheme = installMatchMedia(systemDark);
  const host = new FakeTransport();
  render(
    <AppearanceProvider host={host}>
      <Probe />
    </AppearanceProvider>,
  );
  return { host, user: userEvent.setup(), scheme };
}

const root = document.documentElement;
const state = () => screen.getByRole("status", { name: "state" }).textContent;
let scheme: FakeColorScheme | null = null;

afterEach(() => {
  scheme?.restore();
  scheme = null;
  localStorage.clear();
  root.removeAttribute("data-theme");
  root.removeAttribute("data-mode");
  root.style.colorScheme = "";
});

describe("AppearanceProvider", () => {
  it("starts from the stored choice and sets the window frame once (rule 17)", () => {
    const { host } = setup('{"v":1,"theme":"quiet","mode":"light"}', true);

    expect(state()).toBe("quiet light light");
    expect(root).toHaveAttribute("data-theme", "quiet");
    expect(root).toHaveAttribute("data-mode", "light");
    expect(host.windowThemes).toEqual(["light"]);
  });

  it("starts with Briareu and System when nothing is stored (rule 14)", () => {
    const { host } = setup(null, true);

    expect(state()).toBe("briareu system dark");
    expect(root).toHaveAttribute("data-mode", "dark");
    expect(host.windowThemes).toEqual([null]);
  });

  it("applies a theme at once, everywhere, and keeps it (rule 16)", async () => {
    const { user, host } = setup(null, false);

    await user.click(screen.getByRole("button", { name: "quiet" }));

    expect(root).toHaveAttribute("data-theme", "quiet");
    expect(JSON.parse(localStorage.getItem(APPEARANCE_KEY) ?? "null")).toEqual({ v: 1, theme: "quiet", mode: "system" });
    expect(host.windowThemes).toEqual([null]);
  });

  it("switches with transitions off for that frame, so nothing fades (rule 16)", async () => {
    setup(null, false);
    expect(root).not.toHaveAttribute("data-switching");

    act(() => {
      screen.getByRole("button", { name: "quiet" }).click();
    });
    expect(root).toHaveAttribute("data-theme", "quiet");
    expect(root).toHaveAttribute("data-switching");
    await waitFor(() => {
      expect(root).not.toHaveAttribute("data-switching");
    });
  });

  it("sets the mode, the window frame and the stored value together (rule 20)", async () => {
    const { user, host } = setup(null, false);

    await user.click(screen.getByRole("button", { name: "dark" }));
    expect(root).toHaveAttribute("data-mode", "dark");
    expect(root.style.colorScheme).toBe("dark");
    await user.click(screen.getByRole("button", { name: "system" }));
    expect(root).toHaveAttribute("data-mode", "light");

    expect(host.windowThemes).toEqual([null, "dark", null]);
    expect(JSON.parse(localStorage.getItem(APPEARANCE_KEY) ?? "null")).toEqual({ v: 1, theme: "briareu", mode: "system" });
  });

  it("follows the platform live in System mode only (rule 15)", async () => {
    const { user, scheme } = setup(null, false);

    act(() => {
      scheme.setDark(true);
    });
    expect(root).toHaveAttribute("data-mode", "dark");

    await user.click(screen.getByRole("button", { name: "light" }));
    act(() => {
      scheme.setDark(false);
      scheme.setDark(true);
    });
    expect(root).toHaveAttribute("data-mode", "light");

    await user.click(screen.getByRole("button", { name: "system" }));
    expect(root).toHaveAttribute("data-mode", "dark");
  });

  it("still applies a choice it cannot store, and shows nothing (rule 19)", async () => {
    const { user } = setup(null, false);
    const setItem = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("quota");
    });
    try {
      await user.click(screen.getByRole("button", { name: "quiet" }));
    } finally {
      setItem.mockRestore();
    }
    expect(root).toHaveAttribute("data-theme", "quiet");
    expect(state()).toBe("quiet system light");
  });

  it("treats a stored value it cannot read as the defaults (rule 19)", () => {
    setup('{"v":1,"theme":"sepia","mode":"dark"}', false);
    expect(state()).toBe("briareu system light");
  });
});
