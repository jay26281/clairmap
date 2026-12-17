// 置信度档位与主要信号（ADR-0051 D173，structured-extraction.md“多信号置信度”）：靠档位一眼看出信息的价值，
// 不靠人工逐条确认。
// - 提及：档位只认核心给的 `confidence_evidence.band`，前端不自己算；旧结果没有明细时不分档，照常显示，不报错。
// - 实体：核心只给数值 `confidence`，档位由前端按 `BAND_THRESHOLDS` 算（协调方定）；主要信号取支撑它的最强那条提及的明细。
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
  "validator_passed",
  "validator_not_configured",
  "validator_skipped",
  "rule_context",
  "ocr_confidence",
  "stored_score",
  "record_structure",
  "legacy_sibling_binding",
  "unique_record_roles",
  "column_model",
] as const;
export type ConfidenceSignal = (typeof CONFIDENCE_SIGNALS)[number];

/**
 * 评分版本（v1、v2……）只用于说明，界面不按版本分支：各版的信号都按名字显示，
 * 认不出的信号名显示原名（`label()` 的兜底），不报错。
 */
export interface ConfidenceEvidence {
  version: number;
  prior: number;
  band: ConfidenceBand;
  /** 信号名按已知的列表收窄类型，运行时也可能是新版本才有的名字。 */
  contributions: { signal: ConfidenceSignal | (string & {}); delta: number }[];
  example_capped: boolean;
}

export const BANDS: readonly ConfidenceBand[] = ["high", "medium", "low"];

/**
 * 档位的分界，全前端只写在这一处：ADR-0051 与 docs/specs/structured-extraction.md“多信号置信度”的建议分档，
 * 高 `score ≥ 0.80`，中 `0.50 ≤ score < 0.80`，低 `score < 0.50`。只用于实体（核心不给实体的档位）。
 */
export const BAND_THRESHOLDS = { high: 0.8, medium: 0.5 } as const;

/**
 * 置信度数值的显示（docs/specs/structured-extraction.md“多信号置信度”）：默认四舍五入到三位小数；
 * 若显示的数字会越过档位线（换档），逐位增加精度，停在能保留原档位的最少位数。例：0.7991 → 0.799，0.7999 → 0.7999，
 * 0.8 → 0.800，0.4999 → 0.4999。档位一律按原值判，不按显示值判。
 */
export function confidenceText(score: number): string {
  const band = bandOfScore(score);
  for (let digits = 3; digits <= 12; digits += 1) {
    const text = score.toFixed(digits);
    if (bandOfScore(Number(text)) === band) {
      return text;
    }
  }
  return String(score);
}

/** 实体的档位：按 `BAND_THRESHOLDS` 从分数算。 */
export function bandOfScore(score: number): ConfidenceBand {
  return score >= BAND_THRESHOLDS.high ? "high" : score >= BAND_THRESHOLDS.medium ? "medium" : "low";
}

/** 关系的档位：有核心给的明细用明细（#87 起），没有按阈值从分数算（与实体相同）。 */
export function relationBand(score: number, evidence?: ConfidenceEvidence | null): ConfidenceBand {
  return evidence?.band ?? bandOfScore(score);
}

/** 旧结果只有历史分数：核心的解释里只有 `stored_score` 一项，没有逐项信号。 */
export function onlyStoredScore(evidence: ConfidenceEvidence | null | undefined): boolean {
  return !!evidence && evidence.contributions.length > 0 && evidence.contributions.every((entry) => entry.signal === "stored_score");
}

/** 提及的档位：只认核心给的明细；没有明细（旧结果或还没读到）时为 null，不自己算。 */
export function bandOf(evidence?: ConfidenceEvidence | null): ConfidenceBand | null {
  return evidence?.band ?? null;
}

/** 撑起（或压低）分数的主要信号：按贡献绝对值从大到小，取前 `limit` 个；贡献为 0 的不列。 */
export function topSignals(evidence: ConfidenceEvidence | null | undefined, limit = 3): { signal: string; delta: number }[] {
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

/** 为实体找主要信号时最多看几条证据提及（一次打开详情的上限）。 */
export const STRONGEST_LOOKUPS = 5;

/**
 * 实体的主要信号（协调方定）：只在打开实体详情时，取支撑它的置信度最高的那条证据提及的明细。
 * 证据本身不带分数，实体的分数就是证据里最高的那条：按证据顺序取明细，遇到分数等于实体分数的就停（通常第一条就是），
 * 至多 `STRONGEST_LOOKUPS` 条。那条没有明细（旧结果）时返回 null：只显示档位，不显示信号。
 * `alive()` 为假（详情页已关）时不再取下一条（BUG-10）。
 */
export async function strongestEvidence(
  entityScore: number,
  mentionIds: readonly string[],
  show: (id: string) => Promise<{ confidence: number; evidence?: ConfidenceEvidence } | null>,
  alive: () => boolean = () => true,
): Promise<ConfidenceEvidence | null> {
  let best: { confidence: number; evidence?: ConfidenceEvidence } | null = null;
  for (const id of [...new Set(mentionIds)].slice(0, STRONGEST_LOOKUPS)) {
    if (!alive()) {
      return null;
    }
    const found = await show(id);
    if (!found) {
      continue;
    }
    if (best === null || found.confidence > best.confidence) {
      best = found;
    }
    if (found.confidence >= entityScore - 1e-6) {
      break;
    }
  }
  return best?.evidence ?? null;
}
