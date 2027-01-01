// 风险发现（gui.md 第 6.9 节，ADR-0053 D186、D190；契约 crates/clairmap-contracts/src/finding.rs，命令见 command-api.md 第 19 节）：
// 类型、列表参数、处置与原因的配套。页面在 pages/Findings.svelte。

import { t } from "./i18n";
import type { CommandName, Hlc, ProjectionStatus, Span } from "./commands";
import { type NotReadHint, type OcrSkippedHint, type PartlyReadHint, resultsIncomplete, type UnpublishedHint } from "./pipeline";

export const FINDING_TYPES = [
  "plaintext_credential",
  "password_reuse",
  "privileged_account_exposure",
  "default_or_weak_password",
  "bulk_pii_exposure",
  "sensitive_hidden_content",
  "external_reference_honeytoken",
  "password_hash_exposure",
  "bulk_credential_exposure",
] as const;
export type FindingType = (typeof FINDING_TYPES)[number];

/** 严重度从高到低。 */
export const SEVERITIES = ["critical", "high", "medium", "low", "info"] as const;
export type Severity = (typeof SEVERITIES)[number];

export const FINDING_BANDS = ["high", "medium", "low"] as const;
export type FindingBand = (typeof FINDING_BANDS)[number];

/** 显示状态；`gone`（已消失）缺省不列。 */
export const FINDING_STATES = ["new", "confirmed", "fixed", "recurred", "false_positive", "accepted", "gone"] as const;
export type FindingState = (typeof FINDING_STATES)[number];

export type Disposition = "confirmed" | "fixed" | "false_positive" | "accepted";
export type DecideAction = Disposition | "reopen";

export const REASONS = [
  "rotated",
  "removed",
  "access_restricted",
  "not_secret",
  "example_or_placeholder",
  "test_data",
  "wrong_attribution",
  "duplicate",
  "business_need",
  "compensating_control",
  "out_of_scope",
  "other",
] as const;
export type DispositionReason = (typeof REASONS)[number];

/** 每种处置可选的原因（照契约 `Disposition::allows_reason`）；确认可以不选原因。 */
export const REASONS_FOR: Record<Disposition, readonly DispositionReason[]> = {
  confirmed: ["other"],
  fixed: ["rotated", "removed", "access_restricted", "other"],
  false_positive: ["not_secret", "example_or_placeholder", "test_data", "wrong_attribution", "duplicate", "other"],
  accepted: ["business_need", "compensating_control", "out_of_scope", "other"],
};

/** 这种处置必须选原因（`fixed`、`false_positive`、`accepted`）。 */
export function reasonRequired(action: DecideAction): boolean {
  return action === "fixed" || action === "false_positive" || action === "accepted";
}

/** 备注上限（契约 `MAX_DECISION_NOTE_BYTES`，按 UTF-8 字节）。 */
export const NOTE_MAX_BYTES = 1024;

export function noteBytes(note: string): number {
  return new TextEncoder().encode(note).length;
}

export type FindingSort = "severity" | "score" | "recent";
export type FindingExamples = "include" | "exclude" | "only";

export interface FindingTime {
  hlc: Hlc;
  time: string;
}

export type FindingSubject =
  | { kind: "entity"; entity_id: string; entity_type: string; label: string }
  | { kind: "document"; document_id: string; filename: string }
  | { kind: "mention"; mention_id: string; label?: string }
  | { kind: "project" }
  | { kind: "target"; target_key: string; label: string };

export interface FindingDocumentPlaces {
  document_id: string;
  project_id: string;
  filename: string;
  place_count: number;
}

export interface FindingItem {
  id: string;
  type: FindingType;
  subkind: string;
  rule: string;
  title: string;
  severity: Severity;
  score: number;
  confidence: number;
  band: FindingBand;
  state: FindingState;
  disposition?: { disposition: Disposition; reason?: DispositionReason };
  subject: FindingSubject;
  evidence_count: number;
  document_count: number;
  document_places?: FindingDocumentPlaces[];
  places_incomplete?: boolean;
  impact_count: number;
  first_seen: FindingTime;
  last_seen: FindingTime;
  model_only: boolean;
  /** 只有示例值支撑（D190）；旧核心不给时按假。 */
  example_only?: boolean;
  stale: boolean;
  new_evidence_since_decision?: number;
  acceptance_expired?: boolean;
}

