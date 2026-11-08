import { useEffect, type ReactNode } from "react";

import type { AppStore } from "../lib/appStore";
import { AppStoreContext } from "./appStoreContext";

/** Provides the store and runs its connection for as long as it is mounted. */
export function AppStoreProvider({ store, children }: { store: AppStore; children: ReactNode }) {
  useEffect(() => {
    store.start();
    return () => {
      store.stop();
    };
  }, [store]);
  return <AppStoreContext value={store}>{children}</AppStoreContext>;
}
