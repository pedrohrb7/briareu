import { describe, expect, it } from "vitest";

import { entryWith } from "../../test/fixtures";
import { buildEventRows } from "./eventRows";

const command = (seq: number, call: string) => entryWith(seq, { source: "agent", event: { kind: "command", call_id: call, command: "ls" } });
const result = (seq: number, call: string) =>
  entryWith(seq, { source: "agent", event: { kind: "tool_result", call_id: call, is_error: false, output: "out" } });
const message = (seq: number) => entryWith(seq, { source: "agent", event: { kind: "message", text: "hi" } });

describe("buildEventRows", () => {
  it("folds a result into the command or tool call it answers", () => {
    const rows = buildEventRows([command(1, "a"), message(2), result(3, "a")]);
    expect(rows.map((row) => row.entry.seq)).toEqual([1, 2]);
    expect(rows[0]?.result?.seq).toBe(3);
    expect(rows[1]?.result).toBeNull();
  });

  it("keeps a result that has no call before it as a row of its own", () => {
    const rows = buildEventRows([result(1, "a"), command(2, "a"), result(3, "a")]);
    expect(rows.map((row) => row.entry.seq)).toEqual([1, 2]);
    expect(rows[1]?.result?.seq).toBe(3);
  });

  it("pairs interleaved calls by their id, and a second result for the same call stays visible", () => {
    const rows = buildEventRows([command(1, "a"), command(2, "b"), result(3, "b"), result(4, "a"), result(5, "a")]);
    expect(rows.map((row) => [row.entry.seq, row.result?.seq ?? null])).toEqual([
      [1, 4],
      [2, 3],
      [5, null],
    ]);
  });

  it("returns no rows for no entries", () => {
    expect(buildEventRows([])).toEqual([]);
  });
});
