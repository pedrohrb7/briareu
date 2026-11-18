import { useCallback, useMemo, useState } from "react";

import type { LogEntryView } from "../../bindings/LogEntryView";
import type { WorkerView } from "../../bindings/WorkerView";
import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { isCancellable, isTicking } from "../../lib/board";
import { buildEventRows } from "./eventRows";
import { EventRow } from "./EventRow";
import { FullEntryDialog, type FullTarget } from "./FullEntryDialog";
import { EVENTS_ERROR, EVENTS_LABEL, emptyEvents, LOADING_EVENTS } from "./messages";
import { EmptyState, ErrorState, LoadingState } from "./PanelState";
import { VirtualLog } from "./VirtualLog";

function emptyKind(worker: WorkerView): "queued" | "running" | "ended" {
  if (isTicking(worker.state)) {
    return "running";
  }
  return isCancellable(worker.state) ? "queued" : "ended";
}

/** The Events tab: the worker's log in order (rule 14), virtualized, following the tail. */
export function EventStream({ worker }: { worker: WorkerView }) {
  const store = useAppStoreApi();
  const log = useAppStore((state) => state.logs.get(worker.id));
  const [full, setFull] = useState<FullTarget | null>(null);
  const rows = useMemo(() => buildEventRows(log?.entries ?? [], worker.config_source), [log?.entries, worker.config_source]);

  const showFull = useCallback((entry: LogEntryView) => {
    setFull({ kind: "entry", entry });
  }, []);
  const closeFull = useCallback(() => {
    setFull(null);
  }, []);
  const getItemKey = useCallback((index: number) => rows[index]?.entry.seq ?? index, [rows]);
  const renderRow = useCallback(
    (index: number) => {
      const row = rows[index];
      return row === undefined ? null : <EventRow row={row} onShowFull={showFull} />;
    },
    [rows, showFull],
  );

  if (log === undefined || (rows.length === 0 && (log.loading || (!log.complete && log.error === null)))) {
    return <LoadingState label={LOADING_EVENTS} />;
  }
  if (rows.length === 0 && log.error !== null) {
    return (
      <ErrorState
        message={EVENTS_ERROR}
        error={log.error}
        onRetry={() => {
          store.reloadWorkerLog(worker.id);
        }}
      />
    );
  }
  if (rows.length === 0) {
    return <EmptyState>{emptyEvents(emptyKind(worker))}</EmptyState>;
  }

  return (
    <>
      {/* A later page that failed: what is on screen stays, with a way to ask again. */}
      {log.error === null ? null : (
        <ErrorState
          message={EVENTS_ERROR}
          error={log.error}
          onRetry={() => {
            store.reloadWorkerLog(worker.id);
          }}
        />
      )}
      <VirtualLog label={EVENTS_LABEL} count={rows.length} getItemKey={getItemKey} renderRow={renderRow} />
      <FullEntryDialog target={full} onClose={closeFull} workerId={worker.id} />
    </>
  );
}
