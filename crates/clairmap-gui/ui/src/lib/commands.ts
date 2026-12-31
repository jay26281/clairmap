import type { CommandName } from "./command-names";
import type { ConfidenceEvidence } from "./confidence";
import type { SplitTable } from "./pipeline";
import type { RegisteredImpact } from "./registered";
import { runCommand, runCommandWithPassword, type CommandAdvice, type Outcome } from "./ipc";

export { COMMANDS, type CommandName } from "./command-names";

export function run<T>(name: CommandName, params: object, token?: string, urgent = false, background = false, queue?: string): Promise<Outcome<T>> {
  return runCommand<T>(name, params, token, urgent, background, queue);
}

/** 带口令执行：口令只经这里交给 Rust 一侧（lib/ipc.ts），调用方用完即丢，不存进任何状态。 */
export function runWithPassword<T>(name: CommandName, params: object, password: string): Promise<Outcome<T>> {
  return runCommandWithPassword<T>(name, params, password);
}

// 下面是各命令输出里界面用到的字段（字段级定义以 schemas/ 为准，这里只声明用到的部分）。

export interface PageInfo {
  limit: number;
  offset: number;
  total: number;
}

export interface ProjectSummary {
  id: string;
  company_name?: string | null;
  short_name?: string | null;
  project_name?: string | null;
  status: string;
  is_default: boolean;
  current: boolean;
}

export interface ProjectList {
  projects: ProjectSummary[];
  current_id?: string | null;
}

export interface ParseSummary {
  taken: number;
  done: number;
  failed: number;
  unsupported: number;
  blocked: number;
  held?: number;
  degraded: boolean;
  sandbox_level: string;
  parse_unavailable?: boolean;
  /** 没有进行：本项目已有另一个消费运行。 */
  conflict?: boolean;
  children_published?: number;
  estimate?: { remaining_secs: number; long_trees: number } | null;
}

export interface ImportItem {
  path: string;
  status: string;
  reason?: string | null;
  size?: number | null;
  document_id?: string | null;
}

/** 一批导入的读法汇总（D201）；没有指定、也没有读法不同的旧资料时核心不给。 */
export interface ReadAsSummary {
  requested?: ReadAs | null;
  registered: number;
  unchanged: number;
  pending: number;
  parsed_as_table: number;
  failed: number;
  conflicts: number;
  /** 改读法的资料上有人工处理过的实体、留着等确认的。 */
  registered_entities?: number;
  inapplicable: number;
  existing_other_reading: number;
  replaced?: number;
  previous_failed?: number;
  first_column_only?: number;
  over_limit?: number;
  over_limit_possible?: number;
  over_limit_holding?: number;
  archive_txt_not_inherited?: number;
  archives_pending?: number;
  /** 整批改回的命令行（含资料路径）。 */
  undo_command?: string | null;
  /** 该给而给不出上面那条命令的原因：`path`、`hidden`。 */
  undo_unavailable?: string | null;
}

/** 一批的份数。`restored` 是 `duplicate` 的一部分，不要再加；`restored_unknown` 是旧版没有记录。 */
export interface ImportCounts {
  files_seen: number;
  imported: number;
  duplicate: number;
  restored?: number;
  restored_unknown?: boolean;
  failed: number;
  skipped: number;
  dirs_not_recursive?: number;
  bytes_new: number;
}

/** 已有的人工类别从哪来：手动归的（含随手记指定的），或以前导入时指定的。 */
export type KeptSource = "manual" | "import";

/** 导入指定了类别，而有资料已有人工类别、保留了原来的。 */
export interface CategoryReceipt {
  requested: string;
  kept: number;
  groups: { category: string; source: KeptSource; count: number }[];
  documents: { document_id: string; file_name?: string; category: string; source: KeptSource; member?: boolean }[];
  commands: { source: KeptSource; count: number; command: string }[];
  not_registered?: number;
  members_unclassified?: number;
}

export interface ImportReport {
  batch: { batch_id: string; state: string; source?: string | null };
  counts: ImportCounts;
  items: ImportItem[];
  limits_hit?: string[];
  omitted?: number;
  resumed?: boolean;
  parse?: ParseSummary | null;
  category?: CategoryReceipt | null;
  read_as?: ReadAsSummary | null;
}

export interface ParseStatus {
  running: boolean;
  tasks: { state: string; count: number }[];
  failures: { reason: string; count: number }[];
  held?: number;
  awaiting_credentials?: number;
  over_limit?: number;
}

/** `parse.run` 的输出就是一次运行的小结。 */
export type ParseRun = ParseSummary;

