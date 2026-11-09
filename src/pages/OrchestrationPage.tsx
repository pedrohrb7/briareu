import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent } from "react";

import type { OrchestrationId } from "../bindings/OrchestrationId";
import { ActivityView } from "../components/activity/ActivityView";
import { Board, BoardSkeleton, type Lane } from "../components/board/Board";
import { subtaskCardModel, workerCard } from "../components/board/cardModel";
import {
  BOARD_EMPTY,
  BOARD_EMPTY_LEADER,
  BOARD_ERROR,
  BOARD_LABEL_VIEW,
  boardSummary,
  BOARD_RETRY,
  COLUMN_TITLES,
  MANUAL_COLUMN_TITLES,
  PAGE_BACK,
  PAGE_ERROR,
  PAGE_LOADING,
  PAGE_NOT_FOUND,
  PAGE_NOT_FOUND_HELP,
} from "../components/board/messages";
import { OrchestrationHeader } from "../components/board/OrchestrationHeader";
import { OrchestrationMenu } from "../components/board/OrchestrationMenu";
import { MessageBox } from "../components/leader/MessageBox";
import { NeedsYou } from "../components/leader/NeedsYou";
import { REPLAN_STAGE } from "../components/plan/messages";
import { PlanReview } from "../components/plan/PlanReview";
import { usePlanDraft } from "../components/plan/usePlanDraft";
import { ViewTabs, type LeaderView } from "../components/leader/ViewTabs";
import { WorkerPanel } from "../components/worker/WorkerPanel";
import { shallowArrayEqual, useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import {
  boardColumnsEqual,
  needsYouEqual,
  selectBoardColumns,
  selectNeedsYou,
  selectPendingPlan,
  selectSubtaskCards,
  selectWorkersOf,
} from "../lib/appStore";
import { BOARD_COLUMNS, cardsEqual, groupCards } from "../lib/board";
import { formatNumber } from "../lib/format";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { AlertIcon } from "../ui/icons";
import { Notice } from "../ui/Notice";
import { Spinner } from "../ui/Spinner";
import styles from "./OrchestrationPage.module.css";

const SUBTASK_LANES = BOARD_COLUMNS;
const NO_ENTRIES: never[] = [];
const NO_MESSAGES: never[] = [];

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
  const cards = useAppStore((state) => selectSubtaskCards(state, id), cardsEqual);
  const needs = useAppStore((state) => selectNeedsYou(state, id), needsYouEqual);
  const workers = useAppStore((state) => selectWorkersOf(state, id), shallowArrayEqual);
  const leaderId = useAppStore((state) => state.orchestrations.get(id)?.leader?.worker_id);
  const leaderLog = useAppStore((state) => (leaderId === undefined ? undefined : state.logs.get(leaderId)));
  const pending = useAppStore((state) => (state.orchestrations.get(id)?.mode === "leader" ? selectPendingPlan(state, id) : null));
  const draft = usePlanDraft(pending);
  const [view, setView] = useState<LeaderView>("board");
  // The plan fills the main area: a first plan from the start, any plan once Review opened it. Stepping
  // away (to look at the board) is remembered per version, so the next version opens again.
  const [reviewing, setReviewing] = useState<number | null>(null);
  const [steppedAway, setSteppedAway] = useState<number | null>(null);
  const subtaskColumns = groupCards(cards);
  const questions = detail?.questions ?? NO_MESSAGES;
  const workspace = useRef<HTMLDivElement>(null);

  // The Activity view reads the leader's log; it is paged in when that view is first shown.
  const watching = view === "activity";
  useEffect(() => {
    if (watching && leaderId !== undefined) {
      store.watchWorkerLog(leaderId);
    }
  }, [store, watching, leaderId]);

  const review = useCallback((version: number) => {
    setReviewing(version);
    setSteppedAway(null);
  }, []);
  const leaveReview = useCallback(
    (to: LeaderView) => {
      setReviewing(null);
      setSteppedAway(pending?.version ?? null);
      setView(to);
    },
    [pending?.version],
  );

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

  const leaderMode = summary.mode === "leader";
  const status = detail?.status ?? "loading";
  const lanes: Lane[] = leaderMode
    ? SUBTASK_LANES.filter((column) => subtaskColumns[column].length > 0).map((column) => ({
        id: column,
        title: COLUMN_TITLES[column],
        cards: subtaskColumns[column].map((card) => subtaskCardModel(card, questions, summary.permission_mode === "bypass_permissions")),
      }))
    : BOARD_COLUMNS.filter((column) => columns[column].length > 0).map((column) => ({
        id: column,
        title: MANUAL_COLUMN_TITLES[column],
        cards: columns[column].map((worker) => workerCard(worker, summary.concurrency, questions)),
      }));
  const cardCount = lanes.reduce((sum, lane) => sum + lane.cards.length, 0);
  const planVersion = detail?.plans.filter((plan) => plan.status === "approved").at(-1)?.version ?? null;
  const leaderStopped = summary.stage === "leader_stopped" || summary.stage === "interrupted";
  const inspectorOpen = openWorkerId !== undefined;
  const focusedPlan =
    pending !== null && (reviewing === pending.version || (pending.based_on === null && steppedAway !== pending.version)) ? pending : null;
  const showActivity = leaderMode && view === "activity";
  const shownNeeds = focusedPlan === null ? needs : needs.filter((item) => !(item.kind === "plan" && item.version === focusedPlan.version));

  const board =
    status === "error" && cardCount === 0 ? (
      <div className={styles.boardError}>
        <Notice tone="danger" title={BOARD_ERROR} role="alert">
          {detail?.error === null || detail === undefined ? null : <p className={styles.reason}>{detail.error.message}</p>}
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
    ) : status === "loading" && cardCount === 0 ? (
      <BoardSkeleton />
    ) : (
      <Board lanes={lanes} selectedWorkerId={openWorkerId} onToggleWorker={toggleWorker} emptyText={leaderMode ? BOARD_EMPTY_LEADER : BOARD_EMPTY} />
    );

  return (
    <section className={styles.page} aria-labelledby={goalId}>
      <OrchestrationHeader
        summary={summary}
        goalId={goalId}
        planVersion={planVersion}
        {...(pending !== null && pending.based_on !== null && summary.stage === "awaiting_approval" ? { statusWords: REPLAN_STAGE } : {})}
        {...(leaderMode
          ? {
              activity: {
                current: showActivity,
                onOpen: () => {
                  leaveReview("activity");
                },
              },
            }
          : {})}
        {...(leaderMode ? { actions: <OrchestrationMenu summary={summary} /> } : {})}
      />
      {leaderMode ? <NeedsYou orchestrationId={id} items={shownNeeds} collapsed={inspectorOpen} onReview={review} /> : null}
      {/* The key handler serves everything inside: the board and the panel. */}
      <div
        ref={workspace}
        className={cx(styles.workspace, (inspectorOpen || !leaderMode) && styles.spaced)}
        onKeyDown={onKeyDown}
      >
        <div className={styles.mainColumn}>
          {focusedPlan !== null ? (
            <PlanReview
              summary={summary}
              plan={focusedPlan}
              draft={draft}
              onLeave={() => {
                leaveReview("board");
              }}
            />
          ) : (
            <>
              {leaderMode ? (
                <ViewTabs value={view} onChange={setView} />
              ) : (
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
              )}
              {showActivity ? (
                <ActivityView
                  summary={summary}
                  {...(detail === undefined ? {} : { detail })}
                  workers={workers}
                  leaderEntries={leaderLog?.entries ?? NO_ENTRIES}
                  loading={leaderLog?.loading === true || (leaderId !== undefined && leaderLog === undefined)}
                  error={leaderLog?.error?.message ?? null}
                  onRetry={() => {
                    if (leaderId !== undefined) {
                      store.reloadWorkerLog(leaderId);
                    }
                  }}
                />
              ) : (
                <div className={styles.boardBody}>{board}</div>
              )}
              {leaderMode && summary.stage !== "completed" && summary.stage !== "cancelled" ? (
                <MessageBox orchestrationId={id} messages={detail?.leaderMessages ?? NO_MESSAGES} leaderStopped={leaderStopped} />
              ) : null}
            </>
          )}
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
