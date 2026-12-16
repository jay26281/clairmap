// REQ: GRF-005
import { describe, expect, it } from "vitest";

import { GRID_GAP, layout } from "./force";

// 千节点布局的时间上限，同时作这条测试自己的时限：两处共用一个数，不再出现
// “断言写 20 秒、Vitest 默认 5 秒先判超时”的错位。空闲时约 4 秒，CPU 占满时 6 到 11 秒，
// 30 秒留够余量；它只拦“慢了一个数量级”的退化，布局细微变慢不在单元测试里看。
const THOUSAND_NODE_LIMIT_MS = 30_000;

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
    expect(performance.now() - start).toBeLessThan(THOUSAND_NODE_LIMIT_MS);
  }, THOUSAND_NODE_LIMIT_MS);

  it("isolated new nodes with a group are packed into a compact grid per group below the graph", () => {
    const nodes = [
      { id: "a" },
      { id: "b" },
      ...Array.from({ length: 9 }, (_, index) => ({ id: `p${index}`, group: "pii" })),
      ...Array.from({ length: 4 }, (_, index) => ({ id: `n${index}`, group: "network" })),
    ];
    const positions = layout(nodes, [{ source: "a", target: "b" }]);
    const below = Math.max(positions.a!.y, positions.b!.y);
    const pii = Array.from({ length: 9 }, (_, index) => positions[`p${index}`]!);
    expect(pii.every((point) => point.y > below)).toBe(true);
    // 9 个排成 3×3：横竖都只跨两格
    const xs = pii.map((point) => point.x);
    const ys = pii.map((point) => point.y);
    expect(Math.max(...xs) - Math.min(...xs)).toBeCloseTo(2 * GRID_GAP);
    expect(Math.max(...ys) - Math.min(...ys)).toBeCloseTo(2 * GRID_GAP);
    // 两组不重叠
    const network = Array.from({ length: 4 }, (_, index) => positions[`n${index}`]!);
    expect(Math.max(...network.map((point) => point.x)) < Math.min(...xs) || Math.min(...network.map((point) => point.x)) > Math.max(...xs)).toBe(true);
  });

  it("placed isolated nodes are regridded on a full relayout, but fixed ones stay", () => {
    const positions = layout(
      [
        { id: "p0", x: 500, y: -300, group: "pii" },
        { id: "p1", x: -800, y: 900, group: "pii" },
        { id: "pinned", x: 1234, y: 5678, fixed: true, group: "pii" },
      ],
      [],
    );
    expect(Math.abs(positions.p0!.x - positions.p1!.x)).toBeCloseTo(GRID_GAP);
    expect(positions.pinned).toEqual({ x: 1234, y: 5678 });
  });
});