export interface DocumentSummary {
  document_id: string;
  sha256: string;
  size: number;
  created_at: string;
  first_file_name?: string | null;
  first_source?: string | null;
  first_method?: string | null;
  first_batch_id?: string | null;
  /** 首次来源那几项所取的那条出处的时间；更早的出处已撤下时比 `created_at` 晚。显示来源时配这个时间（#369）。 */
  first_imported_at?: string | null;
  parse_status?: string | null;
  /** 还没补做文字识别：重新解析会影响几个人工处理过的实体，等用户确认。 */
  reparse_waiting?: number;
  provenance_count: number;
  /** 生效类别、敏感级别与标签及来源（ING-017）；值是类别 ID、级别或用户写的标签。 */
  category?: Classified<string> | null;
  sensitivity?: Classified<"normal" | "important" | "core"> | null;
  tags?: Classified<string>[];
}

/** 资料的生效判断及其来源（`human` 人工、`rule` 规则、`model` 模型）；`basis` 是依据。 */
export interface Classified<T> {
  value: T;
  source: "human" | "rule" | "model";
  basis: string;
}

export interface DocList {
  documents: DocumentSummary[];
  page: PageInfo;
}

export interface Locator {
  member?: string | null;
  sheet?: string | null;
  slide?: number | null;
  page?: number | null;
  cell?: string | null;
  line_start?: number | null;
  line_end?: number | null;
  record?: number | null;
}

export interface BlockKind {
  type: string;
  level?: number;
  rows?: number;
  columns?: number;
  row?: number;
  column?: number;
  language?: string | null;
  key?: string;
  name?: string;
  author?: string | null;
  change?: string;
  width?: number | null;
  height?: number | null;
  ocr?: string | null;
  entry?: string;
  size?: number | null;
}

export interface ContentBlock {
  id: string;
  kind: BlockKind;
  locator: Locator;
  origin: string;
  parent?: string | null;
  text: string;
  hidden?: string | null;
}

/** 用户指定的读取方式（D201）：省略是沿用已存的选择，`auto` 是撤回。 */
export type ReadAs = "auto" | "table";

/** 一条笔记的某个版本自己的来源、时间与第几版；那条出处已撤下时整个没有。 */
export interface NoteOrigin {
  batch_id: string;
  /** 资料里的文字，只经 SafeText 显示。 */
  source?: string;
  source_auto?: boolean;
  recorded_at: string;
  version: number;
  versions: number;
}

export interface DocDetail {
  document: DocumentSummary;
  import_places?: { place_count: number; places: string[]; places_incomplete?: boolean };
  /** 能不能指定按表格读，以及已存的选择（D201）；核心没给时不显示入口。 */
  read_as?: {
    eligible: boolean;
    choice?: ReadAs | null;
    /** 选择不起作用的固定原因：最早是以 .csv、.tsv 导入的。 */
    reason?: string | null;
    /** 现在的结果就是按用户指定读成的表格。 */
    applied?: boolean;
    /** 选择还没有生效时，等着的任务状态。 */
    waiting?: string | null;
    table_content?: string | null;
    partial?: boolean;
    /** 太大、图谱放不下（`certain` 为假是只能估）；`holds_others` 是写着同一口令的别的资料也会停住。 */
    over_limit?: { certain: boolean; holds_others: boolean; split?: SplitTable } | null;
  } | null;
  /** 这份资料是哪些笔记的哪个版本；同样的内容可能被几条笔记共用，各带自己的来源与时间。 */
  notes?: { note_id: string; version_id: string; state: "current" | "superseded"; origin?: NoteOrigin }[];
  parse?: {
    state: string;
    task_state: string;
    blocks: number;
    generation: number;
    parser_id?: string | null;
    parser_version?: string | null;
    detected?: string | null;
    encoding?: string | null;
    failure_reason?: string | null;
    quality?: string[];
    markdown_tables?: { fallback?: string | null } | null;
    omitted_blocks: number;
    members?: { listed: number; published: number } | null;
  } | null;
  location?: {
    member_name: string;
    containers: { document_id: string; name: string }[];
  } | null;
  content?: { blocks: ContentBlock[]; page: PageInfo; generation: number } | null;
}

