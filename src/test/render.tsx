// Renders screens against a store on a FakeTransport, inside the providers the app uses.

import { render } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactElement } from "react";

import type { OrchestrationDetail } from "../bindings/OrchestrationDetail";
import type { RepoPreflight } from "../bindings/RepoPreflight";
import { AppearanceProvider } from "../hooks/AppearanceProvider";
import { AppStoreProvider } from "../hooks/AppStoreProvider";
import { createAppStore } from "../lib/appStore";
import { ToastProvider } from "../ui/Toast";
import { FakeTransport } from "./fakeTransport";
import { summary } from "./fixtures";

export const cleanRepository: RepoPreflight = {
  repo_root: "/work/app",
  head_commit: "0123456789abcdef0123456789abcdef01234567",
  head_ref: "main",
  dirty_count: 0,
  dirty_paths: [],
  user_config: { left_out: [], left_out_more: 0, local_settings_load: false, isolated_agents: [], isolated_agents_more: 0 },
};

export function detail(id: string, goal = "goal"): OrchestrationDetail {
  return {
    cursor: 5,
    summary: summary(id, { goal }),
    tasks: [],
    workers: [],
    subtasks: [],
    plans: [],
    questions: [],
    checks: [],
    summaries: [],
    leader_messages: [],
    applies: [],
    notices: [],
  };
}

/** A transport that has loaded an empty list; tests add what they need with `on`. */
export function readyTransport(): FakeTransport {
  return new FakeTransport().on("list_orchestrations", { cursor: 0, items: [] });
}

export function renderWithStore(ui: ReactElement, transport: FakeTransport = readyTransport()) {
  const store = createAppStore(transport, { backoff: () => 20 });
  const user = userEvent.setup();
  const result = render(
    <AppearanceProvider host={transport}>
      <ToastProvider>
        <AppStoreProvider store={store}>{ui}</AppStoreProvider>
      </ToastProvider>
    </AppearanceProvider>,
  );
  return { ...result, store, transport, user };
}
