// 检索页的请求控制（试用反馈 27、46 号）：
// - 一次回车只发一次 search.text：回车时先同步记下“已请求的检索”，随后路由变化触发的那次核对看到同一个检索就不再发；
// - 有几次请求在途时只认最后发出的那次：每次请求带递增的序号，回来时不是最新的就丢掉；
// - 索引每一次从没追平变成追平，只要页面上有结果，就给出“索引已更新，点这里重新检索”的提示，不自己换结果
//   （UI-BATCH-2：以前只在第一次追平时自动重查，之后再追平就停在旧结果上；用户正在看的那一条也不该自己跳走）；
// - 遮挡状态（本机层与项目层合成）一变，就要重取当前结果（UI-BATCH-2：组头文件名曾停在“******”）。
// 页面（pages/Search.svelte）只管显示，这里不碰 Svelte 的状态，便于在 Node 里测。
import type { SearchText } from "./commands";

/** 本机层与项目层合成的遮挡状态（项目层设置了就以它为准）。`project` 是 `project.show` 的 `config`（项目层设置过的键）。 */
export function maskState(local: boolean | null, project: { key: string; value: unknown }[] | null | undefined): string {
  const own = project?.find((entry) => entry.key === "display.mask_secrets")?.value;
  const value = typeof own === "boolean" ? own : local;
  return value === null ? "unknown" : value ? "on" : "off";
}

/** 这次结果里有项目按遮挡给出（组头文件名取自 doc.show，遮挡时是“******”）。 */
export function resultMasked(result: SearchText): boolean {
  return result.projects.some((project) => project.masked);
}

/** 结果上方要不要那句跨项目提示（#130）：跨项目检索、并且有别的项目的命中。 */
export function crossProjectHint(result: SearchText, currentId: string | null): boolean {
  return result.scope !== "project" && result.hits.some((hit) => hit.project_id !== currentId);
}

/** 一次检索的全部条件：检索词、是否跨项目、只查哪一份文档。 */
export interface SearchKey {
  query: string;
  allProjects: boolean;
  doc: string | null;
}

export function sameKey(a: SearchKey | null, b: SearchKey | null): boolean {
  return a !== null && b !== null && a.query === b.query && a.allProjects === b.allProjects && a.doc === b.doc;
}

export interface SearchOutcome {
  ok: boolean;
  data?: SearchText;
  error?: { code: string; message: string; hint?: string };
}

export interface SearchRequest {
  key: SearchKey;
  limit: number;
  /** 发出时索引还没追平（后台在建索引、或索引状态有待办）。 */
  behind: boolean;
  /** 是重查（追平后、补建后、“显示更多”）：页面不清空文档名，不另取索引状态。 */
  refresh: boolean;
}

export interface SearchSessionHooks {
  send(request: SearchRequest): Promise<SearchOutcome>;
  /** 最新那次请求开始或结束时调用，页面据此显示“正在检索”。 */
  onLoading(loading: boolean): void;
  /** 只有最新那次请求的结果会送到这里。 */
  onResult(request: SearchRequest, outcome: SearchOutcome): void;
}

/** 结果本身说明有项目的索引没追平（未建、补建中、落后）。 */
export function resultBehind(result: SearchText): boolean {
  return result.projects.some((project) => project.state === "unbuilt" || project.state === "building" || project.state === "lagging");
}

export class SearchSession {
  private seq = 0;
  /** 最后一次发出的请求（不论回来没有）。 */
  private requested: SearchRequest | null = null;
  /** 页面上有结果、索引在那之后又追平过：该提示“索引已更新，重新检索”。 */
  private stale = false;
  /** 上一次看到的遮挡状态。 */
  private mask: string | null = null;

  constructor(private readonly hooks: SearchSessionHooks) {}

  /** 最后一次请求的条件。 */
  get key(): SearchKey | null {
    return this.requested?.key ?? null;
  }

  /** 用户提交（回车、切换跨项目、去掉文档范围、显示更多）：总是发。 */
  run(key: SearchKey, limit: number, behind: boolean, refresh = false): Promise<void> {
    return this.send({ key, limit, behind, refresh });
  }

  /** 路由带着检索进来（命令框、从阅读器跳来、后退回来）：同一个检索已经发过就不再发。 */
  ensure(key: SearchKey, limit: number, behind: boolean): Promise<void> | null {
    if (key.query === "" || sameKey(this.requested?.key ?? null, key)) {
      return null;
    }
    return this.send({ key, limit, behind, refresh: false });
  }

  /** 要不要显示“索引已更新，重新检索”的提示。 */
  get prompt(): boolean {
    return this.stale;
  }

  /**
   * 索引从“没追平”变成“追平”的那一刻调用（页面看后台进度或索引状态的变化），每一次都调用。
   * 页面上有结果（发过检索）就要提示，不自己重查。返回现在要不要提示。
   */
  caughtUp(): boolean {
    if (this.requested !== null) {
      this.stale = true;
    }
    return this.stale;
  }

  /** 用户点了“重新检索”，或遮挡变了要重取：用原来的条件再查一次（不另取索引状态）。没发过检索时什么也不做。 */
  rerun(): Promise<void> | null {
    const last = this.requested;
    if (!last) {
      return null;
    }
    return this.send({ ...last, behind: false, refresh: true });
  }

  /** 记下现在的遮挡状态；和上一次看到的不同就返回真（要重取当前结果）。第一次只是记下。 */
  maskChanged(state: string): boolean {
    const changed = this.mask !== null && this.mask !== state;
    this.mask = state;
    return changed;
  }

  private async send(request: SearchRequest): Promise<void> {
    this.seq += 1;
    const ticket = this.seq;
    this.requested = request;
    // 发起了新的检索（含重新检索）：提示收掉
    this.stale = false;
    this.hooks.onLoading(true);
    const outcome = await this.hooks.send(request);
    if (ticket !== this.seq) {
      return;
    }
    this.hooks.onLoading(false);
    this.hooks.onResult(request, outcome);
  }
}

/**
 * 同一份文档里的结果按原文先后排（试用反馈 61 号）：核心按索引的行键排，同一文档里后面的块可能排在前面。
 * 正文命中按（解析代、块序）升序；文件名、来源、随手记的命中不在正文里，排在正文之前，彼此保持核心给的先后。
 * 文档之间的先后不变（按每份文档第一次出现的位置）。
 */
export function inReadingOrder<T extends Pick<import("./commands").SearchHit, "project_id" | "document_id" | "location">>(hits: T[]): T[] {
  const groups = new Map<string, T[]>();
  for (const hit of hits) {
    const key = `${hit.project_id}/${hit.document_id}`;
    const group = groups.get(key);
    if (group) {
      group.push(hit);
    } else {
      groups.set(key, [hit]);
    }
  }
  const rank = (hit: T): [number, number, number] =>
    hit.location.type === "block" ? [1, hit.location.generation, hit.location.block_seq] : [0, 0, 0];
  const out: T[] = [];
  for (const group of groups.values()) {
    const sorted = group
      .map((hit, position) => ({ hit, position, rank: rank(hit) }))
      .sort((a, b) => a.rank[0] - b.rank[0] || a.rank[1] - b.rank[1] || a.rank[2] - b.rank[2] || a.position - b.position);
    out.push(...sorted.map((entry) => entry.hit));
  }
  return out;
}
