// 检索结果的片段（G3）：核心给的片段与命中都是原字段里的 UTF-8 字节偏移，这里换成片段文字里的 UTF-16 下标，
// 切成命中前、命中、命中后三段；页面把三段都经 SafeText 按文本节点显示，命中那段包在 <mark> 里。

import type { SearchHit } from "./commands";
import { byteToIndex } from "./mention-marks";

export interface ExcerptParts {
  before: string;
  match: string;
  after: string;
}

/** 片段切成三段；遮挡（没有片段）时为 null，没有命中偏移时整段放在 before。 */
export function excerptParts(hit: Pick<SearchHit, "excerpt" | "match">): ExcerptParts | null {
  const excerpt = hit.excerpt;
  if (!excerpt) {
    return null;
  }
  const text = excerpt.text;
  const found = hit.match;
  if (!found || found.end <= found.start || found.start < excerpt.start) {
    return { before: text, match: "", after: "" };
  }
  const start = byteToIndex(text, found.start - excerpt.start);
  const end = byteToIndex(text, found.end - excerpt.start);
  return { before: text.slice(0, start), match: text.slice(start, end), after: text.slice(end) };
}
