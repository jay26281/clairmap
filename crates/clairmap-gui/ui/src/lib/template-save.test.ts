import { expect, test } from "vitest";
import { selectedTemplateColumns } from "./llm";

// REQ: LLM-006
test("勾回已撤销的列和取消原来选中的列，参数都是字符串列号", () => {
  const preview = {
    columns: 2,
    included_columns: [{ column: 2, label: "url" }, { column: 5, label: "department" }],
    removed_columns: [{ column: 4, label: "person" }],
  };
  expect(selectedTemplateColumns(preview, [2, 5])).toEqual({ keep_column: [], drop_column: [] });
  expect(selectedTemplateColumns(preview, [4, 5, 99])).toEqual({ keep_column: ["4"], drop_column: ["2"] });
  expect(selectedTemplateColumns({ ...preview, removed_columns: [] }, [5])).toEqual({ keep_column: [], drop_column: ["2"] });
});
