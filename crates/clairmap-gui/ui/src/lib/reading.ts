// 阅读视图的排版（PRV-001）：在 doc-layout 的排版项之上分出“段”（页、幻灯片、工作表、容器成员），
// 生成目录，并在文档内查找。查找只看内容块的文字，与显示一致：要转义的字符（PRV-002）把文字切开，匹配不跨过它们。

import type { ContentBlock, Locator } from "./commands";
import { layout, type GroupKey, type LayoutItem, type TableItem } from "./doc-layout";
import { headingText, markdownPieces, newMdState, pieceTexts, type MdPiece } from "./markdown";
import { contentText, segments, type Range } from "./safe-text";

/** 一段：同一页、同一张幻灯片、同一个工作表或同一个容器成员里的排版项（不含分组项）。 */
export interface Section {
  /** 段的序号（从 0 起），也用作页面里定位段的标记。 */
  index: number;
  key: GroupKey;
  items: Exclude<LayoutItem, { type: "group" }>[];
}

const EMPTY_KEY: GroupKey = { member: null, sheet: null, slide: null, page: null };

/** 内容块 → 段。分组变化处起新段；第一个分组之前的块归一个没有分组的段。 */
export function sections(blocks: ContentBlock[]): Section[] {
  const out: Section[] = [];
  let current: Section | null = null;
  for (const item of layout(blocks)) {
    if (item.type === "group") {
      current = { index: out.length, key: item.key, items: [] };
      out.push(current);
      continue;
    }
    if (current === null) {
      current = { index: out.length, key: EMPTY_KEY, items: [] };
      out.push(current);
    }
    current.items.push(item);
  }
  return out;
}

/**
 * 阅读视图里的一项：
 * - `block`：一个内容块；Markdown 文档的段落块另带按行认出的片段（`md`）；
 * - `props`：连续的文档属性（`metadata` 块），收进一个可展开的“文档属性”；
 * - `sheet-mark`：工作簿里标出工作表的属性块，名称已在底部标签上，只在隐藏时显示隐藏标记；
 * - `table`：表格。
 */
export type ReadingItem =
  | { type: "block"; block: ContentBlock; md: MdPiece[] | null }
  | { type: "props"; blocks: ContentBlock[] }
  | { type: "sheet-mark"; block: ContentBlock }
  | TableItem;

export interface ReadingSection {
  index: number;
  key: GroupKey;
  items: ReadingItem[];
}

/** 至少这么多个连续的属性块才收起来；只有一个时照常显示。 */
export const PROPS_MIN_RUN = 2;

function isSheetMark(block: ContentBlock, key: GroupKey): boolean {
  return block.kind.type === "metadata" && block.kind.name === "sheet" && key.sheet !== null;
}

/**
 * 段 → 阅读视图的排法。`markdown` 为真时段落块按 Markdown 认出标题、列表、代码与表格；
 * `raw` 为真时逐块原样（结构视图用，查找的计数要与它显示的一致）。
 */
export function present(list: Section[], options: { markdown?: boolean; raw?: boolean } = {}): ReadingSection[] {
  if (options.raw === true) {
    return list.map((section) => ({
      index: section.index,
      key: section.key,
      items: section.items.map((item) => (item.type === "table" ? item : { type: "block", block: item.block, md: null })),
    }));
  }
  const state = newMdState();
  const out = list.map((section) => {
    const items: ReadingItem[] = [];
    let run: ContentBlock[] = [];
    const flush = (): void => {
      if (run.length >= PROPS_MIN_RUN) {
        items.push({ type: "props", blocks: run });
      } else {
        for (const block of run) {
          items.push({ type: "block", block, md: null });
        }
      }
      run = [];
    };
    for (const item of section.items) {
      if (item.type === "table") {
        flush();
        state.tableOpen = false;
        items.push(item);
        continue;
      }
      const block = item.block;
      if (isSheetMark(block, section.key)) {
        flush();
        items.push({ type: "sheet-mark", block });
        continue;
      }
      if (block.kind.type === "metadata") {
        run.push(block);
        continue;
      }
      flush();
      const md = options.markdown === true && block.kind.type === "paragraph" ? markdownPieces(block.text, state) : null;
      items.push({ type: "block", block, md });
    }
    flush();
    return { index: section.index, key: section.key, items };
  });
  return out;
}

/** 段里有没有要显示的东西：只有工作表标记的段没有（标记不显示），不画空卡片。 */
export function hasVisibleItems(section: ReadingSection): boolean {
  return section.items.some((item) => item.type !== "sheet-mark");
}

/** 隐藏的工作表及其隐藏方式：工作表标记或工作表的表格带 hidden 的。 */
export function sheetHidden(blocks: ContentBlock[]): Map<string, string> {
  const out = new Map<string, string>();
  for (const block of blocks) {
    const sheet = block.locator.sheet;
    if (sheet == null || block.hidden == null || out.has(sheet)) {
      continue;
    }
    const kind = block.kind;
    if (kind.type === "table" || (kind.type === "metadata" && kind.name === "sheet")) {
      out.set(sheet, block.hidden);
    }
  }
  return out;
}

