// 阅读器块窗口的“该不该再读一页”（PRV-004，gui.md 第 13.26 节“滚动”）：只算，不取数、不碰页面。
// DocView 量好几何尺寸交进来，由这里决定往哪头读、读到什么时候停。

export type Direction = "forward" | "backward";

/** 一个矩形的上下沿（视口坐标，像素）。 */
export interface Edge {
  top: number;
  bottom: number;
}

/** 一个滚动框的滚动量度（像素）。 */
export interface ScrollMetrics {
  scrollTop: number;
  scrollHeight: number;
  clientHeight: number;
}

/**
 * 窗口此刻的几何：外层滚动框、两头的哨兵（不在时为 null）；
 * 内容放在内层滚动框里时（工作表的 `.r-table-wrap` 限了高），再给这个框的滚动量度。
 */
export interface Geometry {
  box: Edge;
  topEdge: Edge | null;
  bottomEdge: Edge | null;
  inner?: ScrollMetrics | null;
}

/** 离视口多近（以视口高度计）就该读下一页。 */
export const NEAR_SCREENS = 1.5;

function near(box: Edge, edge: Edge | null): boolean {
  if (!edge) {
    return false;
  }
  const margin = (box.bottom - box.top) * NEAR_SCREENS;
  return edge.top < box.bottom + margin && edge.bottom > box.top - margin;
}

/** 这一头是不是离视口不到一屏半。 */
export function nearEdge(geometry: Geometry | null, direction: Direction): boolean {
  if (!geometry) {
    return false;
  }
  const edge = direction === "forward" ? geometry.bottomEdge : geometry.topEdge;
  if (!near(geometry.box, edge)) {
    return false;
  }
  // 内层框在滚的时候：外层的哨兵总在视口附近（内层框限了高），说明不了什么；看内层框离它自己的两头多远。
  // 23 号的缺陷就是只看外层哨兵，两头总是“近”，窗口前后来回读个不停。
  const inner = geometry.inner;
  if (inner && inner.scrollHeight > inner.clientHeight + 1) {
    const margin = inner.clientHeight * NEAR_SCREENS;
    const rest = direction === "forward" ? inner.scrollHeight - inner.scrollTop - inner.clientHeight : inner.scrollTop;
    return rest < margin;
  }
  return true;
}

/** 读一页的结果：没读到；窗口变长了；窗口已满，读进一页、另一头丢掉了一段。 */
export type Extended = "none" | "grown" | "slid";

export interface PumpDeps {
  /** 量此刻的几何；`direction` 指要看哪一头（内层框有几个时，向后看最后一个、向前看第一个）。 */
  measure: (direction: Direction) => Geometry | null;
  extend: (direction: Direction) => Promise<Extended>;
  alive: () => boolean;
}

/**
 * 滚近了就读，返回读了几页。只由用户滚动（和打开、跳转之后的一次检查）触发，不自己循环：
 * - 一次只朝一个方向读（先看用户滚的方向，缺省先向后读），直到这一头不近；
 * - 窗口已满、读一页就要丢掉另一头时，一次至多读一页：另一头刚丢掉，不能回头再读，否则两头互相顶着来回读。
 */
export async function pump(deps: PumpDeps, prefer: Direction = "forward"): Promise<number> {
  const order: Direction[] = prefer === "forward" ? ["forward", "backward"] : ["backward", "forward"];
  let reads = 0;
  for (const direction of order) {
    while (deps.alive() && nearEdge(deps.measure(direction), direction)) {
      const result = await deps.extend(direction);
      if (result === "none") {
        break;
      }
      reads += 1;
      if (result === "slid") {
        return reads;
      }
    }
    if (reads > 0) {
      return reads;
    }
  }
  return reads;
}
