// 阅读器的提及叠加层（gui.md 第 6.5 节“叠加层”）用到的纯函数：把核心给的字节区间换成界面里的文字位置。
//
// 提及的区间是块文本（UTF-8）里的字节偏移；界面里的字符串是 UTF-16。叠加层不改动页面的 DOM，
// 只用 CSS 自定义高亮（CSS.highlights）给文字区间上样式，所以这里只算位置，不生成任何标记。

import type { Span } from "./commands";

/** UTF-8 字节偏移换成 UTF-16 下标；落在一个字符中间时取这个字符的开头，超出文本时取文本长度。 */
export function byteToIndex(text: string, byte: number): number {
  let bytes = 0;
  let index = 0;
  for (const char of text) {
    if (bytes >= byte) {
      return index;
    }
    const code = char.codePointAt(0) ?? 0;
    const width = code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    if (bytes + width > byte) {
      return index;
    }
    bytes += width;
    index += char.length;
  }
  return index;
}

/** 区间在块文本里对应的 UTF-16 起止；空区间或越界时为 null。 */
export function spanIndices(text: string, span: Span): [number, number] | null {
  if (span.end <= span.start) {
    return null;
  }
  const start = byteToIndex(text, span.start);
  const end = byteToIndex(text, span.end);
  return end > start ? [start, end] : null;
}

/** `needle` 在 `text` 里、起点在 `before` 之前的出现次数（允许重叠），用来在排好版的文字里找到同一处。 */
export function occurrencesBefore(text: string, needle: string, before: number): number {
  if (needle === "") {
    return 0;
  }
  let count = 0;
  let at = text.indexOf(needle);
  while (at !== -1 && at < before) {
    count += 1;
    at = text.indexOf(needle, at + 1);
  }
  return count;
}

/** `needle` 在 `text` 里第 `occurrence` 次出现的位置（从 0 数，允许重叠）；不够这么多次时退回第一次，一次都没有时为 -1。 */
export function nthIndex(text: string, needle: string, occurrence: number): number {
  if (needle === "") {
    return -1;
  }
  const first = text.indexOf(needle);
  let at = first;
  for (let seen = 0; at !== -1 && seen < occurrence; seen += 1) {
    at = text.indexOf(needle, at + 1);
  }
  return at === -1 ? first : at;
}

/** 提及在检视器里显示的值：有规范值用规范值，否则用原文。 */
export function displayValue(row: { raw: string; normalized?: string | null }): string {
  return row.normalized != null && row.normalized !== "" ? row.normalized : row.raw;
}

export interface Group<T> {
  key: string;
  items: T[];
}

/** 按键分组，组按条数从多到少、同数按键排序；组内保持原来的先后。 */
export function groupBy<T>(items: readonly T[], key: (item: T) => string): Group<T>[] {
  const map = new Map<string, T[]>();
  for (const item of items) {
    const k = key(item);
    const list = map.get(k);
    if (list) {
      list.push(item);
    } else {
      map.set(k, [item]);
    }
  }
  return [...map.entries()]
    .map(([k, list]) => ({ key: k, items: list }))
    .sort((a, b) => b.items.length - a.items.length || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
}