/** 一项里经 SafeText 显示、参与查找的文字：[内容块 ID, 文字] 按页面上的顺序。 */
function itemTexts(item: ReadingItem): [string, string][] {
  switch (item.type) {
    case "block":
      return item.md === null
        ? [[item.block.id, item.block.text]]
        : item.md.flatMap(pieceTexts).map((text) => [item.block.id, text]);
    case "props":
      return item.blocks.map((block) => [block.id, block.text]);
    case "sheet-mark":
      return [];
    case "table":
      return item.rows.flatMap((row) =>
        row.flatMap((cell) => (cell === null ? [] : [[cell.block.id, cell.block.text] as [string, string]])),
      );
  }
}

/** 工作表的名称，按第一次出现的顺序，不重复。没有工作表时为空。 */
export function sheetNames(list: { key: GroupKey }[]): string[] {
  const names: string[] = [];
  for (const section of list) {
    const sheet = section.key.sheet;
    if (sheet !== null && !names.includes(sheet)) {
      names.push(sheet);
    }
  }
  return names;
}

/** 某个工作表下要显示的段：属于这个工作表的段，加上不属于任何工作表的段（如工作簿的属性）。 */
export function sectionsOfSheet<T extends { key: GroupKey }>(list: T[], sheet: string | null): T[] {
  if (sheet === null) {
    return list;
  }
  return list.filter((section) => section.key.sheet === null || section.key.sheet === sheet);
}

/** 目录的一项。`text` 来自资料（标题文字、成员名），显示时要经 SafeText。 */
export interface OutlineEntry {
  section: number;
  /** 标题块的 ID；指向段本身时为 null。 */
  block: string | null;
  /** Markdown 段落块里的第几个标题（一个块里可能有几个）；整块是标题时为 null。 */
  part: number | null;
  kind: "member" | "page" | "slide" | "heading";
  /** 缩进层级，从 0 起。 */
  depth: number;
  number?: number;
  text?: string;
}

/** 目录最多列这么多项，再多就不列了（长文档的目录本来也翻不过来）。 */
export const OUTLINE_MAX_ENTRIES = 2000;

/** 目录：容器成员、页、幻灯片，以及其中的标题。工作表在底部的标签里切换，不进目录。 */
export function outline(list: ReadingSection[]): OutlineEntry[] {
  const out: OutlineEntry[] = [];
  const push = (entry: OutlineEntry): boolean => {
    if (out.length >= OUTLINE_MAX_ENTRIES) {
      return false;
    }
    out.push(entry);
    return true;
  };
  const noBlock = { block: null, part: null };
  for (const section of list) {
    const key = section.key;
    let base = 0;
    if (key.member !== null) {
      if (!push({ section: section.index, ...noBlock, kind: "member", depth: 0, text: key.member })) {
        break;
      }
      base = 1;
    }
    if (key.page !== null) {
      if (!push({ section: section.index, ...noBlock, kind: "page", depth: base, number: key.page })) {
        break;
      }
      base += 1;
    } else if (key.slide !== null) {
      if (!push({ section: section.index, ...noBlock, kind: "slide", depth: base, number: key.slide })) {
        break;
      }
      base += 1;
    }
    for (const item of section.items) {
      if (item.type !== "block") {
        continue;
      }
      const headings: { level: number; text: string; part: number | null }[] = [];
      if (item.md !== null) {
        let part = 0;
        for (const piece of item.md) {
          if (piece.type === "heading") {
            headings.push({ level: piece.level, text: headingText(piece.inline), part });
            part += 1;
          }
        }
      } else if (item.block.kind.type === "heading") {
        headings.push({ level: item.block.kind.level ?? 1, text: item.block.text, part: null });
      }
      for (const heading of headings) {
        const level = Math.min(Math.max(heading.level, 1), 6);
        const entry: OutlineEntry = {
          section: section.index,
          block: item.block.id,
          part: heading.part,
          kind: "heading",
          depth: base + level - 1,
          text: heading.text,
        };
        if (!push(entry)) {
          return out;
        }
      }
    }
  }
  return out;
}

/** 查找时最多数这么多处，再多只说“至少这么多”。 */
export const FIND_MAX_HITS = 10000;

/** 在一段不含转义字符的文字里找 `query`，不分大小写；返回 [起, 止) 的 UTF-16 下标。 */
export function plainMatches(text: string, query: string): [number, number][] {
  if (query === "" || text === "") {
    return [];
  }
  const out: [number, number][] = [];
  const haystack = text.toLocaleLowerCase();
  const needle = query.toLocaleLowerCase();
  // 转小写可能改变长度（个别字符），这时退回逐字比较，保证下标落在原文上。
  if (haystack.length !== text.length || needle.length !== query.length) {
    for (let start = 0; start + query.length <= text.length; start += 1) {
      if (text.slice(start, start + query.length).toLocaleLowerCase() === needle) {
        out.push([start, start + query.length]);
        start += query.length - 1;
      }
    }
    return out;
  }
  let from = 0;
  for (;;) {
    const at = haystack.indexOf(needle, from);
    if (at < 0) {
      return out;
    }
    out.push([at, at + needle.length]);
    from = at + needle.length;
  }
}

