import { expect, test } from "vitest";
import { templateSaveNotice, templateSaveParams, type TemplateSelection } from "./llm";

// REQ: LLM-006
test("勾回或取消列时，字符串列号差量和范围一起提交", () => {
  const selection: TemplateSelection = {
    target: { document: "doc", candidate: "candidate", project: "project" },
    data: {
      columns: 2,
      included_columns: [{ column: 2, label: "url" }, { column: 5, label: "department" }],
      removed_columns: [{ column: 4, label: "person" }],
      if_columns: "preview-scope",
    },
    selectedColumns: [2, 5],
  };
  const save = () => templateSaveParams(selection, "doc", "project");
  expect(save()).toEqual({ ...selection.target, if_columns: "preview-scope", keep_column: [], drop_column: [] });
  selection.selectedColumns = [4, 5, 99];
  expect(save()).toEqual({ ...selection.target, if_columns: "preview-scope", keep_column: ["4"], drop_column: ["2"] });
});

// REQ: LLM-006
test("预览清空或切换资料后无法提交旧勾选，重新预览使用新的范围", () => {
  const target = { document: "doc", candidate: "department", project: "project" };
  const department = { column: 5, label: "department" };
  const person = { column: 4, label: "person" };
  let preview: TemplateSelection | null = {
    target,
    data: { columns: 2, included_columns: [person, department], removed_columns: [], if_columns: "before" },
    selectedColumns: [4, 5],
  };
  const save = () => templateSaveParams(preview, "doc", "project");
  expect(save()).toMatchObject({ if_columns: "before", keep_column: [], drop_column: [] });
  expect(templateSaveParams(preview, "other-doc", "project")).toBeNull();
  expect(templateSaveParams(preview, "doc", "other-project")).toBeNull();
  preview = null;
  expect(save()).toBeNull();
  preview = {
    target,
    data: { columns: 1, included_columns: [department], removed_columns: [person], if_columns: "after" },
    selectedColumns: [5],
  };
  expect(save()).toMatchObject({ if_columns: "after", keep_column: [], drop_column: [] });
});

// REQ: LLM-006
test("保存提示列出去掉和加回的列，也接受没有列明细的旧回执", () => {
  expect(templateSaveNotice({ columns: 3, changed: true })).toBe("已保存为模板：3 列。");
  const notice = templateSaveNotice({
    columns: 3,
    changed: true,
    removed_columns: [{ column: 2, label: "url" }],
    restored_columns: [{ column: 4, label: "person" }],
  });
  expect(notice).toContain("去掉了：第 2 列（网址）。");
  expect(notice).toContain("加回了：第 4 列（人员）。");
});