/** 风险规则变了、旧结果还没重算完；旧核心不给，没有这种情况时也不给。 */
export interface RiskRulesChanged {
  /** 要重算的都已在待办里，不必再启动。 */
  recalculating: boolean;
  /** 还没按现在的规则算过、也没有待办的资料数。 */
  documents: number;
}

export interface FindingCoverage {
  projection: ProjectionStatus["state"];
  risk: "current" | "pending" | "backfill_required" | "rules_changed";
  pending_documents: number;
  /** 还没处理完的资料数：在排队或正在解析、抽取的，加上等图谱、等算风险的；没有时不给。 */
  unfinished?: number;
  /** 上面那些里，因为沙箱用不了、解析不了的份数；没有时不给。 */
  unfinished_sandbox?: number;
  /** 删掉的资料还在清理，剩下的结果可能还会变。 */
  cleaning?: boolean;
  /** 结果还不能当成结论的缘由，核心只判断一次；见 `caveatsOf`。 */
  caveats?: FindingCaveat[];
  stale_findings: number;
  /** 后台算完、只核了处数的已处置发现；手动重算或重新处置后不再列出。 */
  count_only?: string[];
  /** 分析失败、等用户重试的项数；没有时不给。 */
  failed?: number;
  rules_changed?: RiskRulesChanged;
  /** 图谱放不下新结果、连累风险停住的资料；没有时不报。 */
  unpublished?: UnpublishedHint;
  /** 图片没有识别文字的资料；没有时不报。 */
  ocr_skipped?: OcrSkippedHint;
  /** 有的部分没读出来、照常算了风险的资料；没有时不报。 */
  partly_read?: PartlyReadHint;
  /** 没读成的资料与还不支持的格式；都没有时不报。 */
  not_read?: NotReadHint;
  /** 发布等待所涉及的资料数；没有时不给。 */
  waiting_upstream?: number;
  /** 抽取规则变过、要先重抽的资料数：这时只说重抽这一步。 */
  reextract_first?: number;
  /** 按旧规则抽过、已经排队或正在重抽的资料数：做完以前仍是重抽这一步。 */
  reextracting?: number;
  /** 有资料在等，而上游有失败的（抽取、图谱各几份）：和它们有关联的会一直等。 */
  upstream_failed?: { extract: number; graph: number };
  /** 没有资料待办，但还有跨资料的发现可以接着算。 */
  shared_pending?: boolean;
  /** 项目已归档。 */
  archived?: boolean;
}

export interface FindingList {
  items: FindingItem[];
  next_cursor?: string;
  coverage?: FindingCoverage;
  /** 按某份资料筛、而这份资料没有读到内容。 */
  document_not_read?: boolean;
  /** 按某份资料筛、而它或它里面的资料还在排队或正在处理。 */
  document_processing?: boolean;
}

export interface FindingCount<K extends string = string> {
  code: K;
  count: number;
}

export interface FindingStats {
  by_type: FindingCount<FindingType>[];
  by_severity: FindingCount<Severity>[];
  by_band: FindingCount<FindingBand>[];
  by_state: FindingCount<FindingState>[];
  excluded: FindingCount[];
  coverage: FindingCoverage;
}

export type EvidenceRef =
  | { kind: "mention"; mention_id: string; document_id: string; block_id: string; span: Span; revision: { hlc: Hlc; client_id: string } }
  | { kind: "relation"; relation_id: string }
  | { kind: "external_reference"; document_id: string; ref_kind: string; target_key: string; block_id?: string }
  | { kind: "document"; document_id: string };

export interface FindingEvidence {
  role: "subject" | "component" | "support" | "location";
  reference: EvidenceRef;
  hidden?: string;
  block_kind?: "body" | "comment" | "notes" | "metadata" | "revision";
  subkind?: string;
  source?: string;
  origin?: string;
  band?: FindingBand;
  first_seen?: FindingTime;
  retired?: boolean;
  unavailable?: boolean;
  /** 这份资料里几处同值，其中有新增的，但分不清是哪一处。 */
  unplaced?: boolean;
}

export interface ImpactItem {
  reference: { id: string; entity_type?: string; role: "account" | "target" | "secret" | "document"; client_asset: boolean };
  label: string;
}