export interface NoteAddResult {
  /** `created_note` 为真时是新建的这条；为假时没有新建，是已有几条里最早的一条，不能当成用户要的那条。 */
  note_id?: string;
  document_id: string;
  created_document: boolean;
  created_note: boolean;
  /** 之前已有的、正文相同的几条（不含新建的这条），各带来源与时间。 */
  existing_notes?: NonNullable<DocDetail["notes"]>;
  /** 上面那几条一共有多少（至多列 20 条）。 */
  existing_notes_total?: number;
  /** 内容对应的资料以前注销过或只剩历史版本，这次重新登记了。 */
  restored?: boolean;
  /** 本次指定了类别，资料已有别的人工类别，没有改。 */
  kept_category?: { category: string; source: KeptSource } | null;
  /** 只提醒、什么都没登记，指定的类别没有用上。 */
  category_not_used?: boolean;
  size: number;
  duplicate?: { first_imported_at: string } | null;
  parse?: ParseSummary | null;
}

/** `doc delete` 与 `note delete` 的处置计数（10b）：笔记删除另有 `note_id` 与版本数。 */
export interface DeleteResult {
  note_id?: string;
  document_id?: string;
  versions: number;
  provenances: number;
  deleted: number;
  retained: number;
  retained_for_note: number;
  gc_pending: number;
  model_dictionary_stopped?: number;
  model_dictionary_unknown?: number;
  model_dictionary_notice?: LlmModelDictionaryUnknownSources;
  /** 本来只靠这里注销的资料撑着、其余的证据都等着重新解析的实体。 */
  stranded?: RegisteredImpact[];
  stranded_omitted?: number;
}

/** `doc gc --dry-run` 的预览：只有计数，物理回收还没有。 */
export interface DocGcResult {
  op_id: string;
  dry_run: boolean;
  scanned: number;
  reclaimable: number;
  removed: number;
  bytes_reclaimed: number;
  skipped_busy: number;
  failed: number;
  more: boolean;
}

/** 混合逻辑时钟时间戳（`wall_ms` 是 Unix 毫秒）。 */
export interface Hlc {
  wall_ms: number;
  counter: number;
}

export interface NoteVersionInfo {
  note_id: string;
  version_id: string;
  document_id: string;
  content_sha256: string;
  created_hlc: Hlc;
  state: "current" | "superseded";
}

/** `note history` 的一页，新到旧。 */
export interface NoteHistory {
  project_id: string;
  note_id: string;
  versions: NoteVersionInfo[];
  next_cursor?: string;
}

/** `note show`：一个版本的原文窗口（按 UTF-8 字节偏移分段）。 */
export interface NoteVersion {
  project_id: string;
  version: NoteVersionInfo;
  window: { text: string; offset: number; end: number; total_bytes: number; next_offset?: number };
}

export interface NoteEditResult {
  note_id: string;
  previous_version_id: string;
  current_version_id: string;
  document_id: string;
  content_sha256: string;
  unchanged: boolean;
  parse?: ParseSummary | null;
}

export interface LogEntry {
  seq: number;
  time: string;
  scope: string;
  action: string;
  outcome: string;
  via: string;
  target?: string | null;
  project_id?: string | null;
  detail?: unknown;
}

export interface LogQueryResult {
  events: LogEntry[];
  total: number;
  limit: number;
  offset: number;
  skipped?: { scope: string; reason: string }[];
}

export interface ConfigEntry {
  key: string;
  value: unknown;
  source?: string;
  is_set: boolean;
}

export interface ConfigChange {
  changed: boolean;
  entry: ConfigEntry;
}

export interface ProjectDetail {
  id: string;
  company_name?: string | null;
  short_name?: string | null;
  project_name?: string | null;
  english_name?: string | null;
  project_type?: string | null;
  uscc?: string | null;
  authorization?: string | null;
  period_start?: string | null;
  period_end?: string | null;
  remark?: string | null;
  status: string;
  is_default: boolean;
  current: boolean;
  created_at: string;
  /** 空时核心省略这两项。 */
  aliases?: string[];
  tags?: string[];
  /** 项目层设置过的配置键（`project config-set`）。 */
  config?: { key: string; value: unknown }[];
}

/** `project set` 的结果：没有变化时 changed 为空（核心不写库、不记审计）；默认项目补全名称即转正。 */
export interface ProjectSetResult {
  project: ProjectDetail;
  changed: string[];
  promoted: boolean;
  new_default_id?: string;
}

export interface ProjectStats {
  project_id: string;
  documents: number;
  files: number;
  notes: number;
  total_size: number;
  batches: number;
  parse: { state: string; count: number }[];
  attention: { awaiting_password: number; parse_failed: number; held: number };
}

export interface BatchSummary {
  batch: {
    batch_id: string;
    kind: string;
    state: string;
    created_at: string;
    finished_at?: string | null;
    source?: string | null;
    runs: number;
  };
  counts: ImportCounts;
}

