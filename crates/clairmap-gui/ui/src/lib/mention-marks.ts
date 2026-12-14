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

// 行首不显示的标记（与 markdown.ts 的列表、引用、标题一致）：列表的“- ”“1. ”、引用的“> ”、标题的“# ”，以及缩进。
const HIDDEN_LIST = /^([ \t]*)([-*+]|\d{1,9}[.)])[ \t]+/;
const HIDDEN_QUOTE = /^ {0,3}>[ \t]?/;
const HIDDEN_HEADING = /^ {0,3}#{1,6}[ \t]+/;

/** 一行原文开头有多少字符在阅读视图里不显示。 */
export function hiddenPrefix(line: string): number {
  const match = HIDDEN_LIST.exec(line) ?? HIDDEN_QUOTE.exec(line) ?? HIDDEN_HEADING.exec(line);
  if (match) {
    return match[0].length;
  }
  return line.length - line.trimStart().length;
}

/**
 * 块原文里的区间 [start, end)（UTF-16 下标）在阅读视图显示文字 `shown` 里的位置 [起, 止)；找不到时为 null。
 * 先整段找（单行、表格格子）；整段找不到（区间跨过了行首不显示的标记，如清单两行之间的“- [ ] ”里的“- ”），
 * 就按行切开：每行去掉行首不显示的部分、去掉首尾空白后依次找，位置从第一段的起点到最后一段的终点。
 * 区间的开头或结尾落在标记里时，标记那部分不显示，只取标记之后的文字。
 */
export function displaySpan(raw: string, start: number, end: number, shown: string): [number, number] | null {
  if (end <= start) {
    return null;
  }
  const needle = raw.slice(start, end);
  const whole = nthIndex(shown, needle, occurrencesBefore(raw, needle, start));
  if (whole !== -1) {
    return [whole, whole + needle.length];
  }
  const pieces: { text: string; at: number }[] = [];
  let lineStart = raw.lastIndexOf("\n", start - 1) + 1;
  while (lineStart < end) {
    const newline = raw.indexOf("\n", lineStart);
    const lineEnd = newline === -1 ? raw.length : newline;
    const line = raw.slice(lineStart, lineEnd).replace(/\r$/, "");
    const from = Math.max(start, lineStart + hiddenPrefix(line));
    const to = Math.min(end, lineStart + line.length);
    if (to > from) {
      const slice = raw.slice(from, to);
      const text = slice.trim();
      if (text !== "") {
        pieces.push({ text, at: from + (slice.length - slice.trimStart().length) });
      }
    }
    if (newline === -1) {
      break;
    }
    lineStart = newline + 1;
  }
  const first = pieces[0];
  if (first === undefined) {
    return null;
  }
  const at = nthIndex(shown, first.text, occurrencesBefore(raw, first.text, first.at));
  if (at === -1) {
    return null;
  }
  let cursor = at + first.text.length;
  for (const piece of pieces.slice(1)) {
    const next = shown.indexOf(piece.text, cursor);
    if (next === -1) {
      return null;
    }
    cursor = next + piece.text.length;
  }
  return [at, cursor];
}

/**
 * 提及在检视器里显示的值：有规范值用规范值，否则用原文。
 * 作用域没定下来的账号，规范值是 `?doc:<文档 ID>#用户名`：作用域就是这份资料本身，只写用户名（银行试用复测）。
 */
export function displayValue(row: { raw: string; normalized?: string | null }): string {
  const normalized = row.normalized ?? "";
  if (normalized.startsWith("?doc:")) {
    const hash = normalized.indexOf("#");
    return hash >= 0 && hash < normalized.length - 1 ? normalized.slice(hash + 1) : row.raw;
  }
  return normalized !== "" ? normalized : row.raw;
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
