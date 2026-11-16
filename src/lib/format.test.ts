import { describe, expect, it } from "vitest";

import { zeroTotals } from "../test/fixtures";
import {
  formatAbsolute,
  formatBytes,
  formatFileSize,
  formatCardTokens,
  formatClockShort,
  formatCommaList,
  formatCostShort,
  formatSpan,
  formatStarted,
  formatList,
  formatTokensShort,
  modelFamily,
  shortModel,
  formatClock,
  formatPlural,
  formatCheckDuration,
  formatDuration,
  formatElapsed,
  formatLastStep,
  formatNumber,
  formatRelative,
  formatTokens,
  formatTokensCompact,
  formatTotalTokens,
  formatUsd,
  formatWorkerCost,
  joinFacts,
  oneLine,
  SEPARATOR,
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
});

describe("time", () => {
  it("formats durations like the CLI, extended with hours", () => {
    expect(formatDuration(450)).toBe("450ms");
    expect(formatDuration(12_340)).toBe("12.3s");
    expect(formatDuration(65_000)).toBe("1m 05s");
    expect(formatDuration(3_725_000)).toBe("1h 02m 05s");
    expect(formatDuration(-5)).toBe("0ms");
  });

  it("writes a check's duration in seconds with a space under a minute, as summary.html does", () => {
    expect(formatCheckDuration(18_249)).toBe("18.2 s");
    expect(formatCheckDuration(450)).toBe("0.4 s");
    expect(formatCheckDuration(65_000)).toBe("1m 05s");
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
  it("joins facts with a middle dot between three-per-em spaces", () => {
    expect(SEPARATOR).toBe("\u2004\u00b7\u2004");
    expect(joinFacts(["version 1", "2 min ago"])).toBe("version 1\u2004\u00b7\u20042 min ago");
    expect(joinFacts(["alone"])).toBe("alone");
    expect(joinFacts([])).toBe("");
  });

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

describe("the prototype's short forms", () => {
  const usage = (input: number, output = 0, cache_read = 0, cache_write = 0) => ({ input, output, cache_read, cache_write });
  it("draws a cost in cents, and keeps the digits of a cost that cents would hide", () => {
    expect(formatCostShort(0.43)).toBe("$0.43");
    expect(formatCostShort(1.984)).toBe("$1.98");
    expect(formatCostShort(0.01)).toBe("$0.01");
    expect(formatCostShort(0.0018)).toBe("$0.0018");
    expect(formatCostShort(0)).toBe("$0.00");
    expect(formatCostShort(null)).toBe("-");
  });

  it("adds the four token counts into one lower-case short number", () => {
    expect(formatTokensShort(usage(0))).toBe("0");
    expect(formatTokensShort(usage(999))).toBe("999");
    expect(formatTokensShort(usage(1000))).toBe("1k");
    expect(formatTokensShort(usage(1500))).toBe("1.5k");
    expect(formatTokensShort(usage(1000, 200, 389_000, 800))).toBe("391k");
    expect(formatTokensShort(usage(2_400_000))).toBe("2.4M");
  });

  it("rounds before it picks the unit", () => {
    expect(formatTokensShort(usage(9_949))).toBe("9.9k");
    expect(formatTokensShort(usage(9_960))).toBe("10k");
    expect(formatTokensShort(usage(999_499))).toBe("999k");
    expect(formatTokensShort(usage(999_500))).toBe("1M");
    expect(formatTokensShort(usage(999_600))).toBe("1M");
    expect(formatTokensShort(usage(1_000_000))).toBe("1M");
  });

  it("writes a list of refs as a phrase", () => {
    expect(formatList(["s1"])).toBe("s1");
    expect(formatList(["s1", "s2"])).toBe("s1 and s2");
    expect(formatList(["s1", "s2", "s3"])).toBe("s1, s2 and s3");
  });

  it("says how long something waited in whole minutes, hours or days", () => {
    expect(formatSpan(10_000)).toBe("under 1 min");
    expect(formatSpan(3 * 60_000 + 20_000)).toBe("3 min");
    expect(formatSpan(125 * 60_000)).toBe("2 h");
    expect(formatSpan(49 * 3_600_000)).toBe("2 d");
    expect(formatSpan(-5)).toBe("under 1 min");
  });

  it("formats a time of day without seconds", () => {
    expect(formatClockShort(Date.UTC(2026, 10, 7, 13, 32, 59), "UTC")).toBe("13:32");
    expect(formatClockShort(Date.UTC(2026, 10, 7, 0, 5, 0), "UTC")).toBe("00:05");
  });

  it("says when something started: the time today, yesterday, days ago, then the date", () => {
    const now = Date.UTC(2026, 10, 8, 15, 0, 0);
    expect(formatStarted(Date.UTC(2026, 10, 8, 13, 20, 0), now, "UTC")).toBe("13:20");
    expect(formatStarted(Date.UTC(2026, 10, 7, 23, 59, 0), now, "UTC")).toBe("yesterday");
    expect(formatStarted(Date.UTC(2026, 10, 4, 9, 0, 0), now, "UTC")).toBe("4 days ago");
    expect(formatStarted(Date.UTC(2026, 8, 1, 9, 0, 0), now, "UTC")).toMatch(/Sep 1, 2026/);
  });
});

describe("plan words", () => {
  it("shortens a model id the way the plan's chips do", () => {
    expect(shortModel("claude-haiku-5-5")).toBe("haiku-5-5");
    expect(shortModel("gpt-5")).toBe("gpt-5");
  });

  it("names a Claude model by its family for cards, and keeps other names whole", () => {
    expect(modelFamily("claude-haiku-5-5")).toBe("haiku");
    expect(modelFamily("claude-sonnet-5-5")).toBe("sonnet");
    expect(modelFamily("claude-opus-5")).toBe("opus");
    expect(modelFamily("gpt-5")).toBe("gpt-5");
    expect(modelFamily("claude-custom-build-x")).toBe("claude-custom-build-x");
  });

  it("puts names side by side with commas", () => {
    expect(formatCommaList(["1", "3"])).toBe("1, 3");
    expect(formatCommaList(["s1"])).toBe("s1");
  });
});

describe("formatFileSize", () => {
  it.each([
    [0, "0 bytes"],
    [1, "1 byte"],
    [1023, "1023 bytes"],
    [1024, "1.0 KB"],
    [2150, "2.1 KB"],
    [1_048_575, "1.0 MB"],
    [1_024 * 1024 - 52, "1023.9 KB"],
    [1_024 * 1024 - 51, "1.0 MB"],
    [1_536, "1.5 KB"],
    [1_280 + 51, "1.3 KB"],
    [1_048_576, "1.0 MB"],
    [4_400_000, "4.2 MB"],
    [1_073_741_824, "1.0 GB"],
    [1_395_864_371, "1.3 GB"],
    [-5, "0 bytes"],
  ])("writes %d bytes as %s", (bytes, text) => {
    expect(formatFileSize(bytes)).toBe(text);
  });

  it("does not show 1024.0 of a unit", () => {
    expect(formatFileSize(1024 * 1024 - 1)).toBe("1.0 MB");
    expect(formatFileSize(1024 ** 3 - 1)).toBe("1.0 GB");
  });
});
