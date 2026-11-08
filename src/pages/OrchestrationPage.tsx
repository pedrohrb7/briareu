import { useCallback, useId, useRef, type KeyboardEvent } from "react";

import type { OrchestrationId } from "../bindings/OrchestrationId";
import { Board, BoardSkeleton } from "../components/board/Board";
import {
  BOARD_ERROR,
  BOARD_LABEL_VIEW,
  boardSummary,
  BOARD_RETRY,
  PAGE_BACK,
  PAGE_ERROR,
  PAGE_LOADING,
  PAGE_NOT_FOUND,
  PAGE_NOT_FOUND_HELP,
} from "../components/board/messages";
import { OrchestrationHeader } from "../components/board/OrchestrationHeader";
import { WorkerPanel } from "../components/worker/WorkerPanel";
import { useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import { boardColumnsEqual, selectBoardColumns } from "../lib/appStore";
import { BOARD_COLUMNS } from "../lib/board";
import { formatNumber } from "../lib/format";
import { Button } from "../ui/Button";
import { AlertIcon } from "../ui/icons";
import { Notice } from "../ui/Notice";
import { Spinner } from "../ui/Spinner";
import styles from "./OrchestrationPage.module.css";

/**
 * The orchestration view: header, board and, beside or over it, the worker panel. The store holds
 * which worker is open (`view.workerId`), so the panel survives a re-render and Escape closes it.
 */
export function OrchestrationPage({ id }: { id: OrchestrationId }) {
  const store = useAppStoreApi();
  const goalId = useId();
  const summary = useAppStore((state) => state.orchestrations.get(id));
  const detail = useAppStore((state) => state.details.get(id));
  const openWorkerId = useAppStore((state) => (state.view.kind === "orchestration" ? state.view.workerId : undefined));
  const columns = useAppStore((state) => selectBoardColumns(state, id), boardColumnsEqual);
  const workspace = useRef<HTMLDivElement>(null);

  /** Focus goes back to the card that opened the panel. */
  const focusCard = useCallback((workerId: string) => {
    const card = [...(workspace.current?.querySelectorAll<HTMLElement>("[data-worker-id]") ?? [])].find(
      (element) => element.dataset["workerId"] === workerId,
    );
    card?.focus();
  }, []);

  const toggleWorker = useCallback(
    (workerId: string) => {
      const { view } = store.getState();
      const isOpen = view.kind === "orchestration" && view.workerId === workerId;
      store.selectView(isOpen ? { kind: "orchestration", id } : { kind: "orchestration", id, workerId });
      if (isOpen) {
        focusCard(workerId);
      }
    },
    [store, id, focusCard],
  );

  const closePanel = useCallback(() => {
    const { view } = store.getState();
    const workerId = view.kind === "orchestration" ? view.workerId : undefined;
    store.selectView({ kind: "orchestration", id });
    if (workerId !== undefined) {
      focusCard(workerId);
    }
  }, [store, id, focusCard]);

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
    // A dialog inside the panel (Show full, Cancel) stops its own Escape before it gets here.
    if (event.key === "Escape" && openWorkerId !== undefined) {
      event.stopPropagation();
      closePanel();
    }
  }

  if (summary === undefined || detail?.status === "not_found") {
    if (detail?.status === "error") {
      return (
        <section className={styles.message}>
          <Notice tone="danger" title={PAGE_ERROR} role="alert">
            {detail.error === null ? null : <p className={styles.reason}>{detail.error.message}</p>}
          </Notice>
          <div>
            <Button
              onClick={() => {
                store.selectView({ kind: "home" });
              }}
            >
              {PAGE_BACK}
            </Button>
          </div>
        </section>
      );
    }
    if (detail?.status === "not_found") {
      return (
        <section className={styles.message}>
          <h1 className={styles.notFound}>{PAGE_NOT_FOUND}</h1>
          <p className={styles.muted}>{PAGE_NOT_FOUND_HELP}</p>
        </section>
      );
    }
    return (
      <section className={styles.message} aria-busy="true">
        <p className={styles.muted} role="status">
          <Spinner /> {PAGE_LOADING}
        </p>
      </section>
    );
  }

  const workerCount = BOARD_COLUMNS.reduce((sum, column) => sum + columns[column].length, 0);
  const status = detail?.status ?? "loading";

  return (
    <section className={styles.page} aria-labelledby={goalId}>
      <OrchestrationHeader summary={summary} goalId={goalId} />
      {/* The key handler serves everything inside: the board and the panel. */}
      <div ref={workspace} className={styles.workspace} onKeyDown={onKeyDown}>
        <div className={styles.boardArea}>
          <div className={styles.views}>
            <h2 className={styles.view}>{BOARD_LABEL_VIEW}</h2>
            <p className={styles.summary}>
              {boardSummary(
                formatNumber(summary.concurrency),
                formatNumber(columns.queued.length),
                formatNumber(columns.running.length),
                formatNumber(columns.done.length + columns.problems.length),
              )}
            </p>
          </div>
          <div className={styles.boardBody}>
            {status === "error" && workerCount === 0 ? (
              <div className={styles.boardError}>
                <Notice tone="danger" title={BOARD_ERROR} role="alert">
                  {detail?.error === null || detail === undefined ? null : (
                    <p className={styles.reason}>{detail.error.message}</p>
                  )}
                </Notice>
                <div>
                  <Button
                    icon={<AlertIcon />}
                    onClick={() => {
                      store.reloadOrchestration(id);
                    }}
                  >
                    {BOARD_RETRY}
                  </Button>
                </div>
              </div>
            ) : status === "loading" && workerCount === 0 ? (
              <BoardSkeleton />
            ) : (
              <Board columns={columns} selectedWorkerId={openWorkerId} onToggleWorker={toggleWorker} />
            )}
          </div>
        </div>
        {openWorkerId === undefined ? null : (
          <div className={styles.panelSlot}>
            <WorkerPanel key={openWorkerId} workerId={openWorkerId} onClose={closePanel} />
          </div>
        )}
      </div>
    </section>
  );
}