export interface FindingDecisionHistory {
  operation_id: string;
  client_id: string;
  time: FindingTime;
  payload:
    | { kind: "set_disposition"; finding_id: string; disposition: Disposition; reason?: DispositionReason; note?: string; until?: string }
    | { kind: "clear_disposition"; finding_id: string };
}

/** 详情：列表项的全部字段（契约里 `summary` 是展平的）加上明细。 */
export interface FindingDetails extends FindingItem {
  anchor: { kind: string; key: string };
  calculation_state: "active" | "gone";
  severity_details: { base: Severity; level: Severity; factors: { factor: string; delta: number }[] };
  confidence_details: { version: string; prior: number; score: number; band: FindingBand; signals: { signal: string; delta: number }[] };
  score_details: {
    version: string;
    score: number;
    severity_weight: number;
    confidence: number;
    importance: number;
    importance_factor: number;
    importance_source: "business_system" | "document_sensitivity" | "default";
  };
  remediation: string;
  ruleset_fingerprint: string;
  truncated: boolean;
}

export interface FindingShow {
  finding: FindingDetails;
  impact: ImpactItem[];
  non_client_impact: ImpactItem[];
  evidence: FindingEvidence[];
  evidence_counts: { document_id: string; category: string; count: number; low_confidence_count?: number }[];
  unplaced_evidence?: { document_id: string; new_count: number; candidate_count: number }[];
  decisions: FindingDecisionHistory[];
  related: FindingItem[];
  requested_id?: string;
  next_cursor?: string;
}

export interface FindingDecideResult {
  items: { operation_id: string; id: string; state: FindingState }[];
  remaining_places?: { document: FindingDocumentPlaces; places: string[]; places_incomplete?: boolean }[];
  place_check_incomplete?: boolean;
}

export interface FindingRunResult {
  documents: number;
  findings_new: number;
  findings_changed: number;
  findings_gone: number;
  pending: number;
  /** 还没处理完的资料数，与覆盖、流水线状态里的是同一个数；没有时不给。 */
  unfinished?: number;
  /** 上面那些里，因为沙箱用不了、解析不了的份数；没有时不给。 */
  unfinished_sandbox?: number;
  /** 删掉的资料还在清理，剩下的结果可能还会变。 */
  cleaning?: boolean;
  /** 结果还不能当成结论的缘由，核心只判断一次；见 `caveatsOf`。 */
  caveats?: FindingCaveat[];
  failed: number;
  caught_up: boolean;
  unpublished?: UnpublishedHint;
  /** 图片没有识别文字的资料；没有时不报。 */
  ocr_skipped?: OcrSkippedHint;
  /** 有的部分没读出来、照常算了风险的资料；没有时不报。 */
  partly_read?: PartlyReadHint;
  /** 没读成的资料与还不支持的格式；都没有时不报。 */
  not_read?: NotReadHint;
  interrupted: boolean;
  /** 时间预算用完（界面不设预算，按契约留着）。 */
  budget_reached?: boolean;
  /** 资料在这次分析的同时还在变（后台在推进前面几段），分析先让开（rsk::run）。 */
  yielded?: boolean;
  /** 换版后头一次计算只核了处数、没逐个核的已处置发现。 */
  count_only?: string[];
  rules_changed?: RiskRulesChanged;
  /** 发布等待所涉及的资料数；没有时不给。 */
  waiting_upstream?: number;
  /** 抽取规则变过、要先重抽的资料数：这时只说重抽这一步。 */
  reextract_first?: number;
  /** 按旧规则抽过、已经排队或正在重抽的资料数：做完以前仍是重抽这一步。 */
  reextracting?: number;
  /** 有资料在等，而上游有失败的（抽取、图谱各几份）：和它们有关联的会一直等。 */
  upstream_failed?: { extract: number; graph: number };
  /** 没有资料待办，但还有跨资料的发现可以接着算。 */
  shared_pending?: boolean;
}

