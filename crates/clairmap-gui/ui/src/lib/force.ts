// 图谱的力导向布局（D135）：在随包的 Worker 里跑（layout.worker.ts），不占界面线程。
// 已经摆好或用户拖动固定的节点不动，只给新节点找位置：新节点先放在与它相连的已有节点旁边。

import { forceCollide, forceLink, forceManyBody, forceSimulation, type SimulationLinkDatum, type SimulationNodeDatum } from "d3-force";

export interface LayoutNode {
  id: string;
  x?: number;
  y?: number;
  /** 不动（已摆好或被用户固定）。 */
  fixed?: boolean;
}

export interface LayoutEdge {
  source: string;
  target: string;
}

export type Positions = Record<string, { x: number; y: number }>;

interface SimNode extends SimulationNodeDatum {
  id: string;
}

/** 跑固定步数的力导向，返回全部节点的坐标。节点多时步数自动减少，耗时大致与节点数成正比。 */
export function layout(nodes: LayoutNode[], edges: LayoutEdge[], seed = 1): Positions {
  const placed = new Map<string, { x: number; y: number }>();
  for (const node of nodes) {
    if (node.x !== undefined && node.y !== undefined) {
      placed.set(node.id, { x: node.x, y: node.y });
    }
  }
  // 可复现的伪随机数：同样的输入得到同样的布局
  let state = seed >>> 0 || 1;
  const random = (): number => {
    state = (state * 1664525 + 1013904223) >>> 0;
    return state / 2 ** 32;
  };
  const neighbours = new Map<string, string[]>();
  for (const edge of edges) {
    neighbours.set(edge.source, [...(neighbours.get(edge.source) ?? []), edge.target]);
    neighbours.set(edge.target, [...(neighbours.get(edge.target) ?? []), edge.source]);
  }
  const sim: SimNode[] = nodes.map((node) => {
    const at = placed.get(node.id);
    if (at) {
      return node.fixed ? { id: node.id, x: at.x, y: at.y, fx: at.x, fy: at.y } : { id: node.id, x: at.x, y: at.y };
    }
    const anchor = (neighbours.get(node.id) ?? []).map((other) => placed.get(other)).find((value) => value !== undefined);
    const angle = random() * Math.PI * 2;
    const radius = 90 + random() * 60;
    return { id: node.id, x: (anchor?.x ?? 0) + Math.cos(angle) * radius, y: (anchor?.y ?? 0) + Math.sin(angle) * radius };
  });
  const ids = new Set(sim.map((node) => node.id));
  const links: SimulationLinkDatum<SimNode>[] = edges
    .filter((edge) => ids.has(edge.source) && ids.has(edge.target) && edge.source !== edge.target)
    .map((edge) => ({ source: edge.source, target: edge.target }));
  const ticks = Math.max(60, Math.min(300, Math.round(300_000 / Math.max(sim.length, 1))));
  const simulation = forceSimulation(sim)
    .randomSource(random)
    .force("charge", forceManyBody<SimNode>().strength(-90).theta(0.9).distanceMax(600))
    .force("link", forceLink<SimNode, SimulationLinkDatum<SimNode>>(links).id((node) => node.id).distance(110).strength(0.5))
    .force("collide", forceCollide<SimNode>(14))
    .stop();
  simulation.tick(ticks);
  const out: Positions = {};
  for (const node of sim) {
    out[node.id] = { x: Math.round((node.x ?? 0) * 10) / 10, y: Math.round((node.y ?? 0) * 10) / 10 };
  }
  return out;
}
