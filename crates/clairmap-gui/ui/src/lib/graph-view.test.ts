// REQ: GRF-005
import { describe, expect, it } from "vitest";

import type { RelationSummary } from "./commands";
import {
  addEntities,
  addInduced,
  addNeighborhood,
  addSeed,
  emptyView,
  entityCount,
  expandGroup,
  groupSize,
  expandable,
  hiddenEdges,
  removeCategory,
  removeNode,
  setNodeInfo,
  setOverview,
} from "./graph-view";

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
    expect(result).toEqual({ added: 2, grouped: 0, dropped: 0 });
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
    expect(addNeighborhood(view, "h1", relations, categoryOf, 3)).toEqual({ added: 0, grouped: 4, dropped: 0 });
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

  it("two-hop neighbourhoods add edges between neighbours; past the threshold only the first hop is grouped", () => {
    const view = emptyView();
    addSeed(view, { id: "h1", type: "host", label: "h1" });
    const twoHop = [rel("r1", ["h1", "host"], ["ip1", "ip"]), rel("r2", ["ip1", "ip"], ["pw", "password"])];
    expect(addNeighborhood(view, "h1", twoHop, categoryOf)).toEqual({ added: 2, grouped: 0, dropped: 0 });
    expect(view.edges.has("r2")).toBe(true);

    const small = emptyView();
    addSeed(small, { id: "h1", type: "host", label: "h1" });
    expect(addNeighborhood(small, "h1", twoHop, categoryOf, 2)).toEqual({ added: 0, grouped: 1, dropped: 1 });
  });

  it("degree minus the edges on the canvas is what is left to expand", () => {
    const view = emptyView();
    addSeed(view, { id: "h1", type: "host", label: "h1" });
    expect(hiddenEdges(view, "h1")).toBeNull();
    setNodeInfo(view, [{ id: "h1", category: "device", degree: 3 }]);
    expect(hiddenEdges(view, "h1")).toBe(3);
    addNeighborhood(view, "h1", [rel("r1", ["h1", "host"], ["ip1", "ip"])], categoryOf);
    expect(hiddenEdges(view, "h1")).toBe(2);
  });

  it("the overview has one node per category; opening one puts its entities on and links them among themselves", () => {
    const view = emptyView();
    setOverview(
      view,
      new Map([
        ["device", 2],
        ["network", 1],
        ["pii", 0],
      ]),
      [
        { from_category: "device", type: "runs_on", to_category: "network", count: 2 },
        { from_category: "device", type: "located_at", to_category: "network", count: 5 },
        { from_category: "device", type: "runs_on", to_category: "device", count: 1 },
      ],
    );
    expect([...view.nodes.keys()].sort()).toEqual(["cat:device", "cat:network"]);
    const edges = [...view.edges.values()];
    expect(edges).toHaveLength(1);
    expect(edges[0]).toMatchObject({ source: "cat:device", target: "cat:network", count: 7, types: ["located_at", "runs_on"] });

    removeCategory(view, "device");
    expect(view.nodes.has("cat:device")).toBe(false);
    expect(view.edges.size).toBe(0);
    expect(addEntities(view, [{ id: "h1", type: "host", label: "h1", category: "device", degree: 2 }, { id: "h2", type: "host", label: "h2" }])).toBe(2);
    // 一端不在画布上的关系不加
    expect(addInduced(view, [rel("r1", ["h1", "host"], ["h2", "host"]), rel("r2", ["h1", "host"], ["ip9", "ip"])])).toBe(1);
    expect(view.nodes.has("ip9")).toBe(false);
    expect(hiddenEdges(view, "h1")).toBe(1);
  });

  it("the N in 'expand N neighbours' prefers what graph neighbors said, and is 0 once expanded", () => {
    const view = emptyView();
    addSeed(view, { id: "h1", type: "host", label: "h1" });
    addNeighborhood(view, "h1", [rel("r1", ["h1", "host"], ["ip1", "ip"])], categoryOf);
    setNodeInfo(view, [{ id: "ip1", category: "network", degree: 4, remaining_neighbors: 3 }]);
    expect(expandable(view, "ip1")).toEqual({ count: 3, exact: true });
    expect(expandable(view, "h1")).toEqual({ count: 0, exact: true });
    setNodeInfo(view, [{ id: "ip1", category: "network", degree: 4 }]);
    expect(expandable(view, "ip1")).toEqual({ count: 3, exact: true });
    // 太多没数完：是“至少”，数是 0 也不写成没有
    setNodeInfo(view, [{ id: "ip1", category: "network", degree: 9, remaining_neighbors: 0, counts_incomplete: true }]);
    expect(expandable(view, "ip1")).toEqual({ count: 0, exact: false, atLeast: true });
    // 只知道边数时：是关系数，不是邻居数
    const other = emptyView();
    addEntities(other, [{ id: "x", type: "host", label: "x", degree: 3 }]);
    expect(expandable(other, "x")).toEqual({ count: 3, exact: false });
    expect(expandable(view, "nope")).toBeNull();
  });
});
