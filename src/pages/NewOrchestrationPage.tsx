import { useMemo, useReducer, useRef, useState, type SyntheticEvent, type KeyboardEvent } from "react";

import type { ApiError } from "../bindings/ApiError";
import type { RepoPreflight } from "../bindings/RepoPreflight";
import { AllowlistEditor } from "../components/new-orchestration/AllowlistEditor";
import { DirtyTreeDialog } from "../components/new-orchestration/DirtyTreeDialog";
import { RepositoryField } from "../components/new-orchestration/RepositoryField";
import { SubtaskEditor } from "../components/new-orchestration/SubtaskEditor";
import { useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import { useRepositoryPreflight } from "../hooks/useRepositoryPreflight";
import { describeError } from "../components/new-orchestration/messages";
import { formReducer, initialForm, toNewOrchestration } from "../lib/newOrchestrationForm";
import { formatNumber } from "../lib/format";
import { toApiCallError } from "../lib/transport";
import { DEFAULT_LIMITS, errorsByField, validateNewOrchestration } from "../lib/validation";
import { Button } from "../ui/Button";
import { TextArea } from "../ui/TextArea";
import { TextField } from "../ui/TextField";
import { Notice } from "../ui/Notice";
import { useToast } from "../ui/toastContext";
import styles from "./NewOrchestrationPage.module.css";

/** How long the user pauses typing a path before it is checked. */
const PREFLIGHT_DELAY_MS = 400;

interface DirtyConfirmation {
  count: number;
  paths: readonly string[];
}

const dirtyOf = (repository: RepoPreflight): DirtyConfirmation => ({
  count: repository.dirty_count,
  paths: repository.dirty_paths,
});

/** The form that creates an orchestration (rules 1, 2, 4, 5, 8, 9, 9a). `preflightDelayMs` is for tests. */
export function NewOrchestrationPage({ preflightDelayMs = PREFLIGHT_DELAY_MS }: { preflightDelayMs?: number }) {
  const store = useAppStoreApi();
  const toast = useToast();
  const limits = useAppStore((state) => state.appInfo?.limits) ?? DEFAULT_LIMITS;
  const [form, dispatch] = useReducer(formReducer, DEFAULT_LIMITS, initialForm);
  const preflight = useRepositoryPreflight(form.repoPath, preflightDelayMs);
  const [submitting, setSubmitting] = useState(false);
  const submittingNow = useRef(false);
  const [dirty, setDirty] = useState<DirtyConfirmation | null>(null);

  // --- Validation: the client's checks, shown once a field is left or holds something wrong ---

  const request = useMemo(() => toNewOrchestration(form, false), [form]);
  const problems = useMemo(() => errorsByField(validateNewOrchestration(request, limits)), [request, limits]);

  function visibleError(field: string, shown: boolean): string | undefined {
    const message = (shown ? problems.get(field) : undefined) ?? form.serverErrors.get(field);
    return message === undefined ? undefined : describeError(field, message);
  }

  const goalError = visibleError("goal", form.goalTouched || form.goal.trim() !== "");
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
    needs.push("Add a goal.");
  }
  if (preflight.status !== "ok" || problems.has("repo_path")) {
    needs.push("Choose a repository that git accepts.");
  }
  if (allProblems.some((field) => field === "tasks" || field.startsWith("tasks["))) {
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
      const detail = await store.createOrchestration(toNewOrchestration(form, confirmDirty));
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

  const checkCommand = (candidate: string): string | undefined => {
    const index = form.allowedCommands.length;
    const found = errorsByField(
      validateNewOrchestration(
        {
          ...request,
          allowed_commands: [...request.allowed_commands, candidate],
        },
        limits,
      ),
    ).get(`allowed_commands[${String(index)}]`);
    return found === undefined ? undefined : describeError(`allowed_commands[${String(index)}]`, found);
  };

  const { min, max } = limits.concurrency;

  return (
    <div className={styles.page}>
      <form
        className={styles.form}
        onSubmit={onSubmit}
        onKeyDown={onKeyDown}
        noValidate
        aria-labelledby="new-title"
        aria-busy={submitting}
      >
        <h1 id="new-title" className={styles.title}>
          New orchestration
        </h1>

        <fieldset className={styles.fieldset} disabled={submitting}>
          <legend className={styles.srOnly}>Orchestration details</legend>

          <section className={styles.section}>
            <TextArea
              label="Goal"
              hint="What the workers should achieve together."
              value={form.goal}
              rows={2}
              placeholder="Make the API paginate its list endpoints"
              error={goalError}
              onChange={(event) => {
                dispatch({ type: "goal", value: event.target.value });
              }}
              onBlur={() => {
                dispatch({ type: "goal_left" });
              }}
            />
          </section>

          <section className={styles.section}>
            <RepositoryField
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
            />
          </section>

          <section className={styles.section}>
            <h2 className={styles.sectionTitle}>Subtasks</h2>
            <p className={styles.help}>
              Each subtask runs as one worker in its own worktree, in the order written once the limit below is reached.
            </p>
            <SubtaskEditor tasks={form.tasks} dispatch={dispatch} errorFor={errorFor} />
          </section>

          <section className={styles.section}>
            <h2 className={styles.sectionTitle}>Run settings</h2>
            <div className={styles.settings}>
              <TextField
                label="Model (optional)"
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
              <TextField
                label="Workers at once"
                type="number"
                inputMode="numeric"
                min={min}
                max={max}
                value={form.concurrency}
                placeholder={String(limits.concurrency.default)}
                hint={`${formatNumber(min)} to ${formatNumber(max)}. The rest wait their turn.`}
                error={visibleError("concurrency", true)}
                onChange={(event) => {
                  dispatch({ type: "concurrency", value: event.target.value });
                }}
              />
            </div>
          </section>

          <section className={styles.section}>
            <h2 className={styles.sectionTitle}>Permissions</h2>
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
            <div className={styles.bypass}>
              <label className={styles.check}>
                <input
                  type="checkbox"
                  className={styles.switch}
                  checked={form.bypassPermissions}
                  onChange={(event) => {
                    dispatch({ type: "bypass", value: event.target.checked });
                  }}
                />
                <span>Bypass permissions</span>
              </label>
              <Notice tone="warning">
                Workers will run any command and edit any file without asking, and the allowlist is ignored. Use it only
                for a repository you can restore. It is marked on the orchestration and on every card.
              </Notice>
            </div>
          </section>
        </fieldset>

        <div className={styles.footer}>
          <p className={styles.needs} id="start-needs">
            {canStart ? "Ready to start." : needs.join(" ")}
          </p>
          <Button
            variant="ghost"
            onClick={() => {
              store.selectView({ kind: "home" });
            }}
          >
            Cancel
          </Button>
          <Button
            type="submit"
            variant="primary"
            size="lg"
            pending={submitting}
            disabled={!canStart}
            aria-describedby="start-needs"
          >
            {submitting ? "Starting..." : "Start"}
          </Button>
        </div>
      </form>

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
