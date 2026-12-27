// 概览“风险发现”一块写什么（试用反馈 22 号）：按 finding.stats 带回的覆盖状态写，没追平时不声称完整
// （command-api.md 第 19.2 节：没有追平时照常返回已算出的发现，不声称完整，界面据此提示）。
// 只有风险分析与图谱都已追平、条数又是 0 时，才写“没有发现”。
import { caveatsOf, type FindingCoverage, type FindingStats, findingStep, type FindingStep, type HaltReason, type Hand, unfinishedText } from "./findings";
import { type MessageKey, t } from "./i18n";

export interface OverviewFindingsText {
  /** 有已算出的发现时列各严重度的条数。 */
  counts: boolean;
  /** 状态说明；为 null 时不写（已追平且有发现）。 */
  key: MessageKey | null;
  vars: Record<string, string | number>;
  /** 写在前面的：还有几份没处理完（`unfinishedText`）、删掉的还在清理、已暂停。 */
  lead?: string;
  /** 接在后面的：有资料没读成、没读全或不支持。现在是哪一步都写。 */
  tail?: string;
  /** 最新的结果没读到：旁边给“重新读取”。 */
  reread?: true;
}

export function findingTotal(stats: FindingStats): number {
  return stats.by_severity.reduce((sum, entry) => sum + entry.count, 0);
}

/** 有没有算出过发现：已消失的也算。 */
export function everFound(stats: FindingStats | null): boolean {
  return stats !== null && (findingTotal(stats) > 0 || stats.by_state.some((entry) => entry.count > 0));
}

/** 这几步各有一句：有发现与没有发现时分开写。 */
const STEP_TEXT: Partial<Record<NonNullable<FindingStep>, [MessageKey, MessageKey]>> = {
  reextracting: ["overview.findings.partial.reextracting", "overview.findings.reextracting"],
  reextract: ["overview.findings.partial.reextract", "overview.findings.reextract"],
  blocked: ["overview.findings.partial.blocked", "overview.findings.blocked"],
  outdated: ["overview.findings.partial.outdated", "overview.findings.rules"],
  first: ["overview.findings.partial", "overview.findings.never"],
  wait: ["overview.findings.partial.waiting", "overview.findings.waiting"],
};

export interface OverviewNow {
  /** 同 `findingStep`。 */
  extracting?: boolean;
  /** 手里的覆盖还算不算数（`RiskFollow.hand`）。 */
  hand?: Hand;
  /** 后台还剩多少份，停着时为 null（`chainLeft`）。 */
  left?: number | null;
  /** 活没做完而后台停着（暂停、白跑）。 */
  halted?: HaltReason | null;
  /** 归档项目什么都不能做，不叫人点。 */
  archived?: boolean;
  /** 还没处理完的份数，流水线状态里现在的（`unfinishedLeft`）；没取到时用覆盖里的。 */
  unfinished?: number | null;
  /** 后台处理暂停着。 */
  paused?: boolean;
}

/** `stats` 为 null 表示还没取到（写“统计中”）。没处理完的份数、没读成的，不管现在是哪一步都写；本窗口正在重抽、手里的结果是旧的，另有说法。 */
export function overviewFindingsText(stats: FindingStats | null, now: OverviewNow = {}): OverviewFindingsText {
  const step = stepText(stats, now);
  const coverage = stats?.coverage;
  if (!coverage || now.extracting || (now.hand ?? "new") !== "new") {
    return step;
  }
  const text = withUnread(step, coverage);
  if (!(coverage.unfinished || coverage.cleaning) || now.archived) {
    return text;
  }
  const more = [coverage.cleaning ? t("findings.cleaning") : "", step.counts && !step.key ? t("overview.findings.unfinished.partial") : "", now.paused ? t("overview.findings.unfinished.paused") : ""].join("");
  const queued = coverage.unfinished ? unfinishedText(now.unfinished ?? coverage.unfinished, coverage.unfinished_sandbox) : "";
  return { ...text, lead: `${queued}${more}` };
}

/** 没读成的那一行照核心列的缘由单独判断，接在这一步的后面；没有别的可写时就只写它，代替“没有发现”。 */
function withUnread(step: OverviewFindingsText, coverage: FindingCoverage): OverviewFindingsText {
  const caveats = caveatsOf(coverage);
  const nothing = caveats.includes("nothing_read");
  if (!nothing && !caveats.includes("partly_read")) {
    return step;
  }
  const alone = step.key === null || step.key === "overview.findings.none";
  // “读到的资料里没有发现”只在缘由只有这一条、又没有发现时写
  const none = alone && caveats.length === 1;
  const key = step.counts ? "overview.findings.partial.unread" : nothing ? "overview.findings.nothing_read" : none ? "overview.findings.unread" : "overview.findings.partial.unread";
  return alone ? { ...step, key, vars: {} } : { ...step, tail: t(key) };
}

