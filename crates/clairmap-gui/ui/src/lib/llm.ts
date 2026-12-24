// 模型服务的显示与表单（gui.md 6.14 的“模型”、LLM-001、LLM-003、LLM-008）：档位、去向、速度、剩余时间的写法，
// 与“加一个模型配置”的参数整理。API Key 不经这里：它只在输入框里，提交时直接交给 callWithPassword（LLM-001、红线 8）。

import type { LlmCandidate, LlmConfigView, LlmJobResult, LlmJobView, LlmKind, LlmTemplateColumn, LlmTemplatePreviewResult, LlmTemplateSaveResult } from "./commands";
import { label, t } from "./i18n";

export interface TemplateSelection {
  target: { document: string; candidate: string; project?: string };
  data: LlmTemplatePreviewResult;
  selectedColumns: number[];
}

/** 只为当前资料的预览生成保存参数，连同预览范围提交字符串列号差量。 */
export function templateSaveParams(selection: TemplateSelection | null, document: string, project?: string) {
  if (!selection || selection.target.document !== document || selection.target.project !== project) {
    return null;
  }
  const { target, data, selectedColumns } = selection;
  const included = new Set(selectedColumns);
  return {
    ...target,
    if_columns: data.if_columns,
    keep_column: data.removed_columns.filter(({ column }) => included.has(column)).map(({ column }) => String(column)),
    drop_column: data.included_columns.filter(({ column }) => !included.has(column)).map(({ column }) => String(column)),
  };
}

/** 兼容还没有列明细的保存回执。 */
export function templateSaveNotice(result: LlmTemplateSaveResult): string {
  const { columns, changed, removed_columns = [], restored_columns = [] } = result;
  const messages = [t(changed ? "analysis.template.saved" : "analysis.template.same", { columns })];
  const columnList = (entries: LlmTemplateColumn[]) => entries.map((entry) =>
    t("analysis.template.column", { n: entry.column, type: label("llm.coltype", entry.label) })
  ).join("、");
  if (removed_columns.length > 0) {
    messages.push(t("analysis.template.removed", { columns: columnList(removed_columns) }));
  }
  if (restored_columns.length > 0) {
    messages.push(t("analysis.template.restored", { columns: columnList(restored_columns) }));
  }
  return messages.join(" ");
}

/** 档位：能力档加资源级，如“2B 档”；没测过、也没手动指定时为空。 */
export function tierText(config: Pick<LlmConfigView, "tier" | "resource_level">): string {
  if (config.tier === undefined || config.tier === null) {
    return "";
  }
  return `${config.tier}${config.resource_level ?? ""} 档`;
}

/** 本机之外的去向都要带出机标记（gui.md 8.3）。 */
export function leavesMachine(kind: LlmKind): boolean {
  return kind !== "local";
}

/** 生成速度：每秒多少 token，保留一位小数；没测过时为空。 */
export function speedText(config: Pick<LlmConfigView, "speed">): string {
  const speed = config.speed;
  if (!speed) {
    return "";
  }
  return `${speed.generate_tps.toFixed(1)} tok/s`;
}

/** 剩余时间：秒数写成“约 3 分钟”“约 1 小时 20 分”；不足一分钟写“不到 1 分钟”。 */
export function etaText(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined) {
    return "";
  }
  if (seconds < 60) {
    return "不到 1 分钟";
  }
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) {
    return `约 ${minutes} 分钟`;
  }
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest === 0 ? `约 ${hours} 小时` : `约 ${hours} 小时 ${rest} 分`;
}

/** 已用时间：12 秒、3 分 05 秒。 */
export function elapsedText(seconds: number): string {
  if (seconds < 60) {
    return `${seconds} 秒`;
  }
  return `${Math.floor(seconds / 60)} 分 ${String(seconds % 60).padStart(2, "0")} 秒`;
}

/**
 * 队列的总进度：没结束的任务里已做完的块与总块数。只有正在处理的任务算已做的块：暂停后回到排队的任务
 * 恢复时从第 0 块重做（llm.md 第 114 行），按 0 计，和核心估时“按 M 块全算”同一口径，恢复后进度不会往回退。
 */
export function queueProgress(jobs: LlmJobView[]): { active: number; done: number; total: number } {
  const open = jobs.filter((job) => job.state === "queued" || job.state === "running" || job.state === "paused");
  return {
    active: open.length,
    done: open.reduce((sum, job) => sum + (job.state === "running" ? job.chunks_done : 0), 0),
    total: open.reduce((sum, job) => sum + job.chunks_total, 0),
  };
}

/** 上次做了的块数：做过几块又回到排队的任务（暂停，或没等到发送许可）给出 N，否则为空。这些块要重做。 */
export function pausedChunks(job: LlmJobView): number | null {
  return (job.state === "queued" || job.state === "paused") && job.chunks_done > 0 ? job.chunks_done : null;
}

export interface RunCounts {
  done: number;
  failed: number;
  /** 只判好一部分的命中判断，合计判了几处、几处没判成。 */
  partial: number;
  partialJudged: number;
  partialMissed: number;
  /** 命中判断以外的任务：通过落地核对的候选数。 */
  accepted: number;
  /** 命中判断的任务数与三种结论的条数。 */
  judged: number;
  judgedTrue: number;
  judgedFalse: number;
  uncertain: number;
}

