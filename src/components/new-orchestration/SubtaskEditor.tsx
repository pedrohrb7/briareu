import { useLayoutEffect, useRef, useState, type Dispatch, type KeyboardEvent } from "react";

import { formatNumber } from "../../lib/format";
import { taskField, type DraftTask, type FormAction } from "../../lib/newOrchestrationForm";
import { Button } from "../../ui/Button";
import { FieldError } from "../../ui/Field";
import { ArrowDownIcon, ArrowUpIcon, CloseIcon, PlusIcon } from "../../ui/icons";
import { TextArea } from "../../ui/TextArea";
import { TextField } from "../../ui/TextField";
import styles from "./SubtaskEditor.module.css";

interface SubtaskEditorProps {
  tasks: readonly DraftTask[];
  dispatch: Dispatch<FormAction>;
  /** The message to show for a field path, or undefined. */
  errorFor: (field: string) => string | undefined;
}

type Control = "title" | "brief" | "up" | "down";

/** Rule 5: the subtasks, one worker each. Add, edit, remove, and reorder with buttons or Alt+Up/Down. */
export function SubtaskEditor({ tasks, dispatch, errorFor }: SubtaskEditorProps) {
  const root = useRef<HTMLDivElement>(null);
  /** Where focus goes once a moved row has been re-rendered in its new place. */
  const refocus = useRef<{ key: number; control: Control } | null>(null);
  const [announcement, setAnnouncement] = useState("");

  useLayoutEffect(() => {
    const target = refocus.current;
    refocus.current = null;
    if (target === null || root.current === null) {
      return;
    }
    const row = root.current.querySelector(`[data-task-key="${String(target.key)}"]`);
    // A moved row that reached an end has a disabled button there: use the other direction.
    const order: Control[] =
      target.control === "up" ? ["up", "down"] : target.control === "down" ? ["down", "up"] : [target.control];
    for (const control of order) {
      const element = row?.querySelector<HTMLElement>(`[data-control="${control}"]`);
      if (element !== null && element !== undefined && !(element instanceof HTMLButtonElement && element.disabled)) {
        element.focus();
        return;
      }
    }
  });

  function move(task: DraftTask, index: number, offset: -1 | 1, control: Control): void {
    const to = index + offset;
    if (to < 0 || to >= tasks.length) {
      return;
    }
    refocus.current = { key: task.key, control };
    dispatch({ type: "task_moved", key: task.key, offset });
    const name = task.title.trim() === "" ? `Subtask ${String(index + 1)}` : task.title.trim();
    setAnnouncement(`${name} moved to position ${formatNumber(to + 1)} of ${formatNumber(tasks.length)}`);
  }

  function onKeyDown(event: KeyboardEvent, task: DraftTask, index: number): void {
    if (!event.altKey || (event.key !== "ArrowUp" && event.key !== "ArrowDown")) {
      return;
    }
    event.preventDefault();
    const target = event.target;
    const control =
      target instanceof HTMLElement && target.dataset.control !== undefined
        ? (target.dataset.control as Control)
        : "title";
    move(task, index, event.key === "ArrowUp" ? -1 : 1, control);
  }

  const listError = errorFor("tasks");

  return (
    <div className={styles.editor} ref={root}>
      <ol className={styles.list}>
        {tasks.map((task, index) => {
          const position = String(index + 1);
          return (
            <li
              key={task.key}
              className={styles.task}
              data-task-key={task.key}
              onKeyDown={(event) => {
                onKeyDown(event, task, index);
              }}
            >
              <span className={styles.index} aria-hidden="true">
                {position}
              </span>
              <h3 className="visually-hidden">Subtask {position}</h3>
              <TextField
                label={`Title of subtask ${position}`}
                labelHidden
                data-control="title"
                value={task.title}
                placeholder="Add pagination to the users endpoint"
                error={errorFor(taskField(index, "title"))}
                onChange={(event) => {
                  dispatch({
                    type: "task_edited",
                    key: task.key,
                    field: "title",
                    value: event.target.value,
                  });
                }}
                onBlur={() => {
                  dispatch({
                    type: "task_left",
                    key: task.key,
                    field: "title",
                  });
                }}
              />
              <TextArea
                label={`Brief of subtask ${position}`}
                labelHidden
                data-control="brief"
                value={task.brief}
                rows={2}
                placeholder="What the worker should do, with the files and constraints it needs. This is its whole prompt."
                error={errorFor(taskField(index, "brief"))}
                onChange={(event) => {
                  dispatch({
                    type: "task_edited",
                    key: task.key,
                    field: "brief",
                    value: event.target.value,
                  });
                }}
                onBlur={() => {
                  dispatch({
                    type: "task_left",
                    key: task.key,
                    field: "brief",
                  });
                }}
              />
              <div className={styles.header}>
                <div className={styles.actions}>
                  <Button
                    variant="ghost"
                    size="sm"
                    data-control="up"
                    aria-label={`Move subtask ${position} up`}
                    disabled={index === 0}
                    icon={<ArrowUpIcon />}
                    onClick={() => {
                      move(task, index, -1, "up");
                    }}
                  />
                  <Button
                    variant="ghost"
                    size="sm"
                    data-control="down"
                    aria-label={`Move subtask ${position} down`}
                    disabled={index === tasks.length - 1}
                    icon={<ArrowDownIcon />}
                    onClick={() => {
                      move(task, index, 1, "down");
                    }}
                  />
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-label={`Remove subtask ${position}`}
                    icon={<CloseIcon />}
                    onClick={() => {
                      dispatch({ type: "task_removed", key: task.key });
                    }}
                  />
                </div>
              </div>
            </li>
          );
        })}
      </ol>
      {listError === undefined ? null : <FieldError>{listError}</FieldError>}
      <div className={styles.footer}>
        <Button
          variant="ghost"
          icon={<PlusIcon />}
          onClick={() => {
            dispatch({ type: "task_added" });
          }}
        >
          Add subtask
        </Button>
        <p className={styles.tip}>Tip: Alt+Up or Alt+Down moves the subtask you are editing.</p>
      </div>
      <p className={styles.srOnly} role="status">
        {announcement}
      </p>
    </div>
  );
}
