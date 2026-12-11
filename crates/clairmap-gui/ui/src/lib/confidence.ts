// 提及的置信度档位与主要信号（ADR-0051 D173，structured-extraction.md“多信号置信度”）：靠档位一眼看出信息的价值，
// 不靠人工逐条确认。档位以核心给的 `confidence_evidence.band` 为准；旧结果没有证据明细时按建议阈值从 `confidence` 算
// （高 ≥ 0.80，中 0.50–0.80，低 < 0.50），照常显示，不报错。
// 同一行或同一表单的证据：引擎在提及属性里写 `_record_group`（记录）、`_record_role`（这一格的角色）、
// `_record_label_block`（提供叶标签的格），以及 `hidden`（隐藏原因）。这里只做分组与取值，显示经 SafeText。

import type { AttributePair } from "./commands";

export type ConfidenceBand = "high" | "medium" | "low";

export const CONFIDENCE_SIGNALS = [
  "label_exact",
  "label_alias",
  "label_fuzzy",
  "model",
  "value_shape",
  "column_consistency",
  "record_role",
  "sheet_context",
  "hidden",
  "document_classification",
  "independent_exact_match",
] as const;
export type ConfidenceSignal = (typeof CONFIDENCE_SIGNALS)[number];

export interface ConfidenceEvidence {
  version: number;
  prior: number;
  band: ConfidenceBand;
  contributions: { signal: ConfidenceSignal; delta: number }[];
  example_capped: boolean;
}

export const BANDS: readonly ConfidenceBand[] = ["high", "medium", "low"];

/** 按建议阈值从分数算档位（旧结果没有证据明细时用）。 */
export function bandOfScore(score: number): ConfidenceBand {
  return score >= 0.8 ? "high" : score >= 0.5 ? "medium" : "low";
}

/** 档位：有证据明细用核心给的，没有就按阈值算。 */
export function bandOf(score: number, evidence?: ConfidenceEvidence | null): ConfidenceBand {
  return evidence?.band ?? bandOfScore(score);
}

/** 撑起（或压低）分数的主要信号：按贡献绝对值从大到小，取前 `limit` 个；贡献为 0 的不列。 */
export function topSignals(evidence: ConfidenceEvidence | null | undefined, limit = 3): { signal: ConfidenceSignal; delta: number }[] {
  if (!evidence) {
    return [];
  }
  return evidence.contributions
    .filter((entry) => entry.delta !== 0 && Number.isFinite(entry.delta))
    .sort((a, b) => Math.abs(b.delta) - Math.abs(a.delta))
    .slice(0, limit);
}

/** 同一记录的属性：引擎生成的记录分组、角色、标签格与隐藏原因。没有时为 null。 */
export interface RecordInfo {
  group: string | null;
  role: string | null;
  labelBlock: string | null;
  hidden: string | null;
}

export function recordInfo(attributes: readonly AttributePair[] | undefined): RecordInfo {
  const value = (name: string): string | null => attributes?.find((entry) => entry.name === name)?.value ?? null;
  return { group: value("_record_group"), role: value("_record_role"), labelBlock: value("_record_label_block"), hidden: value("hidden") };
}

/** 引擎内部属性：在属性列表里不再逐条原样列出（已换成档位、角色与“同一行”）。 */
export function internalAttribute(name: string): boolean {
  return name.startsWith("_record_");
}

/** 同一记录里的其他提及（不含自己），按角色排；记录分组相同即同一行或同一表单。 */
export function recordSiblings<T extends { id: string; attributes?: AttributePair[] }>(
  self: string,
  located: Readonly<Record<string, T>>,
): { id: string; role: string | null }[] {
  const group = recordInfo(located[self]?.attributes).group;
  if (group === null) {
    return [];
  }
  return Object.values(located)
    .filter((entry) => entry.id !== self && recordInfo(entry.attributes).group === group)
    .map((entry) => ({ id: entry.id, role: recordInfo(entry.attributes).role }))
    .sort((a, b) => (a.role ?? "").localeCompare(b.role ?? ""));
}
