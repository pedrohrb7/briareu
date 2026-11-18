import { useContext, useEffect, useId, useRef, useState, type ReactNode, type RefObject } from "react";

import type { WorkerView } from "../../bindings/WorkerView";
import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { isCancellable, isTicking, neverStarted } from "../../lib/board";
import { formatCardTokens, formatClockShort, formatElapsed, formatNumber, formatSpan, formatWorkerCost, shortSha } from "../../lib/format";
import { useNow } from "../../hooks/useNow";
import { forwardOf } from "../../lib/needsYou";
import { ApiCallError, toApiCallError } from "../../lib/transport";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { LinkButton } from "../../ui/LinkButton";
import { CopyButton } from "../../ui/CopyButton";
import { Dialog } from "../../ui/Dialog";
import { Dot } from "../../ui/Dot";
import { CloseIcon, FolderIcon, StopIcon } from "../../ui/icons";
import { StatusText } from "../../ui/StateText";
import { Tabs, type TabItem } from "../../ui/Tabs";
import { useToast } from "../../ui/toastContext";
import { ApplyActionsContext } from "../apply/applyActionsContext";
import { APPLY_THIS_RESULT } from "../board/messages";
import { useOpenFolder } from "../diff/useOpenFolder";
import { focusNeedsItem } from "../leader/needsFocus";
import { ChangedFiles } from "./ChangedFiles";
import { EventStream } from "./EventStream";
import { LoadedSection } from "./LoadedSection";
import {
  ANSWER_ABOVE,
  appliedLine,
  ATTEMPT_LABEL,
  RUNS_LABEL,
  BRANCH_LABEL,
  BYPASS_LABEL,
  CANCEL_ALREADY_ENDED,
  CANCEL_DIALOG_KEEP,
  CANCEL_DIALOG_TITLE,
  CANCEL_FAILED,
  cancelledText,
  CANCELLED_BEFORE_START,
  CANCEL_WORKER,
  CANCELLING,
  cancelDialogText,
  COPY_BRANCH,
  COPY_WORKTREE,
  COST_LABEL,
  DENIED_LIST_LABEL,
  deniedExplanation,
  deniedHeading,
  DEFAULT_MODEL_LABEL,
  exitText,
  FAILURE_TEXT,
  hintText,
  interruptedText,
  PANEL_CLOSE,
  PANEL_NOT_FOUND,
  MODEL_LABEL,
  notInFolder,
  OPEN_FOLDER,
  providerLabel,
  PROVIDER_LABEL,
  TAB_EVENTS,
  TAB_FILES,
  TAB_LIST_LABEL,
  STARTED_FROM_LABEL,
  STATE_WORDS,
  TAB_RAW,
  THE_BASE_COMMIT,
  TOKENS_LABEL,
  WAITING_FOR_SLOT,
  WAITING_LEADER,
  WAITING_YOU,
  withDependencies,
  withTime,
  WORKTREE_LABEL,
} from "./messages";
import { RawLines } from "./RawLines";
import styles from "./WorkerPanel.module.css";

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
  return <Button variant="ghost" aria-label={PANEL_CLOSE} title={PANEL_CLOSE} icon={<CloseIcon />} onClick={onClose} />;
}

interface LoadedProps {
  worker: WorkerView;
  titleId: string;
  title: RefObject<HTMLHeadingElement | null>;
  onClose: () => void;
}

/** The state words and the time that goes with them, ticking while the worker's clock runs. */
function ElapsedLine({ worker, words }: { worker: WorkerView; words: string }) {
  const now = useNow();
  return <>{withTime(words, formatElapsed(worker.started_at, worker.ended_at, now))}</>;
}

function WaitedLine({ since, words }: { since: number; words: string }) {
  const now = useNow();
  return <>{withTime(words, formatSpan(now - since))}</>;
}

/** The words of the state panel's first line: what the worker is doing or what happened to it. */
function stateLine(worker: WorkerView, waitingForYou: boolean): { tone: "run" | "wait" | "ok" | "fail" | "warn" | "quiet"; text: string } {
  switch (worker.state) {
    case "waiting":
      return { tone: "wait", text: waitingForYou ? WAITING_YOU : WAITING_LEADER };
    case "failed":
      return { tone: "fail", text: STATE_WORDS.failed };
    case "succeeded":
      return { tone: "ok", text: STATE_WORDS.succeeded };
    case "interrupted":
      return { tone: "warn", text: STATE_WORDS.interrupted };
    case "starting":
    case "running":
    case "idle":
      return { tone: "run", text: STATE_WORDS[worker.state] };
    case "queued":
    case "cancelled":
    case "dormant":
      return { tone: "quiet", text: STATE_WORDS[worker.state] };
  }
}

const TONE_CLASS = { run: "running", wait: "info", ok: "success", fail: "danger", warn: "warning", quiet: "quiet" } as const;

