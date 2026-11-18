// The state of the "New orchestration" form (spec 9.3: local to the page, a reducer) and the
// pure functions around it: building the request, and wording the field errors for people.
// Validation itself is `validation.ts`; the core validates again and has the last word.

import type { AgentDefaults } from "../bindings/AgentDefaults";
import type { ApiError } from "../bindings/ApiError";
import type { AppInfo } from "../bindings/AppInfo";
import type { ConfigSource } from "../bindings/ConfigSource";
import type { FieldError } from "../bindings/FieldError";
import type { LeaderChoice } from "../bindings/LeaderChoice";
import type { LeaderOption } from "../bindings/LeaderOption";
import type { Limits } from "../bindings/Limits";
import type { NewLeaderOrchestration } from "../bindings/NewLeaderOrchestration";
import type { NewOrchestration } from "../bindings/NewOrchestration";

/** Who splits the work: a leader agent (the default) or the user, who writes the subtasks. */
export type Mode = "leader" | "manual";

/** The CLI the workers run on (v1: Claude Code); the leader's is the one the user picks. */
export const WORKER_PROVIDER = "claude_code";

/**
 * The agent configuration the form holds, per role. While `separate` is false one value sets both
 * roles (the two stay equal); manual mode has no leader and keeps only `workers`.
 */
export interface ConfigChoice {
  leader: ConfigSource;
  workers: ConfigSource;
  separate: boolean;
}

/** The source a role really runs with, and whether the form had to force it to Isolated. */
export interface EffectiveSource {
  source: ConfigSource;
  /** The role's CLI cannot load the user's configuration, so Isolated is forced (rule 6). */
  forcedIsolated: boolean;
}

export interface EffectiveSources {
  /** `null` in manual mode, which has no leader. */
  leader: EffectiveSource | null;
  workers: EffectiveSource;
}

export interface DraftTask {
  /** Identity of the row while the user edits and reorders; never sent. */
  key: number;
  title: string;
  brief: string;
  /** The field was left once: an empty required value is an error from then on. */
  titleTouched: boolean;
  briefTouched: boolean;
}

export interface FormState {
  mode: Mode;
  /** The leader form's goal. */
  goal: string;
  goalTouched: boolean;
  /** The manual form's name (it becomes the orchestration's goal). */
  name: string;
  nameTouched: boolean;
  /** The leader CLI the user picked; null until they pick one (the form then shows the default). */
  leaderProvider: string | null;
  /** The leader's model as typed; null until the user types (the form then shows the prefill). */
  leaderModel: string | null;
  repoPath: string;
  repoTouched: boolean;
  tasks: readonly DraftTask[];
  nextKey: number;
  /** Text of the number input; empty means the limits' default. */
  concurrency: string;
  model: string;
  allowedCommands: readonly string[];
  bypassPermissions: boolean;
  /** Agents may use git remotes in this orchestration (rule 2c); off by default. */
  allowGitRemotes: boolean;
  config: ConfigChoice;
  /** The config came from the Settings defaults or from the user; later defaults never overwrite it. */
  configSeeded: boolean;
  /** Field errors the core returned for the last submit, by field path. Cleared as fields change. */
  serverErrors: ReadonlyMap<string, string>;
  /** A repository refusal the core returned for the last submit. */
  repoRefusal: ApiError | null;
}

export type FormAction =
  | { type: "mode"; value: Mode }
  | { type: "goal"; value: string }
  | { type: "goal_left" }
  | { type: "name"; value: string }
  | { type: "name_left" }
  | { type: "leader_provider"; value: string }
  | { type: "leader_model"; value: string }
  | { type: "repo"; value: string }
  | { type: "repo_left" }
  | { type: "task_added" }
  | { type: "task_edited"; key: number; field: "title" | "brief"; value: string }
  | { type: "task_left"; key: number; field: "title" | "brief" }
  | { type: "task_moved"; key: number; offset: -1 | 1 }
  | { type: "task_removed"; key: number }
  | { type: "concurrency"; value: string }
  | { type: "model"; value: string }
  | { type: "command_added"; value: string }
  | { type: "command_removed"; index: number }
  | { type: "bypass"; value: boolean }
  | { type: "git_remotes"; value: boolean }
  /** The app info landed: start the configuration from its defaults, unless it is already set. */
  | { type: "agent_defaults"; defaults: AgentDefaults }
  /** The user picked a source; `both` is the joined control. */
  | { type: "config_source"; role: "leader" | "workers" | "both"; value: ConfigSource }
  | { type: "config_split" }
  | { type: "config_join" }
  | { type: "server_rejected"; fields: readonly FieldError[]; repoRefusal: ApiError | null };

function newTask(key: number): DraftTask {
  return { key, title: "", brief: "", titleTouched: false, briefTouched: false };
}

