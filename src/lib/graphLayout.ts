// The delegation graph's layout (spec 10, "Graph layout"). Pure: it depends only on the
// structure of the plan (refs, their order and their dependencies), never on states, so a state
// change cannot move a node. The numbers reproduce the approved prototype
// (`docs/concepts/ui-mockups/screens/running.html`): nodes 216 wide, columns 280 apart, rows 150
// apart, 24 of padding, the leader on the left, arrows that stop 2 short of the node.

/** The ref the leader node answers to in `LayoutEdge.from`. */
export const LEADER_REF = "leader";

export interface GraphMetrics {
  nodeWidth: number;
  nodeHeight: number;
  /** Horizontal space between two columns. */
  columnGap: number;
  /** Vertical space between two rows. */
  rowGap: number;
  /** Space around the drawing. */
  padding: number;
  /** How far an arrow stops before the node it points at. */
  arrowGap: number;
  /** Height of the first skip edge's arch above the row; each further lane adds `archStep`. */
  archRise: number;
  archStep: number;
}

export const DEFAULT_METRICS: GraphMetrics = {
  nodeWidth: 216,
  nodeHeight: 74,
  columnGap: 64,
  rowGap: 76,
  padding: 24,
  arrowGap: 2,
  archRise: 42,
  archStep: 18,
};

/** Where a skip edge leaves and enters a node, from the node's left side (the prototype's values). */
const SKIP_START_OFFSET = 166;
const SKIP_END_OFFSET = 36;
const SKIP_MAX_OFFSET = 180;
const SKIP_SPREAD = 24;

export interface LayoutInput {
  ref: string;
  /** Refs of the subtasks that must be accepted first; unknown refs are ignored. */
  dependsOn: readonly string[];
}

export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface LayoutNode extends Box {
  ref: string;
  /** 1 + the longest path from a subtask without dependencies; the leader is layer 0. */
  layer: number;
  /** Position in the column, 0 at the top. */
  row: number;
}

export interface Point {
  x: number;
  y: number;
}

export type EdgeKind =
  /** Leader to a subtask without dependencies: drawn light and dashed, no arrow. */
  | "leader"
  /** A dependency between neighbouring columns. */
  | "dependency"
  /** A dependency that skips at least one column: arched above the row. */
  | "skip";

export interface LayoutEdge {
  id: string;
  /** A subtask ref, or `LEADER_REF`. */
  from: string;
  to: string;
  kind: EdgeKind;
  /** The SVG path data. */
  path: string;
  start: Point;
  end: Point;
  /** The edge ends with an arrow marker. */
  arrow: boolean;
}

export interface GraphLayout {
  /** The structure this layout was made for; equal keys give equal layouts. */
  key: string;
  width: number;
  height: number;
  leader: Box;
  /** In keyboard order: by column, then by row. */
  nodes: readonly LayoutNode[];
  edges: readonly LayoutEdge[];
}

/** What the layout depends on, as a string: ids and dependencies in plan order. */
export function structureKey(input: readonly LayoutInput[]): string {
  return input.map((node) => `${node.ref}:${node.dependsOn.join(",")}`).join("|");
}

/** `12`, `12.5`: no trailing zeros, so equal geometry gives equal text. */
const num = (value: number): string => String(Math.round(value * 100) / 100);

const mean = (values: readonly number[]): number => values.reduce((sum, value) => sum + value, 0) / values.length;

interface SkipPlan {
  from: number;
  to: number;
  lane: number;
}

/** Layers by longest path. A dependency cycle (refused by validation) is cut where it closes. */
function layersOf(deps: readonly (readonly number[])[]): number[] {
  const layer: number[] = deps.map(() => 0);
  const visiting = new Set<number>();
  const visit = (node: number): number => {
    const known = layer[node] ?? 0;
    if (known !== 0) {
      return known;
    }
    visiting.add(node);
    let longest = 0;
    for (const dep of deps[node] ?? []) {
      if (!visiting.has(dep)) {
        longest = Math.max(longest, visit(dep));
      }
    }
    visiting.delete(node);
    const value = longest + 1;
    layer[node] = value;
    return value;
  };
  deps.forEach((_, node) => visit(node));
  return layer;
}