function Loaded({ worker, titleId, title, onClose }: LoadedProps) {
  const [tab, setTab] = useState<TabId>("events");
  const summary = useAppStore((state) => state.orchestrations.get(worker.orchestration_id));
  const detail = useAppStore((state) => state.details.get(worker.orchestration_id));
  const exit = worker.exit === null ? null : exitText(worker.exit.code, worker.exit.signal);
  const failure = worker.state === "failed" ? worker.failure : null;
  const subtask = detail?.subtasks.find((candidate) => candidate.id === worker.task_id) ?? null;
  const asked = detail?.questions.find((question) => question.id === worker.waiting?.question_id) ?? null;
  // A question to the leader that it forwarded to the user is waiting for the user's answer.
  const forwarded = asked === null ? null : forwardOf(detail?.questions ?? [], asked.id);
  const line = stateLine(worker, asked?.addressed_to !== "leader" || forwarded !== null);
  const ref = subtask?.ref ?? (worker.position === null ? "" : `m${String(worker.position + 1)}`);
  const ran = !(worker.state === "queued" || neverStarted(worker));
  const dependencies = subtask?.depends_on.map((link) => link.ref) ?? [];
  // The leader's inspector (spec 10, "Leader panel"): its events and raw output, no files and no Cancel.
  const leader = worker.role === "leader";
  const startedFrom = leader ? null : (worker.base_commit ?? summary?.base_commit ?? null);
  // A manual orchestration has no leader to merge results: each finished worker's result is applied on its own (rule 18).
  const applicable = summary?.mode === "manual" && !leader && worker.state === "succeeded";
  const appliedAt = detail?.applies.find((apply) => apply.id === worker.applied_by)?.applied_at ?? null;
  const openFolder = useOpenFolder(worker.orchestration_id);

  const tabs: TabItem<TabId>[] = [
    { id: "events", label: TAB_EVENTS },
    { id: "raw", label: TAB_RAW },
    ...(leader
      ? []
      : [
          {
            id: "files" as const,
            label: TAB_FILES,
            ...(worker.changed_files === null ? {} : { badge: formatNumber(worker.changed_files.length) }),
          },
        ]),
  ];

  return (
    <>
      <div className={styles.summary}>
        <div className={styles.titleRow}>
          <Dot kind={worker.denials.length > 0 && worker.state === "running" ? "warning" : worker.state} />
          <h2 id={titleId} ref={title} tabIndex={-1} className={styles.title} title={worker.title}>
            {worker.title}
          </h2>
          {ref === "" ? null : <span className={cx("mono", styles.ref)}>{ref}</span>}
          <div className={styles.actions}>
            {leader ? null : <CancelControl worker={worker} />}
            <CloseButton onClose={onClose} />
          </div>
        </div>

        <div className={styles.status}>
          <span className={cx(styles.statusText, styles[TONE_CLASS[line.tone]])}>
            {worker.state === "waiting" && worker.waiting !== null ? (
              <WaitedLine since={worker.waiting.since} words={line.text} />
            ) : isTicking(worker.state) && worker.started_at !== null ? (
              <ElapsedLine worker={worker} words={line.text} />
            ) : applicable && worker.applied_by !== null ? (
              withTime(line.text, appliedLine(appliedAt === null ? null : formatClockShort(appliedAt)))
            ) : ran && worker.started_at !== null && worker.ended_at !== null ? (
              withTime(line.text, formatElapsed(worker.started_at, worker.ended_at, 0))
            ) : (
              line.text
            )}
          </span>
          {asked === null ? null : <p className={styles.statusText}>{asked.question}</p>}
          {forwarded === null ? null : (
            <LinkButton
              className={styles.answerAbove}
              onClick={() => {
                focusNeedsItem(`question:${forwarded.ref}`);
              }}
            >
              {ANSWER_ABOVE}
            </LinkButton>
          )}
          {worker.state === "queued" ? <p className={styles.quiet}>{WAITING_FOR_SLOT}</p> : null}
          {worker.state === "cancelled" && neverStarted(worker) ? <p className={styles.quiet}>{CANCELLED_BEFORE_START}</p> : null}
          {worker.state === "cancelled" && worker.cancellation !== null ? (
            <p className={styles.quiet}>{cancelledText(worker.cancellation.by, worker.cancellation.message)}</p>
          ) : null}
          {failure === null ? null : (
            <>
              <p className={styles.quiet}>{FAILURE_TEXT[failure.reason]}</p>
              {failure.message === null ? null : <p className={cx(styles.quiet, styles.mono)}>{failure.message}</p>}
              {exit === null || failure.message !== null ? null : <p className={styles.quiet}>{exit}</p>}
            </>
          )}
          {worker.state === "interrupted" ? <p className={styles.quiet}>{interruptedText(neverStarted(worker))}</p> : null}
          {worker.hints.map((hint) => (
            <p key={hint.kind === "briareu_tool_denied" ? `${hint.kind}:${hint.tool}` : hint.kind} className={styles.quiet}>
              {hintText(hint)}
            </p>
          ))}
          {applicable && worker.applied_by === null ? (
            <ApplyResult files={worker.changed_files === null ? null : worker.changed_files.length} workerId={worker.id} />
          ) : null}
          {worker.bypass_permissions ? (
            <StatusText tone="warning" dot="warning">
              {BYPASS_LABEL}
            </StatusText>
          ) : null}
        </div>

        {worker.denials.length === 0 ? null : (
          <div className={styles.status}>
            <span className={cx(styles.statusText, styles.warning)}>{deniedHeading(worker.denials.length)}</span>
            <ul className={styles.denials} aria-label={DENIED_LIST_LABEL}>
              {worker.denials.map((denial, index) => (
                // A denial has no id of its own (the call id can be missing), so its place in the list is its key.
                <li key={`${String(index)}-${denial.call_id ?? ""}`} className={styles.command} title={denial.summary}>
                  <span>{denial.summary}</span>
                </li>
              ))}
            </ul>
            <p className={styles.quiet}>{deniedExplanation(worker.denials.length, summary?.allowed_commands ?? [], worker.config_source === "mine")}</p>
          </div>
        )}

        <dl className={styles.kv}>
          <dt>{MODEL_LABEL}</dt>
          <dd className={cx(styles.value, "mono")}>{worker.model ?? subtask?.model ?? DEFAULT_MODEL_LABEL}</dd>
          <dt>{PROVIDER_LABEL}</dt>
          <dd className={styles.value}>{providerLabel(worker.provider)}</dd>
          <dt>{leader ? RUNS_LABEL : ATTEMPT_LABEL}</dt>
          <dd className={cx(styles.value, "tabular")}>{formatNumber(worker.attempt)}</dd>
          {startedFrom === null || !ran ? null : (
            <>
              <dt>{STARTED_FROM_LABEL}</dt>
              <dd className={styles.value}>
                <span className="mono">{shortSha(startedFrom)}</span>
                <span className={styles.tertiary}>
                  {dependencies.length > 0 ? withDependencies(dependencies) : THE_BASE_COMMIT}
                </span>
              </dd>
            </>
          )}
          {ran ? (
            <>
              <dt>{TOKENS_LABEL}</dt>
              <dd className={cx(styles.value, "tabular")}>{formatCardTokens(worker.usage, worker.usage_final)}</dd>
              <dt>{COST_LABEL}</dt>
              <dd className={cx(styles.value, "tabular")}>{formatWorkerCost(worker.cost_usd, worker.cost_final)}</dd>
              {leader ? null : (
                <>
                  <Location label={BRANCH_LABEL} value={worker.branch} copyLabel={COPY_BRANCH} />
                  <Location
                    label={WORKTREE_LABEL}
                    value={worker.worktree_path}
                    copyLabel={COPY_WORKTREE}
                    open={
                      worker.worktree_exists ? (
                        <Button
                          variant="ghost"
                          size="sm"
                          className={styles.small}
                          aria-label={OPEN_FOLDER}
                          title={OPEN_FOLDER}
                          icon={<FolderIcon />}
                          onClick={() => {
                            openFolder({ kind: "worker", worker_id: worker.id });
                          }}
                        />
                      ) : null
                    }
                  />
                </>
              )}
            </>
          ) : null}
        </dl>

        <LoadedSection worker={worker} />
      </div>

      <Tabs label={TAB_LIST_LABEL} tabs={tabs} value={tab} onValueChange={setTab}>
        {tab === "events" ? <EventStream worker={worker} /> : null}
        {tab === "raw" ? <RawLines worker={worker} /> : null}
        {tab === "files" ? <ChangedFiles worker={worker} /> : null}
      </Tabs>
    </>
  );
}

