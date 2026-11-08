import { useSyncExternalStore } from "react";

import { useAppStoreApi } from "./useAppStore";

/**
 * The current time, refreshed by the store's shared clock (once a second). Every component that
 * calls it shares one timer, and the timer runs only while one is mounted, so call it only where
 * the time is shown and changing (an active worker's elapsed time).
 */
export function useNow(): number {
  const { clock } = useAppStoreApi();
  return useSyncExternalStore(clock.subscribe, clock.getNow, clock.getNow);
}
