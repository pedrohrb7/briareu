import { useState } from "react";

import { AppStoreProvider } from "./hooks/AppStoreProvider";
import { useAppStore } from "./hooks/useAppStore";
import { createAppStore, type AppStore } from "./lib/appStore";
import { tauriTransport } from "./lib/bridge";
import { AppShell } from "./pages/AppShell";
import { HomePage } from "./pages/HomePage";
import { NewOrchestrationPage } from "./pages/NewOrchestrationPage";
import { OrchestrationPage } from "./pages/OrchestrationPage";
import { ToastProvider } from "./ui/Toast";

/** `store` is injected by tests; the app otherwise uses a store on the desktop transport. */
export function App({ store: injected }: { store?: AppStore }) {
  // Creating a store connects to nothing; the provider starts it.
  const [own] = useState(() => createAppStore(tauriTransport));
  return (
    <ToastProvider>
      <AppStoreProvider store={injected ?? own}>
        <AppShell>
          <CurrentView />
        </AppShell>
      </AppStoreProvider>
    </ToastProvider>
  );
}

/** The view switch: no router, the store holds which screen is open (spec 9.3). */
function CurrentView() {
  const view = useAppStore((state) => state.view);
  switch (view.kind) {
    case "home":
      return <HomePage />;
    case "new":
      return <NewOrchestrationPage />;
    case "orchestration":
      return <OrchestrationPage id={view.id} />;
  }
}
