// The seam between the UI and the core (spec 9.2, 12). This module has no dependency on Tauri:
// the store, the fake transport and any future transport (WebSocket, SSH relay) import it, and
// only `bridge.ts` knows how the desktop implements it.

import type { ApiError } from "../bindings/ApiError";
import type { ApiErrorCode } from "../bindings/ApiErrorCode";
import type { ApiRequest } from "../bindings/ApiRequest";
import type { ApiResponse } from "../bindings/ApiResponse";
import type { OrchestrationId } from "../bindings/OrchestrationId";
import type { StreamMessage } from "../bindings/StreamMessage";
import type { SubscribeRequest } from "../bindings/SubscribeRequest";
import type { WorkerId } from "../bindings/WorkerId";

export type Method = ApiRequest["method"];
export type RequestOf<M extends Method> = Extract<ApiRequest, { method: M }>;
export type ResultOf<M extends Method> = Extract<ApiResponse, { method: M }>["result"];

/** Called when a subscription ends without the client asking for it (connection lost). */
export type SubscriptionEnd = (error: ApiCallError | null) => void;

/** Why the host's file manager was not opened on a folder. */
export type OpenFolderCode =
  /** Unknown, nothing recorded, or outside what the app may open. */
  | "not_found"
  /** It was recorded but is gone (the clean-up removed it, or the user moved it). */
  | "missing"
  /** The host could not open it. */
  | "open_failed"
  /** The core could not answer (any other `ApiError`, or an unexpected failure). */
  | "error";

export type OpenFolderResult = { ok: true } | { ok: false; code: OpenFolderCode; message: string };

export interface Transport {
  call<M extends Method>(request: RequestOf<M>): Promise<ResultOf<M>>;
  /**
   * Starts a subscription. Messages may reach `onMessage` before the returned promise settles
   * (catch-up is sent as soon as the core accepts the request). The returned function stops the
   * subscription; it is idempotent and never rejects. `onEnd` fires when the transport loses
   * the subscription on its own; the desktop transport has no such signal and never calls it.
   */
  subscribe(
    request: SubscribeRequest,
    onMessage: (message: StreamMessage) => void,
    onEnd?: SubscriptionEnd,
  ): Promise<() => Promise<void>>;
  /** Host-local folder picker; `null` when cancelled. */
  pickDirectory(): Promise<string | null>;
  /**
   * Opens a worker's worktree (or, without a worker, the orchestration's own) in the host's file
   * manager. The host takes the path from the core's records; the UI never sends one. Never
   * rejects: a refusal is `{ ok: false }` with its code and message.
   */
  openWorktree(orchestrationId: OrchestrationId, workerId?: WorkerId): Promise<OpenFolderResult>;
  /** Opens the user's own repository folder of an orchestration in the host's file manager. Never rejects. */
  openRepositoryFolder(orchestrationId: OrchestrationId): Promise<OpenFolderResult>;
  /**
   * Asks the host to draw the user's attention: a system notification and an attention request
   * on the window, never a focus change. Best effort: resolves even when the host has no
   * notification service.
   */
  notifyUser(title: string, body: string): Promise<void>;
  /**
   * Sets the native window's theme (`null`: follow the system) and shows the window if it is still
   * hidden (it starts hidden so no other theme shows first). Best effort: resolves even where the
   * host has no native frame.
   */
  setWindowTheme(theme: "light" | "dark" | null): Promise<void>;
}

/** A failed call, carrying the typed error of the core. */
export class ApiCallError extends Error {
  readonly error: ApiError;

  constructor(error: ApiError) {
    super(error.message);
    this.name = "ApiCallError";
    this.error = error;
  }
}

const CODES: Record<ApiErrorCode, true> = {
  invalid_input: true,
  repo_not_found: true,
  repo_not_git: true,
  repo_bare: true,
  repo_no_commits: true,
  dirty_tree_unconfirmed: true,
  git_unavailable: true,
  bypass_unavailable: true,
  apply_blocked: true,
  apply_failed: true,
  git_timeout: true,
  preview_expired: true,
  first_commit_blocked: true,
  first_commit_failed: true,
  cancelled: true,
  not_found: true,
  conflict: true,
  shutting_down: true,
  leader_unavailable: true,
  orchestration_branch_missing: true,
  orchestration_branch_changed: true,
  internal: true,
};

export function isApiError(value: unknown): value is ApiError {
  if (typeof value !== "object" || value === null) {
    return false;
  }
  const candidate = value as Partial<Record<keyof ApiError, unknown>>;
  return (
    typeof candidate.code === "string" &&
    candidate.code in CODES &&
    typeof candidate.message === "string" &&
    Array.isArray(candidate.fields)
  );
}

/** Anything that went wrong in a call, as an `ApiCallError`; never an untyped throw. */
export function toApiCallError(raw: unknown): ApiCallError {
  if (raw instanceof ApiCallError) {
    return raw;
  }
  if (isApiError(raw)) {
    return new ApiCallError(raw);
  }
  let message = "unexpected error";
  if (raw instanceof Error) {
    message = raw.message;
  } else if (typeof raw === "string") {
    message = raw;
  }
  return new ApiCallError({ code: "internal", message, fields: [], details: null });
}