/**
 * What a finished manual worker's result is to the user's folder, and the way to bring it there.
 * It needs the page's apply actions; a panel drawn without them offers only the words.
 */
function ApplyResult({ files, workerId }: { files: number | null; workerId: string }) {
  const actions = useContext(ApplyActionsContext);
  return (
    <>
      <p className={styles.quiet}>{notInFolder(files)}</p>
      {actions === null ? null : (
        <Button
          variant="primary"
          className={styles.apply}
          onClick={() => {
            actions.openApply(workerId);
          }}
        >
          {APPLY_THIS_RESULT}
        </Button>
      )}
    </>
  );
}

interface LocationProps {
  label: string;
  value: string;
  copyLabel: string;
  /** Open folder, between the path and its copy button, while the folder exists. */
  open?: ReactNode;
}

function Location({ label, value, copyLabel, open = null }: LocationProps) {
  return (
    <>
      <dt>{label}</dt>
      <dd className={cx(styles.value, "mono")}>
        <span className={styles.path} title={value}>
          {value}
        </span>
        {open}
        <CopyButton value={value} label={copyLabel} variant="inline" />
      </dd>
    </>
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
        toasts.push({
          tone: "error",
          message: CANCEL_FAILED,
          detail: error.error.message,
        });
      }
    } finally {
      setPending(false);
      setAsking(false);
    }
  }

  return (
    <>
      <Button
        variant="ghost"
        aria-label={CANCEL_WORKER}
        title={CANCEL_WORKER}
        icon={<StopIcon />}
        onClick={() => {
          setAsking(true);
        }}
      />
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
