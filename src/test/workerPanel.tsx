// Renders a worker panel (or anything inside it) against a store whose transport serves one
// worker with a given log and raw lines. The worker is opened through the store, as the page does.

import type { ReactElement } from "react";

import type { ApplyView } from "../bindings/ApplyView";
import type { LogEntryView } from "../bindings/LogEntryView";
import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";
import type { QuestionView } from "../bindings/QuestionView";
import type { RawLineView } from "../bindings/RawLineView";
import type { WorkerView } from "../bindings/WorkerView";
import { FakeTransport } from "./fakeTransport";
import { summary, emptyLeaderDetail } from "./fixtures";
import { readyTransport, renderWithStore } from "./render";

interface Options {
  entries?: LogEntryView[];
  lines?: RawLineView[];
  /** Pages of raw lines to serve one by one; `lines` is served as a single page otherwise. */
  rawPages?: RawLineView[][];
  /** The questions of the orchestration (a waiting worker's, and the one the leader forwards). */
  questions?: QuestionView[];
  /** Changes to the orchestration's summary (its mode is manual by default). */
  summary?: Partial<OrchestrationSummary>;
  /** The applies of the orchestration, for a worker whose result is in the folder. */
  applies?: ApplyView[];
}

export function serveWorker(
  worker: WorkerView,
  { entries = [], lines = [], rawPages, questions = [], summary: summaryOverrides = {}, applies = [] }: Options = {},
): FakeTransport {
  const pages = rawPages ?? [lines];
  return readyTransport()
    .on("get_orchestration", {
      cursor: 5,
      summary: summary(worker.orchestration_id, summaryOverrides),
      tasks: [],
      ...emptyLeaderDetail,
      questions,
      applies,
      workers: [worker],
    })
    .on("get_worker_log", { entries, last_seq: entries.at(-1)?.seq ?? 0, more: false })
    .on("get_raw_lines", (request) => {
      const after = request.params.after_line_seq;
      const index = pages.findIndex((page) => (page.at(-1)?.line_seq ?? 0) > after);
      const page = pages[index] ?? [];
      return { lines: page, more: index >= 0 && index < pages.length - 1 };
    });
}

/** Renders `ui`, then opens the worker the way a click on its card does. */
export function renderForWorker(ui: ReactElement, worker: WorkerView, transport: FakeTransport) {
  const result = renderWithStore(ui, transport);
  result.store.selectView({ kind: "orchestration", id: worker.orchestration_id, workerId: worker.id });
  return result;
}
