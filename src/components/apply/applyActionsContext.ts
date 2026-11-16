import { createContext, useContext } from "react";

import type { ApplyId } from "../../bindings/ApplyId";

export interface ApplyActions {
  /** Opens the apply dialog; a manual orchestration names the worker whose result it applies. */
  openApply: (workerId?: string | null) => void;
  /** Reverts an apply; the toast says how it went. */
  undo: (applyId: ApplyId) => void;
  /** The apply being undone now, so its buttons show pending. */
  undoing: ApplyId | null;
}

export const ApplyActionsContext = createContext<ApplyActions | null>(null);

export function useApplyActions(): ApplyActions {
  const actions = useContext(ApplyActionsContext);
  if (actions === null) {
    throw new Error("useApplyActions must be used inside <ApplyActionsProvider>");
  }
  return actions;
}
