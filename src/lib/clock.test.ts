import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { createClock } from "./clock";

describe("clock", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(10_000);
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("runs no timer until someone subscribes, and stops it when the last one leaves", () => {
    const clock = createClock(1000);
    expect(vi.getTimerCount()).toBe(0);
    const stopA = clock.subscribe(() => undefined);
    const stopB = clock.subscribe(() => undefined);
    expect(vi.getTimerCount()).toBe(1); // one shared timer, however many subscribers
    stopA();
    expect(vi.getTimerCount()).toBe(1);
    stopB();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("ticks every interval, notifying all subscribers, and the time holds still in between", () => {
    const clock = createClock(1000);
    const a = vi.fn();
    const b = vi.fn();
    clock.subscribe(a);
    clock.subscribe(b);
    expect(clock.getNow()).toBe(10_000);

    vi.advanceTimersByTime(400);
    expect(clock.getNow()).toBe(10_000);
    expect(a).not.toHaveBeenCalled();

    vi.advanceTimersByTime(600);
    expect(clock.getNow()).toBe(11_000);
    expect(a).toHaveBeenCalledTimes(1);
    expect(b).toHaveBeenCalledTimes(1);
  });

  it("starts from the present when read long after the last tick with nobody subscribed", () => {
    const clock = createClock(1000);
    const stop = clock.subscribe(() => undefined);
    vi.advanceTimersByTime(3000);
    stop();
    vi.setSystemTime(60_000);
    expect(clock.getNow()).toBe(60_000);
    expect(clock.getNow()).toBe(60_000); // and is stable within a render
  });
});
