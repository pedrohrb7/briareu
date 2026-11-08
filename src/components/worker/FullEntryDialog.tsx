import { useEffect, useRef, useState } from "react";

import type { LogEntryView } from "../../bindings/LogEntryView";
import type { RawLineView } from "../../bindings/RawLineView";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { toApiCallError } from "../../lib/transport";
import { formatBytes, formatClock, formatNumber } from "../../lib/format";
import { Button } from "../../ui/Button";
import { CopyButton } from "../../ui/CopyButton";
import { Dialog } from "../../ui/Dialog";
import { Notice } from "../../ui/Notice";
import { Spinner } from "../../ui/Spinner";
import { displayEntry } from "./entryDisplay";
import styles from "./FullEntryDialog.module.css";
import {
  FULL_CLOSE,
  FULL_COPY,
  FULL_ERROR,
  FULL_LOADING,
  FULL_RAW_TITLE,
  FULL_ENTRY_TITLE,
  FULL_STORED_CUT,
  fullEntryMeta,
  fullRawMeta,
  RETRY,
} from "./messages";

export type FullTarget = { kind: "entry"; entry: LogEntryView } | { kind: "raw"; line: RawLineView };

interface FullEntryDialogProps {
  /** What to show in full; `null` keeps the dialog closed. */
  target: FullTarget | null;
  workerId: string;
  onClose: () => void;
}

interface Full {
  meta: string;
  headline: string | null;
  text: string;
  /** The stored raw line itself was cut, so there is nothing more to fetch. */
  storedCut: boolean;
}

type Loaded =
  | { status: "loading" }
  | { status: "error"; message: string }
  | { status: "ready"; full: Full };

function fullOfEntry(entry: LogEntryView): Full {
  const shown = displayEntry(entry);
  return {
    meta: fullEntryMeta(formatClock(entry.ts), formatNumber(entry.seq)),
    headline: shown.headline === null ? shown.label : `${shown.label}: ${shown.headline}`,
    text: shown.body ?? "",
    storedCut: false,
  };
}

function fullOfRaw(line: RawLineView): Full {
  return {
    meta: fullRawMeta(formatNumber(line.line_seq), formatBytes(line.byte_len)),
    headline: null,
    text: line.text,
    storedCut: line.truncated,
  };
}

/** Whether the row in the list had only part of it: then the core is asked for the whole. */
function isCut(target: FullTarget): boolean {
  return target.kind === "entry" ? target.entry.truncated : target.line.truncated;
}

/**
 * The whole text of a log entry or raw line. Entries and lines cut by the core (16 KiB) are
 * fetched with `get_log_entry` / `get_raw_line`; ones that were only collapsed in the list are
 * shown from what the list holds.
 */
export function FullEntryDialog({ target, workerId, onClose }: FullEntryDialogProps) {
  return target === null ? null : <Surface target={target} workerId={workerId} onClose={onClose} />;
}

function Surface({ target, workerId, onClose }: Omit<FullEntryDialogProps, "target"> & { target: FullTarget }) {
  const store = useAppStoreApi();
  const close = useRef<HTMLButtonElement>(null);
  const [attempt, setAttempt] = useState(0);
  const [loaded, setLoaded] = useState<Loaded>(() =>
    isCut(target)
      ? { status: "loading" }
      : { status: "ready", full: target.kind === "entry" ? fullOfEntry(target.entry) : fullOfRaw(target.line) },
  );

  useEffect(() => {
    if (!isCut(target)) {
      return;
    }
    let current = true;
    const request =
      target.kind === "entry"
        ? store.getFullEntry(workerId, target.entry.seq).then(fullOfEntry)
        : store.getFullRawLine(workerId, target.line.line_seq).then(fullOfRaw);
    request.then(
      (full) => {
        if (current) {
          setLoaded({ status: "ready", full });
        }
      },
      (error: unknown) => {
        if (current) {
          setLoaded({ status: "error", message: toApiCallError(error).error.message });
        }
      },
    );
    return () => {
      current = false;
    };
  }, [store, workerId, target, attempt]);

  return (
    <Dialog
      open
      size="wide"
      title={target.kind === "entry" ? FULL_ENTRY_TITLE : FULL_RAW_TITLE}
      onClose={onClose}
      initialFocus={close}
      footer={
        <>
          {loaded.status === "ready" ? <CopyButton variant="button" value={loaded.full.text} label={FULL_COPY} /> : null}
          <Button ref={close} onClick={onClose}>
            {FULL_CLOSE}
          </Button>
        </>
      }
    >
      {loaded.status === "loading" ? (
        <p className={styles.status} role="status">
          <Spinner /> {FULL_LOADING}
        </p>
      ) : loaded.status === "error" ? (
        <div className={styles.error}>
          <Notice tone="danger" title={FULL_ERROR} role="alert">
            <p className={styles.reason}>{loaded.message}</p>
          </Notice>
          <div>
            <Button
              size="sm"
              onClick={() => {
                setLoaded({ status: "loading" });
                setAttempt(attempt + 1);
              }}
            >
              {RETRY}
            </Button>
          </div>
        </div>
      ) : (
        <div className={styles.content}>
          <p className={styles.meta}>{loaded.full.meta}</p>
          {loaded.full.headline === null ? null : <p className={styles.headline}>{loaded.full.headline}</p>}
          {loaded.full.storedCut ? <Notice tone="info">{FULL_STORED_CUT}</Notice> : null}
          <pre className={styles.text} tabIndex={0}>
            {loaded.full.text}
          </pre>
        </div>
      )}
    </Dialog>
  );
}
