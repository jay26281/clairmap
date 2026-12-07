import { describe, expect, it } from "vitest";

import type { ContentBlock } from "./commands";
import { GRID_MAX_COLUMNS, layout, locatorParts, type TableItem } from "./doc-layout";

function block(id: string, kind: ContentBlock["kind"], locator: ContentBlock["locator"] = {}, text = id): ContentBlock {
  return { id, kind, locator, origin: "native", text };
}

function cell(row: number, column: number, sheet = "Sheet1"): ContentBlock {
  return block(`c${row}_${column}`, { type: "table_cell", row, column }, { sheet });
}

describe("文档内容的排版", () => {
  // REQ: PRV-001
  it("prv_001_groups_follow_page_sheet_and_slide", () => {
    const items = layout([
      block("a", { type: "paragraph" }, { page: 1 }),
      block("b", { type: "paragraph" }, { page: 1 }),
      block("c", { type: "paragraph" }, { page: 2 }),
      block("d", { type: "paragraph" }, {}),
      block("e", { type: "paragraph" }, { slide: 3 }),
    ]);
    expect(items.map((item) => item.type)).toEqual([
      "group", "block", "block", "group", "block", "block", "group", "block",
    ]);
    expect(items[0]).toMatchObject({ type: "group", key: { page: 1 } });
    expect(items[3]).toMatchObject({ type: "group", key: { page: 2 } });
    expect(items[6]).toMatchObject({ type: "group", key: { slide: 3 } });
  });

  // REQ: PRV-001
  it("prv_001_table_cells_form_a_grid", () => {
    const items = layout([
      block("t", { type: "table", rows: 2, columns: 3 }, { sheet: "Sheet1" }),
      cell(0, 0), cell(0, 2), cell(1, 1),
      block("p", { type: "paragraph" }, { sheet: "Sheet1" }),
    ]);
    expect(items.map((item) => item.type)).toEqual(["group", "table", "block"]);
    const table = items[1] as TableItem;
    expect(table.table?.id).toBe("t");
    expect(table.columns).toBe(3);
    expect(table.rows.map((row) => row.map((entry) => entry?.block.id ?? null))).toEqual([
      ["c0_0", null, "c0_2"],
      [null, "c1_1", null],
    ]);
    expect(table.omitted).toBe(0);
  });

  // REQ: PRV-001
  it("prv_001_a_page_starting_with_cells_is_a_continued_table", () => {
    const items = layout([cell(7, 0), cell(7, 1), cell(8, 0)]);
    expect(items.map((item) => item.type)).toEqual(["group", "table"]);
    const table = items[1] as TableItem;
    expect(table.table).toBeNull();
    expect(table.firstRow).toBe(7);
    expect(table.rows.length).toBe(2);
  });

  it("超出列数上限的单元格只计数；没有单元格的表格是空网格", () => {
    const wide = layout([cell(0, 0), cell(0, GRID_MAX_COLUMNS + 5)])[1] as TableItem;
    expect(wide.columns).toBe(GRID_MAX_COLUMNS);
    expect(wide.omitted).toBe(1);
    const empty = layout([block("t", { type: "table", rows: 0, columns: 0 })])[0] as TableItem;
    expect(empty.rows).toEqual([]);
  });

  // REQ: PRV-001
  it("prv_001_locator_text_prefers_cell_and_lines", () => {
    expect(locatorParts({ line_start: 12, line_end: 18 })).toEqual({ cell: null, rest: "L12-18" });
    expect(locatorParts({ line_start: 5, line_end: 5 })).toEqual({ cell: null, rest: "L5" });
    expect(locatorParts({ cell: "B3", page: 2 })).toEqual({ cell: "B3", rest: "" });
    expect(locatorParts({ page: 4 })).toEqual({ cell: null, rest: "P4" });
    expect(locatorParts({ slide: 2 })).toEqual({ cell: null, rest: "S2" });
    expect(locatorParts({ record: 99 })).toEqual({ cell: null, rest: "#99" });
    expect(locatorParts({})).toEqual({ cell: null, rest: "" });
  });
});