/**
 * 发现页现在给用户哪一步（一次只给一步，做完才出下一步）。要重抽的那些资料，先算风险一份也不会做。
 * - `reextracting`：正在重抽，等它做完；`working`：后台正在往下做，等它做完；`halted`：活没做完而后台停着，写原因、给继续；`reextract`：先重抽；`all`：全部重算；`first`：从没分析过，开始分析；`outdated`：旧版算过，按新规则重算；
 * - `resume`：接着做；`retry`：重试失败的；`wait`：在等图谱，没有用户要做的；
 * - `unfinished`：还有资料没处理完，写份数，不下结论；
 * - `reading`：手里的覆盖是旧的，正在读新的；`unread`：手里的是旧的或没有，也没读到新的，给重新读取；
 * - `blocked`：在等的资料里上游有失败的，不会自己好，去看原因与重试；null：不用做什么。
 */
export type FindingStep = "reextracting" | "working" | "halted" | "reextract" | "blocked" | "first" | "outdated" | "all" | "resume" | "wait" | "retry" | "unfinished" | "reading" | "unread" | null;

/**
 * `known` 为真表示这个项目有算出过的发现（含已消失的）。`extracting` 为真表示本窗口正在重抽：资料一排进队，
 * 核心报的“规则变过”份数就少了，上一次读到的覆盖也可能是点之前的，所以以正在跑的为准。
 * `working` 为真表示抽取、图谱、风险还有哪一段在往下做（`chainLeft`）：覆盖是上一次读的，做着的时候不能据它
 * 叫用户再点一次。要先重抽的、上游失败的后台做不了，照常说。
 * `hand` 说手里的覆盖还算不算数（`RiskFollow.hand`）：不是 `new` 时它说的是哪一步都不照着写。`coverage` 为 null 表示从没读到过。
 */
export function findingStep(coverage: FindingCoverage | null, known: boolean, extracting = false, working = false, halted: HaltReason | null = null, hand: Hand = "new"): FindingStep {
  if (extracting) {
    return "reextracting";
  }
  if (hand !== "new") {
    return hand === "unread" ? "unread" : working ? "working" : "reading";
  }
  if (!coverage) {
    return null;
  }
  const step = stoppedStep(coverage, known);
  if ((coverage.unfinished || coverage.cleaning) && (step === null || step === "resume" || step === "wait" || (working && WORKING_COVERS.includes(step)))) {
    // 没有别的要用户做：只说还有几份没处理完、还在清理，后台停着的原因也在那里说
    return "unfinished";
  }
  if (working && step !== null && WORKING_COVERS.includes(step)) {
    return "working";
  }
  // 要用户同意的几步自己有按钮，照常给；接着做、等图谱、覆盖还没看出来的，改写后台为什么停着
  return halted && (step === null || step === "resume" || step === "wait") ? "halted" : step;
}

/** 手里的覆盖：算数；是旧的（或没有），正在读新的；是旧的（或没有），没读到新的。 */
export type Hand = "new" | "reading" | "unread";

/** 上一次风险分析的回执还说不说。说“要先重抽”的那种，只在这一页确实还停在重抽这一步时说。 */
export function receiptHolds(reextract: boolean, step: FindingStep, extracting: boolean): boolean {
  return !reextract || (!extracting && (step === "reextract" || step === "reextracting"));
}

/** 结果还不能当成结论的缘由，有几样列几样，先后见 command-api.md 第 19.2 节的表。一样都没有才说“没有发现”。 */
export type FindingCaveat = "archived" | "unfinished" | "cleaning" | "sandbox_unavailable" | "reextract" | "rules_changed" | "backfill_required" | "blocked" | "failed" | "behind" | "nothing_read" | "partly_read";

/** 核心给了就照核心的；没给的（旧核心）只按风险段与没读成的粗分，不会说得更满。 */
export function caveatsOf(data: { caveats?: FindingCaveat[]; unfinished?: number; cleaning?: boolean; risk?: FindingCoverage["risk"]; not_read?: NotReadHint } & Parameters<typeof resultsIncomplete>[0]): FindingCaveat[] {
  if (data.caveats) {
    return data.caveats;
  }
  const waiting: FindingCaveat[] = [...(data.unfinished ? (["unfinished"] as const) : []), ...(data.cleaning ? (["cleaning"] as const) : [])];
  if (waiting.length === 0 && data.risk !== "current") {
    waiting.push("behind");
  }
  const unread: FindingCaveat[] = data.not_read?.nothing_read ? ["nothing_read"] : resultsIncomplete(data) || (data.not_read?.unsupported ?? 0) > 0 ? ["partly_read"] : [];
  return [...waiting, ...unread];
}

