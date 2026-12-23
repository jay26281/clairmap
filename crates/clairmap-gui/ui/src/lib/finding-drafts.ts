// 发现页的处置草稿与批量名单（gui.md 第 13.36 节）：单条与批量各用各的草稿，批量名单记下勾选时的样子。
// 这里只放不依赖界面状态的纯函数，页面（pages/Findings.svelte）调用它们，测试直接测它们。
import type {
  DecideAction,
  Disposition,
  DispositionReason,
  FindingFilters,
  FindingItem,
  FindingList,
  FindingShow,
  FindingState,
  FindingStats,
  Severity,
} from "./findings";
import type { LogEntry } from "./commands";
import type { MessageKey } from "./i18n";

/**
 * 批量名单里的一条：勾选时记下等级、标题、编号、状态与处置。名单不从当前这一页推出来，
 * 所以翻页、换页、重读之后不在本页的条目照样留在名单里（跨页批量照旧能发）。
 */
export interface PickedEntry {
  id: string;
  severity: Severity;
  title: string;
  state: FindingState;
  disposition?: { disposition: Disposition; reason?: DispositionReason };
  /** 勾选时已知的“上次处置之后新增的证据”条数（#308）。 */
  newEvidence?: number;
  /** 勾选后读到过状态或处置与勾选时不同（#303）；翻页后仍记得。 */
  changed?: boolean;
}

/** 一条发现在勾选这一刻的样子。 */
export function pickEntry(item: FindingItem): PickedEntry {
  return {
    id: item.id,
    severity: item.severity,
    title: item.title,
    state: item.state,
    ...(item.disposition ? { disposition: { ...item.disposition } } : {}),
    ...(item.new_evidence_since_decision ? { newEvidence: item.new_evidence_since_decision } : {}),
  };
}

/** 勾选或取消勾选一条。 */
export function togglePicked(list: readonly PickedEntry[], item: FindingItem): PickedEntry[] {
  return list.some((entry) => entry.id === item.id) ? list.filter((entry) => entry.id !== item.id) : [...list, pickEntry(item)];
}

/** 从名单里移除一条。 */
export function removePicked(list: readonly PickedEntry[], id: string): PickedEntry[] {
  return list.filter((entry) => entry.id !== id);
}

/** 名单里的编号（交给 decideParams）。 */
export function pickedIds(list: readonly PickedEntry[]): string[] {
  return list.map((entry) => entry.id);
}

/** 名单里有几条不在当前这一页。 */
export function offPageCount(list: readonly PickedEntry[], page: readonly FindingItem[] | undefined): number {
  const shown = new Set((page ?? []).map((entry) => entry.id));
  return list.filter((entry) => !shown.has(entry.id)).length;
}

// —— 处置草稿 ——

/** 一份处置草稿：动作、原因、备注、到期日。 */
export interface DecideDraft {
  action: DecideAction;
  reason: DispositionReason | "";
  note: string;
  until: string;
}

/** 单条与批量各一份草稿。 */
export interface DecideDrafts {
  single: DecideDraft;
  batch: DecideDraft;
}

/** 草稿的初始样子：“确认”，其余空着。 */
export function initialDraft(): DecideDraft {
  return { action: "confirmed", reason: "", note: "", until: "" };
}

/** 换动作时原因清空（各动作可选的原因不同），备注保留；到期日只对接受风险。 */
export function draftForAction(draft: DecideDraft, action: DecideAction): DecideDraft {
  return { action, reason: "", note: draft.note, until: action === "accepted" ? draft.until : "" };
}

/** 两份草稿填的内容是不是一样（等回执期间有没有改过）。 */
export function sameDraft(a: DecideDraft, b: DecideDraft): boolean {
  return a.action === b.action && a.reason === b.reason && a.note === b.note && a.until === b.until;
}

/** 换详情时：只有单条的草稿回初始，批量的草稿不动（#282、#283）。 */
export function draftsOnSelect(drafts: DecideDrafts): DecideDrafts {
  return { single: initialDraft(), batch: drafts.batch };
}

