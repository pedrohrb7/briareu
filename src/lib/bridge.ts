// The only module that imports @tauri-apps/* (enforced by ESLint). It implements `Transport`
// on the Tauri commands of spec 8; everything above it is transport-independent.

import { Channel, invoke } from "@tauri-apps/api/core";

import type { ApiResponse } from "../bindings/ApiResponse";
import type { StreamMessage } from "../bindings/StreamMessage";
import type { SubscriptionId } from "../bindings/SubscriptionId";
import {
  toApiCallError,
  type Method,
  type RequestOf,
  type ResultOf,
  type Transport,
} from "./transport";

export { ApiCallError } from "./transport";
export type { Method, ResultOf, Transport } from "./transport";

async function invokeTyped<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (raw) {
    throw toApiCallError(raw);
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
