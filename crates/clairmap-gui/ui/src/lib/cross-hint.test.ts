// 跨项目检索的一句提示（试用反馈 #130）：跨项目开关打开、结果里有别的项目的命中时，结果上方一行说明
// 打开它会切换项目、命令行的当前项目也跟着变；只有当前项目的命中时不出现，也不逐条重复。
// REQ: PRJ-010
import { describe, expect, it } from "vitest";

import type { SearchHit, SearchText } from "./commands";
import { zhCN } from "./messages/zh-CN";
import { crossProjectHint } from "./search-session";

const hit = (project: string): SearchHit => ({ project_id: project, document_id: "d1" }) as unknown as SearchHit;
const result = (scope: string, projects: string[]): SearchText => ({
  scope,
  hits: projects.map(hit),
  projects: [],
  not_visited_projects: 0,
  truncated: false,
});

describe("跨项目检索的提示（#130）", () => {
  it("prj_010 跨项目且有别的项目的命中时才提示", () => {
    expect(crossProjectHint(result("all", ["p-a", "p-b"]), "p-a")).toBe(true);
    expect(crossProjectHint(result("all", ["p-a", "p-a"]), "p-a")).toBe(false);
    expect(crossProjectHint(result("project", ["p-b"]), "p-a")).toBe(false);
    expect(crossProjectHint(result("all", []), "p-a")).toBe(false);
  });

  it("prj_010 提示的写法", () => {
    expect(zhCN["search.cross.hint"]).toBe("打开别的项目的结果会切换到该项目，命令行的当前项目也跟着变。");
  });
});