/** The configuration a form starts with: the defaults (joined when equal), else Isolated. */
function configFrom(defaults: AgentDefaults | null): ConfigChoice {
  if (defaults === null) {
    return { leader: "isolated", workers: "isolated", separate: false };
  }
  return { ...defaults, separate: defaults.leader !== defaults.workers };
}

export function initialForm(limits: Limits, defaults: AgentDefaults | null = null): FormState {
  return {
    mode: "leader",
    goal: "",
    goalTouched: false,
    name: "",
    nameTouched: false,
    leaderProvider: null,
    leaderModel: null,
    repoPath: "",
    repoTouched: false,
    tasks: [newTask(1)],
    nextKey: 2,
    concurrency: String(limits.concurrency.default),
    model: "",
    allowedCommands: [],
    bypassPermissions: false,
    allowGitRemotes: false,
    config: configFrom(defaults),
    configSeeded: defaults !== null,
    serverErrors: new Map(),
    repoRefusal: null,
  };
}

/** Drops the core's errors for fields whose path starts with one of `prefixes`. */
function without(errors: ReadonlyMap<string, string>, ...prefixes: string[]): ReadonlyMap<string, string> {
  if (errors.size === 0) {
    return errors;
  }
  return new Map([...errors].filter(([field]) => !prefixes.some((prefix) => field.startsWith(prefix))));
}

export function formReducer(state: FormState, action: FormAction): FormState {
  switch (action.type) {
    case "mode":
      return { ...state, mode: action.value, serverErrors: new Map() };
    case "goal":
      return { ...state, goal: action.value, serverErrors: without(state.serverErrors, "goal") };
    case "goal_left":
      return { ...state, goalTouched: true };
    case "name":
      return { ...state, name: action.value, serverErrors: without(state.serverErrors, "goal") };
    case "name_left":
      return { ...state, nameTouched: true };
    case "leader_provider":
      return {
        ...state,
        leaderProvider: action.value,
        serverErrors: without(state.serverErrors, "leader"),
      };
    case "leader_model":
      return { ...state, leaderModel: action.value, serverErrors: without(state.serverErrors, "leader.model") };
    case "repo":
      return {
        ...state,
        repoPath: action.value,
        repoRefusal: null,
        serverErrors: without(state.serverErrors, "repo_path"),
      };
    case "repo_left":
      return { ...state, repoTouched: true };
    case "task_added":
      return {
        ...state,
        tasks: [...state.tasks, newTask(state.nextKey)],
        nextKey: state.nextKey + 1,
        serverErrors: without(state.serverErrors, "tasks"),
      };
    case "task_edited": {
      const index = state.tasks.findIndex((task) => task.key === action.key);
      return {
        ...state,
        tasks: state.tasks.map((task) =>
          task.key === action.key ? { ...task, [action.field]: action.value } : task,
        ),
        serverErrors: without(state.serverErrors, `tasks[${String(index)}].${action.field}`),
      };
    }
    case "task_left":
      return {
        ...state,
        tasks: state.tasks.map((task) =>
          task.key === action.key ? { ...task, [`${action.field}Touched`]: true } : task,
        ),
      };
    case "task_moved": {
      const from = state.tasks.findIndex((task) => task.key === action.key);
      const to = from + action.offset;
      const moving = state.tasks[from];
      const other = state.tasks[to];
      if (moving === undefined || other === undefined) {
        return state;
      }
      const tasks = [...state.tasks];
      tasks[from] = other;
      tasks[to] = moving;
      return { ...state, tasks, serverErrors: without(state.serverErrors, "tasks") };
    }
    case "task_removed":
      return {
        ...state,
        tasks: state.tasks.filter((task) => task.key !== action.key),
        serverErrors: without(state.serverErrors, "tasks"),
      };
    case "concurrency":
      return { ...state, concurrency: action.value, serverErrors: without(state.serverErrors, "concurrency") };
    case "model":
      return { ...state, model: action.value, serverErrors: without(state.serverErrors, "model") };
    case "command_added":
      return {
        ...state,
        allowedCommands: [...state.allowedCommands, action.value],
        serverErrors: without(state.serverErrors, "allowed_commands"),
      };
    case "command_removed":
      return {
        ...state,
        allowedCommands: state.allowedCommands.filter((_, index) => index !== action.index),
        serverErrors: without(state.serverErrors, "allowed_commands"),
      };
    case "bypass":
      return { ...state, bypassPermissions: action.value };
    case "git_remotes":
      return { ...state, allowGitRemotes: action.value };
    case "agent_defaults":
      return state.configSeeded ? state : { ...state, config: configFrom(action.defaults), configSeeded: true };
    case "config_source": {
      const { leader, workers, separate } = state.config;
      const config: ConfigChoice =
        action.role === "both" || !separate
          ? { leader: action.value, workers: action.value, separate }
          : action.role === "leader"
            ? { leader: action.value, workers, separate }
            : { leader, workers: action.value, separate };
      return { ...state, config, configSeeded: true };
    }
    case "config_split":
      return { ...state, config: { ...state.config, separate: true }, configSeeded: true };
    case "config_join":
      // Joining takes the leader's value for both roles.
      return {
        ...state,
        config: { leader: state.config.leader, workers: state.config.leader, separate: false },
        configSeeded: true,
      };
    case "server_rejected":
      return {
        ...state,
        serverErrors: new Map(action.fields.map((error) => [error.field, error.message])),
        repoRefusal: action.repoRefusal,
      };
  }
}