export interface BatchList {
  batches: BatchSummary[];
  total: number;
}

export interface ProvenanceEntry {
  provenance_id: string;
  batch_id: string;
  method: string;
  imported_at: string;
  file_name?: string | null;
  path?: string | null;
  source?: string | null;
  size?: number | null;
  appended_duplicate: boolean;
}

export interface ProvenanceList {
  document_id: string;
  provenance: ProvenanceEntry[];
  page: PageInfo;
}

export interface PasswordList {
  capacity: number;
  masked: boolean;
  entries: { id: string; index: number; value: string; added_at: string; success_count: number }[];
}

export interface PasswordAddResult {
  added: boolean;
  index: number;
  requeued: number;
  parse?: ParseSummary | null;
}

export interface LogVerifyReport {
  chains: {
    scope: string;
    status: "intact" | "broken" | "unreadable";
    events: number;
    checkpoints: number;
    first_break?: { seq: number; reason: string } | null;
    issue?: string | null;
  }[];
  summary: { chains: number; intact: number; broken: number; unreadable: number; without_checkpoint: number };
}

export interface ConfigListEntry extends ConfigEntry {
  value_type: "boolean" | "integer" | "text" | "text_list" | "choice";
  description: string;
  choices?: string[];
  env_var?: string | null;
}

export interface ConfigList {
  path: string;
  exists: boolean;
  entries: ConfigListEntry[];
}

export interface DoctorReport {
  product: string;
  version: string;
  platform: string;
  data_dir: { path: string; exists: boolean };
  key_dir: { path: string; exists: boolean };
  master_key: { path: string; exists: boolean };
  sandbox?: { expected: { level: string }; trial?: { level: string } | null; min_level: string } | null;
  /** 旧核心没有；有的时候四个字段都在，不知道的为 null（D202）。 */
  database_memory_protection?: {
    configured: boolean | null;
    source: "default" | "global" | null;
    active: boolean | null;
    restart_required: boolean | null;
  } | null;
  findings: { code: string; level: "info" | "warning" | "error"; message: string; fix?: string | null; path?: string | null }[];
  summary: { errors: number; warnings: number; infos: number };
}

export interface KeyPathInfo {
  key_dir: { path: string; exists: boolean };
  master_key: { path: string; exists: boolean };
}

export interface VersionInfo {
  product: string;
  version: string;
}

// —— 抽取结果（G2）——

export interface Span {
  start: number;
  end: number;
}

export interface MentionRow {
  id: string;
  type: string;
  document_id: string;
  raw: string;
  normalized?: string | null;
  confidence: number;
  /** 没有标记时省略。 */
  flags?: string[];
  parent?: string | null;
  rule?: string | null;
  retired: boolean;
}

export interface MentionList {
  items: MentionRow[];
  masked: boolean;
  next_cursor?: string | null;
}

export interface AttributePair {
  name: string;
  value: string;
}

export interface MentionDetail {
  mention: {
    id: string;
    type: string;
    block_id: string;
    span: Span;
    /** 复合提及的附加区间；没有时省略。 */
    parts?: { block_id: string; span: Span }[];
    raw: string;
    normalized: string;
    confidence: number;
    parent?: string | null;
    attributes?: AttributePair[];
    extractor: { id: string; version: string; rule?: string | null };
    pack_version?: string | null;
  };
  /** 多信号置信度的明细（ADR-0051 D173）：评分版本、先验、档位、主要贡献；旧结果没有。 */
  confidence_evidence?: ConfidenceEvidence;
  masked: boolean;
  retired: boolean;
}

export interface ExtractStatus {
  ruleset: string;
  documents_extracted: number;
  documents_stale: number;
  mentions: { type: string; count: number }[];
  tasks: { state: string; count: number }[];
  failures: { reason: string; count: number }[];
  flags: { example: number; partial: number; unbound: number };
  tags: { tag: string; count: number }[];
  yara_rules: number;
  /** 旧版提示做的模型判断：至多几份要重跑、几份现在没法重判、用哪条命令查看；没有时省略。 */
  outdated_judgements?: {
    documents: number;
    blocked?: { reason: string; count: number }[];
    command: string;
  };
}

export interface ExtractRun {
  documents: number;
  done: number;
  failed: number;
  mentions_new: number;
  mentions_updated: number;
  mentions_retired: number;
  remaining?: number;
  interrupted?: boolean;
}

