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
    return { before: lineBreaks(text), match: "", after: "" };
  }
  const start = byteToIndex(text, found.start - excerpt.start);
  const end = byteToIndex(text, found.end - excerpt.start);
  return { before: lineBreaks(text.slice(0, start)), match: lineBreaks(text.slice(start, end)), after: lineBreaks(text.slice(end)) };
}

/**
 * 摘录里的换行统一成 \n：原文是 Windows 换行（\r\n）或旧 Mac 换行（\r）时，回车不再被当成控制字符显示成 `\x0D`
 * （试用评测第 4 节第 7 条）。按字节区间切好之后再换，偏移不受影响。
 */
export function lineBreaks(text: string): string {
  return text.replace(/\r\n?/g, "\n");
}
