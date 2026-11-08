import { useState } from "react";

import { AppStoreProvider } from "./hooks/AppStoreProvider";
import { createAppStore, type AppStore } from "./lib/appStore";
import { tauriTransport } from "./lib/bridge";
import { HomePage } from "./pages/HomePage";

/** `store` is injected by tests; the app otherwise uses a store on the desktop transport. */
export function App({ store: injected }: { store?: AppStore }) {
  // Creating a store connects to nothing; the provider starts it.
  const [own] = useState(() => createAppStore(tauriTransport));
  return (
    <AppStoreProvider store={injected ?? own}>
      <HomePage />
    </AppStoreProvider>
  );
}
