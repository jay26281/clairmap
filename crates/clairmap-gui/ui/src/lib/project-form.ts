// 项目设置的“基本属性”表单（gui.md 第 6.13 节，PRJ-005）：表单的值与 `project set` 参数之间的换算。
// 只发生了变化的字段才进参数；可选字段清空即发空文本（核心按“清除”处理）；别名与标签按增删发。

import type { ProjectDetail } from "./commands";

export const TEXT_FIELDS = [
  "company_name",
  "short_name",
  "project_name",
  "english_name",
  "uscc",
  "project_type",
  "period_start",
  "period_end",
  "authorization",
  "remark",
] as const;

export type TextField = (typeof TEXT_FIELDS)[number];

/** 必填（核心不接受清除）：公司全称与简称；默认项目填上这两项即转为正式项目。 */
export const REQUIRED: readonly TextField[] = ["company_name", "short_name"];

export type ProjectForm = Record<TextField, string> & { aliases: string; tags: string };

/** 列表字段在表单里写成一行，用中英文逗号、顿号或换行分隔。 */
export function splitList(text: string): string[] {
  const seen = new Set<string>();
  for (const item of text.split(/[,，、\n]/)) {
    const trimmed = item.trim();
    if (trimmed !== "") {
      seen.add(trimmed);
    }
  }
  return [...seen];
}

export function formOf(project: ProjectDetail): ProjectForm {
  const form = { aliases: (project.aliases ?? []).join("、"), tags: (project.tags ?? []).join("、") } as ProjectForm;
  for (const field of TEXT_FIELDS) {
    form[field] = project[field] ?? "";
  }
  return form;
}

/** 表单相对项目原值的变化，写成 `project set` 的参数（不含 project）；没有变化时返回 null。 */
export function changesOf(project: ProjectDetail, form: ProjectForm): Record<string, unknown> | null {
  const params: Record<string, unknown> = {};
  for (const field of TEXT_FIELDS) {
    const next = form[field].trim();
    if (next !== (project[field] ?? "").trim()) {
      params[field] = next;
    }
  }
  const lists = [
    ["aliases", "alias_add", "alias_remove"],
    ["tags", "tag_add", "tag_remove"],
  ] as const;
  for (const [key, add, remove] of lists) {
    const before = project[key] ?? [];
    const after = splitList(form[key]);
    const added = after.filter((item) => !before.includes(item));
    const removed = before.filter((item) => !after.includes(item));
    if (added.length > 0) {
      params[add] = added;
    }
    if (removed.length > 0) {
      params[remove] = removed;
    }
  }
  return Object.keys(params).length > 0 ? params : null;
}

/** 必填项留空：默认项目可以两项都空（还没转正），一旦填了其中一项就两项都要填。 */
export function missingRequired(project: ProjectDetail, form: ProjectForm): TextField[] {
  const empty = REQUIRED.filter((field) => form[field].trim() === "");
  if (project.is_default && empty.length === REQUIRED.length) {
    return [];
  }
  return empty;
}

/** 这次保存会不会把默认项目转为正式项目。 */
export function promotes(project: ProjectDetail, form: ProjectForm): boolean {
  return project.is_default && REQUIRED.every((field) => form[field].trim() !== "");
}