/** 名单变了之后的批量草稿：名单清空（取消选择、换筛选、逐条移除到空）才回初始，增减成员保留（#285）。 */
export function batchDraftAfterPicks(draft: DecideDraft, picked: readonly PickedEntry[]): DecideDraft {
  return picked.length === 0 ? initialDraft() : draft;
}

/** 提交成功之后的草稿：批量的回初始；单条的保留动作、清掉原因、备注与到期日。 */
export function draftAfterDecide(draft: DecideDraft, kind: keyof DecideDrafts): DecideDraft {
  return kind === "batch" ? initialDraft() : { action: draft.action, reason: "", note: "", until: "" };
}

// —— 详情与当前选中的对得上 ——

/**
 * 详情是不是当前选中的那一条（#284）：换详情的读取期间，`detail` 还是上一条。
 * 发现合并过时核心返回新的那条并带 `requested_id`，按请求的编号算对上。
 */
export function detailMatches(detail: FindingShow | null, selected: string | null): boolean {
  return detail !== null && selected !== null && (detail.requested_id ?? detail.finding.id) === selected;
}

/** 跳原文的那一刻：点的时候选中的是哪条、是第几次跳。 */
export interface JumpTicket {
  selected: string | null;
  step: number;
}

/** 读完原文位置回来时还该不该跳：选中的发现变了，或者又点了别的证据，就不跳。 */
export function jumpStillCurrent(ticket: JumpTicket, now: JumpTicket): boolean {
  return ticket.selected === now.selected && ticket.step === now.step;
}

// —— 处置之后 ——

const NOTICE: Record<DecideAction, MessageKey> = {
  confirmed: "findings.decide.done.confirmed",
  fixed: "findings.decide.done.fixed",
  false_positive: "findings.decide.done.false_positive",
  accepted: "findings.decide.done.accepted",
  reopen: "findings.decide.reopened",
};

/** 处置成功的提示取哪一条（#301）：五个动作各一条，不再一律写“已处置”（与“已处置”这个状态同字）。 */
export function decideNoticeKey(action: DecideAction): MessageKey {
  return NOTICE[action];
}

/** 按回执的显示状态改列表行、详情与详情里的“其他发现”（#301）；返回改了几处。 */
export function applyDecided(rows: readonly FindingItem[] | undefined, detail: FindingShow | null, states: ReadonlyMap<string, FindingState>): number {
  let changed = 0;
  for (const row of [...(rows ?? []), ...(detail ? [detail.finding, ...detail.related] : [])]) {
    const state = states.get(row.id);
    if (state) {
      row.state = state;
      changed += 1;
    }
  }
  return changed;
}

// —— 别处改了状态：重读与对比 ——

/** 一页列表与它的游标。 */
export interface ListPage {
  list: FindingList | null;
  cursor: string | undefined;
}

/**
 * 读列表回来之后的样子（#303）：读到了就换成新的一页和它的游标；没读到（重读或翻页失败）
 * 留着旧的一页和旧游标、给出错误，不清空、不写“没有发现”，页码也不会翻过去而内容还是旧页。
 */
export function listAfterLoad(
  prev: ListPage,
  requested: string | undefined,
  outcome: { ok: boolean; data?: FindingList; error?: { code: string; message: string; hint?: string } },
): ListPage & { error: { code: string; message: string; hint?: string } | null } {
  if (outcome.ok && outcome.data) {
    return { list: outcome.data, cursor: requested, error: null };
  }
  return { list: prev.list, cursor: prev.cursor, error: outcome.error ?? null };
}

function sameDecision(entry: PickedEntry, row: FindingItem): boolean {
  return (
    entry.state === row.state &&
    entry.disposition?.disposition === row.disposition?.disposition &&
    entry.disposition?.reason === row.disposition?.reason
  );
}

/**
 * 把勾选后状态有变化的条目记在名单上（#303）：在读到的行里找得到、状态或处置与勾选时不同。变化不一定来自新决定
 * （重算、接受风险到期也会变）。只用来提醒，不拦提交；找不到的（不在本页）不动，记过的不因翻页消失。
 */
