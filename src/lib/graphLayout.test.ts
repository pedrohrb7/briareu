import { describe, expect, it } from "vitest";

import { DEFAULT_METRICS, LEADER_REF, layoutGraph, structureKey, type GraphLayout, type LayoutInput } from "./graphLayout";

const node = (ref: string, ...dependsOn: string[]): LayoutInput => ({ ref, dependsOn });

/** The prototype's story: s1 and s2 first, s3 after s1, s4 after s3 and s1 (a skip edge). */
const STORY = [node("s1"), node("s2"), node("s3", "s1"), node("s4", "s3", "s1")];

const byRef = (layout: GraphLayout, ref: string) => {
  const found = layout.nodes.find((n) => n.ref === ref);
  if (found === undefined) {
    throw new Error(`no node ${ref}`);
  }
  return found;
};

const overlap = (a: GraphLayout["leader"], b: GraphLayout["leader"]) =>
  a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;

describe("layers and rows", () => {
  it("puts a subtask one layer after its deepest dependency; the leader is layer 0", () => {
    const layout = layoutGraph([node("s1"), node("s2", "s1"), node("s3", "s1", "s2"), node("s4")]);
    expect(layout.nodes.map((n) => [n.ref, n.layer])).toEqual([
      ["s1", 1],
      ["s4", 1],
      ["s2", 2],
      ["s3", 3],
    ]);
  });

  it("lists nodes by column and then by row, for the keyboard", () => {
    expect(layoutGraph(STORY).nodes.map((n) => n.ref)).toEqual(["s1", "s2", "s3", "s4"]);
  });

  it("keeps plan position inside a layer when nothing pulls the nodes apart", () => {
    const layout = layoutGraph([node("s1"), node("s2"), node("s3")]);
    expect(layout.nodes.map((n) => [n.ref, n.row])).toEqual([["s1", 0], ["s2", 1], ["s3", 2]]);
  });

  it("orders a layer by the rows of its dependencies (barycenter) to cut crossings", () => {
    // s3 hangs off s2 and s4 off s1: in plan order s3 would sit above s4 and cross.
    const layout = layoutGraph([node("s1"), node("s2"), node("s3", "s2"), node("s4", "s1")]);
    expect(byRef(layout, "s4").row).toBe(0);
    expect(byRef(layout, "s3").row).toBe(1);
  });

  it("sweeps up too: a first-layer node follows its dependents", () => {
    const layout = layoutGraph([node("s1"), node("s2"), node("s3", "s2"), node("s4", "s2")]);
    // s1 has no dependents, so it keeps a row; s2 is pulled to the rows of s3 and s4.
    expect(byRef(layout, "s2").layer).toBe(1);
    expect(new Set(layout.nodes.filter((n) => n.layer === 1).map((n) => n.row)).size).toBe(2);
  });

  it("ignores unknown dependencies and draws a cycle without looping", () => {
    expect(layoutGraph([node("s1", "s9")]).nodes[0]?.layer).toBe(1);
    const cyclic = layoutGraph([node("s1", "s2"), node("s2", "s1")]);
    expect(cyclic.nodes).toHaveLength(2);
  });

  it("handles an empty plan", () => {
    const layout = layoutGraph([]);
    expect(layout.nodes).toEqual([]);
    expect(layout.edges).toEqual([]);
    expect(layout.width).toBeGreaterThan(0);
  });
});

describe("positions", () => {
  const m = DEFAULT_METRICS;

  it("reproduces the prototype's spacing: columns 280 apart, rows 150 apart, 24 of padding", () => {
    const layout = layoutGraph(STORY);
    expect(layout.leader.x).toBe(24);
    expect(byRef(layout, "s1").x).toBe(304);
    expect(byRef(layout, "s3").x).toBe(584);
    expect(byRef(layout, "s4").x).toBe(864);
    expect(byRef(layout, "s2").y - byRef(layout, "s1").y).toBe(150);
    expect(byRef(layout, "s1").width).toBe(216);
    expect(layout.width).toBe(864 + m.nodeWidth + m.padding);
  });

  it("centres the leader on the first column", () => {
    const layout = layoutGraph(STORY);
    const first = byRef(layout, "s1");
    const second = byRef(layout, "s2");
    const middle = (first.y + second.y + second.height) / 2;
    expect(layout.leader.y + layout.leader.height / 2).toBe(middle);
  });

  it("never overlaps two nodes, the leader included", () => {
    const wide = Array.from({ length: 12 }, (_, i) => node(`s${String(i + 1)}`, ...(i >= 4 ? [`s${String(i - 3)}`, `s${String(i - 2)}`] : [])));
    const layout = layoutGraph(wide);
    const boxes = [layout.leader, ...layout.nodes];
    boxes.forEach((a, i) => {
      boxes.slice(i + 1).forEach((b) => {
        expect(overlap(a, b)).toBe(false);
      });
    });
    boxes.forEach((box) => {
      expect(box.x + box.width).toBeLessThanOrEqual(layout.width);
      expect(box.y + box.height).toBeLessThanOrEqual(layout.height);
      expect(box.y).toBeGreaterThanOrEqual(0);
    });
  });
});

