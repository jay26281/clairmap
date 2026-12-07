// Markdown 文档在阅读视图里的排法（PRV-001）：解析器把 Markdown 按空行分成段落块、原样保留标记；
// 这里只按行认出标题、列表、引用、代码围栏、分隔线与竖线表格，以及行内的代码、加粗与链接，
// 得到的仍是纯文字片段，显示时一律经 SafeText 以文本节点渲染（PRV-002）。链接只显示文字与地址，不可点击、不加载。
// 代码围栏、长表格可能被空行或块长上限切到几个块里，跨块的状态放在 MdState 里顺序传下去。

/** 行内片段。`link` 的地址只作为文字显示。 */
export type Inline =
  | { type: "text" | "code" | "strong"; text: string }
  | { type: "link"; text: string; url: string };

export interface MdListItem {
  /** 缩进层级，1 起，至多 6。 */
  level: number;
  /** 有序列表的编号（如 “1.”），无序时为 null。 */
  marker: string | null;
  inline: Inline[];
}

export type MdPiece =
  | { type: "heading"; level: number; inline: Inline[] }
  | { type: "para"; inline: Inline[] }
  | { type: "quote"; inline: Inline[] }
  | { type: "list"; items: MdListItem[] }
  /** `open` / `close`：围栏是否在本块里开始、结束（跨块的代码前后连起来显示）。 */
  | { type: "code"; lang: string; text: string; open: boolean; close: boolean }
  | { type: "table"; head: Inline[][] | null; rows: Inline[][][] }
  | { type: "rule" };

/** 跨块的状态：是否在代码围栏里、上一块是否以表格结束。 */
export interface MdState {
  fence: string | null;
  fenceLang: string;
  tableOpen: boolean;
}

export function newMdState(): MdState {
  return { fence: null, fenceLang: "", tableOpen: false };
}

const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^`\s]*)/;
const HEADING = /^ {0,3}(#{1,6})(?:[ \t]+(.*?))?(?:[ \t]+#+)?[ \t]*$/;
const SETEXT = /^ {0,3}(=+|-+)[ \t]*$/;
const RULE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const LIST = /^([ \t]*)([-*+]|\d{1,9}[.)])[ \t]+(.*)$/;
const QUOTE = /^ {0,3}>[ \t]?(.*)$/;
const TABLE_SEP = /^ {0,3}\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$/;
const INLINE = /`([^`\n]+)`|\*\*([^*\n]+)\*\*|\[([^\]\n]+)\]\(([^)\s]+)\)/g;

/** 行内标记：`代码`、**加粗**、[文字](地址)；其余原样。 */
export function inlinePieces(text: string): Inline[] {
  const out: Inline[] = [];
  let last = 0;
  for (const match of text.matchAll(INLINE)) {
    const at = match.index ?? 0;
    if (at > last) {
      out.push({ type: "text", text: text.slice(last, at) });
    }
    if (match[1] !== undefined) {
      out.push({ type: "code", text: match[1] });
    } else if (match[2] !== undefined) {
      out.push({ type: "strong", text: match[2] });
    } else {
      out.push({ type: "link", text: match[3] ?? "", url: match[4] ?? "" });
    }
    last = at + match[0].length;
  }
  if (last < text.length) {
    out.push({ type: "text", text: text.slice(last) });
  }
  return out;
}

/** 表格的一行切成单元格：按没有转义的竖线切，去掉首尾的竖线。 */
export function tableCells(line: string): string[] {
  let body = line.trim();
  if (body.startsWith("|")) {
    body = body.slice(1);
  }
  if (body.endsWith("|") && !body.endsWith("\\|")) {
    body = body.slice(0, -1);
  }
  const cells: string[] = [];
  let currentCell = "";
  for (let index = 0; index < body.length; index += 1) {
    const char = body[index];
    if (char === "\\" && body[index + 1] === "|") {
      currentCell += "|";
      index += 1;
    } else if (char === "|") {
      cells.push(currentCell.trim());
      currentCell = "";
    } else {
      currentCell += char;
    }
  }
  cells.push(currentCell.trim());
  return cells;
}

function isTableRow(line: string): boolean {
  return line.includes("|") && line.trim() !== "";
}

