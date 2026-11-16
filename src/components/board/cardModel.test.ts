import { describe, expect, it } from "vitest";

import { subtaskCard } from "../../lib/board";
import { question, subtask, worker } from "../../test/fixtures";
import { subtaskCardModel, workerCard } from "./cardModel";

const NO_QUESTIONS = [] as const;

describe("workerCard (manual orchestration)", () => {
  it("names the card by its ref, title and words, like the prototype's m2 YAML fixtures", () => {
    const card = workerCard(worker("w2", "o1", { title: "YAML fixtures", position: 1, state: "running" }), 2, NO_QUESTIONS);
    expect(card.ref).toBe("m2");
    expect(card.title).toBe("YAML fixtures");
    expect(card.label).toBe("m2 YAML fixtures, running");
  });

  it("shows a queued worker dimmed, with how many run at a time", () => {
    const card = workerCard(worker("w", "o1", { state: "queued", started_at: null }), 2, NO_QUESTIONS);
    expect(card.dimmed).toBe(true);
    expect(card.note.text).toBe("queued, 2 at a time");
    expect(card.dot).toBe("queued");
  });

  it("shows the last step of a running worker as one monospace line, a command without its prompt", () => {
    const command = workerCard(worker("w", "o1", { state: "running", last_step: { kind: "command", command: "npm test -- csv" } }), 2, NO_QUESTIONS);
    expect(command.note).toMatchObject({ text: "npm test -- csv", style: "step", tone: "running" });
    const tool = workerCard(worker("w", "o1", { state: "running", last_step: { kind: "tool_call", tool: "read", target: "src/a.ts" } }), 2, NO_QUESTIONS);
    expect(tool.note.text).toBe("read src/a.ts");
    const none = workerCard(worker("w", "o1", { state: "running", last_step: null }), 2, NO_QUESTIONS);
    expect(none.note).toMatchObject({ text: "running", style: "words" });
    const said = workerCard(worker("w", "o1", { state: "running", last_step: { kind: "message", text: "Reading the toolbar" } }), 2, NO_QUESTIONS);
    expect(said.note).toMatchObject({ text: "Reading the toolbar", style: "prose", tone: "quiet" });
  });

  it("puts a denial before the last step", () => {
    const denial = { call_id: null, tool: "Bash", summary: "sed -i x", input: {} };
    const one = workerCard(worker("w", "o1", { state: "running", denials: [denial], last_step: { kind: "message", text: "hi" } }), 2, NO_QUESTIONS);
    expect(one.note.text).toBe("denied a command");
    expect(one.dot).toBe("warning");
    const two = workerCard(worker("w", "o1", { state: "running", denials: [denial, denial] }), 2, NO_QUESTIONS);
    expect(two.note.text).toBe("denied 2 commands");
  });

  it("says a finished worker is finished, with nothing about merging, and the other end states in one word", () => {
    expect(workerCard(worker("w", "o1", { state: "succeeded" }), 2, NO_QUESTIONS).note).toMatchObject({ text: "finished", extra: null });
    expect(workerCard(worker("w", "o1", { state: "failed" }), 2, NO_QUESTIONS).note.text).toBe("failed");
    expect(workerCard(worker("w", "o1", { state: "cancelled" }), 2, NO_QUESTIONS).note.text).toBe("cancelled");
    expect(workerCard(worker("w", "o1", { state: "interrupted" }), 2, NO_QUESTIONS).note.text).toBe("interrupted");
  });

  it("offers Apply this result on a finished worker that is not in the folder, and says so in its name (rules 18 and 19)", () => {
    const model = workerCard(worker("w", "o1", { state: "succeeded", title: "YAML fixtures", position: 1, applied_by: null }), 2, NO_QUESTIONS);
    expect(model.apply).toBe("available");
    expect(model.label).toBe("m2 YAML fixtures, finished, not in your folder");
  });

  it("marks a finished worker that is in the folder Applied, and offers no apply", () => {
    const model = workerCard(worker("w", "o1", { state: "succeeded", title: "Config loader", position: 0, applied_by: "a1" }), 2, NO_QUESTIONS);
    expect(model.apply).toBe("applied");
    expect(model.note).toMatchObject({ text: "finished", extra: "Applied", extraCheck: true });
    expect(model.label).toBe("m1 Config loader, finished, applied to your folder");
  });

  it("follows an undo: the same worker with no apply is offered again", () => {
    const base = { state: "succeeded", position: 0 } as const;
    expect(workerCard(worker("w", "o1", { ...base, applied_by: "a1" }), 2, NO_QUESTIONS).apply).toBe("applied");
    expect(workerCard(worker("w", "o1", { ...base, applied_by: null }), 2, NO_QUESTIONS).apply).toBe("available");
  });

  it("offers nothing on a worker that did not succeed", () => {
    for (const state of ["queued", "running", "failed", "cancelled", "interrupted", "waiting"] as const) {
      expect(workerCard(worker("w", "o1", { state }), 2, NO_QUESTIONS).apply ?? null).toBeNull();
    }
  });

  it("carries the bypass warning of the worker (rule 9)", () => {
    expect(workerCard(worker("w", "o1", { bypass_permissions: true }), 2, NO_QUESTIONS).bypass).toBe(true);
    expect(workerCard(worker("w", "o1"), 2, NO_QUESTIONS).bypass).toBe(false);
  });
});

