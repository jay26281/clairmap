// 检索页的请求控制（试用反馈 27、46 号）：
// - 一次回车只发一次 search.text：回车时先同步记下“已请求的检索”，随后路由变化触发的那次核对看到同一个检索就不再发；
// - 有几次请求在途时只认最后发出的那次：每次请求带递增的序号，回来时不是最新的就丢掉；
// - 索引追平后自动重查一次：只在当前结果是索引没追平时查的、并且正处在“追平那一刻”时重查，后台轮询再报追平不再重查；
//   用户在输入框里改了词还没提交时不重查，免得盖掉他手上的东西。
// 页面（pages/Search.svelte）只管显示，这里不碰 Svelte 的状态，便于在 Node 里测。
import type { SearchText } from "./commands";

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
  /** 最后一次被采用的结果是不是在索引没追平时查的。 */
  private shownBehind = false;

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

  /**
   * 索引从“没追平”变成“追平”的那一刻调用（页面看后台进度或索引状态的变化）。
   * `dirty`：输入框里的词和当前结果的不一样（用户正在改，还没提交）。返回是否重查了。
   */
  caughtUp(dirty: boolean): Promise<void> | null {
    const last = this.requested;
    if (!last || !this.shownBehind || dirty) {
      return null;
    }
    // 重查之后的结果不再算“没追平时查的”，后台轮询再来不会再查；重查的结果若仍没追平，下一次追平时再查。
    this.shownBehind = false;
    return this.send({ ...last, behind: false, refresh: true });
  }

  private async send(request: SearchRequest): Promise<void> {
    this.seq += 1;
    const ticket = this.seq;
    this.requested = request;
    this.hooks.onLoading(true);
    const outcome = await this.hooks.send(request);
    if (ticket !== this.seq) {
      return;
    }
    this.hooks.onLoading(false);
    if (outcome.data) {
      this.shownBehind = request.behind || resultBehind(outcome.data);
    }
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
