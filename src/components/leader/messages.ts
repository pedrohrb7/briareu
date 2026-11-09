// Copy of the leader's part of the orchestration view: whole sentences, one place (src/CLAUDE.md).

// --- Needs you -------------------------------------------------------------------------------
export const NEEDS_LABEL = "Needs you";
export const needsMore = (count: string): string => `and ${count} more`;
export const LEADER_STOPPED = "The leader stopped";
export const LEADER_STOPPED_TEXT = "running workers continue, nothing new starts";
export const LEADER_INTERRUPTED = "Interrupted";
export const LEADER_INTERRUPTED_TEXT = "when the app closed";
export const ACTION_RESTART = "Restart leader";
export const ACTION_RESUME = "Resume";
export const RESTART_FAILED = "Could not bring the leader back.";
export const PLAN_TITLE = "Plan to approve";
export const REPLAN_TITLE = "Change to approve";
export const planText = (version: string): string => `plan v${version}`;
export const ACTION_REVIEW = "Review";
export const THE_LEADER = "The leader";
export const askText = (question: string): string => `asks: ${question}`;
export const QUESTION_UNKNOWN = "has a question";
export const ACTION_ANSWER = "Answer";
export const SUMMARY_TITLE = "Result to approve";
export const summaryText = (round: string): string => `round ${round}`;
/** Answering a question and reviewing the final summary open in the steps that build them. */
export const NOT_YET = "Opening this is not available yet.";

// --- Views -----------------------------------------------------------------------------------
export const VIEWS_LABEL = "Views";
export const VIEW_GRAPH = "Graph";
export const VIEW_BOARD = "Board";
export const VIEW_ACTIVITY = "Activity";
export const GRAPH_UNAVAILABLE = "The graph view is not available yet.";

// --- Message box -----------------------------------------------------------------------------
export const MESSAGE_LABEL = "Message the leader";
export const MESSAGE_PLACEHOLDER = "Message the leader";
export const MESSAGE_SEND = "Send to the leader";
export const MESSAGE_FAILED = "Could not send the message.";
export const MESSAGES_LABEL = "Messages to the leader";
export const messageTooLong = (limit: string): string => `The message is too long: at most ${limit} characters.`;
export const messageDelivered = (time: string): string => `delivered ${time}`;
export const MESSAGE_WAITING_STOPPED = "waiting, the leader is stopped";
export const MESSAGE_WAITING = "waiting for the leader";