function stepText(stats: FindingStats | null, { extracting = false, hand = "new", left = null, halted = null, archived = false }: OverviewNow): OverviewFindingsText {
  if (!stats && extracting) {
    return { counts: false, key: "overview.findings.reextracting", vars: {} };
  }
  if (!stats) {
    return { counts: false, key: "overview.findings.loading", vars: {} };
  }
  const total = findingTotal(stats);
  const coverage = stats.coverage;
  const counts = total > 0;
  const pending = { count: (coverage?.pending_documents ?? 0).toLocaleString() };
  // 旧核心不带 coverage：按原来的写法，不臆测状态。
  if (!coverage) {
    return { counts, key: counts ? null : "overview.findings.none", vars: {} };
  }
  // 用户现在该做哪一步，与发现页同一个判断。
  const step = findingStep(coverage, everFound(stats), extracting, left !== null, halted, hand);
  if (archived && step !== null) {
    return { counts, key: counts ? "overview.findings.partial.archived" : "overview.findings.archived", vars: {} };
  }
  if (step === "unfinished") {
    // 没有别的步骤，只写前面那几句
    return { counts, key: null, vars: {} };
  }
  if (step === "unread") {
    return { counts, key: counts ? "overview.findings.partial.not_updated" : "overview.findings.not_updated", vars: {}, reread: true };
  }
  if (step === "reading") {
    return { counts, key: counts ? "overview.findings.partial.reading" : "overview.findings.reading", vars: {} };
  }
  if (step === "halted") {
    return { counts, key: counts ? "overview.findings.partial.halted" : "overview.findings.halted", vars: {} };
  }
  if (step === "working") {
    return left
      ? { counts, key: counts ? "overview.findings.partial.working" : "overview.findings.working", vars: { count: left.toLocaleString() } }
      : { counts, key: counts ? "overview.findings.partial.working.now" : "overview.findings.working.now", vars: {} };
  }
  const said = step && !(step === "wait" && coverage.unpublished) ? STEP_TEXT[step] : undefined;
  if (said) {
    return { counts, key: said[counts ? 0 : 1], vars: {} };
  }
  // 图谱放不下的资料也在时，两个原因都写；正在重新处理的、别的失败不说成放不下。
  const rules: OverviewFindingsText = coverage.unpublished?.tables === 0
    ? { counts, key: counts ? "overview.findings.partial.rules_stopped" : "overview.findings.rules_stopped", vars: {} }
    : coverage.unpublished
    ? { counts, key: counts ? "overview.findings.partial.rules_held" : "overview.findings.rules_held", vars: {} }
    : { counts, key: counts ? "overview.findings.partial.rules" : "overview.findings.rules", vars: {} };
  // 规则变了而没开始重算时先说规则：这时的待办数可能是 0（只剩失败的），做完它们也不算完。
  if (coverage.risk === "pending" && coverage.rules_changed && !coverage.rules_changed.recalculating) {
    return rules;
  }
  switch (coverage.risk) {
    case "pending":
      if (coverage.unpublished && coverage.pending_documents === 0) {
        // 说法与流水线面板的提示一致：先说放不下的，再说正在重新处理的，剩下的是别的失败。
        const { tables, reprocessing = 0 } = coverage.unpublished;
        if (tables > 0) {
          return { counts, key: counts ? "overview.findings.partial.held" : "overview.findings.held", vars: {} };
        }
        if (reprocessing > 0) {
          return { counts, key: counts ? "overview.findings.partial.reprocessing" : "overview.findings.reprocessing", vars: {} };
        }
        return { counts, key: counts ? "overview.findings.partial.failed" : "overview.findings.failed", vars: {} };
      }
      if (coverage.pending_documents === 0) {
        return { counts, key: coverage.failed && !coverage.shared_pending ? (counts ? "overview.findings.partial" : "overview.findings.risk_failed") : counts ? "overview.findings.partial.shared" : "overview.findings.shared", vars: {} };
      }
      return { counts, key: counts ? "overview.findings.partial.pending" : "overview.findings.pending", vars: pending };
    case "rules_changed":
      return rules;
    default:
      break;
  }
  if (coverage.rules_changed) {
    return rules;
  }
  if (coverage.projection !== "current") {
    return { counts, key: counts ? "overview.findings.partial.graph" : "overview.findings.graph", vars: {} };
  }
  return { counts, key: counts ? null : "overview.findings.none", vars: {} };
}