/** 一段内容文字里有几处匹配：按显示规则切开后逐段数，转义字符两边的文字不连起来。 */
export function countMatches(text: string, query: string, rules: readonly Range[]): number {
  if (query === "") {
    return 0;
  }
  let count = 0;
  // 与 SafeText 的内容模式一致：CRLF 的 CR 不显示，也就不把两边隔开
  for (const part of segments(contentText(text), rules)) {
    if (!part.escaped) {
      count += plainMatches(part.text, query).length;
    }
  }
  return count;
}

/** 一处匹配：在哪个段、哪个内容块里的第几处。 */
export interface FindHit {
  section: number;
  block: string;
  occurrence: number;
}

/**
 * 在各段里查找；单元格、属性与普通块都算，顺序与页面上的显示顺序一致。
 * 只数页面上经 SafeText 显示的文字（Markdown 的标记符号、工作表标记不显示，也就不算），
 * 这样第几处匹配与页面上第几个高亮对得上。
 */
export function findHits(list: ReadingSection[], query: string, rules: readonly Range[]): FindHit[] {
  const out: FindHit[] = [];
  if (query.trim() === "") {
    return out;
  }
  for (const section of list) {
    let lastBlock = "";
    let occurrence = 0;
    for (const item of section.items) {
      for (const [block, text] of itemTexts(item)) {
        if (block !== lastBlock) {
          lastBlock = block;
          occurrence = 0;
        }
        const count = countMatches(text, query, rules);
        for (let index = 0; index < count; index += 1) {
          if (out.length >= FIND_MAX_HITS) {
            return out;
          }
          out.push({ section: section.index, block, occurrence });
          occurrence += 1;
        }
      }
    }
  }
  return out;
}

/** 工作表的列名：0 → A，25 → Z，26 → AA。 */
export function columnName(index: number): string {
  let name = "";
  let rest = index + 1;
  while (rest > 0) {
    const digit = (rest - 1) % 26;
    name = String.fromCharCode(65 + digit) + name;
    rest = Math.floor((rest - 1) / 26);
  }
  return name;
}

/** 位置说明的组成部分（鼠标停在块上时显示）：页、幻灯片、行、单元格、记录号。文案由调用方按种类取。 */
export type LocatorPart =
  | { kind: "page" | "slide" | "record" | "line"; number: number }
  | { kind: "lines"; start: number; end: number }
  | { kind: "cell"; text: string };

export function locatorPieces(locator: Locator): LocatorPart[] {
  const out: LocatorPart[] = [];
  if (locator.page != null) {
    out.push({ kind: "page", number: locator.page });
  }
  if (locator.slide != null) {
    out.push({ kind: "slide", number: locator.slide });
  }
  if (locator.line_start != null) {
    if (locator.line_end != null && locator.line_end !== locator.line_start) {
      out.push({ kind: "lines", start: locator.line_start, end: locator.line_end });
    } else {
      out.push({ kind: "line", number: locator.line_start });
    }
  }
  if (locator.cell != null) {
    out.push({ kind: "cell", text: locator.cell });
  }
  if (locator.record != null) {
    out.push({ kind: "record", number: locator.record });
  }
  return out;
}

/** 来自资料的短文字放进提示框（title 属性）之前的写法：要转义的字符换成可见的转义，与 SafeText 一致。 */
export function escapedText(value: string, rules: readonly Range[]): string {
  return segments(value, rules)
    .map((part) => part.text)
    .join("");
}

/** 键列的上限（em）：再长的键在列里折行，值列另有 45% 的上限保护。 */
export const KV_KEY_MAX_EM = 24;

/**
 * 一段里键值块的键列宽（em）：按最长的键估（中日韩字记 1em，其余记 0.6em），同一段的键值行共用这一列，
 * 值才上下对齐。没有键值块时返回 null。
 */
export function kvKeyWidth(items: ReadingItem[]): number | null {
  let widest: number | null = null;
  for (const item of items) {
    if (item.type !== "block") {
      continue;
    }
    const kind = item.block.kind;
    const key = kind.type === "key_value" ? (kind.key ?? "") : kind.type === "metadata" ? (kind.name ?? "") : null;
    if (key === null) {
      continue;
    }
    let width = 0;
    for (const char of key) {
      width += /[⺀-鿿가-힯豈-﫿＀-￯]/u.test(char) ? 1 : 0.6;
    }
    widest = Math.max(widest ?? 0, width);
  }
  return widest === null ? null : Math.min(Math.round(widest * 10) / 10 + 0.5, KV_KEY_MAX_EM);
}
