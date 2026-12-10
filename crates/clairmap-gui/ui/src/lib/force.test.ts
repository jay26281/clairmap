// REQ: GRF-005
import { describe, expect, it } from "vitest";

import { layout } from "./force";

describe("force layout", () => {
  it("places every node, keeps fixed ones where they are, and is reproducible", () => {
    const nodes = [{ id: "a", x: 0, y: 0, fixed: true }, { id: "b" }, { id: "c" }];
    const edges = [
      { source: "a", target: "b" },
      { source: "b", target: "c" },
    ];
    const first = layout(nodes, edges);
    expect(Object.keys(first).sort()).toEqual(["a", "b", "c"]);
    expect(first.a).toEqual({ x: 0, y: 0 });
    expect(first.b).not.toEqual(first.c);
    expect(layout(nodes, edges)).toEqual(first);
  });

  it("lays out a thousand nodes in a bounded time on the test machine", () => {
    const nodes = Array.from({ length: 1000 }, (_, i) => ({ id: `n${i}` }));
    const edges = nodes.slice(1).map((node, i) => ({ source: node.id, target: `n${Math.floor(i / 3)}` }));
    const start = performance.now();
    const out = layout(nodes, edges);
    expect(Object.keys(out)).toHaveLength(1000);
    expect(performance.now() - start).toBeLessThan(20_000);
  });
});
