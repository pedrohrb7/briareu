import type { ReactNode } from "react";

import symbolUrl from "../assets/brand/briareu-simbolo.svg";
import { ConnectionBanner } from "../components/shell/ConnectionBanner";
import { OrchestrationList } from "../components/orchestrations/OrchestrationList";
import { useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { Dot } from "../ui/Dot";
import { HomeIcon, PlusIcon } from "../ui/icons";
import { formatPlural } from "../lib/format";
import { useNeedsNotifications } from "../hooks/useNeedsNotifications";
import styles from "./AppShell.module.css";
import { WORKERS_RUNNING } from "./shell.messages";

/**
 * The sidebar (brand row with New, connection banner, Home, the orchestrations) and the main area
 * that holds the current view. There is no header strip (DESIGN_SYSTEM.md, Layout).
 */
export function AppShell({ children }: { children: ReactNode }) {
  const store = useAppStoreApi();
  useNeedsNotifications();
  const creating = useAppStore((state) => state.view.kind === "new");
  const home = useAppStore((state) => state.view.kind === "home");
  const running = useAppStore((state) => {
    let total = 0;
    for (const summary of state.orchestrations.values()) {
      total += summary.worker_counts.running + summary.worker_counts.starting;
    }
    return total;
  });

  return (
    <div className={styles.shell}>
      <aside className={styles.sidebar} aria-label="Briareu">
        <div className={styles.brandRow}>
          <button
            type="button"
            className={styles.brand}
            aria-label="Briareu"
            onClick={() => {
              store.selectView({ kind: "home" });
            }}
          >
            {/* The symbol alone, its colors fixed in every theme (DESIGN_SYSTEM.md, Brand). */}
            <img className={styles.symbol} src={symbolUrl} alt="" width={24} height={24} />
          </button>
          <Button
            size="sm"
            icon={<PlusIcon />}
            aria-label="New orchestration"
            aria-current={creating ? "page" : undefined}
            className={cx(creating && styles.current)}
            onClick={() => {
              store.selectView({ kind: "new" });
            }}
          >
            New
          </Button>
        </div>
        <ConnectionBanner />
        <button
          type="button"
          className={styles.navItem}
          aria-current={home ? "page" : undefined}
          onClick={() => {
            store.selectView({ kind: "home" });
          }}
        >
          <HomeIcon />
          Home
        </button>
        <div className={styles.listArea}>
          <OrchestrationList />
        </div>
        {running > 0 ? (
          <p className={styles.running}>
            <Dot kind="running" />
            {formatPlural(running, WORKERS_RUNNING)}
          </p>
        ) : null}
      </aside>
      <main className={styles.main}>{children}</main>
    </div>
  );
}
