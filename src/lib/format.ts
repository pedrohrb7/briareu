// Display formats (spec 9.4). Where they overlap with the CLI (crates/briareu-cli/src/format.rs)
// they are the same: thousands separators, "(est.)" and "(partial)" markers, durations, the
// last-step line. Pure functions of their inputs; the current time is always a parameter.

import type { LastStep } from "../bindings/LastStep";
import type { TokenUsage } from "../bindings/TokenUsage";
import type { Totals } from "../bindings/Totals";

const integer = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });
const compact = new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 });

/** 1234567 as "1,234,567". */
export function formatNumber(value: number): string {
  return integer.format(value);
}

/** 1234 as "1.2K"; plain below 1,000. For cards, where space is short. */
export function formatTokensCompact(value: number): string {
  return value < 1000 ? formatNumber(value) : compact.format(value);
}

/** "in 1,234 / out 56", like the CLI. */
export function formatTokens(usage: TokenUsage): string {
  return `in ${formatNumber(usage.input)} / out ${formatNumber(usage.output)}`;
}

/** Usage of an orchestration, marked when some count is not confirmed by the provider. */
export function formatTotalTokens(totals: Totals): string {
  const text = formatTokens(totals.usage);
  return totals.usage_is_estimate ? `${text} (est.)` : text;
}

/**
 * The size of a file version in the diff labels ("Binary file, not shown", too large), in parity
 * with the CLI's `format::size`: "1 byte", "512 bytes", "2.1 KB", "4.2 MB", "1.5 GB". Units of
 * 1024, one decimal with ties rounded up, done in integers like the CLI so both agree on every
 * byte count. A value that would round up to 1024.0 of a unit moves to the next unit; GB is the
 * last unit and starts at 1 GiB.
 */
export function formatFileSize(bytes: number): string {
  const size = Math.max(0, Math.floor(bytes));
  if (size < 1024) {
    return size === 1 ? "1 byte" : `${String(size)} bytes`;
  }
  let divisor = 1024n;
  for (const unit of ["KB", "MB", "GB"]) {
    const tenths = (BigInt(size) * 10n + divisor / 2n) / divisor;
    if (unit === "GB" || tenths < 10_240n) {
      return `${String(tenths / 10n)}.${String(tenths % 10n)} ${unit}`;
    }
    divisor *= 1024n;
  }
  return `${String(size)} bytes`;
}

/** 4 decimals under $1 (small costs matter), 2 from $1. */
export function formatUsd(value: number): string {
  return `$${value.toFixed(Math.abs(value) < 1 ? 4 : 2)}`;
}

/** A worker's cost: "-" when unknown, "(est.)" while it is not the provider's final number. */
export function formatWorkerCost(cost: number | null, isFinal: boolean): string {
  if (cost === null) {
    return "-";
  }
  return isFinal ? formatUsd(cost) : `${formatUsd(cost)} (est.)`;
}

/** "450ms" / "12.3s" / "1m 05s" / "1h 02m 05s": the CLI's choices, extended with hours. */
export function formatDuration(ms: number): string {
  const total = Math.max(0, Math.floor(ms));
  if (total < 1000) {
    return `${String(total)}ms`;
  }
  if (total < 60_000) {
    return `${String(Math.floor(total / 1000))}.${String(Math.floor((total % 1000) / 100))}s`;
  }
  const pad = (n: number): string => String(n).padStart(2, "0");
  const seconds = Math.floor(total / 1000) % 60;
  const minutes = Math.floor(total / 60_000);
  if (minutes < 60) {
    return `${String(minutes)}m ${pad(seconds)}s`;
  }
  return `${String(Math.floor(minutes / 60))}h ${pad(minutes % 60)}m ${pad(seconds)}s`;
}