/** 每条缘由的那一句。沙箱的原因已经写在没处理完的那一句里。`none` 为真表示一条发现都没有、缘由也只有这一条：读到的里确实没有。 */
function caveatText(caveat: FindingCaveat, count: number, sandbox: number | undefined, none: boolean): string {
  switch (caveat) {
    case "unfinished":
      return unfinishedText(count, sandbox);
    case "sandbox_unavailable":
      return "";
    case "cleaning":
      return t("findings.cleaning");
    case "archived":
      return t("findings.caveat.archived");
    case "nothing_read":
      return t("findings.empty.nothing_read");
    case "partly_read":
      return t(none ? "findings.empty.unread" : "findings.partly_read");
    default:
      return t("findings.empty.partial");
  }
}

/** “还有 N 份没处理完，现在还不能下结论”，沙箱用不了的写明原因。发现页、概览、导出与分析回执都用这一句。 */
export function unfinishedText(count: number, sandbox: number | undefined): string {
  const text = count > 0 ? t("findings.unfinished", { count: count.toLocaleString() }) : t("findings.unfinished.now");
  return sandbox ? `${text}${t("pipeline.wait.sandbox_unavailable", { count: sandbox.toLocaleString() })}。` : text;
}

/** 列表是空的时怎么说：有几样缘由写几句，一样都没有才说没有。`left` 是流水线状态里现在的份数，没取到时用覆盖里的。 */
export function emptyText(coverage: FindingCoverage | null, left: number | null, hand: Hand): string {
  if (!coverage) {
    return t("findings.empty");
  }
  if (hand !== "new") {
    return t("findings.empty.partial");
  }
  const caveats = caveatsOf(coverage);
  const texts = caveats.map((caveat) => caveatText(caveat, left ?? coverage.unfinished ?? 0, coverage.unfinished_sandbox, caveats.length === 1));
  return texts.length === 0 ? t("findings.empty") : texts.join("");
}

/** 活没做完而后台停着的原因：暂停、别的程序占着、没有进展、出错。 */
export type HaltReason = "paused" | "lock" | "idle" | "error";

/** 后台还在做时，这几步都等它做完再说。 */
const WORKING_COVERS: readonly FindingStep[] = ["first", "outdated", "all", "resume", "wait"];

function stoppedStep(coverage: FindingCoverage, known: boolean): FindingStep {
  if (coverage.reextracting) {
    return "reextracting";
  }
  if (coverage.reextract_first) {
    return "reextract";
  }
  const rules = rulesChangedMode(coverage);
  if (coverage.risk === "backfill_required") {
    return known || coverage.stale_findings > 0 || rules !== null ? "outdated" : "first";
  }
  if (rules === "all") {
    return "all";
  }
  if (coverage.risk === "pending") {
    if (rules === "resume" || coverage.pending_documents > 0 || coverage.shared_pending) {
      return "resume";
    }
    if (coverage.waiting_upstream) {
      return coverage.upstream_failed ? "blocked" : "wait";
    }
    if (!coverage.failed && !coverage.unpublished) {
      return "resume";
    }
  }
  return coverage.failed ? "retry" : null;
}

/** 风险规则变了时发现页写什么、按钮跑哪一种；没变时为 null。旧结果只有全部重算才补得全。 */
export type RulesChangedMode = "all" | "resume";

export function rulesChangedMode(coverage: FindingCoverage): RulesChangedMode | null {
  const change = coverage.rules_changed;
  if (change?.recalculating) {
    return "resume";
  }
  // 不看 `stale_findings`：剩下的旧发现可能在等上游或失败，再全部重算也消不掉。
  return change || coverage.risk === "rules_changed" ? "all" : null;
}

/**
 * 发现页给不给“继续风险分析”（BUG-11）：核心把覆盖记成 `pending`（停下、让开或没做完都会这样），又没有分析在跑时就给。
 * 后台流水线接上风险段之后也给：停下后剩下的是要用户点了才做的那一类，后台不会替用户接着做。
 */
export function resumeOffered(coverage: FindingCoverage | null | undefined, running: boolean): boolean {
  return coverage?.risk === "pending" && !running;
}

