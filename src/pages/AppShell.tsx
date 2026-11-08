import type { ReactNode } from "react";

import { ConnectionBanner } from "../components/shell/ConnectionBanner";
import { OrchestrationList } from "../components/orchestrations/OrchestrationList";
import { useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import { Button } from "../ui/Button";
import { PlusIcon } from "../ui/icons";
import styles from "./AppShell.module.css";

/** Header, connection banner, orchestrations sidebar and the main area that holds the current view. */
export function AppShell({ children }: { children: ReactNode }) {
  const store = useAppStoreApi();
  const creating = useAppStore((state) => state.view.kind === "new");

  return (
    <div className={styles.shell}>
      <header className={styles.header}>
        <span className={styles.brand}>Orquestra</span>
      </header>
      <ConnectionBanner />
      <div className={styles.body}>
        <aside className={styles.sidebar} aria-label="Orchestrations">
          <div className={styles.sidebarHeader}>
            <Button
              variant="secondary"
              className={styles.newButton}
              icon={<PlusIcon />}
              aria-current={creating ? "page" : undefined}
              onClick={() => {
                store.selectView({ kind: "new" });
              }}
            >
              New orchestration
            </Button>
          </div>
          <div className={styles.sidebarList}>
            <OrchestrationList />
          </div>
        </aside>
        <main className={styles.main}>{children}</main>
      </div>
    </div>
  );
}
