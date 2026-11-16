import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ApiError } from "../bindings/ApiError";
import { createAppStore } from "../lib/appStore";
import { ApiCallError } from "../lib/transport";
import { FakeTransport } from "../test/fakeTransport";
import { cleanRepository } from "../test/render";
import { AppStoreProvider } from "./AppStoreProvider";
import { useRepositoryPreflight } from "./useRepositoryPreflight";

const offered: ApiError = {
  code: "repo_not_git",
  message: "not a repository",
  fields: [],
  details: { kind: "first_commit_offer", offer: { kind: "offered", folder: "/work/new", init: true } },
};

function setup() {
  const transport = new FakeTransport();
  const store = createAppStore(transport, { backoff: () => 20 });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <AppStoreProvider store={store}>{children}</AppStoreProvider>
  );
  return { transport, wrapper };
}

const flush = () =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(300);
  });

describe("useRepositoryPreflight", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("is idle for an empty path and checks a typed one after the pause", async () => {
    const { transport, wrapper } = setup();
    transport.on("preflight_repository", cleanRepository);
    const { result, rerender } = renderHook(({ path }) => useRepositoryPreflight(path, 200), {
      wrapper,
      initialProps: { path: "  " },
    });
    expect(result.current).toEqual({ status: "idle" });

    rerender({ path: "/work/app" });
    expect(result.current).toEqual({ status: "checking" });
    await flush();

    expect(result.current).toEqual({ status: "ok", repository: cleanRepository });
    expect(transport.callsTo("preflight_repository")).toHaveLength(1);
  });

  it("checks the same path again when recheck changes, showing checking until the answer lands", async () => {
    const { transport, wrapper } = setup();
    transport.on("preflight_repository", () => {
      throw new ApiCallError(offered);
    });
    const { result, rerender } = renderHook(({ recheck }) => useRepositoryPreflight("/work/new", 200, recheck), {
      wrapper,
      initialProps: { recheck: 0 },
    });
    await flush();
    expect(result.current).toMatchObject({ status: "refused", error: { code: "repo_not_git" } });

    transport.on("preflight_repository", cleanRepository);
    rerender({ recheck: 1 });
    expect(result.current).toEqual({ status: "checking" });
    await flush();

    expect(result.current).toEqual({ status: "ok", repository: cleanRepository });
    expect(transport.callsTo("preflight_repository")).toHaveLength(2);
  });

  it("does not check again when it renders with the same recheck", async () => {
    const { transport, wrapper } = setup();
    transport.on("preflight_repository", cleanRepository);
    const { rerender } = renderHook(({ recheck }) => useRepositoryPreflight("/work/app", 200, recheck), {
      wrapper,
      initialProps: { recheck: 2 },
    });
    await flush();
    rerender({ recheck: 2 });
    await flush();

    expect(transport.callsTo("preflight_repository")).toHaveLength(1);
  });

  it("never shows the answer of a check that a recheck replaced", async () => {
    const { transport, wrapper } = setup();
    let release: (() => void) | undefined;
    transport.on(
      "preflight_repository",
      () =>
        new Promise((resolve) => {
          release = () => {
            resolve({ ...cleanRepository, head_ref: "stale" });
          };
        }),
    );
    const { result, rerender } = renderHook(({ recheck }) => useRepositoryPreflight("/work/app", 0, recheck), {
      wrapper,
      initialProps: { recheck: 0 },
    });
    await flush();
    const releaseFirst = release;
    transport.on("preflight_repository", { ...cleanRepository, head_ref: "fresh" });
    rerender({ recheck: 1 });
    await flush();
    await act(async () => {
      releaseFirst?.();
      await Promise.resolve();
    });

    expect(result.current).toEqual({ status: "ok", repository: { ...cleanRepository, head_ref: "fresh" } });
  });
});
