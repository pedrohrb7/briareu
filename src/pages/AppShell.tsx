import type { ReactNode } from "react";

import { ConnectionBanner } from "../components/shell/ConnectionBanner";
import { OrchestrationList } from "../components/orchestrations/OrchestrationList";
import { useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { HomeIcon, PlusIcon } from "../ui/icons";
import styles from "./AppShell.module.css";

/**
 * The sidebar (brand row with New, connection banner, Home, the orchestrations) and the main area
 * that holds the current view. There is no header strip (DESIGN_SYSTEM.md, Layout).
 */
export function AppShell({ children }: { children: ReactNode }) {
  const store = useAppStoreApi();
  const creating = useAppStore((state) => state.view.kind === "new");
  const home = useAppStore((state) => state.view.kind === "home");

  return (
    <div className={styles.shell}>
      <aside className={styles.sidebar} aria-label="Orquestra">
        <div className={styles.brandRow}>
          <button
            type="button"
            className={styles.brand}
            onClick={() => {
              store.selectView({ kind: "home" });
            }}
          >
            <span className={styles.mark} aria-hidden="true">
              O
            </span>
            Orquestra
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
      </aside>
      <main className={styles.main}>{children}</main>
    </div>
  );
}
