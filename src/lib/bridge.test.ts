import { beforeEach, describe, expect, it, vi } from "vitest";

import type { StreamMessage } from "../bindings/StreamMessage";
import { ApiCallError, tauriTransport } from "./bridge";

const tauri = vi.hoisted(() => {
  class FakeChannel {
    static last: FakeChannel | undefined;
    onmessage: (message: unknown) => void;
    constructor(onmessage: (message: unknown) => void) {
      this.onmessage = onmessage;
      FakeChannel.last = this;
    }
  }
  return { invoke: vi.fn(), Channel: FakeChannel };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke, Channel: tauri.Channel }));

beforeEach(() => {
  tauri.invoke.mockReset();
});

const apiError = { code: "not_found", message: "no such worker", fields: [], details: null };

describe("call", () => {
  it("invokes api_call with the request and returns the typed result", async () => {
    const list = { cursor: 3, items: [] };
    tauri.invoke.mockResolvedValue({ method: "list_orchestrations", result: list });
    const result = await tauriTransport.call({ method: "list_orchestrations" });
    expect(result).toEqual(list);
    expect(tauri.invoke).toHaveBeenCalledWith("api_call", { request: { method: "list_orchestrations" } });
  });

  it("passes params through", async () => {
    tauri.invoke.mockResolvedValue({ method: "preflight_repository", result: {} });
    await tauriTransport.call({ method: "preflight_repository", params: { path: "/r" } });
    expect(tauri.invoke).toHaveBeenCalledWith("api_call", {
      request: { method: "preflight_repository", params: { path: "/r" } },
    });
  });

  it("maps a rejected ApiError to ApiCallError with the typed error", async () => {
    tauri.invoke.mockRejectedValue(apiError);
    const error = await tauriTransport.call({ method: "app_info" }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiCallError);
    expect((error as ApiCallError).error).toEqual(apiError);
    expect((error as ApiCallError).message).toBe("no such worker");
  });

  it.each([["a string", "boom"], ["an Error", new TypeError("no ipc")], ["an unknown shape", { code: "weird" }], ["null", null]])(
    "turns %s into an internal ApiCallError",
    async (_name, raw) => {
      tauri.invoke.mockRejectedValue(raw);
      const error = await tauriTransport.call({ method: "app_info" }).catch((e: unknown) => e);
      expect(error).toBeInstanceOf(ApiCallError);
      expect((error as ApiCallError).error.code).toBe("internal");
    },
  );

  it("treats an answer for another method as an internal error", async () => {
    tauri.invoke.mockResolvedValue({ method: "app_info", result: {} });
    const error = await tauriTransport.call({ method: "list_orchestrations" }).catch((e: unknown) => e);
    expect((error as ApiCallError).error.code).toBe("internal");
  });
});

describe("subscribe", () => {
  const request = { from: 7, entries: { scope: "none" } } as const;

  it("sends the request and the channel to api_subscribe and forwards messages", async () => {
    tauri.invoke.mockResolvedValue(42);
    const onMessage = vi.fn();
    await tauriTransport.subscribe(request, onMessage);
    expect(tauri.invoke).toHaveBeenCalledWith("api_subscribe", { request, onMessage: tauri.Channel.last });
    const message: StreamMessage = { type: "caught_up", cursor: 7 };
    tauri.Channel.last?.onmessage(message);
    expect(onMessage).toHaveBeenCalledWith(message);
  });

  it("delivers messages that arrive before the id is known", async () => {
    let resolveId: (id: number) => void = () => undefined;
    tauri.invoke.mockReturnValue(new Promise<number>((resolve) => (resolveId = resolve)));
    const onMessage = vi.fn();
    const pending = tauriTransport.subscribe(request, onMessage);
    tauri.Channel.last?.onmessage({ type: "caught_up", cursor: 1 });
    expect(onMessage).toHaveBeenCalledTimes(1);
    resolveId(5);
    await pending;
  });

  it("unsubscribes once, with the id, and stops delivering", async () => {
    tauri.invoke.mockResolvedValueOnce(42).mockResolvedValue(null);
    const onMessage = vi.fn();
    const unsubscribe = await tauriTransport.subscribe(request, onMessage);
    await Promise.all([unsubscribe(), unsubscribe()]);
    await unsubscribe();
    expect(tauri.invoke.mock.calls.filter(([name]) => name === "api_unsubscribe")).toEqual([
      ["api_unsubscribe", { id: 42 }],
    ]);
    tauri.Channel.last?.onmessage({ type: "caught_up", cursor: 9 });
    expect(onMessage).not.toHaveBeenCalled();
  });

  it("never rejects on unsubscribe, even when the core is gone", async () => {
    tauri.invoke.mockResolvedValueOnce(1).mockRejectedValue(apiError);
    const unsubscribe = await tauriTransport.subscribe(request, vi.fn());
    await expect(unsubscribe()).resolves.toBeUndefined();
  });

  it("rejects with an ApiCallError when api_subscribe fails, and drops late messages", async () => {
    tauri.invoke.mockRejectedValue({ ...apiError, code: "invalid_input" });
    const onMessage = vi.fn();
    const error = await tauriTransport.subscribe(request, onMessage).catch((e: unknown) => e);
    expect((error as ApiCallError).error.code).toBe("invalid_input");
    tauri.Channel.last?.onmessage({ type: "caught_up", cursor: 1 });
    expect(onMessage).not.toHaveBeenCalled();
  });
});

describe("pickDirectory", () => {
  it("returns the folder, or null when cancelled", async () => {
    tauri.invoke.mockResolvedValueOnce("/home/me/repo").mockResolvedValueOnce(null);
    expect(await tauriTransport.pickDirectory()).toBe("/home/me/repo");
    expect(tauri.invoke).toHaveBeenCalledWith("pick_directory", undefined);
    expect(await tauriTransport.pickDirectory()).toBeNull();
  });
});

describe("notifyUser", () => {
  it("invokes notify_user with the texts", async () => {
    tauri.invoke.mockResolvedValueOnce(null);
    await tauriTransport.notifyUser("Plan ready", "Review it");
    expect(tauri.invoke).toHaveBeenCalledWith("notify_user", {
      title: "Plan ready",
      body: "Review it",
    });
  });
});

describe("setWindowTheme", () => {
  it("invokes set_window_theme with the mode, or null to follow the system", async () => {
    tauri.invoke.mockResolvedValue(null);
    await tauriTransport.setWindowTheme("dark");
    await tauriTransport.setWindowTheme(null);
    expect(tauri.invoke).toHaveBeenNthCalledWith(1, "set_window_theme", { theme: "dark" });
    expect(tauri.invoke).toHaveBeenNthCalledWith(2, "set_window_theme", { theme: null });
  });
});