/** 一个段落块的文字 → 片段。`state` 会被更新，交给下一个块。 */
export function markdownPieces(text: string, state: MdState): MdPiece[] {
  const out: MdPiece[] = [];
  const lines = text.split("\n").map((line) => (line.endsWith("\r") ? line.slice(0, -1) : line));
  let para: string[] = [];
  let quote: string[] = [];
  let list: MdListItem[] = [];
  let code: string[] = [];
  let codeOpen = false;
  let table: { head: Inline[][] | null; rows: Inline[][][] } | null = null;
  const continuingTable = state.tableOpen;
  state.tableOpen = false;

  const flushPara = (): void => {
    if (para.length > 0) {
      out.push({ type: "para", inline: inlinePieces(para.join("\n")) });
      para = [];
    }
  };
  const flushQuote = (): void => {
    if (quote.length > 0) {
      out.push({ type: "quote", inline: inlinePieces(quote.join("\n")) });
      quote = [];
    }
  };
  const flushList = (): void => {
    if (list.length > 0) {
      out.push({ type: "list", items: list });
      list = [];
    }
  };
  const flushTable = (): void => {
    if (table !== null) {
      out.push({ type: "table", head: table.head, rows: table.rows });
      table = null;
    }
  };
  const flushAll = (): void => {
    flushPara();
    flushQuote();
    flushList();
    flushTable();
  };
  const row = (line: string): Inline[][] => tableCells(line).map(inlinePieces);

  // 上一块的代码围栏还没关：这一块从代码开始（open 为 false，与上一块连起来显示）
  let inCode = state.fence !== null;

  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index] ?? "";
    if (inCode) {
      const close = FENCE.exec(line);
      const marker = close?.[1];
      if (
        marker !== undefined &&
        state.fence !== null &&
        marker[0] === state.fence[0] &&
        marker.length >= state.fence.length &&
        line.trim() === marker
      ) {
        out.push({ type: "code", lang: state.fenceLang, text: code.join("\n"), open: codeOpen, close: true });
        code = [];
        inCode = false;
        state.fence = null;
        state.fenceLang = "";
      } else {
        code.push(line);
      }
      continue;
    }
    const fence = FENCE.exec(line);
    if (fence) {
      flushAll();
      inCode = true;
      codeOpen = true;
      code = [];
      state.fence = fence[1] ?? "```";
      state.fenceLang = fence[2] ?? "";
      continue;
    }
    // 表格：表头行加分隔行起头；上一块以表格结束时，本块开头的竖线行接着当表格行
    if (table !== null) {
      if (isTableRow(line)) {
        table.rows.push(row(line));
        continue;
      }
      flushTable();
    }
    const next = lines[index + 1];
    if (isTableRow(line) && next !== undefined && TABLE_SEP.test(next) && next.includes("-")) {
      flushAll();
      table = { head: row(line), rows: [] };
      index += 1;
      continue;
    }
    if (continuingTable && out.length === 0 && para.length === 0 && list.length === 0 && isTableRow(line)) {
      table = { head: null, rows: [row(line)] };
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) {
      flushAll();
      out.push({ type: "heading", level: (heading[1] ?? "#").length, inline: inlinePieces(heading[2] ?? "") });
      continue;
    }
    const setext = SETEXT.exec(line);
    if (setext && para.length > 0) {
      const level = (setext[1] ?? "=").startsWith("=") ? 1 : 2;
      const textOfHeading = para.join("\n");
      para = [];
      flushAll();
      out.push({ type: "heading", level, inline: inlinePieces(textOfHeading) });
      continue;
    }
    if (RULE.test(line)) {
      flushAll();
      out.push({ type: "rule" });
      continue;
    }
    const item = LIST.exec(line);
    if (item) {
      flushPara();
      flushQuote();
      const indent = (item[1] ?? "").replace(/\t/g, "    ").length;
      const marker = item[2] ?? "-";
      list.push({
        level: Math.min(Math.floor(indent / 2) + 1, 6),
        marker: /\d/.test(marker) ? marker : null,
        inline: inlinePieces(item[3] ?? ""),
      });
      continue;
    }
    const quoted = QUOTE.exec(line);
    if (quoted) {
      flushPara();
      flushList();
      quote.push(quoted[1] ?? "");
      continue;
    }
    // 列表项的续行（缩进的普通行）接到上一项后面
    const lastItem = list[list.length - 1];
    if (lastItem !== undefined && /^[ \t]+\S/.test(line)) {
      lastItem.inline = [...lastItem.inline, { type: "text", text: "\n" }, ...inlinePieces(line.trim())];
      continue;
    }
    flushList();
    flushQuote();
    para.push(line);
  }
  if (inCode) {
    out.push({ type: "code", lang: state.fenceLang, text: code.join("\n"), open: codeOpen, close: false });
  }
  state.tableOpen = table !== null;
  flushAll();
  return out;
}

/** 行内片段里经 SafeText 显示、参与查找的文字，顺序与页面一致（链接是文字、地址两段）。 */
export function inlineTexts(list: Inline[]): string[] {
  const out: string[] = [];
  for (const part of list) {
    out.push(part.text);
    if (part.type === "link") {
      out.push(part.url);
    }
  }
  return out;
}

/** 一个片段里参与查找的文字，顺序与页面一致。 */
export function pieceTexts(piece: MdPiece): string[] {
  switch (piece.type) {
    case "heading":
    case "para":
    case "quote":
      return inlineTexts(piece.inline);
    case "list":
      return piece.items.flatMap((item) => inlineTexts(item.inline));
    case "code":
      return [piece.text];
    case "table":
      return [...(piece.head ?? []), ...piece.rows.flat()].flatMap(inlineTexts);
    case "rule":
      return [];
  }
}

/** 标题在目录里显示的文字：只取文字部分，不带链接地址。 */
export function headingText(list: Inline[]): string {
  return list.map((part) => part.text).join("");
}
