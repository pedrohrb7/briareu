import { useEffect, useId, useRef, useState, type RefObject } from "react";

import type { WorkerView } from "../../bindings/WorkerView";
import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { isCancellable, neverStarted } from "../../lib/board";
import { formatNumber } from "../../lib/format";
import { ApiCallError, toApiCallError } from "../../lib/transport";
import { Badge } from "../../ui/Badge";
import { Button } from "../../ui/Button";
import { CopyButton } from "../../ui/CopyButton";
import { Dialog } from "../../ui/Dialog";
import { AlertIcon, CloseIcon } from "../../ui/icons";
import { Notice } from "../../ui/Notice";
import { StateBadge } from "../../ui/StateBadge";
import { Tabs, type TabItem } from "../../ui/Tabs";
import { useToast } from "../../ui/toastContext";
import { ChangedFiles } from "./ChangedFiles";
import { DenialsList } from "./DenialsList";
import { EventStream } from "./EventStream";
import {
  BRANCH_LABEL,
  BYPASS_LABEL,
  CANCEL_ALREADY_ENDED,
  CANCEL_DIALOG_KEEP,
  CANCEL_DIALOG_TITLE,
  CANCEL_FAILED,
  CANCEL_WORKER,
  CANCELLING,
  cancelDialogText,
  COPY_BRANCH,
  COPY_WORKTREE,
  DEFAULT_MODEL_LABEL,
  exitText,
  FAILURE_TEXT,
  hintText,
  interruptedText,
  PANEL_CLOSE,
  PANEL_NOT_FOUND,
  providerLabel,
  TAB_EVENTS,
  TAB_FILES,
  TAB_LIST_LABEL,
  TAB_RAW,
  WORKTREE_LABEL,
} from "./messages";
import { RawLines } from "./RawLines";
import styles from "./WorkerPanel.module.css";
import { WorkerNumbers } from "./WorkerNumbers";

type TabId = "events" | "raw" | "files";

interface WorkerPanelProps {
  workerId: string;
  onClose: () => void;
}

/**
 * The side panel of one worker (rules 14 to 18, 20): state and failure, where its worktree is,
 * what was denied, Cancel while it is active, and the Events, Raw and Changed files tabs. A
 * labelled region; focus moves to its title when it opens.
 */
export function WorkerPanel({ workerId, onClose }: WorkerPanelProps) {
  const worker = useAppStore((state) => state.workers.get(workerId));
  const titleId = useId();
  const title = useRef<HTMLHeadingElement>(null);

  // Focus moves to the title when the panel opens, and again if the worker arrives after it.
  const found = worker !== undefined;
  useEffect(() => {
    title.current?.focus();
  }, [found]);

  return (
    <aside className={styles.panel} aria-labelledby={titleId}>
      {worker === undefined ? (
        <div className={styles.summary}>
          <div className={styles.titleRow}>
            <h2 id={titleId} ref={title} tabIndex={-1} className={styles.title}>
              {PANEL_NOT_FOUND}
            </h2>
            <CloseButton onClose={onClose} />
          </div>
        </div>
      ) : (
        <Loaded worker={worker} titleId={titleId} title={title} onClose={onClose} />
      )}
    </aside>
  );
}

function CloseButton({ onClose }: { onClose: () => void }) {
  return (
    <Button variant="ghost" size="sm" aria-label={PANEL_CLOSE} title={PANEL_CLOSE} icon={<CloseIcon />} onClick={onClose} />
  );
}

interface LoadedProps {
  worker: WorkerView;
  titleId: string;
  title: RefObject<HTMLHeadingElement | null>;
  onClose: () => void;
}

