import { useEffect, useMemo, useId, useReducer, useRef, useState, type SyntheticEvent, type KeyboardEvent } from "react";

import type { ApiError } from "../bindings/ApiError";
import type { RepoPreflight } from "../bindings/RepoPreflight";
import { FirstCommitDialog } from "../components/first-commit/FirstCommitDialog";
import { AllowlistEditor } from "../components/new-orchestration/AllowlistEditor";
import { ConfigurationField } from "../components/new-orchestration/ConfigurationField";
import { DirtyTreeDialog } from "../components/new-orchestration/DirtyTreeDialog";
import { PermissionSettings } from "../components/new-orchestration/PermissionSettings";
import { RepositoryField } from "../components/new-orchestration/RepositoryField";
import { LeaderField } from "../components/new-orchestration/LeaderField";
import { LeaderNote } from "../components/new-orchestration/LeaderNote";
import { ModeChoice } from "../components/new-orchestration/ModeChoice";
import { SubtaskEditor } from "../components/new-orchestration/SubtaskEditor";
import { useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import { useRepositoryPreflight } from "../hooks/useRepositoryPreflight";
import {
  describeError,
  FIRST_COMMIT_ALREADY_THERE,
  firstCommitMade,
  NEEDS_FIRST_COMMIT,
  NEEDS_REPOSITORY,
  REPOSITORY_NOTE,
  START_NEEDS_FIRST_COMMIT,
} from "../components/new-orchestration/messages";
import {
  defaultLeader,
  effectiveSources,
  formReducer,
  initialForm,
  leaderModelShown,
  toNewLeaderOrchestration,
  toNewOrchestration,
  WORKER_PROVIDER,
} from "../lib/newOrchestrationForm";
import type { FirstCommitBrief } from "../bindings/FirstCommitBrief";
import type { View } from "../lib/appState";
import { offerOf } from "../lib/firstCommit";
import { formatNumber, shortSha } from "../lib/format";
import { toApiCallError } from "../lib/transport";
import type { LeaderOption } from "../bindings/LeaderOption";
import type { SandboxSupport } from "../bindings/SandboxSupport";
import { DEFAULT_LIMITS, errorsByField, validateNewLeaderOrchestration, validateNewOrchestration } from "../lib/validation";
import { Button } from "../ui/Button";
import { TextArea } from "../ui/TextArea";
import { TextField } from "../ui/TextField";
import { cx } from "../ui/cx";
import { useToast } from "../ui/toastContext";
import styles from "./NewOrchestrationPage.module.css";

/** How long the user pauses typing a path before it is checked. */
const PREFLIGHT_DELAY_MS = 400;

interface DirtyConfirmation {
  count: number;
  paths: readonly string[];
}

const NO_LEADERS: readonly LeaderOption[] = [];
/** Until the host's answer arrives the option is not shown as unavailable. */
const AVAILABLE: SandboxSupport = { kind: "available" };

const dirtyOf = (repository: RepoPreflight): DirtyConfirmation => ({
  count: repository.dirty_count,
  paths: repository.dirty_paths,
});

/** The mode the view asks for: Home's second action opens the form with the subtasks by hand. */
function modeOf(view: View): "leader" | "manual" {
  return view.kind === "new" && view.mode === "manual" ? "manual" : "leader";
}

/** The start button's words: the manual form says how many workers it starts. */
function startLabel(mode: "leader" | "manual", subtasks: number): string {
  if (mode === "leader" || subtasks === 0) {
    return "Start";
  }
  return subtasks === 1 ? "Start 1 worker" : `Start ${formatNumber(subtasks)} workers`;
}

/**
 * The form that creates an orchestration, with a leader or by hand (plan rules 1 to 3; business
 * rules 1, 2, 4, 5, 8, 9, 9a of phase 1). `preflightDelayMs` is for tests.
 */
export function NewOrchestrationPage({ preflightDelayMs = PREFLIGHT_DELAY_MS }: { preflightDelayMs?: number }) {
  const store = useAppStoreApi();
  const toast = useToast();
  const limits = useAppStore((state) => state.appInfo?.limits) ?? DEFAULT_LIMITS;
  const leaders = useAppStore((state) => state.appInfo?.leaders) ?? NO_LEADERS;
  const lastLeader = useAppStore((state) => state.appInfo?.last_leader) ?? null;
  const info = useAppStore((state) => state.appInfo);
  const defaults = info?.agent_defaults ?? null;
  const view = useAppStore((state) => state.view);
  const [form, dispatch] = useReducer(formReducer, DEFAULT_LIMITS, (limits) =>
    modeOf(view) === "manual"
      ? formReducer(initialForm(limits, defaults), { type: "mode", value: "manual" })
      : initialForm(limits, defaults),
  );
  // The Settings defaults seed the configuration once, when the app info lands; a choice made on
  // the form before that is never overwritten (the reducer keeps it).
  useEffect(() => {
    if (defaults !== null) {
      dispatch({ type: "agent_defaults", defaults });
    }
  }, [defaults]);
  // Every selection of this view (the sidebar's "New", Home's second action) sets the mode, even
  // while the form is already open; what was typed stays.
  const seenView = useRef(view);
  useEffect(() => {
    if (seenView.current !== view) {
      seenView.current = view;
      dispatch({ type: "mode", value: modeOf(view) });
    }
  }, [view]);
  // The first commit (rules 58 to 75): the folder the dialog works on, the counter that makes the
  // field check the folder again, and the one that gives focus back to the field.
  const [firstCommitFolder, setFirstCommitFolder] = useState<string | null>(null);
  const [recheck, setRecheck] = useState(0);
  const [focusRepository, setFocusRepository] = useState(0);
  const preflight = useRepositoryPreflight(form.repoPath, preflightDelayMs, recheck);
  const offered = preflight.status === "refused" && offerOf(preflight.error)?.kind === "offered";
  const sandbox = useAppStore((state) => state.appInfo?.tools.sandbox) ?? AVAILABLE;
  const [submitting, setSubmitting] = useState(false);
  const submittingNow = useRef(false);
  const [dirty, setDirty] = useState<DirtyConfirmation | null>(null);

  const leaderMode = form.mode === "leader";
  const provider = form.leaderProvider ?? defaultLeader(leaders, lastLeader);
  const leaderModel = leaderModelShown(form, provider, lastLeader);
  const chosenLeader = leaders.find((option) => option.provider === provider);
  const leaderCanLead = chosenLeader?.installed === true && chosenLeader.supports_tools;

  // --- Validation: the client's checks, shown once a field is left or holds something wrong ---

  const request = useMemo(() => toNewOrchestration(form, false, info), [form, info]);
  const leaderRequest = useMemo(
    () => toNewLeaderOrchestration(form, { provider, model: leaderModel }, false, info),
    [form, provider, leaderModel, info],
  );
  const sources = useMemo(() => effectiveSources(form, info, provider), [form, info, provider]);
  const problems = useMemo(
    () =>
      errorsByField(
        leaderMode ? validateNewLeaderOrchestration(leaderRequest, limits) : validateNewOrchestration(request, limits),
      ),
    [leaderMode, leaderRequest, request, limits],
  );

  function visibleError(field: string, shown: boolean): string | undefined {
    const message = (shown ? problems.get(field) : undefined) ?? form.serverErrors.get(field);
    return message === undefined ? undefined : describeError(field, message, form.mode);
  }

  const goalShown = leaderMode ? form.goalTouched || form.goal.trim() !== "" : form.nameTouched || form.name.trim() !== "";
  const goalError = visibleError("goal", goalShown);
  const repoClientError = visibleError("repo_path", form.repoTouched || form.repoPath.trim() !== "");
  const repoRefusal = form.repoRefusal === null ? undefined : form.repoRefusal.message;
  const errorFor = (field: string): string | undefined => {
    const task = /^tasks\[(\d+)\]\.(title|brief)$/.exec(field);
    const draft = task === null ? undefined : form.tasks[Number(task[1])];
    const touched =
      draft === undefined || task === null
        ? true
        : task[2] === "title"
          ? draft.titleTouched || draft.title.trim() !== ""
          : draft.briefTouched || draft.brief.trim() !== "";
    return visibleError(field, field === "tasks" || touched);
  };

  // --- What still stands between the user and Start (rules 1, 2 and 5) ---

  const allProblems = [...problems.keys()];
  const needs: string[] = [];
  if (problems.has("goal")) {
    needs.push(leaderMode ? "Add a goal." : "Add a name.");
  }
  if (preflight.status !== "ok" || problems.has("repo_path")) {
    needs.push(offered ? NEEDS_FIRST_COMMIT : NEEDS_REPOSITORY);
  }
  if (leaderMode && !leaderCanLead) {
    needs.push("Choose a leader that is installed.");
  }
  if (!leaderMode && allProblems.some((field) => field === "tasks" || field.startsWith("tasks["))) {
    needs.push("Give every subtask a unique title and a brief.");
  }
  if (allProblems.some((field) => !["goal", "repo_path", "tasks"].includes(field) && !field.startsWith("tasks["))) {
    needs.push("Fix the invalid settings.");
  }
  const canStart = needs.length === 0;

  // --- Submitting ---

  async function submit(confirmDirty: boolean): Promise<void> {
    if (submittingNow.current) {
      return;
    }
    submittingNow.current = true;
    setSubmitting(true);
    try {
      const detail = leaderMode
        ? await store.createLeaderOrchestration({ ...leaderRequest, confirm_dirty: confirmDirty })
        : await store.createOrchestration(toNewOrchestration(form, confirmDirty, info));
      store.selectView({ kind: "orchestration", id: detail.summary.id });
    } catch (raw) {
      handleFailure(toApiCallError(raw).error);
    } finally {
      submittingNow.current = false;
      setSubmitting(false);
    }
  }

  function handleFailure(error: ApiError): void {
    switch (error.code) {
      case "dirty_tree_unconfirmed": {
        const known = error.details?.kind === "dirty_tree" ? error.details : null;
        setDirty(
          known !== null
            ? { count: known.dirty_count, paths: known.dirty_paths }
            : preflight.status === "ok"
              ? dirtyOf(preflight.repository)
              : { count: 0, paths: [] },
        );
        return;
      }
      case "repo_not_found":
      case "repo_not_git":
      case "repo_bare":
      case "repo_no_commits":
        dispatch({
          type: "server_rejected",
          fields: error.fields,
          repoRefusal: error,
        });
        return;
      case "invalid_input":
        dispatch({
          type: "server_rejected",
          fields: error.fields,
          repoRefusal: null,
        });
        if (error.fields.length === 0) {
          toast.push({ tone: "error", message: error.message });
        }
        return;
      case "leader_unavailable":
        toast.push({
          tone: "error",
          message: "The leader could not be started.",
          detail: error.message,
        });
        return;
      default:
        toast.push({
          tone: "error",
          message: "The orchestration could not be created.",
          detail: `${error.code}: ${error.message}`,
        });
    }
  }

  function onSubmit(event: SyntheticEvent): void {
    event.preventDefault();
    if (!canStart || submittingNow.current) {
      return;
    }
    // Rule 4: a dirty tree needs the user's word first. The core checks again on its own.
    if (preflight.status === "ok" && preflight.repository.dirty_count > 0) {
      setDirty(dirtyOf(preflight.repository));
      return;
    }
    void submit(false);
  }

  /** Enter in a field must not start (and spend) anything: only the Start button does. */
  function onKeyDown(event: KeyboardEvent<HTMLFormElement>): void {
    if (event.key === "Enter" && event.target instanceof HTMLInputElement) {
      event.preventDefault();
    }
  }

  async function browse(): Promise<void> {
    try {
      const picked = await store.pickDirectory();
      if (picked !== null) {
        dispatch({ type: "repo", value: picked });
      }
    } catch (raw) {
      toast.push({
        tone: "error",
        message: "The folder picker failed.",
        detail: toApiCallError(raw).message,
      });
    }
  }

  /** The dialog is done: close it, check the folder again and put focus back where the opener was. */
  function firstCommitDone(message: string, tone: "success" | "info"): void {
    setFirstCommitFolder(null);
    setRecheck((count) => count + 1);
    setFocusRepository((count) => count + 1);
    toast.push({ tone, message });
  }

  const checkCommand = (candidate: string): string | undefined => {
    const index = form.allowedCommands.length;
    const candidates = [...form.allowedCommands, candidate];
    const found = errorsByField(
      leaderMode
        ? validateNewLeaderOrchestration({ ...leaderRequest, allowed_commands: candidates }, limits)
        : validateNewOrchestration({ ...request, allowed_commands: candidates }, limits),
    ).get(`allowed_commands[${String(index)}]`);
    return found === undefined ? undefined : describeError(`allowed_commands[${String(index)}]`, found);
  };

  const parallel = (
    <TextField
      label="Parallel"
      font="numeric"
      inputMode="numeric"
      value={form.concurrency}
      placeholder={String(limits.concurrency.default)}
      autoComplete="off"
      error={visibleError("concurrency", true)}
      onChange={(event) => {
        dispatch({ type: "concurrency", value: event.target.value });
      }}
    />
  );

  const repositoryNoteId = useId();
  const repository = (
    <RepositoryField
      variant={form.mode}
      value={form.repoPath}
      onChange={(value) => {
        dispatch({ type: "repo", value });
      }}
      onBlur={() => {
        dispatch({ type: "repo_left" });
      }}
      onBrowse={browse}
      preflight={preflight}
      error={repoClientError ?? repoRefusal}
      onMakeFirstCommit={setFirstCommitFolder}
      focusRequest={focusRepository}
      {...(form.mode === "manual" ? { describedBy: repositoryNoteId } : {})}
    />
  );

  const commands = (
    <AllowlistEditor
      commands={form.allowedCommands}
      check={checkCommand}
      errorFor={(index) => visibleError(`allowed_commands[${String(index)}]`, true)}
      onAdd={(value) => {
        dispatch({ type: "command_added", value });
      }}
      onRemove={(index) => {
        dispatch({ type: "command_removed", index });
      }}
    />
  );

  const permissions = (
    <PermissionSettings
      variant={form.mode}
      skipPrompts={form.bypassPermissions}
      onSkipPrompts={(value) => {
        dispatch({ type: "bypass", value });
      }}
      gitRemotes={form.allowGitRemotes}
      onGitRemotes={(value) => {
        dispatch({ type: "git_remotes", value });
      }}
      sandbox={sandbox}
    />
  );

  const labelOf = (cliProvider: string): string =>
    leaders.find((option) => option.provider === cliProvider)?.label ?? cliProvider;
  const configurationErrors = (role: "leader" | "workers"): string | undefined => visibleError(`${role}_config`, true);
  const leaderConfigError = configurationErrors("leader");
  const workersConfigError = configurationErrors("workers");
  const configuration = (
    <ConfigurationField
      variant={form.mode}
      config={form.config}
      sources={sources}
      loading={info === null}
      cli={{ leader: labelOf(provider), workers: labelOf(WORKER_PROVIDER) }}
      errors={{
        ...(leaderConfigError === undefined || !leaderMode ? {} : { leader: leaderConfigError }),
        ...(workersConfigError === undefined ? {} : { workers: workersConfigError }),
      }}
      notes={preflight.status === "ok" ? preflight.repository.user_config : null}
      gitRemotes={form.allowGitRemotes}
      onChange={(role, value) => {
        dispatch({ type: "config_source", role, value });
      }}
      onSplit={() => {
        dispatch({ type: "config_split" });
      }}
      onJoin={() => {
        dispatch({ type: "config_join" });
      }}
    />
  );

  const modeChoice = (
    <ModeChoice
      mode={form.mode}
      onChange={(mode) => {
        dispatch({ type: "mode", value: mode });
      }}
    />
  );

  return (
    <div className={styles.page}>
      <div className={cx(styles.scroll, leaderMode && styles.leaderScroll)}>
        <form
          id="new-orchestration"
          className={cx(styles.form, leaderMode && styles.leaderForm)}
          onSubmit={onSubmit}
          onKeyDown={onKeyDown}
          noValidate
          aria-labelledby="new-title"
          aria-busy={submitting}
        >
          <div className={styles.heading}>
            <h1 id="new-title" className={styles.title}>
              New orchestration
            </h1>
            <p className={styles.subtitle}>
              {leaderMode
                ? "Describe what you want done. Nothing runs until you approve a plan."
                : "You write the subtasks. Every worker starts from the base commit, and each result reaches your folder when you apply it."}
            </p>
          </div>

          <fieldset className={styles.fieldset} disabled={submitting}>
            {leaderMode ? (
              <>
                <TextArea
                  label="Goal"
                  font="large"
                  value={form.goal}
                  rows={3}
                  placeholder="Add a CSV export to the sales report"
                  error={goalError}
                  onChange={(event) => {
                    dispatch({ type: "goal", value: event.target.value });
                  }}
                  onBlur={() => {
                    dispatch({ type: "goal_left" });
                  }}
                />
                {repository}
                {modeChoice}
                <div className={styles.leaderRow}>
                  <LeaderField
                    leaders={leaders}
                    provider={provider}
                    model={leaderModel}
                    providerError={visibleError("leader.provider", true)}
                    modelError={visibleError("leader.model", true)}
                    onProvider={(value) => {
                      dispatch({ type: "leader_provider", value });
                    }}
                    onModel={(value) => {
                      dispatch({ type: "leader_model", value });
                    }}
                  />
                  {parallel}
                  <LeaderNote option={chosenLeader} />
                </div>
                {configuration}
                {commands}
                {permissions}
              </>
            ) : (
              <>
                <div className={styles.pair}>
                  <TextField
                    label="Name"
                    value={form.name}
                    placeholder="Rename the config keys"
                    error={goalError}
                    onChange={(event) => {
                      dispatch({ type: "name", value: event.target.value });
                    }}
                    onBlur={() => {
                      dispatch({ type: "name_left" });
                    }}
                  />
                  {repository}
                  <p id={repositoryNoteId} className={styles.repositoryNote}>{REPOSITORY_NOTE}</p>
                </div>
                {modeChoice}
                <SubtaskEditor tasks={form.tasks} dispatch={dispatch} errorFor={errorFor} />
                <div className={styles.modelRow}>
                  <TextField
                    label="Model"
                    font="mono"
                    value={form.model}
                    placeholder="the CLI's default"
                    spellCheck={false}
                    autoComplete="off"
                    error={visibleError("model", true)}
                    onChange={(event) => {
                      dispatch({ type: "model", value: event.target.value });
                    }}
                  />
                  {parallel}
                  {commands}
                </div>
                {configuration}
                {permissions}
              </>
            )}
          </fieldset>
        </form>
      </div>

      <footer className={styles.footer}>
        <div className={cx(styles.footerIn, !leaderMode && styles.footerManual)}>
          <p className="visually-hidden" id="start-needs">
            {canStart ? "Ready to start." : needs.join(" ")}
          </p>
          {leaderMode ? null : (
            <Button
              variant="ghost"
              onClick={() => {
                dispatch({ type: "mode", value: "leader" });
              }}
            >
              Cancel
            </Button>
          )}
          {offered ? (
            <span className={styles.footnote}>{START_NEEDS_FIRST_COMMIT}</span>
          ) : leaderMode ? (
            <span className={styles.footnote}>The leader reads the repository first</span>
          ) : null}
          <Button
            type="submit"
            form="new-orchestration"
            variant="primary"
            size="lg"
            className={styles.start}
            pending={submitting}
            disabled={!canStart}
            aria-describedby="start-needs"
          >
            {submitting ? "Starting..." : startLabel(form.mode, form.tasks.length)}
          </Button>
        </div>
      </footer>

      <FirstCommitDialog
        open={firstCommitFolder !== null}
        folder={firstCommitFolder ?? ""}
        onClose={() => {
          setFirstCommitFolder(null);
        }}
        onCommitted={(commit: FirstCommitBrief) => {
          firstCommitDone(firstCommitMade(commit.branch, shortSha(commit.commit), commit.files), "success");
        }}
        onAlreadyHasCommit={() => {
          firstCommitDone(FIRST_COMMIT_ALREADY_THERE, "info");
        }}
      />

      <DirtyTreeDialog
        open={dirty !== null}
        count={dirty?.count ?? 0}
        paths={dirty?.paths ?? []}
        onCancel={() => {
          setDirty(null);
        }}
        onConfirm={() => {
          setDirty(null);
          void submit(true);
        }}
      />
    </div>
  );
}
