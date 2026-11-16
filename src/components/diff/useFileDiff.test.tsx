import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiCallError } from "../../lib/transport";
import { LOADING_DELAY_MS, useFileDiff } from "./useFileDiff";

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

const settle = () => act(() => vi.advanceTimersByTimeAsync(0));

type Props = { path: string | null; wholeFile?: boolean; resetKey?: string };

function setup(load: (path: string, whole: boolean) => Promise<string>, initial: Props = { path: "a.ts" }) {
  return renderHook(({ path, wholeFile = false, resetKey }: Props) => useFileDiff({ load, path, wholeFile, resetKey }), {
    initialProps: initial,
  });
}

describe("useFileDiff (rule 48)", () => {
  it("is idle until a file is selected", () => {
    const load = vi.fn();
    const { result } = setup(load, { path: null });
    expect(result.current.state).toEqual({ status: "idle" });
    expect(load).not.toHaveBeenCalled();
  });

  it("loads quietly, shows the loading state only after 150 ms, then the result", async () => {
    let finish: (value: string) => void = () => undefined;
    const load = vi.fn(() => new Promise<string>((resolve) => (finish = resolve)));
    const { result } = setup(load);
    expect(result.current.state).toEqual({ status: "loading", visible: false });
    await act(() => vi.advanceTimersByTimeAsync(LOADING_DELAY_MS));
    expect(result.current.state).toEqual({ status: "loading", visible: true });
    finish("diff");
    await settle();
    expect(result.current.state).toEqual({ status: "ready", value: "diff" });
    expect(load).toHaveBeenCalledWith("a.ts", false);
  });

  it("never shows the loading state for a quick answer", async () => {
    const { result } = setup(() => Promise.resolve("diff"));
    await settle();
    await act(() => vi.advanceTimersByTimeAsync(LOADING_DELAY_MS * 2));
    expect(result.current.state).toEqual({ status: "ready", value: "diff" });
  });

  it("keeps what it loaded: going back to a file asks nothing, and the whole file is another request", async () => {
    const load = vi.fn((path: string, whole: boolean) => Promise.resolve(`${path}:${String(whole)}`));
    const { result, rerender } = setup(load);
    await settle();
    rerender({ path: "b.ts" });
    await settle();
    rerender({ path: "a.ts" });
    expect(result.current.state).toEqual({ status: "ready", value: "a.ts:false" });
    expect(load).toHaveBeenCalledTimes(2);
    rerender({ path: "a.ts", wholeFile: true });
    await settle();
    expect(result.current.state).toEqual({ status: "ready", value: "a.ts:true" });
    expect(load).toHaveBeenCalledTimes(3);
  });

  it("forgets everything when the reset key changes (a refreshed preview)", async () => {
    const load = vi.fn(() => Promise.resolve("diff"));
    const { rerender } = setup(load, { path: "a.ts", resetKey: "t1" });
    await settle();
    rerender({ path: "a.ts", resetKey: "t2" });
    await settle();
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("reports an error with its reason, and Try again asks once more", async () => {
    const load = vi
      .fn<(path: string, whole: boolean) => Promise<string>>()
      .mockRejectedValueOnce(new ApiCallError({ code: "git_timeout", message: "git took too long", fields: [], details: null }))
      .mockResolvedValueOnce("diff");
    const { result } = setup(load);
    await settle();
    expect(result.current.state).toMatchObject({ status: "error", expired: false, error: { message: "git took too long" } });
    act(() => {
      result.current.retry();
    });
    await settle();
    expect(result.current.state).toEqual({ status: "ready", value: "diff" });
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("marks an expired preview, which is not a plain error", async () => {
    const load = vi.fn(() =>
      Promise.reject(new ApiCallError({ code: "preview_expired", message: "expired", fields: [], details: null })),
    );
    const { result } = setup(load);
    await settle();
    expect(result.current.state).toMatchObject({ status: "error", expired: true });
  });

  it("turns an untyped failure into an error state", async () => {
    const { result } = setup(() => Promise.reject(new Error("boom")));
    await settle();
    expect(result.current.state).toMatchObject({ status: "error", error: { message: "boom" } });
  });

  it("ignores an answer that arrives after the user moved to another file", async () => {
    const resolvers = new Map<string, (value: string) => void>();
    const load = vi.fn((path: string) => new Promise<string>((resolve) => resolvers.set(path, resolve)));
    const { result, rerender } = setup(load);
    rerender({ path: "b.ts" });
    resolvers.get("a.ts")?.("late a");
    resolvers.get("b.ts")?.("b");
    await settle();
    expect(result.current.state).toEqual({ status: "ready", value: "b" });
  });
});