/** A check command's duration as summary.html writes it: "18.2 s" under a minute, else as `formatDuration`. */
export function formatCheckDuration(ms: number): string {
  const total = Math.max(0, Math.floor(ms));
  if (total >= 60_000) {
    return formatDuration(total);
  }
  return `${(Math.floor(total / 100) / 10).toFixed(1)} s`;
}

/** Time a worker has run: until `endedAt`, or `now` while it is active; "-" before it started. */
export function formatElapsed(startedAt: number | null, endedAt: number | null, now: number): string {
  if (startedAt === null) {
    return "-";
  }
  return formatDuration((endedAt ?? now) - startedAt);
}

/** The first 7 characters of a commit hash, git's default. */
export function shortSha(sha: string): string {
  return sha.slice(0, 7);
}

/** The first non-empty line, trimmed and cut to `max` characters; "..." marks a cut. */
export function oneLine(text: string, max: number): string {
  const lines = text.trim().split("\n");
  const line = (lines.find((candidate) => candidate.trim() !== "") ?? "").trim();
  const chars = Array.from(line);
  return chars.length > max || lines.length > 1 ? `${chars.slice(0, max).join("")}...` : line;
}

/** What a worker did last, on one line ("said: ...", "$ command", "Tool target"). */
export function formatLastStep(step: LastStep | null, max = 100): string {
  if (step === null) {
    return "";
  }
  switch (step.kind) {
    case "message":
      return `said: ${oneLine(step.text, max)}`;
    case "command":
      return `$ ${oneLine(step.command, max)}`;
    case "tool_call":
      return `${step.tool} ${oneLine(step.target, max)}`.trimEnd();
  }
}

/** Local date and time, e.g. "Nov 7, 2026, 9:30:05 PM". `timeZone` is for tests. */
export function formatAbsolute(ms: number, timeZone?: string): string {
  return new Intl.DateTimeFormat("en-US", { dateStyle: "medium", timeStyle: "medium", timeZone }).format(ms);
}

/** "just now", "5 min ago", "2 h ago", "3 d ago"; the date after 30 days. */
export function formatRelative(ms: number, now: number): string {
  const seconds = Math.floor((now - ms) / 1000);
  if (seconds < 45) {
    return "just now";
  }
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) {
    return `${String(minutes)} min ago`;
  }
  const hours = Math.round(minutes / 60);
  if (hours < 24) {
    return `${String(hours)} h ago`;
  }
  const days = Math.round(hours / 24);
  return days <= 30 ? `${String(days)} d ago` : formatAbsolute(ms);
}

/** A worker card's tokens, "in 1.2K / out 340"; "(est.)" until the provider's totals arrive. */
export function formatCardTokens(usage: TokenUsage, isFinal: boolean): string {
  const text = `in ${formatTokensCompact(usage.input)} / out ${formatTokensCompact(usage.output)}`;
  return isFinal ? text : `${text} (est.)`;
}

/** Time of day, 24 hours, e.g. "21:30:05"; the log rows use it. `timeZone` is for tests. */
export function formatClock(ms: number, timeZone?: string): string {
  return new Intl.DateTimeFormat("en-GB", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hourCycle: "h23",
    timeZone,
  }).format(ms);
}