/**
 * 一次 llm.run 的完成计数。只有状态是 done 的任务算完成：失败的、只判好一部分的单独计，退回排队的与已取消的都不算。
 * 命中判断的“通过”是判为真，和其他任务的“通过落地核对”不是一回事，分开加。
 */
export function runCounts(results: LlmJobResult[]): RunCounts {
  const done = results.filter((result) => result.job.state === "done");
  const partial = results.filter((result) => result.job.state === "partial");
  // 部分完成的里面判好的也已生效，三种结论一起数。
  const judged = [...done.filter((result) => result.job.task === "hit_judge"), ...partial];
  const sum = (list: LlmJobResult[], pick: (result: LlmJobResult) => number): number => list.reduce((total, result) => total + pick(result), 0);
  return {
    done: done.length,
    failed: results.filter((result) => result.job.state === "failed").length,
    partial: partial.length,
    partialJudged: sum(partial, (result) => result.job.gaps?.judged ?? 0),
    partialMissed: sum(partial, (result) => result.job.gaps?.unjudged ?? 0),
    accepted: sum(done.filter((result) => result.job.task !== "hit_judge"), (result) => result.accepted),
    judged: judged.length,
    judgedTrue: sum(judged, (result) => result.accepted),
    judgedFalse: sum(judged, (result) => result.rejected),
    uncertain: sum(judged, (result) => result.uncertain ?? 0),
  };
}

/** 表单里的值（都是输入框的文字）。 */
export interface ConfigForm {
  name: string;
  protocol: "openai" | "anthropic";
  base_url: string;
  model: string;
  /** 空串表示按地址推断。 */
  kind: "" | LlmKind;
  /** 空串表示由 llm test 探测；可写 2 或 2B。 */
  tier: string;
  default: boolean;
  replace: boolean;
}

export function emptyForm(): ConfigForm {
  return { name: "", protocol: "openai", base_url: "", model: "", kind: "", tier: "", default: false, replace: false };
}

const NAME = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;
const TIER = /^[0-4][ABCabc]?$/;

/** 表单校验：返回第一个问题的文案键，没有问题时为 null。核心还会再校验一遍。 */
export function formProblem(form: ConfigForm): "llm.form.bad.name" | "llm.form.bad.url" | "llm.form.bad.model" | "llm.form.bad.tier" | null {
  if (!NAME.test(form.name.trim())) {
    return "llm.form.bad.name";
  }
  if (!/^https?:\/\/\S+$/i.test(form.base_url.trim())) {
    return "llm.form.bad.url";
  }
  if (form.model.trim() === "") {
    return "llm.form.bad.model";
  }
  if (form.tier.trim() !== "" && !TIER.test(form.tier.trim())) {
    return "llm.form.bad.tier";
  }
  return null;
}

/** `llm config-add` 的参数。withKey 为真时只带 api_key_stdin 开关，Key 本身经 callWithPassword 另行交给 Rust 一侧。 */
export function configAddParams(form: ConfigForm, withKey: boolean): Record<string, unknown> {
  const params: Record<string, unknown> = {
    name: form.name.trim(),
    protocol: form.protocol,
    base_url: form.base_url.trim(),
    model: form.model.trim(),
    default: form.default,
    replace: form.replace,
  };
  if (form.kind !== "") {
    params.kind = form.kind;
  }
  const tier = form.tier.trim().toUpperCase();
  if (tier !== "") {
    // 只有能力档时按整数给（兼容第一包），带资源级时给字符串。
    params.tier = /^[0-4]$/.test(tier) ? Number(tier) : tier;
  }
  if (withKey) {
    params.api_key_stdin = true;
  }
  return params;
}

const KIND_ORDER = ["classification", "column", "entity", "relation", "hit_judgement"];

/** 候选按种类分组（分类、列、实体、关系、命中判断，其余排在后面）；组内保持核心给的先后。 */
export function candidateGroups(candidates: readonly LlmCandidate[]): { key: string; items: LlmCandidate[] }[] {
  const groups = new Map<string, LlmCandidate[]>();
  for (const candidate of candidates) {
    const list = groups.get(candidate.kind);
    if (list) {
      list.push(candidate);
    } else {
      groups.set(candidate.kind, [candidate]);
    }
  }
  const rank = (key: string): number => {
    const index = KIND_ORDER.indexOf(key);
    return index === -1 ? KIND_ORDER.length : index;
  };
  return [...groups.entries()]
    .map(([key, items]) => ({ key, items }))
    .sort((a, b) => rank(a.key) - rank(b.key) || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
}

/**
 * 候选的原文位置（块内的字符偏移与长度，按 Unicode 标量值计）换成阅读器用的 UTF-8 字节区间。
 * 超出块文本时截到文本末尾；区间为空时返回 null。
 */
export function charSpanToBytes(text: string, offset: number, length: number): { start: number; end: number } | null {
  let chars = 0;
  let bytes = 0;
  let start = -1;
  const end = offset + length;
  for (const char of text) {
    if (chars === offset) {
      start = bytes;
    }
    if (chars === end) {
      break;
    }
    const code = char.codePointAt(0) ?? 0;
    bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    chars += 1;
  }
  if (start === -1) {
    return null;
  }
  return bytes > start ? { start, end: bytes } : null;
}