export interface PackRow {
  id: string;
  name: string;
  version: string;
  origin: string;
  enabled: boolean;
  invalid: boolean;
  signed: boolean;
  rules: number;
  enabled_rules: number;
  warnings: number;
}

export interface RuleRow {
  reference: string;
  name: string;
  category: string;
  severity: string;
  matcher: string;
  produces?: string | null;
  enabled: boolean;
  samples: number;
}

export interface RuleList {
  packs: PackRow[];
  rules: RuleRow[];
}

export interface RuleExample {
  text: string;
  expect?: string | null;
}

export interface RuleDetail {
  pack: PackRow;
  rule?: {
    id: string;
    name: string;
    category: string;
    severity: string;
    enabled?: boolean;
    confidence?: number | null;
    produces?: string | null;
    matcher: { type: string; [key: string]: unknown };
    // 规则定义里空的列表与缺省值在输出里省略
    validators?: string[];
    tags?: string[];
    examples?: { positive?: RuleExample[]; negative?: RuleExample[] };
    context?: { keywords?: string[]; required?: string[]; window: number } | null;
  } | null;
}

export interface RuleHit {
  rule: string;
  raw: string;
  normalized?: string | null;
  confidence: number;
  block_id?: string | null;
  span: Span;
  tags?: string[];
  attributes?: AttributePair[];
}

export interface RuleTestResult {
  hits: RuleHit[];
  masked: boolean;
  samples?: {
    passed: number;
    failed?: { rule: string; positive: boolean; index: number; kind: string }[];
  } | null;
}

export interface DictRow {
  id: string;
  name: string;
  kind: string;
  scope: string;
  version: string;
  entries: number;
  enabled: boolean;
  signed: boolean;
}

export interface DictList {
  items: DictRow[];
}

// —— 检索（G3，cli.search-*） ——

export interface IndexStatus {
  state: "unbuilt" | "building" | "ready" | "incompatible";
  index_version?: number | null;
  pending: number;
  failed: number;
}

export interface IndexRun {
  op_id: string;
  mode: string;
  indexed: number;
  empty: number;
  superseded: number;
  failed: number;
  remaining: number;
  index: IndexStatus;
  budget_reached: boolean;
  interrupted: boolean;
}

export type SearchLocation =
  | { type: "block"; generation: number; block_seq: number; page?: number | null; line_start?: number | null; line_end?: number | null }
  | { type: "provenance"; provenance_id: string }
  | { type: "note"; note_id: string; version_id: string };

export interface SearchHit {
  project_id: string;
  document_id: string;
  kind: "body" | "file_name" | "source" | "note_text";
  field: string;
  masked: boolean;
  location: SearchLocation;
  locator?: { page?: number | null; sheet?: string | null; cell?: string | null; slide?: number | null; member?: string | null; line_start?: number | null; line_end?: number | null } | null;
  excerpt?: { text: string; start: number; end: number; cut_before: boolean; cut_after: boolean } | null;
  match?: { start: number; end: number } | null;
  /** 命中前后的相邻块或同行单元格，每侧至多 256 字节；遮挡模式下不带（核心 #120）。 */
  context?: { before?: string; after?: string } | null;
  /** 命中所在块的隐藏原因，如 `revision`（修订里删掉的文字）、`row`、`sheet`（核心 #120）。 */
  hidden?: string | null;
}

export interface SearchProject {
  project_id: string;
  state: string;
  index: IndexStatus;
  masked: boolean;
  budget: boolean;
  no_effective_ir?: boolean | null;
}

export interface SearchText {
  scope: string;
  hits: SearchHit[];
  projects: SearchProject[];
  not_visited_projects: number;
  truncated: boolean;
  more?: boolean | null;
}

// —— 实体与关系（切片 9b，ADR-0045；按原值输出，ADR-0046） ——

export type GraphState = "candidate" | "confirmed" | "rejected";
export type GraphSource = "rule" | "plugin" | "model" | "human";

/** 图谱投影的覆盖情况：`backfill_required` 是旧项目还没补建，`pending` 是有输入还没投影；空页不代表没有。 */
export interface ProjectionStatus {
  state: "current" | "backfill_required" | "pending" | "failed";
  reason?: string;
  pending?: number;
  /** 处理失败的资料数（核心 #130 起）；`failed` 状态时待处理数为 0，只剩这些。 */
  failed?: number;
}

