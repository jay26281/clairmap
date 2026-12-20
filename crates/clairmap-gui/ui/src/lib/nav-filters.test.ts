// 资料列表看得见生效的导航条件（试用反馈 #272、#274）：只有导航条件（或批次）时也算“筛选了”，
// 筛空时写“没有符合筛选条件的资料”并给清除；导航收起后列表上方按 activeNavFilters 列出胶囊，可逐条去掉。
// REQ: SCH-004
import { describe, expect, it } from "vitest";

import { zhCN as messages } from "./messages/zh-CN";
import { activeNavFilters, listFiltered, NEW_LIST_FIELDS, removeNavFilter } from "./navigation";

describe("资料列表的筛选判定（#272）", () => {
  it("sch_004 只有导航条件或批次时也算筛选了", () => {
    expect(listFiltered({})).toBe(false);
    expect(listFiltered({ format_group: ["spreadsheet"] })).toBe(true);
    expect(listFiltered({ dir: "d1" })).toBe(true);
    expect(listFiltered({ tag: ["t1"] })).toBe(true);
    expect(listFiltered({ batch: "b1" })).toBe(true);
    expect(listFiltered({ entity_type: ["email"] })).toBe(true);
    expect(listFiltered({ format_group: [] })).toBe(false);
    expect(listFiltered({ kind: "note" })).toBe(true);
    expect(listFiltered({ name: "合同" })).toBe(true);
  });

  it("sch_004 生效条件的列表含全部导航字段，多选的每个取值一条", () => {
    const filters = {
      format_group: ["spreadsheet", "document"],
      dir: "d1",
      dir_direct: true,
      entity_category: ["credential"],
      entity_type: ["email"],
      tag: ["t1"],
      category: ["c1"],
      sensitivity: ["core"],
      batch: "b1",
    };
    const active = activeNavFilters(filters);
    expect(new Set(active.map((item) => item.field))).toEqual(new Set(NEW_LIST_FIELDS));
    expect(active.filter((item) => item.field === "format_group").map((item) => item.value)).toEqual(["spreadsheet", "document"]);
    expect(activeNavFilters({ batch: "b1", source: "x" })).toEqual([]);
  });

  it("sch_004 去掉目录时连只看本层一起去掉；多选的只去掉那一个取值", () => {
    const filters = { dir: "d1", dir_direct: true, format_group: ["spreadsheet", "document"], kind: "file" as const };
    const noDir = removeNavFilter(filters, { field: "dir", value: "d1" });
    expect(noDir.dir).toBeUndefined();
    expect(noDir.dir_direct).toBeUndefined();
    expect(noDir.kind).toBe("file");
    const oneFormat = removeNavFilter(filters, { field: "format_group", value: "spreadsheet" });
    expect(oneFormat.format_group).toEqual(["document"]);
    expect(oneFormat.dir).toBe("d1");
    const noFormat = removeNavFilter({ format_group: ["document"] }, { field: "format_group", value: "document" });
    expect(noFormat.format_group).toBeUndefined();
    expect(filters.dir).toBe("d1");
  });

  it("sch_004 种类胶囊“全部”改叫“全部种类”", () => {
    expect(messages["docs.kind.all"]).toBe("全部种类");
  });
});