/** 发现页出现所需的命令（能力发现）；处置、重算各自再看 `finding.decide`、`finding.run`。 */
export const FINDING_PAGE_COMMANDS: readonly CommandName[] = ["finding.list", "finding.show"];

/** 发现页的路由筛选（写进路由，与 `finding list` 的参数一一对应；每项单选，“全部”时不带）。 */
export interface FindingFilters {
  type?: FindingType;
  severity?: Severity;
  band?: FindingBand;
  state?: FindingState;
  doc?: string;
  entity?: string;
  rule?: string;
  modelOnly?: boolean;
  examples?: FindingExamples;
  sort?: FindingSort;
}

/**
 * `finding list` 的参数。`has` 判断核心接受哪个参数：旧核心没有 `examples` 时不带（D190 之前的核心没有示例值的口径）。
 * 选了“已消失”时带上 `include_gone`。
 */
export function listParams(filters: FindingFilters, has: (arg: string) => boolean, limit: number, cursor?: string): Record<string, unknown> {
  return {
    ...(filters.type ? { type: [filters.type] } : {}),
    ...(filters.severity ? { severity: [filters.severity] } : {}),
    ...(filters.band ? { band: [filters.band] } : {}),
    ...(filters.state ? { state: [filters.state] } : {}),
    ...(filters.state === "gone" ? { include_gone: true } : {}),
    ...(filters.doc ? { doc: filters.doc } : {}),
    ...(filters.entity ? { entity: filters.entity } : {}),
    ...(filters.rule ? { rule: filters.rule } : {}),
    ...(filters.modelOnly ? { model_only: true } : {}),
    ...(filters.examples && filters.examples !== "include" && has("examples") ? { examples: filters.examples } : {}),
    ...(filters.sort && filters.sort !== "severity" ? { sort: filters.sort } : {}),
    limit,
    ...(cursor ? { cursor } : {}),
  };
}

export type ExportFormat = "csv" | "json";
export type ExportRows = "finding" | "evidence";

export interface FindingExportResult {
  items: number;
  /** 风险算到哪了；旧核心不给。 */
  risk?: FindingCoverage["risk"];
  /** 还没处理完的资料数；没有时不给。 */
  unfinished?: number;
  /** 上面那些里，因为沙箱用不了、解析不了的份数；没有时不给。 */
  unfinished_sandbox?: number;
  /** 删掉的资料还在清理，剩下的结果可能还会变。 */
  cleaning?: boolean;
  /** 结果还不能当成结论的缘由，核心只判断一次；见 `caveatsOf`。 */
  caveats?: FindingCaveat[];
  format: ExportFormat;
  rows: ExportRows;
  with_values: boolean;
  /** 导出的内容不包括它们的最新结果。 */
  unpublished?: UnpublishedHint;
  ocr_skipped?: OcrSkippedHint;
  /** 有的部分没读出来、照常算了风险的资料；没有时不报。 */
  partly_read?: PartlyReadHint;
  /** 没读成的资料与还不支持的格式；都没有时不报。 */
  not_read?: NotReadHint;
}

/** 导出回执里另说的几句：有几样缘由写几句；一样都没有而导出 0 条时，写确实没有。没读成的是哪几份另有一句。 */
export function exportCaveat(data: Pick<FindingExportResult, "items" | "risk" | "unfinished" | "unfinished_sandbox" | "cleaning" | "caveats" | "not_read">): string {
  if (!data.risk) {
    return "";
  }
  const caveats = caveatsOf(data);
  if (caveats.length === 0) {
    return data.items === 0 ? t("findings.empty") : "";
  }
  return caveats
    .map((caveat) => caveatText(caveat, data.unfinished ?? 0, data.unfinished_sandbox, caveats.length === 1 && data.items === 0))
    .join("");
}

/**
 * `finding export` 的参数：沿用当前列表的筛选（不含分页与排序），缺省含原值（RPT-001、D156）；
 * 不含原值时带 `without_values`（不导出值这一列，不是遮挡，ADR-0053 RK5）。
 */
