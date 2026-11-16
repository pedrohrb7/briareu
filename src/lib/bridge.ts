// The only module that imports @tauri-apps/* (enforced by ESLint). It implements `Transport`
// on the Tauri commands of spec 8; everything above it is transport-independent.

import { Channel, invoke } from "@tauri-apps/api/core";

import type { ApiResponse } from "../bindings/ApiResponse";
import type { StreamMessage } from "../bindings/StreamMessage";
import type { SubscriptionId } from "../bindings/SubscriptionId";
import {
  isApiError,
  toApiCallError,
  type Method,
  type OpenFolderCode,
  type OpenFolderResult,
  type RequestOf,
  type ResultOf,
  type Transport,
} from "./transport";

export { ApiCallError } from "./transport";
export type { Method, OpenFolderCode, OpenFolderResult, ResultOf, Transport } from "./transport";

async function invokeTyped<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (raw) {
    throw toApiCallError(raw);
  }
}

const FOLDER_CODES: ReadonlySet<string> = new Set(["not_found", "missing", "open_failed"]);

/**
 * The two open commands fail with `{ code, message }`: `not_found`, `missing` or `open_failed` of
 * the shell, or an `ApiError` of the core. Never throws: the caller shows the message of the code.
 */
async function openFolder(command: string, args: Record<string, unknown>): Promise<OpenFolderResult> {
  try {
    await invoke<null>(command, args);
    return { ok: true };
  } catch (raw) {
    // An `ApiError` of the core (it has `fields`) can carry `not_found` too: only the shell's own
    // refusals, which have just a code and a message, are folder codes.
    if (typeof raw === "object" && raw !== null && !isApiError(raw)) {
      const { code, message } = raw as { code?: unknown; message?: unknown };
      if (typeof code === "string" && FOLDER_CODES.has(code) && typeof message === "string") {
        return { ok: false, code: code as OpenFolderCode, message };
      }
    }
    return { ok: false, code: "error", message: toApiCallError(raw).message };
  }
}

export const tauriTransport: Transport = {
  async call<M extends Method>(request: RequestOf<M>): Promise<ResultOf<M>> {
    const response = await invokeTyped<ApiResponse>("api_call", { request });
    if (response.method !== request.method) {
      throw toApiCallError(`the core answered ${response.method} to ${request.method}`);
    }
    // The core answers a method with the same method tag (checked above), so the result type
    // is the one the generated union gives for M.
    return response.result as ResultOf<M>;
  },

  async subscribe(request, onMessage) {
    let active = true;
    // The handler is set before the channel is sent, and does not wait for the id: catch-up
    // messages can arrive before `api_subscribe` returns.
    const channel = new Channel<StreamMessage>((message) => {
      if (active) {
        onMessage(message);
      }
    });
    let id: SubscriptionId;
    try {
      id = await invokeTyped<SubscriptionId>("api_subscribe", { request, onMessage: channel });
    } catch (error) {
      active = false;
      throw error;
    }
    let stopping: Promise<void> | null = null;
    return () => {
      active = false;
      stopping ??= invokeTyped<null>("api_unsubscribe", { id }).then(() => undefined, () => undefined);
      return stopping;
    };
  },

  openWorktree(orchestrationId, workerId) {
    return openFolder("open_worktree", { orchestrationId, workerId: workerId ?? null });
  },

  openRepositoryFolder(orchestrationId) {
    return openFolder("open_repository_folder", { orchestrationId });
  },

  async pickDirectory() {
    return (await invokeTyped<string | null>("pick_directory")) ?? null;
  },

  async notifyUser(title, body) {
    await invokeTyped<null>("notify_user", { title, body });
  },

  async setWindowTheme(theme) {
    await invokeTyped<null>("set_window_theme", { theme });
  },
};
