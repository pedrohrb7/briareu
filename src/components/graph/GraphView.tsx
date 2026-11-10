import { memo, useMemo } from "react";

import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { QuestionView } from "../../bindings/QuestionView";
import type { WorkerView } from "../../bindings/WorkerView";
import type { GraphModel } from "../../lib/appStore";
import { formatCostShort, shortModel, shortSha } from "../../lib/format";
import type { LayoutEdge } from "../../lib/graphLayout";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import { BoardCard } from "../board/BoardCard";
import { subtaskCardModel, type CardModel } from "../board/cardModel";
import { providerLabel } from "../worker/messages";
import styles from "./GraphView.module.css";
import { GRAPH_EMPTY, GRAPH_LABEL, GRAPH_PENDING, LEADER_STATE_WORDS, LEADER_TITLE, leaderLabel } from "./messages";

interface GraphViewProps {
  summary: OrchestrationSummary;
  graph: GraphModel;
  questions: readonly QuestionView[];
  /** The worker whose inspector is open. */
  selectedWorkerId: string | undefined;
  onToggleWorker: (workerId: string) => void;
}

const MARKER_ID = "graph-arrow";

/** running.html writes the commit an accepted subtask was merged as after "accepted"; the board does not. */
function withCommit(card: CardModel, commit: string | null): CardModel {
  if (commit === null || card.note.extra !== null || card.note.tone !== "success") {
    return card;
  }
  return { ...card, note: { ...card.note, extra: shortSha(commit), extraMono: true } };
}

/** One edge: dashed and light from the leader, solid with an arrow for a dependency (running.html). */
const GraphEdge = memo(function GraphEdge({ edge }: { edge: LayoutEdge }) {
  return (
    <path
      d={edge.path}
      className={cx(styles.edge, edge.kind === "leader" ? styles.leaderEdge : styles.dependencyEdge)}
      {...(edge.arrow ? { markerEnd: `url(#${MARKER_ID})` } : {})}
      data-edge={edge.id}
    />
  );
});

interface LeaderNodeProps {
  summary: OrchestrationSummary;
  leader: WorkerView | null;
  box: { x: number; y: number; width: number };
  selected: boolean;
  onToggle: (workerId: string) => void;
}

/** The leader on the left: its dot, the CLI and model, its state and cost. Opens its inspector. */
function LeaderNode({ summary, leader, box, selected, onToggle }: LeaderNodeProps) {
  const brief = summary.leader;
  const state = leader?.state ?? brief?.state ?? "idle";
  const words = LEADER_STATE_WORDS[state];
  const model = leader?.model ?? brief?.model ?? null;
  const provider = leader?.provider ?? brief?.provider ?? null;
  const cost = leader?.cost_usd ?? brief?.cost_usd ?? null;
  const style = { left: box.x, top: box.y, width: box.width };
  const body = (
    <>
      <span className={styles.leaderTop}>
        <Dot kind={state} />
        <span className={styles.leaderTitle}>{LEADER_TITLE}</span>
      </span>
      <span className={styles.leaderSub}>
        {provider === null ? null : <span>{providerLabel(provider).toLowerCase()}</span>}
        {provider === null || model === null ? null : <span aria-hidden="true">&middot;</span>}
        {model === null ? null : <span className="mono">{shortModel(model)}</span>}
      </span>
      <span className={cx(styles.leaderSub, "tabular")}>
        <span>{words}</span>
        {cost === null ? null : (
          <>
            <span aria-hidden="true">&middot;</span>
            <span>{formatCostShort(cost)}</span>
          </>
        )}
      </span>
    </>
  );
  if (leader === null) {
    return (
      <div className={styles.leader} style={style}>
        {body}
      </div>
    );
  }
  return (
    <button
      type="button"
      className={cx(styles.leader, selected && styles.selected)}
      style={style}
      data-worker-id={leader.id}
      aria-pressed={selected}
      aria-label={leaderLabel(words)}
      onClick={() => {
        onToggle(leader.id);
      }}
    >
      {body}
    </button>
  );
}

/**
 * The delegation graph (running.html): the leader on the left, one node per subtask of the
 * current plan in its dependency column, dashed edges from the leader to the subtasks without
 * dependencies, arrows for dependencies, arches over skipped columns. The layout depends only on
 * the plan's structure, so a state change never moves a node. Nodes are the board's cards and
 * open the same inspector; Tab follows the columns. Before a plan is approved, the pending plan's
 * structure is drawn greyed.
 */
export function GraphView({ summary, graph, questions, selectedWorkerId, onToggleWorker }: GraphViewProps) {
  const bypass = summary.permission_mode === "bypass_permissions";
  const { layout, source } = graph;
  const cards = useMemo(
    () =>
      graph.nodes.map((node): CardModel =>
        node.card === null
          ? {
              key: node.ref,
              workerId: null,
              title: node.title,
              ref: node.ref,
              dot: "queued",
              dimmed: false,
              worker: null,
              model: null,
              note: { tone: "quiet", text: "", style: "words", extra: null },
              bypass: false,
              label: `${node.ref} ${node.title}`,
            }
          : withCommit(subtaskCardModel(node.card, questions, bypass), node.card.subtask.accepted?.commit ?? null),
      ),
    [graph.nodes, questions, bypass],
  );

  if (source === "empty") {
    return (
      <div className={styles.empty}>
        <p>{GRAPH_EMPTY}</p>
      </div>
    );
  }
  return (
    <div className={cx(styles.graph, source === "pending" && styles.pending)} role="group" aria-label={GRAPH_LABEL}>
      {source === "pending" ? <p className="visually-hidden">{GRAPH_PENDING}</p> : null}
      <div className={styles.canvas} style={{ width: layout.width, height: layout.height }}>
        <svg className={styles.edges} width={layout.width} height={layout.height} aria-hidden="true">
          <defs>
            <marker id={MARKER_ID} viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto">
              <path d="M0 0L8 4L0 8z" className={styles.arrow} />
            </marker>
          </defs>
          {layout.edges.map((edge) => (
            <GraphEdge key={edge.id} edge={edge} />
          ))}
        </svg>
        <LeaderNode
          summary={summary}
          leader={graph.leader}
          box={layout.leader}
          selected={graph.leader !== null && selectedWorkerId === graph.leader.id}
          onToggle={onToggleWorker}
        />
        {graph.nodes.map((node, index) => {
          const card = cards[index];
          if (card === undefined) {
            return null;
          }
          return (
            <BoardCard
              key={node.ref}
              card={source === "pending" ? { ...card, workerId: null } : card}
              selected={card.workerId !== null && card.workerId === selectedWorkerId}
              onToggle={onToggleWorker}
              variant="node"
              style={{ left: node.box.x, top: node.box.y, width: node.box.width }}
            />
          );
        })}
      </div>
    </div>
  );
}
