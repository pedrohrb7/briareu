import { describe, expect, it } from "vitest";

import { zeroTotals } from "../test/fixtures";
import {
  formatAbsolute,
  formatBytes,
  formatCardTokens,
  formatClock,
  formatPlural,
  formatDuration,
  formatElapsed,
  formatLastStep,
  formatNumber,
  formatRelative,
  formatTokens,
  formatTokensCompact,
  formatTotalCost,
  formatTotalTokens,
  formatUsd,
  workerCountParts,
  formatWorkerCost,
  oneLine,
  shortSha,
} from "./format";

describe("tokens", () => {
  it("uses thousands separators like the CLI", () => {
    expect(formatNumber(0)).toBe("0");
    expect(formatNumber(999)).toBe("999");
    expect(formatNumber(1000)).toBe("1,000");
    expect(formatNumber(1_234_567)).toBe("1,234,567");
    expect(formatTokens({ input: 1234, output: 56, cache_read: 0, cache_write: 0 })).toBe("in 1,234 / out 56");
  });

  it("has a compact form for cards", () => {
    expect(formatTokensCompact(950)).toBe("950");
    expect(formatTokensCompact(1234)).toBe("1.2K");
    expect(formatTokensCompact(2_500_000)).toBe("2.5M");
  });

  it("marks totals only when the usage is an estimate", () => {
    expect(formatTotalTokens({ ...zeroTotals, cost_is_estimate: true })).not.toContain("est.");
    expect(formatTotalTokens({ ...zeroTotals, usage_is_estimate: true })).toBe("in 0 / out 0 (est.)");
  });
});

describe("cost", () => {
  it("uses 4 decimals under $1 and 2 from $1", () => {
    expect(formatUsd(0.0031)).toBe("$0.0031");
    expect(formatUsd(0.5)).toBe("$0.5000");
    expect(formatUsd(12.3456)).toBe("$12.35");
  });

  it("marks a worker cost as an estimate until final, and unknown as a dash", () => {
    expect(formatWorkerCost(null, true)).toBe("-");
    expect(formatWorkerCost(0.5, true)).toBe("$0.5000");
    expect(formatWorkerCost(0.5, false)).toBe("$0.5000 (est.)");
  });

  it("marks totals by cost_is_estimate and cost_partial, not by usage_is_estimate", () => {
    const total = (cost_is_estimate: boolean, cost_partial: boolean, usage_is_estimate = false) =>
      formatTotalCost({ ...zeroTotals, cost_usd: 0.5, cost_is_estimate, cost_partial, usage_is_estimate });
    expect(total(false, false, true)).toBe("$0.5000");
    expect(total(true, false)).toBe("$0.5000 (est.)");
    expect(total(false, true)).toBe("$0.5000 (partial)");
    expect(total(true, true)).toBe("$0.5000 (est., partial)");
    expect(formatTotalCost({ ...zeroTotals, cost_partial: true })).toBe("-");
  });
});

describe("time", () => {
  it("formats durations like the CLI, extended with hours", () => {
    expect(formatDuration(450)).toBe("450ms");
    expect(formatDuration(12_340)).toBe("12.3s");
    expect(formatDuration(65_000)).toBe("1m 05s");
    expect(formatDuration(3_725_000)).toBe("1h 02m 05s");
    expect(formatDuration(-5)).toBe("0ms");
  });

  it("measures elapsed time to the end, or to now while active", () => {
    expect(formatElapsed(null, null, 5000)).toBe("-");
    expect(formatElapsed(1000, null, 66_000)).toBe("1m 05s");
    expect(formatElapsed(1000, 3000, 66_000)).toBe("2.0s");
  });

  it("formats relative and absolute timestamps", () => {
    const now = 1_000_000_000_000;
    expect(formatRelative(now - 10_000, now)).toBe("just now");
    expect(formatRelative(now - 5 * 60_000, now)).toBe("5 min ago");
    expect(formatRelative(now - 3 * 3_600_000, now)).toBe("3 h ago");
    expect(formatRelative(now - 2 * 86_400_000, now)).toBe("2 d ago");
    expect(formatAbsolute(Date.UTC(2026, 10, 7, 21, 30, 5), "UTC")).toBe("Nov 7, 2026, 9:30:05 PM");
  });
});

describe("text", () => {
  it("shortens a SHA to 7 characters", () => {
    expect(shortSha("0123456789abcdef")).toBe("0123456");
    expect(shortSha("abc")).toBe("abc");
  });

  it("keeps the first line and marks cuts", () => {
    expect(oneLine("short", 10)).toBe("short");
    expect(oneLine("first\nsecond", 10)).toBe("first...");
    expect(oneLine("abcdefghij", 4)).toBe("abcd...");
  });

  it("describes the last step on one line", () => {
    expect(formatLastStep(null)).toBe("");
    expect(formatLastStep({ kind: "message", text: "done\nmore" })).toBe("said: done...");
    expect(formatLastStep({ kind: "command", command: "npm test" })).toBe("$ npm test");
    expect(formatLastStep({ kind: "tool_call", tool: "Read", target: "a.ts" })).toBe("Read a.ts");
    expect(formatLastStep({ kind: "tool_call", tool: "Glob", target: "" })).toBe("Glob");
  });
});

describe("workerCountParts", () => {
  const none = { queued: 0, starting: 0, running: 0, waiting: 0, succeeded: 0, failed: 0, cancelled: 0, interrupted: 0 };

  it("lists only the states that have workers, most active first", () => {
    expect(workerCountParts({ ...none, failed: 1, running: 2, succeeded: 3 })).toEqual([
      { state: "running", count: 2 },
      { state: "succeeded", count: 3 },
      { state: "failed", count: 1 },
    ]);
  });

  it("is empty when there are no workers", () => {
    expect(workerCountParts(none)).toEqual([]);
  });
});

describe("worker card formats", () => {
  const usage = { input: 1234, output: 56, cache_read: 0, cache_write: 0 };

  it("shows tokens compactly and marks estimates", () => {
    expect(formatCardTokens(usage, true)).toBe("in 1.2K / out 56");
    expect(formatCardTokens(usage, false)).toBe("in 1.2K / out 56 (est.)");
    expect(formatCardTokens({ ...usage, input: 0, output: 0 }, false)).toBe("in 0 / out 0 (est.)");
    expect(formatCardTokens({ ...usage, input: 0, output: 0 }, true)).toBe("in 0 / out 0");
  });

  it("formats a time of day in 24 hours", () => {
    expect(formatClock(Date.UTC(2026, 10, 7, 21, 30, 5), "UTC")).toBe("21:30:05");
    expect(formatClock(Date.UTC(2026, 10, 7, 0, 0, 0), "UTC")).toBe("00:00:00");
  });

  it("formats stored lengths", () => {
    expect(formatBytes(950)).toBe("950 B");
    expect(formatBytes(1536)).toBe("1.5 KiB");
    expect(formatBytes(2 * 1024 * 1024)).toBe("2.0 MiB");
  });

  it("picks the singular for one and fills in the count", () => {
    const forms = { one: "{count} denial", other: "{count} denials" };
    expect(formatPlural(1, forms)).toBe("1 denial");
    expect(formatPlural(2, forms)).toBe("2 denials");
    expect(formatPlural(0, forms)).toBe("0 denials");
    expect(formatPlural(1500, forms)).toBe("1,500 denials");
  });
});
