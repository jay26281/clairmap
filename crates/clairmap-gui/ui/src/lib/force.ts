// 图谱的力导向布局（D135）：在随包的 Worker 里跑（layout.worker.ts），不占界面线程。
// 已经摆好或用户拖动固定的节点不动，只给新节点找位置：新节点先放在与它相连的已有节点旁边。

import { forceCollide, forceLink, forceManyBody, forceSimulation, type SimulationLinkDatum, type SimulationNodeDatum } from "d3-force";

export interface LayoutNode {
  id: string;
  x?: number;
  y?: number;
  /** 不动（已摆好或被用户固定）。 */
  fixed?: boolean;
  /** 分组（大类）：没有边、也没被固定的节点按组排成紧凑的方阵，不交给力导向（否则几百个孤立节点散成一大片，缩到看不清）。 */
  group?: string;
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
  // 孤立的节点（没有边、带分组、没被固定）：不进力导向，最后按组排成方阵；重新布局时同样重排
  const isolated = nodes.filter((node) => !node.fixed && !neighbours.has(node.id) && node.group !== undefined);
  const isolatedIds = new Set(isolated.map((node) => node.id));
  const sim: SimNode[] = nodes.filter((node) => !isolatedIds.has(node.id)).map((node) => {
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
  placeIsolated(isolated, out);
  return out;
}

/** 方阵里两个节点的间距（与节点标签的宽度相当）。 */
export const GRID_GAP = 90;

/** 把孤立节点按组排成方阵，放在已有节点的下方，各组从左到右排开、组间留一格。 */
function placeIsolated(nodes: LayoutNode[], out: Positions): void {
  if (nodes.length === 0) {
    return;
  }
  const points = Object.values(out);
  const left = points.length > 0 ? Math.min(...points.map((point) => point.x)) : 0;
  const bottom = points.length > 0 ? Math.max(...points.map((point) => point.y)) + GRID_GAP * 2 : 0;
  const groups = new Map<string, LayoutNode[]>();
  for (const node of nodes) {
    const key = node.group ?? "";
    groups.set(key, [...(groups.get(key) ?? []), node]);
  }
  let x0 = left;
  for (const key of [...groups.keys()].sort()) {
    const members = groups.get(key) ?? [];
    const columns = Math.max(1, Math.ceil(Math.sqrt(members.length)));
    members.forEach((node, index) => {
      out[node.id] = { x: x0 + (index % columns) * GRID_GAP, y: bottom + Math.floor(index / columns) * GRID_GAP };
    });
    x0 += (columns + 1) * GRID_GAP;
  }
}
