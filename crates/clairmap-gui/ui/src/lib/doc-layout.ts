// 文档内容的排版（PRV-001）：把 doc.show 给出的一页内容块排成“分组标题、文本块、表格网格”。
// 规则与命令行 doc show 一致：成员、工作表、幻灯片、页变了就起一个分组；表格容器之后连续的单元格归它，
// 页面从单元格开始（容器在上一页）时单独成一个“续表”。

import type { ContentBlock, Locator } from "./commands";

/** 网格最多画这么多列与行，超出的只计数。 */
export const GRID_MAX_COLUMNS = 50;
export const GRID_MAX_ROWS = 1000;

export interface GroupKey {
  member: string | null;
  sheet: string | null;
  slide: number | null;
  page: number | null;
}

export interface GridCell {
  block: ContentBlock;
}

export interface TableItem {
  type: "table";
  /** 表格容器；续表时没有。 */
  table: ContentBlock | null;
  /** 第一行的行号（从 0 起）。 */
  firstRow: number;
  columns: number;
  /** 行 × 列；空位为 null。 */
  rows: (GridCell | null)[][];
  /** 因为超出列数或行数上限而没有画出来的单元格数。 */
  omitted: number;
}

export type LayoutItem =
  | { type: "group"; key: GroupKey }
  | { type: "block"; block: ContentBlock }
  | TableItem;

function keyOf(locator: Locator): GroupKey {
  return {
    member: locator.member ?? null,
    sheet: locator.sheet ?? null,
    slide: locator.slide ?? null,
    page: locator.page ?? null,
  };
}

function sameKey(a: GroupKey, b: GroupKey): boolean {
  return a.member === b.member && a.sheet === b.sheet && a.slide === b.slide && a.page === b.page;
}

function isEmptyKey(key: GroupKey): boolean {
  return key.member === null && key.sheet === null && key.slide === null && key.page === null;
}

function isCell(block: ContentBlock): boolean {
  return block.kind.type === "table_cell";
}

function tableOf(table: ContentBlock | null, cells: ContentBlock[]): TableItem {
  let minRow = Number.MAX_SAFE_INTEGER;
  let maxRow = 0;
  let maxColumn = 0;
  for (const cell of cells) {
    const row = cell.kind.row ?? 0;
    const column = cell.kind.column ?? 0;
    minRow = Math.min(minRow, row);
    maxRow = Math.max(maxRow, row);
    maxColumn = Math.max(maxColumn, column);
  }
  if (cells.length === 0) {
    return { type: "table", table, firstRow: 0, columns: 0, rows: [], omitted: 0 };
  }
  const columns = Math.min(maxColumn + 1, GRID_MAX_COLUMNS);
  const rowCount = Math.min(maxRow - minRow + 1, GRID_MAX_ROWS);
  const rows: (GridCell | null)[][] = Array.from({ length: rowCount }, () =>
    Array.from({ length: columns }, () => null),
  );
  let omitted = 0;
  for (const cell of cells) {
    const row = (cell.kind.row ?? 0) - minRow;
    const column = cell.kind.column ?? 0;
    const line = rows[row];
    if (line === undefined || column >= columns) {
      omitted += 1;
      continue;
    }
    line[column] = { block: cell };
  }
  return { type: "table", table, firstRow: minRow, columns, rows, omitted };
}

/** 一页内容块 → 排版项。 */
export function layout(blocks: ContentBlock[]): LayoutItem[] {
  const out: LayoutItem[] = [];
  let current: GroupKey = { member: null, sheet: null, slide: null, page: null };
  const group = (locator: Locator) => {
    const next = keyOf(locator);
    if (!isEmptyKey(next) && !sameKey(next, current)) {
      out.push({ type: "group", key: next });
    }
    current = next;
  };
  let index = 0;
  while (index < blocks.length) {
    const block = blocks[index];
    if (block === undefined) {
      break;
    }
    const cell = isCell(block);
    if (block.kind.type === "table" || cell) {
      const start = cell ? index : index + 1;
      let end = start;
      while (end < blocks.length && isCell(blocks[end] as ContentBlock)) {
        end += 1;
      }
      group(block.locator);
      out.push(tableOf(cell ? null : block, blocks.slice(start, end)));
      index = end;
      continue;
    }
    group(block.locator);
    out.push({ type: "block", block });
    index += 1;
  }
  return out;
}

/** 定位信息的写法：单元格与行号优先，其次记录号、页、幻灯片；都没有时为空串。 */
export function locatorParts(locator: Locator): { cell: string | null; rest: string } {
  const parts: string[] = [];
  if (locator.line_start != null) {
    parts.push(
      locator.line_end != null && locator.line_end !== locator.line_start
        ? `L${locator.line_start}-${locator.line_end}`
        : `L${locator.line_start}`,
    );
  }
  const cell = locator.cell ?? null;
  if (cell === null && parts.length === 0) {
    if (locator.record != null) {
      parts.push(`#${locator.record}`);
    } else if (locator.page != null) {
      parts.push(`P${locator.page}`);
    } else if (locator.slide != null) {
      parts.push(`S${locator.slide}`);
    }
  }
  return { cell, rest: parts.join(" ") };
}
