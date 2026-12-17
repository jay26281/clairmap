// 当前打开的文档的提及（gui.md 第 6.5 节）：检视器“本文的实体”“命中的规则”与阅读器的提及叠加层共用这一份。
//
// 提及列表（mention.list）不带位置，叠加层要的块 ID 与区间逐条用 mention.show 取，在后台进行、有上限；
// 取到多少画多少。遮挡模式开着时核心给的原文已是占位，叠加层按区间画，不依赖原文。

import type { MentionDetail, MentionList, MentionRow } from "./commands";
import { bandOf, type ConfidenceBand, type ConfidenceEvidence } from "./confidence";
import { readOrder, REST } from "./read-order";
import { available, callPage, withProject } from "./state.svelte";

/** 一份文档最多列出多少条提及（mention.list 的上限）。 */
export const LIST_CAP = 1000;
/** 最多为多少条提及取位置（叠加层）。 */
export const LOCATE_CAP = 400;
/**
 * 同时取几条位置。桌面后端每次调用现建引擎、并发读不提速（BUG-14）：本机实测大表上单条 mention.show 0.24–0.45 秒，
 * 2 路并发两条 0.62 秒，6 路并发六条 3.15 秒（每条都拖到 3 秒）。并发多了总量不快，离开资料页时还留下一批要跑几秒的调用，
 * 和实体列表、检索抢核心（BUG-10），所以只开 2 路。
 */
const PARALLEL = 2;

export type Located = MentionDetail["mention"];

/** 检视器里点中的东西：一类实体、一个值、一条规则或一处提及。阅读器高亮它在本文的全部位置。 */
export type Focus =
  | { kind: "type"; type: string }
  | { kind: "value"; type: string; value: string }
  | { kind: "rule"; rule: string }
  | { kind: "mention"; id: string };

export const mentions = $state({
  doc: null as string | null,
  rows: [] as MentionRow[],
  located: {} as Record<string, Located>,
  /** 多信号置信度的明细，与位置一起逐条取到；旧结果没有。 */
  evidence: {} as Record<string, ConfidenceEvidence>,
  /** “本文的实体”的档位筛选：null 为全部，"none" 为没有置信度明细的。 */
  band: null as ConfidenceBand | "none" | null,
  locating: false,
  truncated: false,
  loading: false,
  masked: false,
  error: null as { code: string; message: string; hint?: string } | null,
  /** 叠加层开关（阅读器工具栏）。 */
  overlay: true,
  focus: null as Focus | null,
  /** 每点一次同一个焦点加一，阅读器据此跳到下一处。 */
  step: 0,
});

let generation = 0;

/** 能不能列提及（能力发现）。 */
export function mentionsAvailable(): boolean {
  return available("mention.list");
}

/**
 * 离开资料页时调用（BUG-10）：作废进行中的取数，已经发出的那几条回来后丢掉，不再发下一条 mention.show。
 * 不然叠加层的逐条定位在别的页面上还要跑几分钟，和实体列表、检索抢核心。回到资料页时按选中的文档重新取。
 */
export function cancelMentions(): void {
  generation += 1;
  mentions.doc = null;
  mentions.loading = false;
  mentions.locating = false;
}

/** 换文档时调用：清空并重新取。 */
export async function loadMentions(doc: string | null): Promise<void> {
  generation += 1;
  const mine = generation;
  mentions.doc = doc;
  mentions.rows = [];
  mentions.located = {};
  mentions.evidence = {};
  mentions.band = null;
  mentions.truncated = false;
  mentions.error = null;
  mentions.focus = null;
  mentions.step = 0;
  if (doc === null || !mentionsAvailable()) {
    return;
  }
  mentions.loading = true;
  // 排在阅读器的首屏正文后面（BUG-14）：等的期间换了文档或离开资料页就不再发。
  const outcome = await readOrder.run(REST, () => mine === generation, () =>
    callPage<MentionList>("mention.list", withProject({ doc, limit: LIST_CAP })),
  );
  if (mine !== generation || outcome === null) {
    return;
  }
  mentions.loading = false;
  if (!outcome.data) {
    mentions.error = outcome.error ?? null;
    return;
  }
  mentions.rows = outcome.data.items.filter((row) => !row.retired);
  mentions.masked = outcome.data.masked;
  mentions.truncated = Boolean(outcome.data.next_cursor);
  if (available("mention.show")) {
    await locate(mine);
  }
}

async function locate(mine: number): Promise<void> {
  const queue = mentions.rows.slice(0, LOCATE_CAP).map((row) => row.id);
  mentions.locating = true;
  const batch: Record<string, Located> = {};
  const evidence: Record<string, ConfidenceEvidence> = {};
  let pending = 0;
  const flush = (): void => {
    if (mine === generation && pending > 0) {
      mentions.located = { ...mentions.located, ...batch };
      mentions.evidence = { ...mentions.evidence, ...evidence };
      pending = 0;
    }
  };
  const worker = async (): Promise<void> => {
    for (let id = queue.shift(); id !== undefined; id = queue.shift()) {
      const outcome = await callPage<MentionDetail>("mention.show", withProject({ id }));
      if (mine !== generation) {
        return;
      }
      if (outcome.data) {
        batch[id] = outcome.data.mention;
        if (outcome.data.confidence_evidence) {
          evidence[id] = outcome.data.confidence_evidence;
        }
        pending += 1;
        if (pending >= 40) {
          flush();
        }
      }
    }
  };
  await Promise.all(Array.from({ length: PARALLEL }, worker));
  flush();
  if (mine === generation) {
    mentions.locating = false;
  }
}

/** 提及是否在焦点里。 */
export function inFocus(row: MentionRow, focus: Focus | null, value: (row: MentionRow) => string): boolean {
  if (focus === null) {
    return false;
  }
  switch (focus.kind) {
    case "type":
      return row.type === focus.type;
    case "value":
      return row.type === focus.type && value(row) === focus.value;
    case "rule":
      return row.rule === focus.rule;
    case "mention":
      return row.id === focus.id;
  }
}

function sameFocus(a: Focus | null, b: Focus): boolean {
  return a !== null && JSON.stringify(a) === JSON.stringify(b);
}

/** 点中一项：再点同一项跳到下一处。 */
export function setFocus(focus: Focus): void {
  if (sameFocus(mentions.focus, focus)) {
    mentions.step += 1;
  } else {
    mentions.focus = focus;
    mentions.step = 0;
  }
  mentions.overlay = true;
}

export function clearFocus(): void {
  mentions.focus = null;
  mentions.step = 0;
}

/** 一条提及的档位：只认核心给的明细；没有明细（旧结果或还没读到）时为 null。 */
export function mentionBand(row: MentionRow): ConfidenceBand | null {
  return bandOf(mentions.evidence[row.id]);
}

/** 按“本文的实体”的档位筛选后的提及。 */
export function bandRows(): MentionRow[] {
  const band = mentions.band;
  if (band === null) {
    return mentions.rows;
  }
  return mentions.rows.filter((row) => (mentionBand(row) ?? "none") === band);
}
