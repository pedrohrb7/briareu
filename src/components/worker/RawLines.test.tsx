import { act, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { RawLineView } from "../../bindings/RawLineView";
import { useAppStore } from "../../hooks/useAppStore";
import { batch, entry, rawLine, worker } from "../../test/fixtures";
import { mockLayout } from "../../test/layout";
import { renderForWorker, serveWorker } from "../../test/workerPanel";
import { RawLines } from "./RawLines";

function RawLinesOf({ id }: { id: string }) {
  const w = useAppStore((state) => state.workers.get(id));
  return w === undefined ? null : <RawLines worker={w} />;
}

let restoreLayout: () => void;
beforeEach(() => {
  restoreLayout = mockLayout({ viewport: 4000, row: 40 });
});
afterEach(() => {
  restoreLayout();
});

function raw(lines: RawLineView[][] | RawLineView[]) {
  const w = worker("w1", "o1");
  const pages = (Array.isArray(lines[0]) ? lines : [lines]) as RawLineView[][];
  const transport = serveWorker(w, { rawPages: pages });
  return { ...renderForWorker(<RawLinesOf id="w1" />, w, transport), transport };
}

describe("RawLines (the Raw tab)", () => {
  it("shows the original lines with their number and byte length, in monospace", async () => {
    raw([rawLine("w1", 1, { text: '{"type":"system"}', byte_len: 17 }), rawLine("w1", 2, { byte_len: 1536 })]);

    expect(await screen.findByText('{"type":"system"}')).toBeInTheDocument();
    expect(screen.getByText("Line 1")).toBeInTheDocument();
    expect(screen.getByText("17 B")).toBeInTheDocument();
    expect(screen.getByText("1.5 KiB")).toBeInTheDocument();
    expect(screen.getByText('{"type":"system"}').tagName).toBe("PRE");
    expect(screen.getByRole("region", { name: "Raw lines" })).toBeInTheDocument();
  });

  it("marks a line that was not valid UTF-8", async () => {
    raw([rawLine("w1", 1, { text: "bad �� bytes", valid_utf8: false })]);
    expect(await screen.findByText("Invalid UTF-8")).toBeInTheDocument();
    expect(screen.getByText(/bad .* bytes/)).toBeInTheDocument();
  });

  it("shows the whole of a line cut by the core through Show full (get_raw_line), and notes a line cut at the source", async () => {
    const full = "y".repeat(40_000);
    const { user, transport } = raw([rawLine("w1", 7, { text: "y".repeat(16_384), byte_len: 40_000, truncated: true })]);
    transport.on("get_raw_line", rawLine("w1", 7, { text: full, byte_len: 40_000, truncated: false }));

    await user.click(await screen.findByRole("button", { name: "Show full: Line 7" }));

    const dialog = await screen.findByRole("dialog", { name: "Full raw line" });
    await waitFor(() => {
      expect(within(dialog).getByText(full)).toBeInTheDocument();
    });
    expect(within(dialog).getByText("Raw line 7, 39.1 KiB")).toBeInTheDocument();
    expect(transport.callsTo("get_raw_line")[0]).toEqual({ method: "get_raw_line", params: { worker_id: "w1", line_seq: 7 } });
    expect(within(dialog).queryByText(/cut at the size limit/)).toBeNull();

    await user.keyboard("{Escape}");
    transport.on("get_raw_line", rawLine("w1", 7, { text: "still cut", truncated: true }));
    await user.click(screen.getByRole("button", { name: "Show full: Line 7" }));
    expect(await screen.findByText(/stored line itself was cut at the size limit/)).toBeInTheDocument();
  });

  it("collapses a long line that was not cut and shows it from what the list holds", async () => {
    const text = `{"data":"${"q".repeat(900)}"}`;
    const { user, transport } = raw([rawLine("w1", 1, { text, byte_len: text.length })]);

    await user.click(await screen.findByRole("button", { name: "Show full: Line 1" }));

    expect(await screen.findByRole("dialog")).toHaveTextContent(text);
    expect(transport.callsTo("get_raw_line")).toHaveLength(0);
  });

  it("keeps asking for pages while the user is near the end, until the lines are complete", async () => {
    const page = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => rawLine("w1", from + i));
    const { transport } = raw([page(1, 30), page(31, 60), page(61, 70)]);

    expect(await screen.findByText("Line 70")).toBeInTheDocument();
    expect(transport.callsTo("get_raw_lines").map((call) => (call.method === "get_raw_lines" ? call.params.after_line_seq : -1))).toEqual([
      0, 30, 60,
    ]);
  });

  it("asks for lines that arrive while the tab is open (they are not streamed)", async () => {
    const { transport } = raw([rawLine("w1", 1)]);
    await screen.findByText("Line 1");
    transport.on("get_raw_lines", { lines: [rawLine("w1", 2)], more: false });

    act(() => {
      transport.lastSubscription.push({ type: "batch", ...batch({ cursor: 300, entries: [entry(300, "w1", 1)] }) });
    });
    expect(await screen.findByText("Line 2")).toBeInTheDocument();
  });

  it("shows a loading state, an empty state and an error with Retry", async () => {
    const w = worker("w1", "o1");
    const transport = serveWorker(w);
    let release: () => void = () => undefined;
    transport.on("get_raw_lines", () => new Promise((resolve) => {
      release = () => {
        resolve({ lines: [], more: false });
      };
    }));
    const { unmount } = renderForWorker(<RawLinesOf id="w1" />, w, transport);
    expect(await screen.findByText("Loading raw lines...")).toBeInTheDocument();
    release();
    expect(await screen.findByText("No output lines yet.")).toBeInTheDocument();
    unmount();

    const failing = serveWorker(w);
    failing.fail("get_raw_lines", { code: "internal", message: "cannot read lines" });
    const { user } = renderForWorker(<RawLinesOf id="w1" />, w, failing);
    expect(await screen.findByRole("alert")).toHaveTextContent("cannot read lines");

    failing.on("get_raw_lines", { lines: [rawLine("w1", 1)], more: false });
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Line 1")).toBeInTheDocument();
  });
});