function Loaded({ worker, titleId, title, onClose }: LoadedProps) {
  const [tab, setTab] = useState<TabId>("events");
  const exit = worker.exit === null ? null : exitText(worker.exit.code, worker.exit.signal);
  const failure = worker.state === "failed" ? worker.failure : null;

  const tabs: TabItem<TabId>[] = [
    { id: "events", label: TAB_EVENTS },
    { id: "raw", label: TAB_RAW },
    {
      id: "files",
      label: TAB_FILES,
      ...(worker.changed_files === null ? {} : { badge: formatNumber(worker.changed_files.length) }),
    },
  ];

  return (
    <>
      <div className={styles.summary}>
        <div className={styles.titleRow}>
          <h2 id={titleId} ref={title} tabIndex={-1} className={styles.title} title={worker.title}>
            {worker.title}
          </h2>
          <div className={styles.actions}>
            <CancelControl worker={worker} />
            <CloseButton onClose={onClose} />
          </div>
        </div>

        <div className={styles.status}>
          <StateBadge state={worker.state} />
          <Badge>{providerLabel(worker.provider)}</Badge>
          {worker.model === null ? <Badge>{DEFAULT_MODEL_LABEL}</Badge> : <Badge font="mono">{worker.model}</Badge>}
          {worker.bypass_permissions ? (
            <Badge tone="warning" icon={<AlertIcon />}>
              {BYPASS_LABEL}
            </Badge>
          ) : null}
        </div>

        <WorkerNumbers worker={worker} />

        {failure === null ? null : (
          <Notice tone="danger" title={FAILURE_TEXT[failure.reason]}>
            {failure.message === null ? null : <p className={styles.mono}>{failure.message}</p>}
            {exit === null || failure.message !== null ? null : <p>{exit}</p>}
          </Notice>
        )}
        {worker.state === "interrupted" ? <Notice tone="warning" title={interruptedText(neverStarted(worker))} /> : null}
        {worker.hints.map((hint) => (
          <Notice key={hint.kind} tone="info">
            <p>{hintText(hint)}</p>
          </Notice>
        ))}

        {worker.state === "queued" || neverStarted(worker) ? null : (
          <dl className={styles.where}>
            <Location label={WORKTREE_LABEL} value={worker.worktree_path} copyLabel={COPY_WORKTREE} />
            <Location label={BRANCH_LABEL} value={worker.branch} copyLabel={COPY_BRANCH} />
          </dl>
        )}

        <DenialsList denials={worker.denials} />
      </div>

      <Tabs label={TAB_LIST_LABEL} tabs={tabs} value={tab} onValueChange={setTab}>
        {tab === "events" ? <EventStream worker={worker} /> : null}
        {tab === "raw" ? <RawLines worker={worker} /> : null}
        {tab === "files" ? <ChangedFiles worker={worker} /> : null}
      </Tabs>
    </>
  );
}

function Location({ label, value, copyLabel }: { label: string; value: string; copyLabel: string }) {
  return (
    <div className={styles.location}>
      <dt>{label}</dt>
      <dd className={styles.value}>{value}</dd>
      <CopyButton value={value} label={copyLabel} />
    </div>
  );
}

/** Rule 17: Cancel while queued, starting or running, after a confirmation. */
function CancelControl({ worker }: { worker: WorkerView }) {
  const store = useAppStoreApi();
  const toasts = useToast();
  const [asking, setAsking] = useState(false);
  const [pending, setPending] = useState(false);
  const [requested, setRequested] = useState(false);
  const keep = useRef<HTMLButtonElement>(null);

  if (!isCancellable(worker.state)) {
    return null;
  }
  if (requested) {
    return (
      <span className={styles.cancelling} role="status">
        {CANCELLING}
      </span>
    );
  }

  async function cancel(): Promise<void> {
    setPending(true);
    try {
      await store.cancelWorker(worker.id);
      setRequested(true);
    } catch (raw) {
      const error = toApiCallError(raw);
      if (error instanceof ApiCallError && error.error.code === "conflict") {
        toasts.push({ tone: "info", message: CANCEL_ALREADY_ENDED });
      } else {
        toasts.push({ tone: "error", message: CANCEL_FAILED, detail: error.error.message });
      }
    } finally {
      setPending(false);
      setAsking(false);
    }
  }

  return (
    <>
      <Button
        variant="danger"
        size="sm"
        onClick={() => {
          setAsking(true);
        }}
      >
        {CANCEL_WORKER}
      </Button>
      <Dialog
        open={asking}
        title={CANCEL_DIALOG_TITLE}
        onClose={() => {
          if (!pending) {
            setAsking(false);
          }
        }}
        initialFocus={keep}
        footer={
          <>
            <Button
              ref={keep}
              onClick={() => {
                setAsking(false);
              }}
            >
              {CANCEL_DIALOG_KEEP}
            </Button>
            <Button
              variant="danger"
              pending={pending}
              onClick={() => {
                void cancel();
              }}
            >
              {CANCEL_WORKER}
            </Button>
          </>
        }
      >
        <p>{cancelDialogText(worker.state !== "queued")}</p>
      </Dialog>
    </>
  );
}