export function exportParams(
  filters: FindingFilters,
  has: (arg: string) => boolean,
  out: string,
  options: { format: ExportFormat; rows: ExportRows; withValues: boolean },
): Record<string, unknown> {
  const { limit: _limit, cursor: _cursor, sort: _sort, ...scope } = listParams(filters, has, 1);
  return {
    out,
    ...(options.format !== "csv" ? { format: options.format } : {}),
    ...(options.rows !== "finding" ? { rows: options.rows } : {}),
    ...(options.withValues ? {} : { without_values: true }),
    ...scope,
  };
}

/** `finding decide` 的参数；不合要求（缺原因、原因不配、到期日不是日期、备注超长）时为 null。 */
export function decideParams(
  ids: readonly string[],
  action: DecideAction,
  input: { reason?: DispositionReason | ""; note?: string; until?: string },
): Record<string, unknown> | null {
  if (ids.length === 0 || ids.length > 1000) {
    return null;
  }
  if (action === "reopen") {
    return { id: [...ids], as: "reopen" };
  }
  const reason = input.reason || undefined;
  if (reasonRequired(action) && !reason) {
    return null;
  }
  if (reason && !REASONS_FOR[action].includes(reason)) {
    return null;
  }
  const note = input.note?.trim() ?? "";
  if (noteBytes(note) > NOTE_MAX_BYTES) {
    return null;
  }
  const until = action === "accepted" ? (input.until ?? "") : "";
  if (until !== "" && !/^\d{4}-\d{2}-\d{2}$/.test(until)) {
    return null;
  }
  return {
    id: [...ids],
    as: action,
    ...(reason ? { reason } : {}),
    ...(note !== "" ? { note } : {}),
    ...(until !== "" ? { until } : {}),
  };
}

/** 证据所在的资料（关系证据没有）。 */
export function evidenceDocument(evidence: FindingEvidence): string | null {
  const ref = evidence.reference;
  return ref.kind === "relation" ? null : ref.document_id;
}

/**
 * 跳到原文前先 `doc locate --mention` 核对（ADR-0053：证据不复制原文窗口）：带上证据当时的提及修订，
 * 核心据此判断原文是不是还是那一版。退役、不可用的证据不定位。
 */
export function evidenceLocateParams(evidence: FindingEvidence, project: string | null): Record<string, unknown> | null {
  const ref = evidence.reference;
  if (ref.kind !== "mention" || evidence.unavailable || evidence.retired) {
    return null;
  }
  return {
    ...(project ? { project } : {}),
    document: ref.document_id,
    mention: ref.mention_id,
    expect_mention_hlc: `${ref.revision.hlc.wall_ms}:${ref.revision.hlc.counter}`,
    expect_mention_by: ref.revision.client_id,
    limit: 1,
  };
}

/** 主体的显示文字：实体、提及、目标的原值标签，资料的文件名；项目级没有。 */
export function subjectText(subject: FindingSubject): string | null {
  switch (subject.kind) {
    case "entity":
    case "target":
      return subject.label;
    case "mention":
      return subject.label ?? null;
    case "document":
      return subject.filename;
    case "project":
      return null;
  }
}

/** 主体值过长时列表里截短（详情给全）；按码点截，不劈开代理对。 */
export function shortValue(value: string, max = 48): string {
  const chars = [...value];
  return chars.length > max ? `${chars.slice(0, max).join("")}…` : value;
}

/** 评分（0–10）一位小数。 */
export function scoreText(score: number): string {
  return score.toFixed(1);
}

/** 处置历史一条的到期日、备注等是否带着。 */
export function decisionDisposition(entry: FindingDecisionHistory): DecideAction {
  return entry.payload.kind === "clear_disposition" ? "reopen" : entry.payload.disposition;
}

/**
 * 用 `parallel` 路依次处理 `items`：每一路做完一条再取下一条。`alive()` 为假（页面已关）时不再取下一条，
 * 已经发出的那几条照常做完（为列出的条目逐条取文件名与片段，离开页面后不再接着取；实体页用。发现页见 click-reads.ts）。
 */
export async function drain<T>(items: readonly T[], parallel: number, work: (item: T) => Promise<void>, alive: () => boolean): Promise<void> {
  let next = 0;
  const worker = async (): Promise<void> => {
    while (alive() && next < items.length) {
      const item = items[next] as T;
      next += 1;
      await work(item);
    }
  };
  await Promise.all(Array.from({ length: parallel }, worker));
}
