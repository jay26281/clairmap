// 人工处理过的实体因重新解析、重抽失效（gui.md 第 6.16 节，command-api.md 的 `registered_loss`）：契约形状与界面要的换算。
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
  /** 事前的名单里按只做这一份算。 */
  impact: "retired" | "possible" | "partial";
  /** 和名单里其余资料一起做时的影响；与只做这一份相同则没有。 */
  together?: "retired" | "possible" | "partial";
  documents: string[];
  needs_ocr?: boolean;
  /** 可能失效的：要等模型重跑完才认得出来。 */
  needs_model?: boolean;
  /** 现在就没显示，恢复规则以后重抽能找回，重新解析以后就不能了。 */
  dormant?: boolean;
  /** 编号按值固定、只确认或驳回过，多半会自动接上：名单里只给个数，能展开。 */
  returns?: boolean;
  /** 做完人还在，但这些决定没了。 */
  lost?: ("state" | "merge" | "alias_added" | "alias_removed" | "selection")[];
  next?: RegisteredNext[];
}

/** 选定过候选、没有对应实体的一处文字。 */
export interface SelectedText {
  mention_id: string;
  document_id: string;
  /** 资料里的文字，不可信，只经 SafeText 显示。 */
  text?: string;
}

export interface HeldDocument {
  document_id: string;
  name?: string;
  /** 要改成的读法（D201）；确认时照样带回去。 */
  read_as?: ReadAs;
  entities: RegisteredImpact[];
  selections?: SelectedText[];
  omitted?: number;
  /** 只做这一份的代号；现在不能确认的没有。 */
  confirmation?: string;
}

export interface RegisteredHold {
  reason: "registered_entities" | "ocr_unavailable";
  documents: number;
  entities: number;
  /** 全部一起做会整个失效的个数。 */
  retired?: number;
  /** 全部一起做可能失效的个数。 */
  possible?: number;
  items: HeldDocument[];
  omitted?: number;
  /** 整张名单一起做的代号：确认时带回去，名单变过核心就不做、重新列出来。只能逐份做的没有。 */
  confirmation?: string;
  /** 代号只管其中这么多份；管全部时没有。 */
  confirmation_documents?: number;
}

export interface RegisteredLoss {
  total: number;
  entities: RegisteredImpact[];
  /** 不管用了的候选选择。 */
  selections?: SelectedText[];
  omitted?: number;
  /** 写过“可能失效”、重新认出来以后还在的个数。 */
  kept?: number;
  /** 所在项目：照抄的命令带上它。 */
  project?: string;
  held?: RegisteredHold;
}

function record(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null ? (value as Record<string, unknown>) : null;
}

/**
 * 命令结果里的 `registered_loss`：命令自己的，或导入、填口令接着解析的那一份。没有时为 null。
 * 核心不输出空的字段（没有人失效时没有 `entities`），在这里补成空的；别处一律用这里换算过的，不直接读结果。
 */
export function lossOf(data: unknown): RegisteredLoss | null {
  const root = record(data);
  const found = [root, record(root?.parse), record(root?.pipeline)].map((part) => record(part?.registered_loss)).find((loss) => loss);
  return found ? { ...(found as unknown as RegisteredLoss), entities: (found.entities as RegisteredImpact[] | undefined) ?? [] } : null;
}

export function hasLoss(loss: RegisteredLoss | null | undefined): boolean {
  return !!loss && (loss.total > 0 || (loss.selections?.length ?? 0) > 0);
}

/** 几次后台推进各弄没几个：还没看过的并在一起，后来的不顶掉先来的。 */
export function mergeLoss(before: RegisteredLoss | null, next: RegisteredLoss): RegisteredLoss {
  if (!before) {
    return next;
  }
  return {
    total: before.total + next.total,
    entities: [...before.entities, ...next.entities],
    selections: [...(before.selections ?? []), ...(next.selections ?? [])],
    omitted: (before.omitted ?? 0) + (next.omitted ?? 0),
    kept: (before.kept ?? 0) + (next.kept ?? 0),
    ...(next.project ?? before.project ? { project: next.project ?? before.project } : {}),
    ...(next.held ?? before.held ? { held: next.held ?? before.held } : {}),
  };
}

/**
 * 名单里的一份新增、换成新列出来的，或做完了拿掉（`next` 为空）。其余几份留着；整批的个数与代号按旧名单算的，不再给。
 * 一份都不剩时为 undefined。
 */
export function replaceHeld(held: RegisteredHold, document: string, next?: HeldDocument): RegisteredHold | undefined {
  const items = held.items.flatMap((item) => (item.document_id === document ? (next ? [next] : []) : [item]));
  if (next && !held.items.some((item) => item.document_id === document)) {
    items.push(next);
  }
  const documents = held.documents - (held.items.length - items.length);
  if (documents <= 0) {
    return undefined;
  }
  const listed = new Set(items.flatMap((item) => item.entities.map((impact) => impact.entity_id))).size;
  const partly = (held.omitted ?? 0) > 0 || items.some((item) => (item.omitted ?? 0) > 0);
  return {
    reason: held.reason,
    documents,
    entities: partly ? held.entities : listed,
    items: items.map((item) => ({ ...item, entities: item.entities.map(({ together: _, ...impact }) => impact) })),
    ...(held.omitted ? { omitted: held.omitted } : {}),
  };
}

/**
 * 一条命令的结果之后，留着没做的名单是什么。结果里没写的不等于没有了：后台推进、逐份确认都只说自己那一段。
 * 单份重新解析只换它自己那一份；批量的给的是整张新名单。
 */
export function heldAfter(before: RegisteredHold | undefined, next: RegisteredHold | undefined, single: boolean): RegisteredHold | undefined {
  if (!next || !before) {
    return next ?? before;
  }
  const item = next.items[0];
  if (single && item) {
    return replaceHeld(before, item.document_id, item);
  }
  return next;
}

/** 接回一处登记要照抄的命令；桌面还没有登记的入口。 */
export function nextCommands(impact: RegisteredImpact, next: RegisteredNext, project?: string): string[] {
  const at = project ? ` --project ${project}` : "";
  const doc = next.document_id ?? "";
  const merge = impact.impact === "partial" ? [`clairmap entity merge ${impact.entity_id} <新登记的实体 ID>${at}`] : [];
  switch (next.action) {
    case "reextract":
    case "unrecognized":
      return [`clairmap extract run --doc ${doc}${at}`];
    case "register":
      return [`clairmap entity create ${next.mention_id ?? ""}${at}`, ...merge];
    case "enable_ocr":
      return ["clairmap config set ocr.enabled true", `clairmap parse run --ocr-pending${at}`, `clairmap mention list --doc ${doc}${at}`];
    case "find":
      return [`clairmap mention list --doc ${doc}${at}`, `clairmap entity create <提及 ID>${at}`, ...merge];
    default:
      return [];
  }
}
