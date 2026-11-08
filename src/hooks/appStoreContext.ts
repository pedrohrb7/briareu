import { createContext } from "react";

import type { AppStore } from "../lib/appStore";

export const AppStoreContext = createContext<AppStore | null>(null);
