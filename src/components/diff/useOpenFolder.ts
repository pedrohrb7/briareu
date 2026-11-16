import { useCallback } from "react";

import type { FolderRef } from "../../bindings/FolderRef";
import type { OrchestrationId } from "../../bindings/OrchestrationId";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { useToast } from "../../ui/toastContext";
import { OPEN_FOLDER_FAILED } from "./messages";

/**
 * Opens the folder a "too large" diff points at in the system's file manager. The shell takes the
 * path from the core's records, never from here; a refusal shows as a toast with its reason.
 */
export function useOpenFolder(orchestrationId: OrchestrationId): (folder: FolderRef) => void {
  const store = useAppStoreApi();
  const toasts = useToast();
  return useCallback(
    (folder) => {
      const result =
        folder.kind === "user_folder"
          ? store.openRepositoryFolder(orchestrationId)
          : store.openWorktree(orchestrationId, folder.kind === "worker" ? folder.worker_id : undefined);
      void result.then((outcome) => {
        if (!outcome.ok) {
          toasts.push({ tone: "error", message: OPEN_FOLDER_FAILED[outcome.code], detail: outcome.message });
        }
      });
    },
    [store, orchestrationId, toasts],
  );
}
