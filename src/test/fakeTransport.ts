// A scripted Transport for tests of the store and of the screens (spec 9.2). Calls answer from
// handlers registered with `on`; subscriptions are controlled by the test through `push`,
// `end` and the optional `holdSubscribe`.

import type { ApiError } from "../bindings/ApiError";
import type { StreamMessage } from "../bindings/StreamMessage";
import type { SubscribeRequest } from "../bindings/SubscribeRequest";
import {
  ApiCallError,
  type Method,
  type OpenFolderResult,
  type RequestOf,
  type ResultOf,
  type SubscriptionEnd,
  type Transport,
} from "../lib/transport";

type Handler<M extends Method> = ResultOf<M> | ((request: RequestOf<M>) => ResultOf<M> | Promise<ResultOf<M>>);

export interface FakeSubscription {
  readonly request: SubscribeRequest;
  /** Delivers a message to the store, as the channel would. */
  push(message: StreamMessage): void;
  /** The transport loses the subscription. */
  end(error?: ApiCallError): void;
  /** The store asked to stop it. */
  readonly stopped: boolean;
}

export class FakeTransport implements Transport {
  /** Everything that happened, in order: `call:<method>`, `subscribe`, `unsubscribe`, `pick`, `notify`. */
  readonly log: string[] = [];
  /** The requests of every call, in order. */
  readonly calls: RequestOf<Method>[] = [];
  readonly subscriptions: FakeSubscription[] = [];
  directory: string | null = null;
  /** The notifications asked for, in order. */
  readonly notifications: { title: string; body: string }[] = [];
  /** The native window themes asked for, in order (`null`: follow the system). */
  readonly windowThemes: ("light" | "dark" | null)[] = [];

  /** The folders the UI asked to open, in order: a worktree (a worker's, or `null` for the orchestration's) or the user's folder. */
  readonly opened: ({ kind: "worktree"; orchestrationId: string; workerId: string | null } | { kind: "repository"; orchestrationId: string })[] = [];
  /** What opening a folder answers; a test sets a refusal to see it. */
  openFolderResult: OpenFolderResult = { ok: true };

  private readonly handlers = new Map<Method, unknown>();
  private held: (() => void)[] | null = null;

  /** Answers `method` with a value, or with a function of the request (it may throw an ApiCallError). */
  on<M extends Method>(method: M, handler: Handler<M>): this {
    this.handlers.set(method, handler);
    return this;
  }

  /** Makes `method` fail with a typed error. */
  fail(method: Method, error: Partial<ApiError> & Pick<ApiError, "code">): this {
    return this.on(method, () => {
      throw new ApiCallError({ message: error.code, fields: [], details: null, ...error });
    });
  }

  /** Subscribe calls stay pending (their messages can still arrive) until `releaseSubscribes`. */
  holdSubscribe(): void {
    this.held = [];
  }

  releaseSubscribes(): void {
    const waiting = this.held ?? [];
    this.held = null;
    waiting.forEach((release) => {
      release();
    });
  }

  callsTo(method: Method): RequestOf<Method>[] {
    return this.calls.filter((call) => call.method === method);
  }

  get lastSubscription(): FakeSubscription {
    const last = this.subscriptions.at(-1);
    if (last === undefined) {
      throw new Error("no subscription was started");
    }
    return last;
  }

  async call<M extends Method>(request: RequestOf<M>): Promise<ResultOf<M>> {
    this.log.push(`call:${request.method}`);
    this.calls.push(request);
    await Promise.resolve();
    if (!this.handlers.has(request.method)) {
      throw new ApiCallError({
        code: "internal",
        message: `FakeTransport: no response scripted for ${request.method}`,
        fields: [],
        details: null,
      });
    }
    const handler = this.handlers.get(request.method) as Handler<M>;
    return typeof handler === "function" ? handler(request) : handler;
  }

  async subscribe(
    request: SubscribeRequest,
    onMessage: (message: StreamMessage) => void,
    onEnd?: SubscriptionEnd,
  ): Promise<() => Promise<void>> {
    this.log.push("subscribe");
    let stopped = false;
    this.subscriptions.push({
      request,
      push: (message) => {
        if (!stopped) {
          onMessage(message);
        }
      },
      end: (error) => {
        if (!stopped) {
          onEnd?.(error ?? null);
        }
      },
      get stopped() {
        return stopped;
      },
    });
    if (this.held !== null) {
      await new Promise<void>((release) => this.held?.push(release));
    }
    return () => {
      if (!stopped) {
        this.log.push("unsubscribe");
      }
      stopped = true;
      return Promise.resolve();
    };
  }

  pickDirectory(): Promise<string | null> {
    this.log.push("pick");
    return Promise.resolve(this.directory);
  }

  openWorktree(orchestrationId: string, workerId?: string): Promise<OpenFolderResult> {
    this.log.push("open_worktree");
    this.opened.push({ kind: "worktree", orchestrationId, workerId: workerId ?? null });
    return Promise.resolve(this.openFolderResult);
  }

  openRepositoryFolder(orchestrationId: string): Promise<OpenFolderResult> {
    this.log.push("open_repository_folder");
    this.opened.push({ kind: "repository", orchestrationId });
    return Promise.resolve(this.openFolderResult);
  }

  notifyUser(title: string, body: string): Promise<void> {
    this.log.push("notify");
    this.notifications.push({ title, body });
    return Promise.resolve();
  }

  setWindowTheme(theme: "light" | "dark" | null): Promise<void> {
    this.windowThemes.push(theme);
    return Promise.resolve();
  }
}
