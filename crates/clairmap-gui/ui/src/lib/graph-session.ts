// 图谱画布的状态放在页面外（G5）：离开图谱页再回来，画布还在；从实体页再点“在图谱中查看”时，起点加进同一张画布。
// 按项目分：切换项目后是一张新画布。只存在内存里，不写盘（命名视图要存储，等核心的命令）。

import type { ProjectionStatus, RelationSummary } from "./commands";
import { emptyView, type GraphView } from "./graph-view";

export interface GraphSession {
  projectId: string | null;
  view: GraphView;
  /** 用户拖动过的节点：重新布局时不动。 */
  pinned: Set<string>;
  /** 离开页面时各节点的位置，回来时照原样摆回去。 */
  positions: Map<string, { x: number; y: number }>;
  /** 取到过的关系摘要，检视器用。 */
  relations: Map<string, RelationSummary>;
  selected: string | null;
  projection: ProjectionStatus | null;
  notice: string | null;
  /** 左上角的筛选（gui.md 第 6.8 节）：大类的标识与实体类型；空集表示不筛。 */
  filter: { categories: Set<string>; types: Set<string> };
}

function fresh(projectId: string | null): GraphSession {
  return {
    projectId,
    view: emptyView(),
    pinned: new Set(),
    positions: new Map(),
    relations: new Map(),
    selected: null,
    projection: null,
    notice: null,
    filter: { categories: new Set(), types: new Set() },
  };
}

let session: GraphSession = fresh(null);

/** 当前项目的图谱状态；项目换了就换一张新的。 */
export function graphSession(projectId: string | null): GraphSession {
  if (session.projectId !== projectId) {
    session = fresh(projectId);
  }
  return session;
}