describe("subtaskCardModel (leader orchestration)", () => {
  const card = (status: Parameters<typeof subtask>[1] extends infer T ? NonNullable<T> : never, w = worker("w1", "o1", { state: "running", task_id: "task-s1" })) =>
    subtaskCard(subtask("s1", status), w);

  it("dims a blocked subtask and says what blocks it", () => {
    const model = subtaskCardModel(subtaskCard(subtask("s4", { status: "planned", blocked_by: ["s3"], title: "Endpoint tests" }), null), NO_QUESTIONS, false);
    expect(model.dimmed).toBe(true);
    expect(model.label).toBe("s4 Endpoint tests, blocked by s3");
    expect(model.workerId).toBeNull();
    expect(model.worker).toBeNull();
  });

  it("names the card by ref, title and words for the inspector's button", () => {
    const model = subtaskCardModel(card({ status: "active", title: "CSV formatter" }), NO_QUESTIONS, false);
    expect(model.label).toBe("s1 CSV formatter, running");
    expect(model.workerId).toBe("w1");
    expect(model.dimmed).toBe(false);
  });

  it("says accepted for a merged subtask, and succeeded while the leader has not accepted it", () => {
    expect(subtaskCardModel(card({ status: "accepted" }), NO_QUESTIONS, false).note).toMatchObject({ text: "accepted", tone: "success" });
    expect(subtaskCardModel(card({ status: "succeeded" }), NO_QUESTIONS, false).note.text).toBe("succeeded");
  });

  it("says a conflict and a failure as problems", () => {
    expect(subtaskCardModel(card({ status: "conflict" }), NO_QUESTIONS, false).note).toMatchObject({ text: "conflict", tone: "danger" });
    expect(subtaskCardModel(card({ status: "conflict" }), NO_QUESTIONS, false).dot).toBe("failed");
  });

  it("says who a waiting worker waits for: your answer, or the leader", () => {
    const waiting = worker("w1", "o1", { state: "waiting", task_id: "task-s1", waiting: { question_id: "question-q1", since: 1 } });
    const toUser = question("o1", "q1", { addressed_to: "user" });
    const toLeader = question("o1", "q1", { addressed_to: "leader" });
    expect(subtaskCardModel(subtaskCard(subtask("s1", { status: "active" }), waiting), [toUser], false).note.text).toBe("waiting for your answer");
    expect(subtaskCardModel(subtaskCard(subtask("s1", { status: "active" }), waiting), [toLeader], false).note.text).toBe("waiting for the leader");
  });

  it("says a subtask held by a pending change does not start until it is decided (rule 25)", () => {
    const model = subtaskCardModel(subtaskCard(subtask("s1", { status: "ready", held_by_version: 3 }), null), NO_QUESTIONS, false);
    expect(model.note.text).toBe("held until plan v3 is decided");
  });

  it("says a worker waits for your answer once the leader forwarded its question, and for the leader until then", () => {
    const waiting = worker("w1", "o1", { state: "waiting", task_id: "task-s1", waiting: { question_id: "question-q1", since: 1 } });
    const toLeader = question("o1", "q1", { addressed_to: "leader" });
    const forward = question("o1", "q2", { addressed_to: "user", forwards_question_id: "question-q1" });
    const model = (questions: Parameters<typeof subtaskCardModel>[1]) =>
      subtaskCardModel(subtaskCard(subtask("s1", { status: "active" }), waiting), questions, false);
    expect(model([toLeader, forward]).note.text).toBe("waiting for your answer");
    expect(model([toLeader, { ...forward, state: "answered" }]).note.text).toBe("waiting for the leader");
    expect(model([toLeader]).label).toBe("s1 Title of s1, waiting for the leader");
  });

  it("marks every subtask of a bypass-permissions orchestration, before a worker exists too", () => {
    const blocked = subtaskCard(subtask("s4", { status: "planned", blocked_by: ["s3"] }), null);
    expect(subtaskCardModel(blocked, NO_QUESTIONS, true).bypass).toBe(true);
    expect(subtaskCardModel(blocked, NO_QUESTIONS, false).bypass).toBe(false);
  });

  it("leaves the model out when none is set", () => {
    expect(subtaskCardModel(subtaskCard(subtask("s4", { status: "planned", blocked_by: ["s3"] }), null), NO_QUESTIONS, false).model).toBeNull();
  });

  it("shows the requested model before there is a worker, and the worker's once there is one", () => {
    expect(subtaskCardModel(subtaskCard(subtask("s1", { status: "ready", model: "haiku" }), null), NO_QUESTIONS, false).model).toBe("haiku");
    const running = card({ status: "active", model: "haiku" }, worker("w1", "o1", { state: "running", model: "claude-haiku-5-5" }));
    expect(subtaskCardModel(running, NO_QUESTIONS, false).model).toBe("claude-haiku-5-5");
  });
});