/** "950 B", "1.5 KiB", "2.0 MiB": the stored length of a raw line. */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${formatNumber(bytes)} B`;
  }
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KiB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

const plurals = new Intl.PluralRules("en-US");

/** Picks the sentence for `count` ("one" or "other" in English) and fills `{count}` with the formatted number. */
export function formatPlural(count: number, forms: { one: string; other: string }): string {
  const form = plurals.select(count) === "one" ? forms.one : forms.other;
  return form.replace("{count}", formatNumber(count));
}

// --- The prototype's short forms (direction 2): small costs and token counts, spans, clock times --

/** A cost as the cards and totals draw it: "$0.43"; more digits only when cents would hide it ("$0.0018"). */
export function formatCostShort(value: number | null): string {
  if (value === null) {
    return "-";
  }
  if (value === 0 || Math.abs(value) >= 0.01) {
    return `$${value.toFixed(2)}`;
  }
  return `$${value.toFixed(4)}`;
}

/** "391k", "1.2M": all four counts of a usage together, lower-case like the prototype; plain below 1,000. */
export function formatTokensShort(usage: TokenUsage): string {
  const total = usage.input + usage.output + usage.cache_read + usage.cache_write;
  const trim = (value: number): string => value.toFixed(value < 10 ? 1 : 0).replace(/\.0$/, "");
  if (total < 1000) {
    return formatNumber(total);
  }
  // Round first, then pick the unit: 999,600 is "1M", never "1000k".
  const thousands = trim(total / 1000);
  return Number(thousands) < 1000 ? `${thousands}k` : `${trim(total / 1_000_000)}M`;
}

const lists = new Intl.ListFormat("en-GB", { style: "long", type: "conjunction" });

/**
 * Between inline facts ("version 1 · 2 min ago"): a middle dot between three-per-em spaces
 * (U+2004), a fixed third of the font size. The UI face's word space is narrow, so plain spaces
 * would crowd the dot at 12px.
 */
export const SEPARATOR = "\u2004\u00b7\u2004";

/** Inline facts joined by {@link SEPARATOR}. */
export function joinFacts(parts: readonly string[]): string {
  return parts.join(SEPARATOR);
}

/** A list as a phrase: "s1", "s1 and s2", "s1, s2 and s3". */
export function formatList(items: readonly string[]): string {
  return lists.format(items);
}

/** How long something has waited, whole minutes: "under 1 min", "3 min", "2 h", "3 d". */
export function formatSpan(ms: number): string {
  const minutes = Math.floor(Math.max(0, ms) / 60_000);
  if (minutes < 1) {
    return "under 1 min";
  }
  if (minutes < 60) {
    return `${String(minutes)} min`;
  }
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${String(hours)} h` : `${String(Math.floor(hours / 24))} d`;
}

/** Time of day without seconds, 24 hours: "13:32". The activity timeline uses it. `timeZone` is for tests. */
export function formatClockShort(ms: number, timeZone?: string): string {
  return new Intl.DateTimeFormat("en-GB", { hour: "2-digit", minute: "2-digit", hourCycle: "h23", timeZone }).format(ms);
}

/** When something started, for the Home list: the time today, "yesterday", "4 days ago", then the date. */
export function formatStarted(ms: number, now: number, timeZone?: string): string {
  const day = (value: number): number => {
    const parts = new Intl.DateTimeFormat("en-US", { year: "numeric", month: "numeric", day: "numeric", timeZone }).formatToParts(value);
    const part = (type: string): number => Number(parts.find((candidate) => candidate.type === type)?.value ?? 0);
    return Math.floor(Date.UTC(part("year"), part("month") - 1, part("day")) / 86_400_000);
  };
  const days = day(now) - day(ms);
  if (days <= 0) {
    return formatClockShort(ms, timeZone);
  }
  if (days === 1) {
    return "yesterday";
  }
  return days <= 30 ? `${String(days)} days ago` : formatAbsolute(ms, timeZone);
}

// --- Plans ------------------------------------------------------------------------------------

/** A model id as the prototype's chips write it: "claude-haiku-5-5" as "haiku-5-5". */
export function shortModel(model: string): string {
  return model.replace(/^claude-/, "");
}

/**
 * A Claude model by its family, as the board's cards and the graph's nodes write it:
 * "claude-haiku-5-5" is "haiku". Other models keep their whole name.
 */
export function modelFamily(model: string): string {
  const family = /^claude-([a-z]+)(?:-\d+)*$/.exec(model)?.[1];
  return family ?? model;
}

/** Short names side by side, as the plan's Runs column writes them: "1, 3". */
export function formatCommaList(items: readonly string[]): string {
  return items.join(", ");
}