function computeLayout(input: readonly LayoutInput[], m: GraphMetrics): GraphLayout {
  // Duplicate refs: the first wins (the core never produces them).
  const nodes = input.filter((node, index) => input.findIndex((other) => other.ref === node.ref) === index);
  const indexOf = new Map(nodes.map((node, index) => [node.ref, index]));
  const deps: number[][] = nodes.map((node, self) => {
    const found = node.dependsOn
      .map((ref) => indexOf.get(ref))
      .filter((dep): dep is number => dep !== undefined && dep !== self);
    return [...new Set(found)];
  });
  const layerOf = layersOf(deps);
  // A dependency that does not point to a lower layer closes a cycle: it is not drawn.
  const edgesIn: number[][] = deps.map((list, node) => list.filter((dep) => (layerOf[dep] ?? 0) < (layerOf[node] ?? 0)));
  const dependents: number[][] = nodes.map(() => []);
  edgesIn.forEach((list, node) => {
    list.forEach((dep) => dependents[dep]?.push(node));
  });

  const lastLayer = Math.max(0, ...layerOf);
  const columns: number[][] = Array.from({ length: lastLayer + 1 }, () => []);
  nodes.forEach((_, node) => columns[layerOf[node] ?? 1]?.push(node));
  const rowOf: number[] = nodes.map(() => 0);
  columns.forEach((column) => {
    column.forEach((node, row) => (rowOf[node] = row));
  });

  // Barycenter sweeps: down (towards the dependencies), then up (towards the dependents). A node
  // with no neighbour keeps its row as its value; ties keep the plan position.
  const sweep = (layer: number, neighbours: readonly (readonly number[])[]): void => {
    const column = columns[layer] ?? [];
    const keyed = column.map((node, row) => {
      const near = neighbours[node] ?? [];
      return { node, value: near.length === 0 ? row : mean(near.map((other) => rowOf[other] ?? 0)) };
    });
    keyed.sort((a, b) => a.value - b.value || a.node - b.node);
    columns[layer] = keyed.map((item) => item.node);
    columns[layer].forEach((node, row) => (rowOf[node] = row));
  };
  for (let layer = 2; layer <= lastLayer; layer += 1) {
    sweep(layer, edgesIn);
  }
  for (let layer = lastLayer - 1; layer >= 1; layer -= 1) {
    sweep(layer, dependents);
  }

  // Skip edges get a lane each so that overlapping arches do not run on top of each other.
  const skips: SkipPlan[] = [];
  const byColumns = nodes
    .flatMap((_, to) => edgesIn[to]?.map((from) => ({ from, to })) ?? [])
    .filter(({ from, to }) => (layerOf[to] ?? 0) - (layerOf[from] ?? 0) >= 2)
    .sort(
      (a, b) =>
        (layerOf[a.from] ?? 0) - (layerOf[b.from] ?? 0) ||
        (layerOf[a.to] ?? 0) - (layerOf[b.to] ?? 0) ||
        a.from - b.from ||
        a.to - b.to,
    );
  for (const { from, to } of byColumns) {
    let lane = 0;
    while (
      skips.some(
        (other) =>
          other.lane === lane &&
          (layerOf[other.from] ?? 0) < (layerOf[to] ?? 0) &&
          (layerOf[from] ?? 0) < (layerOf[other.to] ?? 0),
      )
    ) {
      lane += 1;
    }
    skips.push({ from, to, lane });
  }
  const rise = (lane: number): number => m.archRise + lane * m.archStep;
  const archRoom = skips.length === 0 ? 0 : Math.max(...skips.map((skip) => rise(skip.lane)));

  // Positions: columns left to right, rows top-aligned under the arches.
  const top = m.padding + archRoom;
  const columnX = (layer: number): number => m.padding + layer * (m.nodeWidth + m.columnGap);
  const rowY = (row: number): number => top + row * (m.nodeHeight + m.rowGap);
  const placed: LayoutNode[] = [];
  for (let layer = 1; layer <= lastLayer; layer += 1) {
    (columns[layer] ?? []).forEach((node, row) => {
      placed.push({
        ref: nodes[node]?.ref ?? "",
        layer,
        row,
        x: columnX(layer),
        y: rowY(row),
        width: m.nodeWidth,
        height: m.nodeHeight,
      });
    });
  }
  const byIndex = new Map<number, LayoutNode>();
  placed.forEach((node) => {
    byIndex.set(indexOf.get(node.ref) ?? -1, node);
  });
  const at = (index: number): LayoutNode => {
    const node = byIndex.get(index);
    if (node === undefined) {
      throw new Error("graph layout: unplaced node");
    }
    return node;
  };

  // The leader sits on the middle of the first column, which is the only one it connects to.
  const first = columns[1]?.length ?? 0;
  const firstHeight = first === 0 ? m.nodeHeight : first * m.nodeHeight + (first - 1) * m.rowGap;
  const leader: Box = {
    x: m.padding,
    y: top + (firstHeight - m.nodeHeight) / 2,
    width: m.nodeWidth,
    height: m.nodeHeight,
  };

  const edges: LayoutEdge[] = [];
  const horizontal = (id: string, from: string, to: string, kind: EdgeKind, a: Box, b: Box, arrow: boolean): void => {
    const start = { x: a.x + a.width, y: a.y + a.height / 2 };
    const end = { x: b.x - (arrow ? m.arrowGap : 0), y: b.y + b.height / 2 };
    const middle = start.x + (end.x - start.x) / 2;
    const path =
      start.y === end.y
        ? `M${num(start.x)} ${num(start.y)} L${num(end.x)} ${num(end.y)}`
        : `M${num(start.x)} ${num(start.y)} C${num(middle)} ${num(start.y)}, ${num(middle)} ${num(end.y)}, ${num(end.x)} ${num(end.y)}`;
    edges.push({ id, from, to, kind, path, start, end, arrow });
  };
  const ordered = (list: readonly number[]): number[] =>
    [...list].sort((a, b) => at(a).layer - at(b).layer || at(a).row - at(b).row);

  for (const node of columns[1] ?? []) {
    const ref = at(node).ref;
    horizontal(`${LEADER_REF}->${ref}`, LEADER_REF, ref, "leader", leader, at(node), false);
  }

  // How the skip edges that share a node spread over its top, so arrowheads do not stack.
  const spread = (count: number, limit: number, index: number, first: number, sign: 1 | -1): number => {
    const step = count > 1 ? Math.min(SKIP_SPREAD, Math.floor((limit - SKIP_END_OFFSET) / (count - 1))) : 0;
    return Math.max(SKIP_END_OFFSET, first + sign * index * step);
  };
  const skipOf = new Map(skips.map((skip) => [`${String(skip.from)}>${String(skip.to)}`, skip]));
  for (const to of placed.map((node) => indexOf.get(node.ref) ?? -1)) {
    for (const from of ordered(edgesIn[to] ?? [])) {
      const source = at(from);
      const target = at(to);
      const id = `${source.ref}->${target.ref}`;
      const skip = skipOf.get(`${String(from)}>${String(to)}`);
      if (skip === undefined) {
        horizontal(id, source.ref, target.ref, "dependency", source, target, true);
        continue;
      }
      const leaving = ordered(skips.filter((other) => other.from === from).map((other) => other.to));
      const entering = ordered(skips.filter((other) => other.to === to).map((other) => other.from));
      const startX =
        source.x +
        spread(leaving.length, SKIP_MAX_OFFSET, leaving.indexOf(to), SKIP_START_OFFSET, -1);
      const endX =
        target.x + spread(entering.length, SKIP_MAX_OFFSET, entering.indexOf(from), SKIP_END_OFFSET, 1);
      const spanned = placed.filter((node) => node.layer >= source.layer && node.layer <= target.layer);
      const archY = Math.min(...spanned.map((node) => node.y)) - rise(skip.lane);
      const start = { x: startX, y: source.y };
      const end = { x: endX, y: target.y - m.arrowGap };
      const path = `M${num(start.x)} ${num(start.y)} C${num(start.x)} ${num(archY)}, ${num(end.x)} ${num(archY)}, ${num(end.x)} ${num(end.y)}`;
      edges.push({ id, from: source.ref, to: target.ref, kind: "skip", path, start, end, arrow: true });
    }
  }

  const right = lastLayer === 0 ? leader.x + leader.width : columnX(lastLayer) + m.nodeWidth;
  const bottom = Math.max(leader.y + leader.height, ...placed.map((node) => node.y + node.height));
  return {
    key: structureKey(input),
    width: right + m.padding,
    height: bottom + m.padding,
    leader,
    nodes: placed,
    edges,
  };
}

const CACHE_LIMIT = 32;
const cache = new Map<string, GraphLayout>();

/**
 * The layout of a plan's structure. Memoized on the structure (refs, order, dependencies), so
 * the same structure gives the same object and a state change cannot move anything. Custom
 * metrics skip the cache.
 */
export function layoutGraph(input: readonly LayoutInput[], metrics?: GraphMetrics): GraphLayout {
  if (metrics !== undefined) {
    return computeLayout(input, metrics);
  }
  const key = structureKey(input);
  const held = cache.get(key);
  if (held !== undefined) {
    return held;
  }
  const layout = computeLayout(input, DEFAULT_METRICS);
  if (cache.size >= CACHE_LIMIT) {
    const oldest = cache.keys().next();
    if (oldest.done !== true) {
      cache.delete(oldest.value);
    }
  }
  cache.set(key, layout);
  return layout;
}