export function rememberChanges(picked: PickedEntry[], rows: readonly FindingItem[]): PickedEntry[] {
  const byId = new Map(rows.map((row) => [row.id, row]));
  const differs = (entry: PickedEntry): boolean => {
    const row = byId.get(entry.id);
    return !entry.changed && row !== undefined && !sameDecision(entry, row);
  };
  return picked.some(differs) ? picked.map((entry) => (differs(entry) ? { ...entry, changed: true } : entry)) : picked;
}

/**
 * 详情读到之后，把同编号的列表行改成详情里的样子（状态、处置与标记），列表行与详情一致（#303）；返回改没改。
 * 合并过的发现按请求的编号找行。
 */
export function syncRowFromDetail(rows: readonly FindingItem[] | undefined, detail: FindingShow): boolean {
  const ids = new Set([detail.finding.id, ...(detail.requested_id ? [detail.requested_id] : [])]);
  const fresh = detail.finding;
  let changed = false;
  for (const row of rows ?? []) {
    if (!ids.has(row.id)) {
      continue;
    }
    row.state = fresh.state;
    if (fresh.disposition) {
      row.disposition = { ...fresh.disposition };
    } else {
      delete row.disposition;
    }
    row.new_evidence_since_decision = fresh.new_evidence_since_decision;
    row.acceptance_expired = fresh.acceptance_expired;
    row.stale = fresh.stale;
    changed = true;
  }
  return changed;
}

// —— 审计里单条处置的对象（#305） ——

/**
 * 审计事件的对象能不能点到发现详情：只有“处置单条发现”（`finding_decision`、对象不是项目编号，
 * findings.md 第 9.4 节：批量时对象是项目编号）、事件属于当前项目时才给路由；其余动作不在这里做。
 */
export function auditFindingRoute(
  event: Pick<LogEntry, "action" | "scope" | "target" | "project_id">,
  currentProject: string | null,
): { page: "findings"; filters: Record<string, never>; selected: string } | null {
  if (event.action !== "finding_decision" || !currentProject || !event.target) {
    return null;
  }
  const inProject = event.scope === `project:${currentProject}` || event.project_id === currentProject;
  if (!inProject || event.target === currentProject) {
    return null;
  }
  return { page: "findings", filters: {}, selected: event.target };
}

// —— 再登记会让新增证据从新决定算起（#308，findings.md 第 6.1 节） ——

/** 单条处置时要不要提醒“提交后，新增证据从这次处置算起”。 */
export function newEvidenceHint(item: Pick<FindingItem, "new_evidence_since_decision"> | null | undefined): boolean {
  return (item?.new_evidence_since_decision ?? 0) > 0;
}

/** 名单里已知有“处置后新增的证据”的条数：本页读到的行优先，不在本页的按勾选时记下的。 */
export function newEvidenceCount(picked: readonly PickedEntry[], rows: readonly FindingItem[]): number {
  const byId = new Map(rows.map((row) => [row.id, row]));
  return picked.filter((entry) => {
    const row = byId.get(entry.id);
    return (row ? (row.new_evidence_since_decision ?? 0) : (entry.newEvidence ?? 0)) > 0;
  }).length;
}

// —— 按“已消失”筛不出已处置的（#317） ——

/**
 * 按“已消失”筛出 0 条、但项目里有“已处置”的发现时，提示改看“已处置”：已处置的发现证据都没了
 * 仍按“已处置”列出（findings.md 状态表），按“已消失”筛不出来。界面拿不到逐条的计算状态，
 * 所以按项目里有没有“已处置”的发现来给，只是提示。
 */
export function goneEmptyHint(filters: FindingFilters, list: FindingList | null, stats: FindingStats | null): boolean {
  if (filters.state !== "gone" || !list || list.items.length > 0) {
    return false;
  }
  return (stats?.by_state.find((entry) => entry.code === "fixed")?.count ?? 0) > 0;
}