export interface EntitySummary {
  id: string;
  type: string;
  identity_kind: string;
  canon_v?: number;
  label: string;
  normalized?: string;
  state: GraphState;
  sources: GraphSource[];
  confidence: number;
  evidence_count: number;
  /** `--descendants` 时这条实体是否由根资料提供证据（核心 #139）；本件与子件都有证据的算本件。 */
  in_document?: boolean;
  retired: boolean;
  /** 活跃的候选与已确认的相连聚合边数（核心 #61 起）。 */
  degree?: number;
  /** 凭据类实体关联的主机与账号，各至多 3 个，加总数（`--include_related`，核心 #120）。 */
  related?: EntityRelated | null;
}

export interface EntityRelated {
  hosts: RelationEndpoint[];
  host_count: number;
  accounts: RelationEndpoint[];
  account_count: number;
}

export interface EntityList {
  items: EntitySummary[];
  /** `--descendants` 时本页由根资料提供证据的实体数（核心 #139）；按页给，沿游标相加。 */
  document_count?: number;
  /** `--descendants` 时本页仅在子件有证据的实体数（核心 #139）。 */
  descendants_only_count?: number;
  next_cursor?: string;
  projection: ProjectionStatus;
}

export interface GraphEvidence {
  /** 关系详情里这条证据所属的基础关系；实体证据不带。 */
  base_relation_id?: string;
  mention_id: string;
  document_id: string;
  block_id?: string;
  span?: Span;
  parts?: { block_id: string; span: Span }[];
  role: string;
  source: GraphSource;
  evidence_generation: number;
  /** 支撑这条证据时的提及载荷修订，`doc locate` 拿它核对原文没被换掉。 */
  payload_revision: { wall_ms: number; counter: number };
  payload_revision_by?: string;
  observed_ms?: number;
  retired: boolean;
  /** 原证据不可核对（旧解析块不在了）：不拿当前块冒充。 */
  unavailable: boolean;
}

export type EntityAliasValue =
  | { kind: "name"; label: string; mention_id: string; provenance_id?: string }
  | { kind: "legacy_id"; legacy_id: string };

export interface EntityAlias {
  id: string;
  basis_entity_id: string;
  source: GraphSource;
  value: EntityAliasValue;
  retired: boolean;
}

export interface EntityMember {
  id: string;
  type: string;
  identity_kind: string;
  label?: string;
  normalized?: string;
  retired: boolean;
}

/** `entity stats` 的一页：只计本页的已核实活跃实体，全项目总数要沿游标链求和（lib/graph.ts 的 sumEntityStats）。 */
export interface EntityStats {
  page_count: number;
  by_type: { type: string; count: number }[];
  by_category: { category: string; count: number }[];
  next_cursor?: string;
  projection: ProjectionStatus;
}

export interface EntityShow {
  entity: EntitySummary;
  requested_id?: string;
  evidence: GraphEvidence[];
  aliases: EntityAlias[];
  members: EntityMember[];
  next_cursor?: string;
  projection: ProjectionStatus;
}

export interface RelationEndpoint {
  id: string;
  type: string;
  label: string;
  /** 端点的规范值；账号是 `用户名@系统标识`，作用域定不了时是 `?doc:<文档 ID>#用户名`。核心还没带时为空（见 gui.md 第 13.32 节）。 */
  normalized?: string | null;
}

export interface RelationSummary {
  id: string;
  type: string;
  from: RelationEndpoint;
  to: RelationEndpoint;
  state: GraphState;
  sources: GraphSource[];
  confidence: number;
  /** 多信号置信度的明细（#87 起）；旧结果没有。 */
  confidence_evidence?: ConfidenceEvidence;
  /** 支撑这条关系的记录（同一行或同一表单）：所在资料与两端所在的块（#87 起）；没有时省略。 */
  records?: RelationRecord[];
  evidence_count: number;
  /** 聚合了几条有效的基础关系；单条或历史详情可省略。 */
  base_edge_count?: number;
  retired: boolean;
}

export interface RelationRecord {
  group: string;
  document_id: string;
  from_block_id: string;
  to_block_id: string;
  /** structure：按表格或表单结构认出的记录；sibling_keys：旧式的同组键名。 */
  basis: "structure" | "sibling_keys";
}

export interface RelationList {
  items: RelationSummary[];
  next_cursor?: string;
  projection: ProjectionStatus;
}

export interface RelationShow {
  relation: RelationSummary;
  attributes: { name: string; value: string }[];
  evidence: GraphEvidence[];
  next_cursor?: string;
  projection: ProjectionStatus;
}

// —— 原文定位（切片 10b，ADR-0048 D161） ——

export interface ExcerptText {
  text: string;
  start: number;
  end: number;
  cut_before: boolean;
  cut_after: boolean;
}