/** Whether the CLI of `provider` can load the user's configuration; `null` while the app info loads. */
function supportsMine(appInfo: AppInfo | null, provider: string): boolean | null {
  if (appInfo === null) {
    return null;
  }
  return appInfo.user_config.find((entry) => entry.provider === provider)?.supported ?? false;
}

function effective(source: ConfigSource, supported: boolean | null): EffectiveSource {
  if (supported === null) {
    // The capabilities are not known yet: nothing is sent as Mine.
    return { source: "isolated", forcedIsolated: false };
  }
  return supported ? { source, forcedIsolated: false } : { source: "isolated", forcedIsolated: true };
}

/**
 * The sources the request carries (pure): the form's choice per role, forced to Isolated for a
 * role whose CLI cannot load the user's configuration. Manual mode has no leader.
 */
export function effectiveSources(
  state: FormState,
  appInfo: AppInfo | null,
  leaderProvider: string,
): EffectiveSources {
  return {
    leader:
      state.mode === "manual"
        ? null
        : effective(state.config.leader, supportsMine(appInfo, leaderProvider)),
    workers: effective(state.config.workers, supportsMine(appInfo, WORKER_PROVIDER)),
  };
}

/** The manual request for the core. Text is trimmed where the core compares trimmed (rule 5). */
export function toNewOrchestration(
  state: FormState,
  confirmDirty: boolean,
  appInfo: AppInfo | null,
): NewOrchestration {
  const concurrency = state.concurrency.trim();
  const model = state.model.trim();
  return {
    goal: state.name.trim(),
    repo_path: state.repoPath.trim(),
    tasks: state.tasks.map((task) => ({ title: task.title.trim(), brief: task.brief })),
    concurrency: concurrency === "" ? null : Number(concurrency),
    model: model === "" ? null : model,
    allowed_commands: state.allowedCommands.map((command) => command.trim()),
    bypass_permissions: state.bypassPermissions,
    allow_git_remotes: state.allowGitRemotes,
    confirm_dirty: confirmDirty,
    workers_config: effectiveSources({ ...state, mode: "manual" }, appInfo, "").workers.source,
  };
}

/** The field path of subtask `index`'s `field`, as validation and the core name it. */
export const taskField = (index: number, field: "title" | "brief"): string =>
  `tasks[${String(index)}].${field}`;

/**
 * The leader the form shows before the user picks one (rule 3): the previous orchestration's if
 * it can still lead, else the first CLI that can, else the first listed.
 */
export function defaultLeader(leaders: readonly LeaderOption[], last: LeaderChoice | null): string {
  const canLead = (option: LeaderOption): boolean => option.installed && option.supports_tools;
  const previous = leaders.find((option) => option.provider === last?.provider && canLead(option));
  return previous?.provider ?? leaders.find(canLead)?.provider ?? leaders[0]?.provider ?? "";
}

/** The leader's model the form shows: what the user typed, else the previous run's for the same CLI. */
export function leaderModelShown(state: FormState, provider: string, last: LeaderChoice | null): string {
  if (state.leaderModel !== null) {
    return state.leaderModel;
  }
  return last?.provider === provider ? (last.model ?? "") : "";
}

/** The leader request for the core: no subtasks, the leader's model apart from the workers'. */
export function toNewLeaderOrchestration(
  state: FormState,
  leader: LeaderChoice,
  confirmDirty: boolean,
  appInfo: AppInfo | null,
): NewLeaderOrchestration {
  const concurrency = state.concurrency.trim();
  const model = leader.model?.trim() ?? "";
  const sources = effectiveSources({ ...state, mode: "leader" }, appInfo, leader.provider);
  return {
    goal: state.goal.trim(),
    repo_path: state.repoPath.trim(),
    leader: { provider: leader.provider, model: model === "" ? null : model },
    concurrency: concurrency === "" ? null : Number(concurrency),
    allowed_commands: state.allowedCommands.map((command) => command.trim()),
    bypass_permissions: state.bypassPermissions,
    allow_git_remotes: state.allowGitRemotes,
    confirm_dirty: confirmDirty,
    leader_config: sources.leader?.source ?? "isolated",
    workers_config: sources.workers.source,
  };
}
