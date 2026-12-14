// 显示安全的文本切分（PRV-002）：把来自资料的文本切成“原样显示”与“显示成可见转义”两类片段。
//
// 哪些字符要转义由 Rust 一侧给出（display_rules，取自 clairmap-core 的 text 模块），这里不另抄一份清单。
// 片段一律作为文本节点渲染（SafeText.svelte），界面里没有任何把字符串当 HTML 的地方。

/** 闭区间 [起, 止]，按码点升序、互不相邻。 */
export type Range = readonly [number, number];

export interface DisplayRules {
  /** 名称类短文本（文件名、路径、来源、对象）里要转义的字符。 */
  names: Range[];
  /** 内容块的文本里要转义的字符（换行与制表符保留）。 */
  content: Range[];
  /** 实体类型的显示信息（中文名、所属大类、是不是秘密值），取自核心的本体表。 */
  entity_types?: EntityTypeLabel[];
  /** 关系类型的标识，本体第 4 节的行序（中文名在文案表的 `relation.type.*`）。 */
  relation_types?: string[];
}

export interface EntityTypeLabel {
  id: string;
  name: string;
  /** 大类的中文名。 */
  category: string;
  /** 大类的标识（`graph neighbors`、`graph summary` 输出里的 `category`）；旧的外壳没有。 */
  category_id?: string;
  secret: boolean;
}

export interface Segment {
  text: string;
  /** 为真时 text 是一个字符的可见转义，如 \u{202E}。 */
  escaped: boolean;
}

/** 码点是否落在区间表里（二分查找）。 */
export function inRanges(code: number, ranges: readonly Range[]): boolean {
  let low = 0;
  let high = ranges.length - 1;
  while (low <= high) {
    const middle = (low + high) >> 1;
    const range = ranges[middle];
    if (range === undefined) {
      return false;
    }
    if (code < range[0]) {
      high = middle - 1;
    } else if (code > range[1]) {
      low = middle + 1;
    } else {
      return true;
    }
  }
  return false;
}

/** 一个码点的可见转义，写法与命令行一致：小于 0x80 的写 \x1B，其余写 \u{202E}。 */
export function escapeOf(code: number): string {
  const hex = code.toString(16).toUpperCase();
  return code < 0x80 ? `\\x${hex.padStart(2, "0")}` : `\\u{${hex}}`;
}

/** 是不是不成对的代理项（合法的文本里不该有，照样显示成转义）。 */
function isLoneSurrogate(code: number): boolean {
  return code >= 0xd800 && code <= 0xdfff;
}

/**
 * 内容块的文字先去掉 CRLF 换行里的 CR：Windows 换行的文本文件（邮件、聊天导出、配置）每行末尾都有一个 CR，
 * 照规则画成 `\x0D` 满屏都是（银行试用第 4 节一般第 7 条）。单独出现的 CR 不动，仍画成转义。
 * 高亮与证据定位按显示出来的文字查找（mention-marks 的 displaySpan），去掉 CR 不影响对位。
 */
export function contentText(text: string): string {
  return text.includes("\r\n") ? text.replace(/\r\n/g, "\n") : text;
}

/** 把文本切成片段：连续的普通字符合成一段，每个要转义的字符单独一段。 */
export function segments(text: string, ranges: readonly Range[]): Segment[] {
  const out: Segment[] = [];
  let plain = "";
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0;
    if (inRanges(code, ranges) || isLoneSurrogate(code)) {
      if (plain !== "") {
        out.push({ text: plain, escaped: false });
        plain = "";
      }
      out.push({ text: escapeOf(code), escaped: true });
    } else {
      plain += char;
    }
  }
  if (plain !== "") {
    out.push({ text: plain, escaped: false });
  }
  return out;
}

/**
 * 画在画布上的文字（图谱的节点与边标签）：库只按纯文本画，但双向控制、零宽等字符照样会起作用，
 * 所以先按与 SafeText 相同的规则把它们换成可见转义，再把结果当纯文本交出去。
 */
export function plainText(text: string, ranges: readonly Range[]): string {
  return segments(text, ranges)
    .map((part) => part.text)
    .join("");
}
