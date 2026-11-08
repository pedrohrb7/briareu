import { useCallback, useEffect, useState } from "react";

import type { RawLineView } from "../../bindings/RawLineView";
import type { WorkerView } from "../../bindings/WorkerView";
import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { formatBytes, formatNumber } from "../../lib/format";
import { Badge } from "../../ui/Badge";
import { Button } from "../../ui/Button";
import { AlertIcon } from "../../ui/icons";
import { cx } from "../../ui/cx";
import { previewOf } from "./entryDisplay";
import { FullEntryDialog, type FullTarget } from "./FullEntryDialog";
import {
  EMPTY_RAW,
  INVALID_UTF8,
  LOADING_RAW,
  RAW_ERROR,
  RAW_LABEL,
  rawLineNumber,
  SHOW_FULL,
} from "./messages";
import { EmptyState, ErrorState, LoadingState } from "./PanelState";
import styles from "./RawLines.module.css";
import { VirtualLog } from "./VirtualLog";

/** A raw line is one long line of JSON: fewer lines, more characters than a log entry. */
const RAW_PREVIEW_LINES = 3;
const RAW_PREVIEW_CHARS = 200;
/** Ask for the next page when the view is this close to the last line held. */
const PREFETCH_ROWS = 20;

function RawRow({ line, onShowFull }: { line: RawLineView; onShowFull: (line: RawLineView) => void }) {
  const preview = previewOf(line.text, RAW_PREVIEW_LINES, RAW_PREVIEW_CHARS);
  const number = formatNumber(line.line_seq);
  return (
    <div className={styles.row}>
      <div className={styles.head}>
        <span className={cx(styles.number, "tabular")}>{rawLineNumber(number)}</span>
        <span className={cx(styles.bytes, "tabular")}>{formatBytes(line.byte_len)}</span>
        {line.valid_utf8 ? null : (
          <Badge tone="warning" icon={<AlertIcon />}>
            {INVALID_UTF8}
          </Badge>
        )}
      </div>
      <pre className={styles.text}>{preview.text}</pre>
      {preview.cut || line.truncated ? (
        <Button
          variant="ghost"
          size="sm"
          className={styles.showFull}
          aria-label={`${SHOW_FULL}: ${rawLineNumber(number)}`}
          onClick={() => {
            onShowFull(line);
          }}
        >
          {SHOW_FULL}
        </Button>
      ) : null}
    </div>
  );
}

/** The Raw tab: the original stdout lines, paged on demand while the user scrolls. */
export function RawLines({ worker }: { worker: WorkerView }) {
  const store = useAppStoreApi();
  const raw = useAppStore((state) => state.rawLines.get(worker.id));
  const [full, setFull] = useState<FullTarget | null>(null);
  const lines = raw?.lines;
  const complete = raw?.complete === true;
  const busy = raw?.loading === true;

  useEffect(() => {
    store.loadRawLines(worker.id);
  }, [store, worker.id]);

  const onVisibleEnd = useCallback(
    (lastIndex: number) => {
      if (lines !== undefined && !complete && !busy && lastIndex >= lines.length - PREFETCH_ROWS) {
        store.loadRawLines(worker.id);
      }
    },
    [store, worker.id, lines, complete, busy],
  );
  const showFull = useCallback((line: RawLineView) => {
    setFull({ kind: "raw", line });
  }, []);
  const closeFull = useCallback(() => {
    setFull(null);
  }, []);
  const getItemKey = useCallback((index: number) => lines?.[index]?.line_seq ?? index, [lines]);
  const renderRow = useCallback(
    (index: number) => {
      const line = lines?.[index];
      return line === undefined ? null : <RawRow line={line} onShowFull={showFull} />;
    },
    [lines, showFull],
  );

  if (raw === undefined || lines === undefined || (lines.length === 0 && (raw.loading || (!raw.complete && raw.error === null)))) {
    return <LoadingState label={LOADING_RAW} />;
  }
  if (lines.length === 0 && raw.error !== null) {
    return (
      <ErrorState
        message={RAW_ERROR}
        error={raw.error}
        onRetry={() => {
          store.loadRawLines(worker.id);
        }}
      />
    );
  }
  if (lines.length === 0) {
    return <EmptyState>{EMPTY_RAW}</EmptyState>;
  }
  return (
    <>
      {raw.error === null ? null : (
        <ErrorState
          message={RAW_ERROR}
          error={raw.error}
          onRetry={() => {
            store.loadRawLines(worker.id);
          }}
        />
      )}
      <VirtualLog
        label={RAW_LABEL}
        count={lines.length}
        getItemKey={getItemKey}
        renderRow={renderRow}
        onVisibleEnd={onVisibleEnd}
      />
      <FullEntryDialog target={full} onClose={closeFull} workerId={worker.id} />
    </>
  );
}
