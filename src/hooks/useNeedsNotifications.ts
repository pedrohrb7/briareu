import { useEffect } from "react";

import { notificationTitle } from "../components/leader/notifications";
import { newNeedsItems } from "../lib/needsYou";
import { useAppStoreApi } from "./useAppStore";

/**
 * Asks the host to notify the user when an orchestration gets a new item that needs them (a plan,
 * a question, a summary, a stopped leader) while the window is not focused. What already waited
 * when the list first loaded does not notify, and nothing here moves focus: the host decides how to show it.
 */
export function useNeedsNotifications(): void {
  const store = useAppStoreApi();
  useEffect(() => {
    let loaded = store.getState().loaded;
    let previous = store.getState().orchestrations;
    return store.subscribe(() => {
      const state = store.getState();
      if (!state.loaded) {
        return;
      }
      const next = state.orchestrations;
      if (!loaded) {
        // The first list: what it holds was there before this run, so it does not notify.
        loaded = true;
        previous = next;
        return;
      }
      if (next === previous) {
        return;
      }
      const before = previous;
      previous = next;
      if (document.hasFocus()) {
        return;
      }
      for (const [id, summary] of next) {
        // An orchestration that was not in the list yet (made from the CLI, say) is new in full.
        const was = before.get(id)?.needs_user ?? null;
        for (const item of newNeedsItems(was, summary.needs_user, state.details.get(id)?.plans)) {
          void store.notifyUser(notificationTitle(item), summary.goal);
        }
      }
    });
  }, [store]);
}
