// REQ: GRF-005
import { describe, expect, it } from "vitest";

import type { RelationSummary } from "./commands";
import { addNeighborhood, addSeed, emptyView, entityCount, expandGroup, groupSize, removeNode } from "./graph-view";

function rel(id: string, from: [string, string], to: [string, string], extra: Partial<RelationSummary> = {}): RelationSummary {
  return {
    id,
    type: "runs_on",
    from: { id: from[0], type: from[1], label: from[0] },
    to: { id: to[0], type: to[1], label: to[0] },
    state: "candidate",
    sources: ["rule"],
    confidence: 0.5,
    evidence_count: 1,
    retired: false,
    ...extra,
  };
}
const CATEGORY: Record<string, string> = { ip: "网络", host: "主机", password: "凭据" };
const categoryOf = (type: string): string => CATEGORY[type] ?? "";

describe("graph view model", () => {
  it("adds a seed and its neighbours, linking ones already on the canvas", () => {
    const view = emptyView();
    addSeed(view, { id: "h1", type: "host", label: "h1" });
    const result = addNeighborhood(view, "h1", [rel("r1", ["h1", "host"], ["ip1", "ip"], { base_edge_count: 3 }), rel("r2", ["pw", "password"], ["h1", "host"])], categoryOf);
    expect(result).toEqual({ added: 2, grouped: 0 });
    expect(entityCount(view)).toBe(2 + 1);
    expect(view.edges.get("r1")).toMatchObject({ source: "h1", target: "ip1", count: 3, state: "candidate" });
    const seed = view.nodes.get("h1");
    expect(seed?.kind === "entity" && seed.seed && seed.expanded).toBe(true);

    // 从 ip1 展开：回到 h1 的关系只连边，不重复加点
    addNeighborhood(view, "ip1", [rel("r1", ["h1", "host"], ["ip1", "ip"])], categoryOf);
    expect(entityCount(view)).toBe(3);
  });

  it("groups new neighbours by category past the threshold, and expands a group when it fits", () => {
    const view = emptyView();
    addSeed(view, { id: "h1", type: "host", label: "h1" });
    const relations = [
      rel("a", ["h1", "host"], ["ip1", "ip"]),
      rel("b", ["h1", "host"], ["ip2", "ip"]),
      rel("c", ["h1", "host"], ["ip2", "ip"], { type: "resolves_to" }),
      rel("d", ["pw", "password"], ["h1", "host"]),
    ];
    expect(addNeighborhood(view, "h1", relations, categoryOf, 3)).toEqual({ added: 0, grouped: 4 });
    const group = view.nodes.get("grp:h1:网络");
    expect(group?.kind).toBe("group");
    if (group?.kind === "group") {
      expect(groupSize(group)).toBe(2);
    }
    expect(view.edges.get("grp:h1:网络")).toMatchObject({ source: "h1", count: 3 });
    expect(view.nodes.has("grp:h1:凭据")).toBe(true);

    // 网络这组有 2 个实体：1 + 2 = 3，放得下
    expect(expandGroup(view, "grp:h1:网络", 3)).toBe(true);
    expect(view.nodes.has("grp:h1:网络")).toBe(false);
    expect(entityCount(view)).toBe(3);
    // 再放凭据就超了
    expect(expandGroup(view, "grp:h1:凭据", 3)).toBe(false);
  });

  it("removes a node with its edges and the groups it owns", () => {
    const view = emptyView();
    addSeed(view, { id: "h1", type: "host", label: "h1" });
    addNeighborhood(view, "h1", [rel("a", ["h1", "host"], ["ip1", "ip"]), rel("b", ["h1", "host"], ["ip2", "ip"])], categoryOf, 2);
    removeNode(view, "h1");
    expect([...view.nodes.keys()]).toEqual([]);
    expect([...view.edges.keys()]).toEqual([]);
  });
});