/** `doc locate` 的一段原文窗口：片段与区间都是原字段里的 UTF-8 字节偏移；区间可以超出片段。 */
export interface LocateWindow {
  excerpt: ExcerptText;
  ranges: { start: number; end: number }[];
  range_truncated: boolean;
}

/** `doc locate`：exact 是原文仍是证据当时的那一版；superseded 是资料已换了代或载荷；unavailable 是找不到了。 */
export interface DocLocate {
  state: "exact" | "superseded" | "unavailable";
  /** 核对过的原文锚点（选区问答把它原样交给发送参数 about）。 */
  location?: import("./qa").SourceLocation;
  windows: LocateWindow[];
  projection: ProjectionStatus;
  next_cursor?: string;
}

// —— 模型服务（M2，LLM-001 至 LLM-010；契约 crates/clairmap-contracts/src/llm_cmd.rs） ——

/** 去向：本机（回环）、自托管（内网或自己的服务器）、在线（第三方）。 */
export type LlmKind = "local" | "self-hosted" | "online";

export interface LlmSpeed {
  prompt_tps: number;
  generate_tps: number;
}

/** 一套模型配置。任何输出都不含 API Key，只有 has_api_key。 */
export interface LlmConfigView {
  config_id?: string;
  name: string;
  protocol: "openai" | "anthropic";
  base_url: string;
  model: string;
  kind: LlmKind;
  kind_declared: boolean;
  tier?: number;
  resource_level?: "A" | "B" | "C";
  tier_source?: "probe" | "manual" | "online";
  structured?: string;
  speed?: LlmSpeed;
  context_tokens?: number;
  has_api_key: boolean;
  is_default: boolean;
  created_at: string;
  tested_at?: string;
}

/** 核心给出的提醒：message 照原文显示。 */
export interface LlmWarning {
  code: string;
  message: string;
  /** 与入口无关的处理建议（如 `llm.test_needed`）。 */
  advice?: CommandAdvice;
}

export interface LlmConfigList {
  configs: LlmConfigView[];
  default?: string;
}

export interface LlmConfigDetail {
  config: LlmConfigView;
  address?: "loopback" | "private" | "public";
  /** 没有提醒时核心省略这个字段。 */
  warnings?: LlmWarning[];
}

export interface LlmConfigAddResult {
  config: LlmConfigView;
  replaced: boolean;
  /** 没有提醒时核心省略这个字段。 */
  warnings?: LlmWarning[];
}

export interface LlmConfigChangeResult {
  name: string;
  changed: boolean;
  default?: string;
}

export interface LlmProbe {
  name: string;
  passed: boolean;
  value?: number;
  note?: string;
  duration_ms: number;
}

export interface LlmTestReport {
  config: LlmConfigView;
  address?: "loopback" | "private" | "public";
  structured?: string;
  probes: LlmProbe[];
  suggested_tier?: number;
  applied_tier?: number;
  /** 没有提醒时核心省略这个字段。 */
  warnings?: LlmWarning[];
  /** 取消时为真：配置没有写回。 */
  interrupted?: boolean;
}

export interface LlmRecommendation {
  tier: number;
  model_class: string;
  quantization: string;
  memory_mb: number;
  note: string;
}

export interface LlmHardware {
  os: string;
  arch: string;
  logical_cores: number;
  physical_cores?: number;
  isa: string[];
  memory_total_mb?: number;
  memory_available_mb?: number;
  gpus: { vendor: string; memory_mb?: number; unified: boolean }[];
  gpu_detection: boolean;
  suggested_tier: number;
  recommendations: LlmRecommendation[];
  notes: string[];
}

export interface LlmJobView {
  job_id: string;
  task: string;
  document_id: string;
  state: string;
  priority: "low" | "normal" | "high";
  config: string;
  chunks_total: number;
  chunks_done: number;
  eta_seconds?: number;
  error?: string;
  /** 有没答好的块时才有。 */
  gaps?: LlmJobGaps;
  created_at: string;
}

export interface LlmQueueReport {
  paused: boolean;
  jobs: LlmJobView[];
  changed: number;
  eta_seconds?: number;
  stopped?: LlmStopped;
}

export interface LlmSkip {
  task: string;
  document_id?: string;
  code: string;
  needs_tier?: number;
  /** 核心给出的原因，照原文显示。 */
  message: string;
  /** 与入口无关的跳过说明或处理建议。 */
  advice?: CommandAdvice;
}

