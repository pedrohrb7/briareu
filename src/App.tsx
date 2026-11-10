import { useState } from "react";

import { AppearanceProvider } from "./hooks/AppearanceProvider";
import { AppStoreProvider } from "./hooks/AppStoreProvider";
import { useAppStore } from "./hooks/useAppStore";
import { createAppStore, type AppStore } from "./lib/appStore";
import { tauriTransport } from "./lib/bridge";
import type { Transport } from "./lib/transport";
import { AppShell } from "./pages/AppShell";
import { HomePage } from "./pages/HomePage";
import { NewOrchestrationPage } from "./pages/NewOrchestrationPage";
import { OrchestrationPage } from "./pages/OrchestrationPage";
import { SettingsPage } from "./pages/SettingsPage";
import { ToastProvider } from "./ui/Toast";

/**
 * `store` and `host` are injected by tests; the app otherwise uses a store on the desktop transport
 * and the same transport for the window frame.
 */
export function App({ store: injected, host = tauriTransport }: { store?: AppStore; host?: Pick<Transport, "setWindowTheme"> }) {
  // Creating a store connects to nothing; the provider starts it.
  const [own] = useState(() => createAppStore(tauriTransport));
  return (
    <AppearanceProvider host={host}>
      <ToastProvider>
        <AppStoreProvider store={injected ?? own}>
          <AppShell>
            <CurrentView />
          </AppShell>
        </AppStoreProvider>
      </ToastProvider>
    </AppearanceProvider>
  );
}

/**
 * The view switch: no router, the store holds which screen is open (spec 9.3). The orchestration
 * page is keyed by id so its local state (tab, filters, restart flag) starts over per orchestration.
 */
function CurrentView() {
  const view = useAppStore((state) => state.view);
  switch (view.kind) {
    case "home":
      return <HomePage />;
    case "new":
      return <NewOrchestrationPage />;
    case "orchestration":
      return <OrchestrationPage key={view.id} id={view.id} />;
    case "settings":
      return <SettingsPage />;
  }
}
