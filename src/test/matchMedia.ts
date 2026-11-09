/**
 * A controllable `window.matchMedia` for the platform's dark preference (jsdom has none).
 * `setDark` changes the answer and fires `change` like a browser when the system switches.
 */
export interface FakeColorScheme {
  setDark(dark: boolean): void;
  restore(): void;
}

export function installMatchMedia(initialDark: boolean): FakeColorScheme {
  let dark = initialDark;
  const listeners = new Set<(event: MediaQueryListEvent) => void>();
  const list = (query: string): MediaQueryList =>
    ({
      get matches() {
        return query === "(prefers-color-scheme: dark)" ? dark : false;
      },
      media: query,
      onchange: null,
      addEventListener: (_type: string, listener: (event: MediaQueryListEvent) => void) => {
        listeners.add(listener);
      },
      removeEventListener: (_type: string, listener: (event: MediaQueryListEvent) => void) => {
        listeners.delete(listener);
      },
      addListener: () => undefined,
      removeListener: () => undefined,
      dispatchEvent: () => true,
    }) as unknown as MediaQueryList;
  Object.defineProperty(window, "matchMedia", { configurable: true, writable: true, value: list });
  return {
    setDark(value) {
      dark = value;
      for (const listener of [...listeners]) {
        listener({ matches: value, media: "(prefers-color-scheme: dark)" } as MediaQueryListEvent);
      }
    },
    restore() {
      Reflect.deleteProperty(window, "matchMedia");
      listeners.clear();
    },
  };
}
