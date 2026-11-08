import { useContext, useState, useSyncExternalStore } from "react";

import type { AppState } from "../lib/appState";
import type { AppStore } from "../lib/appStore";
import { AppStoreContext } from "./appStoreContext";

/** The store itself, for calling actions. Does not subscribe, so it never re-renders. */
export function useAppStoreApi(): AppStore {
  const store = useContext(AppStoreContext);
  if (store === null) {
    throw new Error("useAppStore must be used inside <AppStoreProvider>");
  }
  return store;
}

export function shallowArrayEqual<T>(a: readonly T[], b: readonly T[]): boolean {
  return a.length === b.length && a.every((item, index) => Object.is(item, b[index]));
}

/** Keeps the last selection so an equal result keeps its identity (what useSyncExternalStore needs). */
class Selection<T> {
  private state: AppState | null = null;
  private selector: ((state: AppState) => T) | null = null;
  private value: T | undefined;

  read(state: AppState, selector: (state: AppState) => T, isEqual: (a: T, b: T) => boolean): T {
    if (this.state === state && this.selector === selector) {
      return this.value as T;
    }
    const value = selector(state);
    if (this.state === null || !isEqual(this.value as T, value)) {
      this.value = value;
    }
    this.state = state;
    this.selector = selector;
    return this.value as T;
  }
}

/**
 * Reads a slice of the state. The component re-renders only when the selected value changes
 * (`Object.is`, or `isEqual` for selectors that build a new array or object each call).
 */
export function useAppStore<T>(
  selector: (state: AppState) => T,
  isEqual: (a: T, b: T) => boolean = Object.is,
): T {
  const store = useAppStoreApi();
  const [selection] = useState(() => new Selection<T>());
  const getSnapshot = (): T => selection.read(store.getState(), selector, isEqual);
  return useSyncExternalStore(store.subscribe, getSnapshot, getSnapshot);
}
