import { useEffect, useState } from "react";

import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";
import { ASKS, askedThroughLeader, needsMore, RESTART_FAILED, waitingFor } from "../components/leader/messages";
import { rowOf } from "../components/leader/needsRow";
import { useNow } from "../hooks/useNow";
import { toApiCallError } from "../lib/transport";
import { useToast } from "../ui/toastContext";

import { shallowArrayEqual, useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import { costTitle } from "../components/board/costTitle";
import { MODE_LABELS } from "../components/board/messages";
import { orchestrationStatus } from "../components/orchestrations/status";
import { needsYouEqual, selectNeedsYou, selectOrchestrationList } from "../lib/appStore";
import { formatCostShort, formatNumber, formatPlural, formatSpan, formatStarted, SEPARATOR } from "../lib/format";
import { needsKeys } from "../lib/needsYou";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { cx } from "../ui/cx";
import { Dot } from "../ui/Dot";
import { StatusText } from "../ui/StateText";
import styles from "./HomePage.module.css";
import {
  EMPTY_FOUND_HEADING,
  EMPTY_LOCAL,
  EMPTY_TEXT,
  EMPTY_TITLE,
  HOME_NEEDS,
  HOME_NEEDS_HEADING,
  HOME_NEW,
  HOME_NEW_MANUAL,
  HOME_NOTHING_RUNNING,
  HOME_OPEN,
  HOME_RECENT_HEADING,
  HOME_RUNNING,
  HOME_START_HEADING,
  HOME_TITLE,
  startedText,
  TOOL_CLAUDE,
  TOOL_FOUND,
  TOOL_GIT,
  TOOL_MISSING,
} from "./home.messages";

/** The main area when nothing is open: the first-run empty state, or Home as the prototype draws it. */
export function HomePage() {
  const store = useAppStoreApi();
  const loaded = useAppStore((state) => state.loaded);
  const items = useAppStore(selectOrchestrationList, shallowArrayEqual);
  const tools = useAppStore((state) => state.appInfo?.tools ?? null);
  // Fixed at mount: "started 13:20" does not need to tick.
  const [now] = useState(() => Date.now());

  if (!loaded) {
    return null;
  }

  const newOrchestration = (): void => {
    store.selectView({ kind: "new" });
  };

  if (items.length === 0) {
    const gitVersion = tools?.git_version?.replace(/^git version\s+/, "") ?? null;
    return (
      <div className={styles.emptyPage}>
        <section className={styles.emptyState} aria-labelledby="home-title">
          <div className={styles.copy}>
            <h1 id="home-title" className={styles.heading}>
              {EMPTY_TITLE}
            </h1>
            <p className={styles.description}>{EMPTY_TEXT}</p>
          </div>
          <Button variant="primary" size="xl" onClick={newOrchestration}>
            {HOME_NEW}
          </Button>
          {tools === null ? null : (
            <div className={styles.found}>
              <h2 className={cx("label", styles.foundHeading)}>{EMPTY_FOUND_HEADING}</h2>
              <Found name={TOOL_GIT} version={gitVersion} found={tools.git_version !== null} />
              <Found name={TOOL_CLAUDE} version={null} found={tools.claude_found} />
            </div>
          )}
          <p className={styles.local}>{EMPTY_LOCAL}</p>
        </section>
      </div>
    );
  }

  const running = items.filter((item) => item.state === "running").length;
  const waiting = items.filter((item) => orchestrationStatus(item).needs > 0);
  return (
    <section className={styles.home} aria-labelledby="home-title">
      <header className={styles.header}>
        <h1 id="home-title" className={styles.title}>
          {HOME_TITLE}
        </h1>
        <p className={styles.meta}>
          <span>{running === 0 ? HOME_NOTHING_RUNNING : formatPlural(running, HOME_RUNNING)}</span>
          {waiting.length === 0 ? null : (
            <>
              <span className={styles.sep}>&middot;</span>
              <span>{formatPlural(waiting.length, HOME_NEEDS)}</span>
            </>
          )}
        </p>
      </header>
      <div className={styles.content}>
        {waiting.length === 0 ? null : (
          <section className={styles.block} aria-labelledby="home-needs">
            <h2 id="home-needs" className={cx("label", styles.sectionLabel)}>
              {HOME_NEEDS_HEADING}
              <span className={cx(styles.count, "tabular")}>{formatNumber(waiting.length)}</span>
            </h2>
            {waiting.map((item) => (
              <NeedsCard
                key={item.id}
                summary={item}
                onOpen={() => {
                  store.selectView({ kind: "orchestration", id: item.id });
                }}
              />
            ))}
          </section>
        )}
        <section className={styles.startBlock} aria-labelledby="home-start">
          <h2 id="home-start" className={cx("label", styles.sectionLabel)}>
            {HOME_START_HEADING}
          </h2>
          <div className={styles.actions}>
            <Button variant="primary" size="lg" onClick={newOrchestration}>
              {HOME_NEW}
            </Button>
            <Button
              size="lg"
              onClick={() => {
                store.selectView({ kind: "new", mode: "manual" });
              }}
            >
              {HOME_NEW_MANUAL}
            </Button>
          </div>
        </section>
        <section aria-labelledby="home-recent">
          <h2 id="home-recent" className={cx("label", styles.sectionLabel, styles.recentLabel)}>
            {HOME_RECENT_HEADING}
          </h2>
          <ul>
            {items.map((item) => {
              const status = orchestrationStatus(item);
              return (
                <li key={item.id}>
                  <button
                    type="button"
                    className={styles.row}
                    onClick={() => {
                      store.selectView({ kind: "orchestration", id: item.id });
                    }}
                  >
                    <span className={styles.rowTitle}>
                      <Dot kind={status.listDot} />
                      <span className={styles.goal} title={item.goal}>
                        {item.goal}
                      </span>
                      {item.mode === "manual" ? <Chip>{MODE_LABELS.manual}</Chip> : null}
                    </span>
                    <StatusText tone={status.listTone} className={styles.words}>
                      {status.listWords}
                    </StatusText>
                    <span
                      className={cx(styles.cost, "tabular")}
                      {...(costTitle(item.totals) === undefined ? {} : { title: costTitle(item.totals) })}
                    >
                      {formatCostShort(item.totals.cost_usd)}
                    </span>
                    <span className={styles.started}>{startedText(formatStarted(item.created_at, now))}</span>
                  </button>
                </li>
              );
            })}
          </ul>
        </section>
      </div>
    </section>
  );
}

/**
 * The first thing an orchestration needs, as home.html draws it: who asks and what, beside the
 * goal, with the question itself, then the action and "Open the orchestration". Answer and
 * Review open the orchestration; Restart leader and Resume act here.
 * The question's words come from a one-off fetch of the orchestration, which is not open here.
 */
function NeedsCard({ summary, onOpen }: { summary: OrchestrationSummary; onOpen: () => void }) {
  const store = useAppStoreApi();
  const toasts = useToast();
  const [restarting, setRestarting] = useState(false);
  const items = useAppStore((state) => selectNeedsYou(state, summary.id), needsYouEqual);
  const wanted = needsKeys(summary.needs_user)
    .map((key) => key.key)
    .join(",");
  useEffect(() => {
    store.peekOrchestration(summary.id);
  }, [store, summary.id, wanted]);

  const first = items[0];
  if (first === undefined) {
    return null;
  }
  const row = rowOf(first);
  const question = first.kind === "question" ? first.question : null;
  const more = items.length - 1;
  return (
    <div className={styles.inbox}>
      <div className={styles.inboxHead}>
        <Dot kind={row.dot} />
        <span className={styles.inboxWho}>
          <span className={styles.inboxTitle}>{row.title}</span>
          {question !== null
            ? ` ${first.kind === "question" && first.origin !== null ? askedThroughLeader : ASKS}`
            : row.text === null
              ? null
              : `${first.kind === "plan" || first.kind === "summary" ? SEPARATOR : " "}${row.text}`}
        </span>
        <span className={styles.inboxGoal} title={summary.goal}>
          &middot; {summary.goal}
        </span>
        <span className={styles.grow} />
        {more > 0 ? <span className={styles.inboxQuiet}>{needsMore(formatNumber(more))}</span> : null}
        {row.since === null ? null : (
          <span className={cx(styles.inboxQuiet, "tabular")}>
            <Waiting since={row.since} />
          </span>
        )}
      </div>
      {question === null ? null : <p className={styles.quote}>{question.question}</p>}
      <div className={styles.actions}>
        <Button
          variant="primary"
          pending={restarting}
          onClick={() => {
            if (row.action.kind !== "restart") {
              onOpen();
              return;
            }
            // Restart leader and Resume act here, as in the orchestration's inbox.
            setRestarting(true);
            store
              .restartLeader(summary.id)
              .catch((raw: unknown) => {
                toasts.push({ tone: "error", message: RESTART_FAILED, detail: toApiCallError(raw).error.message });
              })
              .finally(() => {
                setRestarting(false);
              });
          }}
        >
          {row.action.label}
        </Button>
        <Button variant="ghost" onClick={onOpen}>
          {HOME_OPEN}
        </Button>
      </div>
    </div>
  );
}

function Waiting({ since }: { since: number }) {
  const now = useNow();
  return <>{waitingFor(formatSpan(now - since))}</>;
}

function Found({ name, version, found }: { name: string; version: string | null; found: boolean }) {
  return (
    <div className={styles.foundRow}>
      <Dot kind={found ? "success" : "danger"} />
      <span className={styles.foundName}>{name}</span>
      {version === null ? null : <span className={cx("mono", styles.version)}>{version}</span>}
      <span className={cx(styles.foundState, found ? styles.ok : styles.fail)}>{found ? TOOL_FOUND : TOOL_MISSING}</span>
    </div>
  );
}