describe("edges", () => {
  it("draws the prototype's shapes", () => {
    const layout = layoutGraph(STORY);
    const edge = (id: string) => layout.edges.find((e) => e.id === id);
    const top = byRef(layout, "s1").y;

    // Dashed from the leader to the subtasks without dependencies, no arrow, curved.
    const toS1 = edge(`${LEADER_REF}->s1`);
    expect(toS1?.kind).toBe("leader");
    expect(toS1?.arrow).toBe(false);
    expect(toS1?.start.x).toBe(240);
    expect(toS1?.end).toEqual({ x: 304, y: top + 37 });
    expect(toS1?.path.startsWith("M240 ")).toBe(true);
    expect(toS1?.path).toContain(" C272 ");
    expect(edge(`${LEADER_REF}->s2`)?.kind).toBe("leader");
    expect(edge(`${LEADER_REF}->s3`)).toBeUndefined();

    // Solid, straight when on the same line, stopping 2 short of the node.
    expect(edge("s1->s3")?.path).toBe(`M520 ${String(top + 37)} L582 ${String(top + 37)}`);
    expect(edge("s3->s4")?.path).toBe(`M800 ${String(top + 37)} L862 ${String(top + 37)}`);
    expect(edge("s1->s3")?.arrow).toBe(true);
  });

  it("arches a skip edge above the row, from the top of one node to the top of the other", () => {
    const layout = layoutGraph(STORY);
    const skip = layout.edges.find((e) => e.id === "s1->s4");
    const top = byRef(layout, "s1").y;
    expect(skip?.kind).toBe("skip");
    expect(skip?.path).toBe(`M470 ${String(top)} C470 ${String(top - 42)}, 900 ${String(top - 42)}, 900 ${String(top - 2)}`);
    expect(top - 42).toBeGreaterThanOrEqual(24);
  });

  it("gives overlapping skip edges their own arch and their own attachment points", () => {
    const layout = layoutGraph([
      node("s1"),
      node("s2", "s1"),
      node("s3", "s2"),
      node("s4", "s3", "s1", "s2"),
    ]);
    const skips = layout.edges.filter((e) => e.kind === "skip");
    expect(skips.map((e) => e.id)).toEqual(["s1->s4", "s2->s4"]);
    expect(skips[0]?.path).not.toBe(skips[1]?.path);
    expect(skips[0]?.end.x).not.toBe(skips[1]?.end.x);
    const heights = skips.map((e) => Number(e.path.split(" C")[1]?.split(" ")[1]?.replace(",", "")));
    expect(new Set(heights).size).toBe(2);
  });

  it("curves between neighbouring columns on different lines", () => {
    const layout = layoutGraph([node("s1"), node("s2"), node("s3", "s2", "s1")]);
    const edge = layout.edges.find((e) => e.id === "s2->s3");
    expect(edge?.path).toContain(" C");
    expect(edge?.start.x).toBe(520);
  });
});

describe("stability", () => {
  it("is deterministic and memoized on the structure", () => {
    const first = layoutGraph(STORY);
    const second = layoutGraph(STORY.map((n) => ({ ...n, dependsOn: [...n.dependsOn] })));
    expect(second).toBe(first);
    expect(JSON.stringify(layoutGraph(STORY, DEFAULT_METRICS))).toBe(JSON.stringify(first));
    expect(first.key).toBe(structureKey(STORY));
  });

  it("changes when the structure does", () => {
    expect(layoutGraph([...STORY, node("s5", "s4")])).not.toBe(layoutGraph(STORY));
    expect(layoutGraph([node("s1"), node("s2", "s1")]).key).not.toBe(layoutGraph([node("s1"), node("s2")]).key);
  });
});