/** 模型候选：值与依据句是资料内容（不可信文字，只经 SafeText 显示）。位置是块内的字符偏移（按 Unicode 标量值计）。 */
export interface LlmCandidate {
  candidate_id: string;
  task: string;
  kind: "entity" | "relation" | "classification" | "column" | "hit_judgement" | string;
  label: string;
  value?: string;
  block_id?: string;
  offset?: number;
  length?: number;
  evidence?: string;
  from?: string;
  to?: string;
  state: "accepted" | "rejected" | string;
  reason?: string;
  config: string;
  model: string;
  template: string;
  job_id: string;
  mention_id?: string;
}

/** 一项任务里没答好的部分；`message` 是核心给的说明，命令行也显示同一句。 */
export interface LlmJobGaps {
  answered: number;
  unanswered: number;
  unasked?: number;
  reasons: { reason: string; count: number }[];
  /** 命中判断：判了几处（已生效）、几处没判成。 */
  judged?: number;
  unjudged?: number;
  tries?: number;
  /** 现有模型都试过多轮，再跑多半还是这样。 */
  exhausted?: boolean;
  message: string;
}

/** 模型服务用不了，队列提前停下。 */
export interface LlmStopped {
  reason: string;
  task: string;
  document_id: string;
  message: string;
}

export interface LlmJobResult {
  job: LlmJobView;
  /** 命中判断是判为真的条数；其他任务是通过落地核对的候选数（不等于判为真）。 */
  accepted: number;
  rejected: number;
  /** 结论为拿不准的命中判断数；旧版核心不给，按 0。 */
  uncertain?: number;
  calls: number;
  output_tokens?: number;
  candidates: LlmCandidate[];
  /** 已入队的任务重新选块后没有适用内容时的说明。 */
  advice?: CommandAdvice;
}

export interface LlmRunReport {
  enqueued: number;
  /** 没有跳过的任务时核心省略这个字段。 */
  skipped?: LlmSkip[];
  results: LlmJobResult[];
  paused: boolean;
  remaining: number;
  eta_seconds?: number;
  busy: boolean;
  budget_exhausted: boolean;
  stopped?: LlmStopped;
}

export interface LlmCandidateList {
  document_id: string;
  candidates: LlmCandidate[];
  rejected_hidden: number;
}

export interface LlmColumnRevokeResult {
  retired: number;
}

export interface LlmTemplateColumn {
  column: number;
  label: string;
  user_excluded?: boolean;
}

export interface LlmTemplatePreviewResult {
  columns: number;
  included_columns: LlmTemplateColumn[];
  removed_columns: LlmTemplateColumn[];
  if_columns: string;
}

export interface LlmTemplateSaveResult {
  columns: number;
  changed: boolean;
  removed_columns?: LlmTemplateColumn[];
  restored_columns?: LlmTemplateColumn[];
}

export interface LlmModelDictionaryChange {
  stopped_unknown?: number;
  discarded_unknown?: number;
  revoked: boolean;
  changed: boolean;
}

/** 词表列表中的来源未知提示。只包含计数、说明与撤销命令。 */
export interface LlmModelDictionaryUnknownSources {
  count: number;
  message: string;
  fix: string;
}

export interface LlmModelDictionaryUpgrade {
  stopped: number;
  restorable: number;
  message: string;
  fix: string;
}

// —— 图谱的只读命令（#61） ——

/** `graph neighbors` 的一个节点：标签是资料内容（不可信文字）。 */
export interface GraphNodeInfo {
  id: string;
  type: string;
  /** 大类的标识（如 `credential`）。 */
  category: string;
  label: string;
  state: GraphState;
  /** 满足这次关系筛选的相连聚合边数。 */
  degree: number;
  /** 满足筛选、但不在这次节点数组里的不同邻居数。 */
  remaining_neighbors: number;
}

export interface GraphNeighbors {
  nodes: GraphNodeInfo[];
  edges: RelationSummary[];
  /** 节点上限挡住了深度范围内仍可达的节点。 */
  truncated: boolean;
  projection: ProjectionStatus;
}

/** `graph summary` 的一页：先计节点、再计边，沿游标求和才是全项目的数。 */
export interface GraphSummary {
  by_category: { category: string; count: number }[];
  by_type: { type: string; count: number }[];
  by_relation: { from_category: string; type: string; to_category: string; count: number }[];
  next_cursor?: string;
  projection: ProjectionStatus;
  /**
   * 全图的实体数与关系数（首页给出，不必翻完续页）。核心 .106 下一轮加的可选字段，名字以核心定稿为准；
   * 没有时界面沿游标翻完续页再写总数。
   */
  total_entities?: number;
  total_relations?: number;
}
