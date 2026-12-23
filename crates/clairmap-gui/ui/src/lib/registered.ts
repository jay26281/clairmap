// 人工登记的实体因重新解析、重抽失效（gui.md 第 6.16 节，command-api.md 的 `registered_loss`）：契约形状与界面要的换算。
// 判断都在核心：留下哪几份、会失效哪几个、怎么接回；界面只照着显示，不另算一套，也不代人确认。

import type { ReadAs } from "./commands";

export type RecoveryAction = "reextract" | "register" | "find" | "unrecognized" | "enable_ocr" | "automatic" | "source_removed";

export interface RegisteredNext {
  action: RecoveryAction;
  document_id?: string;
  mention_id?: string;
  /** 换了编号，按同样的文字找到了现在的那一处。 */
  moved?: boolean;
}

export interface RegisteredImpact {
  entity_id: string;
  /** 资料里的文字，不可信，只经 SafeText 显示。 */
  name?: string;
  state: string;
  impact: "retired" | "partial";
  documents: string[];
  needs_ocr?: boolean;
  next?: RegisteredNext[];
}

export interface HeldDocument {
  document_id: string;
  name?: string;
  /** 要改成的读法（D201）；确认时照样带回去。 */
  read_as?: ReadAs;
  entities: RegisteredImpact[];
  omitted?: number;
}

export interface RegisteredHold {
  reason: "registered_entities";
  documents: number;
  entities: number;
  items: HeldDocument[];
  omitted?: number;
  /** 名单代号：确认时带回去，名单变过核心就不做、重新列出来。 */
  confirmation?: string;
}

export interface RegisteredLoss {
  total: number;
  entities: RegisteredImpact[];
  omitted?: number;
  held?: RegisteredHold;
}

function record(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null ? (value as Record<string, unknown>) : null;
}

/** 命令结果里的 `registered_loss`：命令自己的，或导入、填口令接着解析的那一份。没有时为 null。 */
export function lossOf(data: unknown): RegisteredLoss | null {
  const root = record(data);
  const found = [root, record(root?.parse), record(root?.pipeline)].map((part) => record(part?.registered_loss)).find((loss) => loss);
  return found ? (found as unknown as RegisteredLoss) : null;
}

/** 几次后台推进各弄没几个：还没看过的并在一起，后来的不顶掉先来的。 */
export function mergeLoss(before: RegisteredLoss | null, next: RegisteredLoss): RegisteredLoss {
  if (!before) {
    return next;
  }
  return {
    total: before.total + next.total,
    entities: [...before.entities, ...next.entities],
    omitted: (before.omitted ?? 0) + (next.omitted ?? 0),
    ...(next.held ?? before.held ? { held: next.held ?? before.held } : {}),
  };
}

/** 接回一处登记要照抄的命令；桌面还没有登记的入口。 */
export function nextCommands(impact: RegisteredImpact, next: RegisteredNext): string[] {
  const doc = next.document_id ?? "";
  const merge = impact.impact === "partial" ? [`clairmap entity merge ${impact.entity_id} <新登记的实体 ID>`] : [];
  switch (next.action) {
    case "reextract":
    case "unrecognized":
      return [`clairmap extract run --doc ${doc}`];
    case "register":
      return [`clairmap entity create ${next.mention_id ?? ""}`, ...merge];
    case "enable_ocr":
      return ["clairmap config set ocr.enabled true", "clairmap parse run --ocr-pending", `clairmap mention list --doc ${doc}`];
    case "find":
      return [`clairmap mention list --doc ${doc}`, "clairmap entity create <提及 ID>", ...merge];
    default:
      return [];
  }
}
