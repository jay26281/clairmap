// REQ: PRJ-005
import { describe, expect, it } from "vitest";

import type { ProjectDetail } from "./commands";
import { changesOf, formOf, missingRequired, promotes, splitList } from "./project-form";

const project: ProjectDetail = {
  id: "p1",
  company_name: "东岚国际机场有限公司",
  short_name: "东岚空港",
  project_name: "2026 渗透测试",
  uscc: null,
  period_start: "2026-12-01",
  status: "active",
  is_default: false,
  current: true,
  created_at: "2026-12-01T00:00:00Z",
  aliases: ["DLIA"],
  tags: ["民航", "等保三级"],
};

describe("project form", () => {
  it("round-trips without changes", () => {
    expect(changesOf(project, formOf(project))).toBeNull();
  });

  it("sends only changed fields; clearing an optional one sends empty text", () => {
    const form = formOf(project);
    form.project_name = "  2026 复测 ";
    form.period_start = "";
    form.uscc = "91440106Y1BKBFFW83";
    expect(changesOf(project, form)).toEqual({ project_name: "2026 复测", period_start: "", uscc: "91440106Y1BKBFFW83" });
  });

  it("diffs aliases and tags into add and remove lists", () => {
    const form = formOf(project);
    form.aliases = "DLIA，东岚空港";
    form.tags = "民航\n关基";
    expect(changesOf(project, form)).toEqual({ alias_add: ["东岚空港"], tag_add: ["关基"], tag_remove: ["等保三级"] });
  });

  it("treats aliases and tags the core left out as empty", () => {
    const bare: ProjectDetail = { ...project, aliases: undefined, tags: undefined };
    const form = formOf(bare);
    expect(form.aliases).toBe("");
    expect(changesOf(bare, form)).toBeNull();
    form.tags = "民航";
    expect(changesOf(bare, form)).toEqual({ tag_add: ["民航"] });
  });

  it("splits lists on commas, 顿号 and new lines, dropping blanks and repeats", () => {
    expect(splitList(" a、b，a\n\n c ,")).toEqual(["a", "b", "c"]);
  });

  it("requires both names, except a default project left unnamed; naming it promotes it", () => {
    const form = formOf(project);
    form.short_name = " ";
    expect(missingRequired(project, form)).toEqual(["short_name"]);

    const fallback: ProjectDetail = { ...project, is_default: true, company_name: null, short_name: null };
    const blank = formOf(fallback);
    expect(missingRequired(fallback, blank)).toEqual([]);
    expect(promotes(fallback, blank)).toBe(false);
    blank.company_name = "某公司";
    expect(missingRequired(fallback, blank)).toEqual(["short_name"]);
    blank.short_name = "某";
    expect(promotes(fallback, blank)).toBe(true);
  });
});
