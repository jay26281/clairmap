import { expect, test } from "vitest";
import { selectedTemplateColumns } from "./llm";

// REQ: LLM-006
test("只加回当前预览里勾选的列，参数用注册表约定的字符串列号", () => {
  const removed = [{ column: 2, label: "url" }, { column: 4, label: "person" }];
  expect(selectedTemplateColumns(removed, [])).toEqual([]);
  expect(selectedTemplateColumns(removed, [4, 5])).toEqual(["4"]);
  expect(selectedTemplateColumns(removed, [4, 2])).toEqual(["2", "4"]);
});
