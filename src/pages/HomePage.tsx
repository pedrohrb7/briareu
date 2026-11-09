import { useState } from "react";

import { shallowArrayEqual, useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import { costTitle } from "../components/board/costTitle";
import { MODE_LABELS } from "../components/board/messages";
import { orchestrationStatus } from "../components/orchestrations/status";
import { selectOrchestrationList } from "../lib/appStore";
import { formatCostShort, formatNumber, formatPlural, formatStarted } from "../lib/format";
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
  needsText,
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
            {waiting.map((item) => {
              const status = orchestrationStatus(item);
              return (
                <div key={item.id} className={styles.inbox}>
                  <div className={styles.inboxHead}>
                    <Dot kind={status.listDot} />
                    <span className={styles.inboxGoal} title={item.goal}>
                      {item.goal}
                    </span>
                  </div>
                  <ul className={styles.needs}>
                    {needsKeys(item.needs_user).map((key) => (
                      <li key={key.key}>{needsText(key)}</li>
                    ))}
                  </ul>
                  <div className={styles.actions}>
                    <Button
                      variant="primary"
                      onClick={() => {
                        store.selectView({ kind: "orchestration", id: item.id });
                      }}
                    >
                      {HOME_OPEN}
                    </Button>
                  </div>
                </div>
              );
            })}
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
