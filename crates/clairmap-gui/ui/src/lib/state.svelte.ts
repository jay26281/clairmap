// 界面的全局状态：路由与历史、项目、命令清单（能力发现）、浮层、提示、遮挡模式、待导入的路径、长操作与活动。
// 长操作（导入、解析）的状态放在这里而不是页面里，切换页面时不丢。

import { MEMORY_PROTECTION_ENV, MEMORY_PROTECTION_UNREADABLE } from "./memory-protection";
import { importDoneText } from "./batch-counts";
import { hasLoss, heldAfter, lossOf, mergeLoss, type RegisteredLoss } from "./registered";
import {
  COMMANDS,
  run,
  runWithPassword,
  type CommandName,
  type ConfigChange,
  type ConfigEntry,
  type EntityStats,
  type ExtractRun,
  type LlmQueueReport,
  type LlmRunReport,
  type ImportReport,
  type ParseRun,
  type ProjectList,
  type ProjectStats,
  type ProjectSummary,
} from "./commands";
import { newToken } from "./format";
import { STATS_ENOUGH, STATS_PAGE, sumEntityStats, type EntityTotals } from "./graph";
import { runCounts } from "./llm";
import { t } from "./i18n";
import { actionLabel, presentAdvice, presentNotice, projectScoped, type NoticeAction, type PresentedNotice } from "./notices";
import { cancelCommand, commandManifest, displayRules, type ManifestEntry, type Outcome, type Progress } from "./ipc";
import type { DisplayRules, EntityTypeLabel } from "./safe-text";
import { type FindingRunResult, unfinishedText } from "./findings";
import { unreadText } from "./pipeline";

/** 资料列表的筛选与排序（D136）：写进路由，前进后退可恢复。 */
export interface DocFilters {
  kind?: "file" | "note";
  status?: string[];
  type?: string[];
  source?: string;
  name?: string;
  batch?: string;
  parent?: string;
  sort?: "imported" | "name" | "size" | "type";
  desc?: boolean;
  // 资料导航（D177，gui.md 第 6.4 节）：核心开放了的才传给 doc.list（参数级能力发现）。
  format_group?: string[];
  dir?: string;
  dir_direct?: boolean;
  entity_category?: string[];
  entity_type?: string[];
  tag?: string[];
  category?: string[];
  sensitivity?: string[];
}

/** 阅读器要定位的位置：检索命中（G3，按块序与检索词），或实体与关系的证据（G4，按块 ID 与字节区间）。 */
export interface DocTarget {
  generation?: number;
  seq?: number;
  query: string;
  /** 证据的定位：主区间与附加区间都是块文本里的 UTF-8 字节区间；`generation` 是证据所属的解析代。 */
  evidence?: {
    mention: string;
    generation: number;
    pieces: { block_id: string; span: { start: number; end: number } }[];
  };
  /** 只知道块 ID 时（如关系的记录与两端）：滚到这一块并短暂标出。 */
  block?: string;
  /** 模型候选的原文位置（G6）：块内的字符偏移与长度（按 Unicode 标量值计）；`step` 让再点同一条也重新定位。 */
  candidate?: { id: string; block_id: string; offset: number; length: number; step: number };
  /** 再点同一处（如同一条引用）时加一，让阅读器重新定位并重新钉住（钉住的高亮几秒后会淡出）。 */
  step?: number;
}

export type SettingsSection = "display" | "import" | "sandbox" | "performance" | "rules" | "models" | "keys" | "about";

/** 项目设置的分区（gui.md 第 6.13 节）；其余分区等对应命令。 */
export type ProjectSettingsSection = "basic" | "storage" | "danger";

export type Route =
  | { page: "overview" }
  | {
      page: "docs";
      filters: DocFilters;
      doc?: string;
      view?: "docs" | "batches";
      /** 从检索结果打开：定位到这一块（解析代与块序），并在阅读器里查找检索词。 */
      at?: DocTarget;
      /** 用户要的是这份资料的哪条笔记：只有刚记下的、刚编辑过的与用户点选的才写；检索与问答的命中只是代表，不写（#356）。 */
      note?: string;
    }
  | { page: "search"; query?: string; allProjects?: boolean; doc?: string }
  /** 问答页（gui.md 第 6.18 节）：打开时选中的对话。 */
  | { page: "qa"; conversation?: string }
  | {
      page: "entities";
      /** 实体或关系的列表。 */
      view?: "entities" | "relations";
      /** 类型筛选（实体类型或关系类型，随 view）。 */
      type?: string;
      /** 状态筛选；缺省为候选与已确认（核心的缺省）。 */
      state?: "candidate" | "confirmed" | "rejected";
      /** 实体的置信度档位筛选（核心 `entity list --band`）；缺省为全部。 */
      band?: "high" | "medium" | "low";
      /** 按值找（实体）：核心接受 `query` 时整个项目里找，否则只在已列出的这一页里找。 */
      q?: string;
      /** 实体的排序：出现次数（缺省）、值、置信度、相连关系数。 */
      sort?: "evidence" | "value" | "confidence" | "degree";
      /** 选中的实体或关系 ID。 */
      selected?: string;
    }
  | { page: "graph"; /** 起点实体（从实体页“在图谱中查看”进来）。 */ seed?: string }
  /** 风险发现（gui.md 第 6.9 节）：筛选写进路由，`selected` 是打开的发现。 */
  | { page: "findings"; filters: import("./findings").FindingFilters; selected?: string }
  | { page: "pending" }
  | { page: "analysis" }
  | { page: "audit" }
  | { page: "project-settings"; section?: ProjectSettingsSection }
  | { page: "projects" }
  | {
      page: "settings";
      section?: SettingsSection;
      /** 规则与词典分区里选中的包或规则（`<包 ID>/<规则 ID>`）；模型分区里选中的配置名。 */
      target?: string;
      /** 模型分区：打开后测试选中的配置（核心的 `llm.test_needed`、`llm.test_quick` 提示）。 */
      run?: "quick" | "full";
    };

export type PageId = Route["page"];

/** 浮层：同时只开一个（gui.md 第 4.1 节：最多两层，第二层是系统对话框）。 */
export type Overlay = "import" | "note" | "palette" | "activity" | "switcher" | "classify" | "registered" | "reading-updates" | null;

export interface Job {
  kind: "import" | "parse" | "extract" | "llm" | "finding";
  token: string;
  progress: Progress | null;
  /** 开始的时刻（毫秒）：核心不发进度事件的长操作（风险分析）据此显示已用时间。 */
  startedAt: number;
  /** 进行中的任务属于哪个项目（切换项目后仍在跑，活动中心显示项目名）。 */
  projectId: string | null;
}

/** 活动中心里“刚完成”的一项：只有计数与链接，不含文件名（第 8.6 节）。 */
export interface ActivityItem {
  id: number;
  kind: "import" | "parse" | "extract" | "note" | "password" | "llm" | "finding";
  ok: boolean;
  text: string;
  projectId: string | null;
  /** 点进去去哪里。 */
  route?: Route;
}

/** 本窗口发起的最近一次风险分析的结果（BUG-11）：离开发现页再回来仍在，下一次分析开始时清掉。 */
export interface FindingRunState {
  projectId: string | null;
  ok: boolean;
  text: string;
  /** 每次结束加一：发现页据此重取列表。 */
  stamp: number;
  /** 说的是“要先重抽”：重抽做完就不再显示。 */
  reextract?: boolean;
}

export interface Notice {
  id: number;
  text: string;
  /** 提示条上的动作：去一个页面（如“查看这一批”），或做一件事（如“重新整理图谱”）。 */
  action?: { label: string; route: Route } | { label: string; run: () => void };
  /** 归类键：同键的提示只留最新一条（lib/notices.ts）。 */
  key?: string;
  /** 核心的一次性提示不自动消失；操作结果 4 秒后消失。 */
  sticky: boolean;
  /**
   * 核心随命令结果发来的（一次性提示、带代码的建议）：同一句只留一条（UI-BATCH-2）。不 sticky 的切页、切项目时收掉；
   * sticky 的（如只在启动时发一次的主密钥位置提醒）留到用户关掉（验收 12-20）。
   */
  core?: boolean;
  /** 带项目级动作的核心提示：请求发出时的项目。切到别的项目后去掉动作、文字标上一个项目。 */
  projectId?: string | null;
}

const MASK_KEY = "display.mask_secrets";
const SIDEBAR_KEY = "clairmap.sidebar.collapsed";
const INSPECTOR_KEY = "clairmap.inspector.open";

function stored(key: string, fallback: boolean): boolean {
  try {
    const value = localStorage.getItem(key);
    return value === null ? fallback : value === "1";
  } catch {
    return fallback;
  }
}

function store(key: string, value: boolean): void {
  try {
    localStorage.setItem(key, value ? "1" : "0");
  } catch {
    // 存不下（无痕模式的限制）就只在这次运行里生效。
  }
}

/** 打开项目的进度（见 `openProject`）。 */
export interface ProjectOpening {
  projectId: string;
  /** `waiting`：别的程序正占着项目库，过一会儿自动再试。 */
  phase: "checking" | "upgrading" | "waiting" | "failed";
  /** 没打开的原因：项目库比程序新、升级前的备份没留成、项目库坏了、项目已被删除、其余。 */
  reason?: "newer" | "backup" | "damaged" | "gone" | "error";
  error: { code: string; message: string; hint?: string } | null;
}

export const app = $state({
  /** 显示规则、命令清单与项目列表都取到之后为真；之前不渲染任何来自资料的文本。 */
  ready: false,
  /** 启动失败的说明（固定文案）。 */
  fatal: null as string | null,
  route: { page: "overview" } as Route,
  projects: [] as ProjectSummary[],
  currentId: null as string | null,
  /** 当前项目的统计（概览、左栏的待处理数）；没有取到时为 null。 */
  stats: null as ProjectStats | null,
  /** 当前项目还没放出页面：在核项目库的版本、在升级，或升级失败。为 null 时各页照常显示。 */
  opening: null as ProjectOpening | null,
  notices: [] as Notice[],
  overlay: null as Overlay,
  /** 遮挡模式的生效值；还没取到时为 null。 */
  mask: null as boolean | null,
  /** 待导入的路径（选择、拖入或粘贴）。 */
  staged: [] as string[],
  /** 记一条的预填内容（粘贴文字时）。 */
  notePrefill: "",
  job: null as Job | null,
  activity: [] as ActivityItem[],
  /** 最近一次风险分析的结果；在跑时看 `job`（`kind` 为 `finding`）。 */
  findingRun: null as FindingRunState | null,
  sidebarCollapsed: stored(SIDEBAR_KEY, false),
  inspectorOpen: stored(INSPECTOR_KEY, true),
  /** 历史的变化计数：后退、前进按钮据此刷新可用状态。 */
  historyTick: 0,
});

let rules: DisplayRules = { names: [], content: [] };
let manifest = new Map<string, ManifestEntry>();
let noticeSeq = 0;
let activitySeq = 0;

/** 每个项目各自的前进、后退历史（gui.md 第 5.2 节）。 */
const histories = new Map<string, { back: Route[]; forward: Route[] }>();

function history(): { back: Route[]; forward: Route[] } {
  const key = app.currentId ?? "";
  let entry = histories.get(key);
  if (!entry) {
    entry = { back: [], forward: [] };
    histories.set(key, entry);
  }
  return entry;
}

/** 实体类型的显示信息：中文名、大类、是不是秘密值（本体规范 2.2，来自 Rust 一侧）。没有对应项时退回类型标识。 */
export function entityType(id: string): EntityTypeLabel {
  return rules.entity_types?.find((entry) => entry.id === id) ?? { id, name: id, category: "", secret: false };
}

/** 大类的中文名：按标识（如 `credential`）在实体类型表里找；旧的外壳没有标识时原样返回。 */
export function categoryName(code: string): string {
  return rules.entity_types?.find((entry) => entry.category_id === code)?.category ?? code;
}

/** 全部大类的标识，本体表的先后。 */
export function categoryCodes(): string[] {
  const codes: string[] = [];
  for (const entry of rules.entity_types ?? []) {
    if (entry.category_id && !codes.includes(entry.category_id)) {
      codes.push(entry.category_id);
    }
  }
  return codes;
}

/** 大类在本体表里的先后（检视器按它排大类）。 */
export function categoryOrder(category: string): number {
  const index = (rules.entity_types ?? []).findIndex((entry) => entry.category === category);
  return index < 0 ? Number.MAX_SAFE_INTEGER : index;
}

/** 显示规则（启动时取到；取到之前界面不渲染资料文本）。 */
export function currentRules(): DisplayRules {
  return rules;
}

/**
 * 能力发现（D126）：命令在核心的清单里、也在前端的白名单（COMMANDS）里才算可用。
 * 白名单只能收窄，清单不能放宽它。
 */
export function available(name: CommandName): boolean {
  return manifest.has(name) && (COMMANDS as readonly string[]).includes(name);
}

/** 参数级的能力发现：命令可用、并且核心的参数里有这一项（如 search.text 的 all_projects）。 */
export function hasArg(name: CommandName, arg: string): boolean {
  return manifestEntry(name)?.args?.includes(arg) ?? false;
}

export function availableAll(names: readonly CommandName[]): boolean {
  return names.every(available);
}

/** 专用入口按核心声明的项目输出契约发现能力。 */
export function hasProjectOutput(output: string): boolean {
  return Array.from(manifest.values()).some((entry) => entry.scope === "project" && entry.output === output);
}

/** 命令清单里的条目（副作用、作用域、要不要口令）。 */
export function manifestEntry(name: CommandName): ManifestEntry | undefined {
  return available(name) ? manifest.get(name) : undefined;
}

function cloneRoute(route: Route): Route {
  return JSON.parse(JSON.stringify(route)) as Route;
}

export function navigate(route: Route): void {
  const entry = history();
  entry.back.push(cloneRoute(app.route));
  if (entry.back.length > 100) {
    entry.back.shift();
  }
  entry.forward = [];
  leavePageIfChanged(app.route, route);
  app.route = route;
  app.overlay = null;
  app.historyTick += 1;
}

/** 换掉当前位置而不进历史（列表里切换选中、改筛选时的细节变化）。 */
export function replaceRoute(route: Route): void {
  leavePageIfChanged(app.route, route);
  app.route = route;
}

export function canGoBack(): boolean {
  void app.historyTick;
  return history().back.length > 0;
}

export function canGoForward(): boolean {
  void app.historyTick;
  return history().forward.length > 0;
}

export function goBack(): void {
  const entry = history();
  const previous = entry.back.pop();
  if (previous) {
    entry.forward.push(cloneRoute(app.route));
    leavePageIfChanged(app.route, previous);
    app.route = previous;
    app.historyTick += 1;
  }
}

export function goForward(): void {
  const entry = history();
  const next = entry.forward.pop();
  if (next) {
    entry.back.push(cloneRoute(app.route));
    leavePageIfChanged(app.route, next);
    app.route = next;
    app.historyTick += 1;
  }
}

/**
 * 资料页离开时记下的位置（试用评测第 4 节第 6 条）：筛选、视图与打开的资料（路由），列表的页码与滚动位置。
 * 从左栏回到资料页时接着上次的样子，不从头开始。只在本窗口这次打开期间有效。
 */
export const docsMemory = {
  /** 记下时的项目：换了项目就不恢复。 */
  project: null as string | null,
  route: null as Extract<Route, { page: "docs" }> | null,
  /** 记下页码与滚动位置时的筛选与视图（对得上才恢复）。 */
  key: "",
  offset: 0,
  scroll: 0,
};

/** 左栏“资料”的去处：上次离开时的筛选、视图与打开的资料；没有记下时是全部资料。 */
export function lastDocsRoute(): Route {
  const last = docsMemory.project === app.currentId ? docsMemory.route : null;
  return last ? { page: "docs", filters: { ...last.filters }, ...(last.view ? { view: last.view } : {}), ...(last.doc ? { doc: last.doc } : {}) } : { page: "docs", filters: {} };
}

// 确认单份重读后回到原名单，保留所在页。
let readingNavigation = $state<{ project: string | null; activity: boolean; confirming: boolean } | null>(null);

export function readingUpdatesOpen(): boolean {
  return app.overlay === "reading-updates" || (
    app.overlay === "registered" && readingNavigation?.project === app.currentId && readingNavigation.confirming
  );
}

export function openOverlay(overlay: Overlay): void {
  if (!overlayAllowed(overlay)) {
    return;
  }
  if (overlay === "reading-updates") {
    readingNavigation = { project: app.currentId, activity: app.overlay === "activity", confirming: false };
  } else if (overlay === "registered" && app.overlay === "reading-updates" && readingNavigation) {
    readingNavigation.confirming = true;
  } else if (overlay !== "registered" || app.overlay !== "registered") {
    readingNavigation = null;
  }
  app.overlay = overlay;
}

/** 打开后台任务面板时要展开失败项的段（实体页、图谱页与提示条的“查看原因与重试”）；面板展开后清掉。 */
export const failuresFocus = $state({ segment: null as "graph" | "extract" | null });

/** 打开后台任务面板，并展开图谱段的失败项。 */
export function openGraphFailures(): void {
  openFailures("graph");
}

/** 打开后台任务面板，并展开这一段的失败项。 */
export function openFailures(segment: "graph" | "extract"): void {
  failuresFocus.segment = segment;
  app.overlay = "activity";
}

/** 要设置分类的资料（“设置分类…”浮层，gui.md 第 6.17 节）。 */
export const classifyTarget = $state({ documents: [] as string[], done: 0 });

export function openClassify(documents: string[]): void {
  classifyTarget.documents = [...documents];
  app.overlay = "classify";
}

export function closeOverlay(): void {
  if (readingNavigation?.project === app.currentId && app.overlay === "registered" && readingNavigation.confirming) {
    readingNavigation.confirming = false;
    app.overlay = "reading-updates";
    return;
  }
  app.overlay = app.overlay === "reading-updates" && readingNavigation?.project === app.currentId
    && readingNavigation.activity ? "activity" : null;
  readingNavigation = null;
}

export function setSidebarCollapsed(collapsed: boolean): void {
  app.sidebarCollapsed = collapsed;
  store(SIDEBAR_KEY, collapsed);
}

export function setInspectorOpen(open: boolean): void {
  app.inspectorOpen = open;
  store(INSPECTOR_KEY, open);
}

export function pushNotice(
  text: string,
  options: { action?: Notice["action"]; sticky?: boolean; key?: string; core?: boolean; projectId?: string | null } = {},
): void {
  noticeSeq += 1;
  const id = noticeSeq;
  const sticky = options.sticky ?? true;
  // 同类的提示（如每次分析后的图谱投影）只留最新一条，不越堆越多。
  if (options.key !== undefined) {
    app.notices = app.notices.filter((notice) => notice.key !== options.key);
  }
  app.notices.push({
    id,
    text,
    action: options.action,
    sticky,
    key: options.key,
    ...(options.core ? { core: true } : {}),
    ...(options.projectId !== undefined ? { projectId: options.projectId } : {}),
  });
  if (!sticky) {
    setTimeout(() => dismissNotice(id), options.action ? 8000 : 4000);
  }
}

export function dismissNotice(id: number): void {
  app.notices = app.notices.filter((notice) => notice.id !== id);
}

/** 记一项“刚完成”的活动；最多留 20 项。 */
export function pushActivity(item: Omit<ActivityItem, "id" | "projectId">, projectId: string | null = app.currentId): void {
  activitySeq += 1;
  app.activity.unshift({ ...item, id: activitySeq, projectId });
  if (app.activity.length > 20) {
    app.activity.length = 20;
  }
}

function channelError<T>(): Outcome<T> {
  return {
    ok: false,
    error: { code: "INTERNAL", message: t("error.ipc") },
    notices: [],
    suggestions: [],
  };
}

/** 核心的一次性提示进提示栏：认得的换成界面的写法（lib/notices.ts）。 */
/** 切换项目时加一（UI-BATCH-2）：切换前发出、切换后才回来的调用，不往新项目推核心提示。 */
let projectEpoch = 0;

/** 上一次提醒过的坏配置说明（D202）。换了说法（文件改好了、等重启）再提醒一次。 */
let protectionNotice = "";

function pushCoreNotices(outcome: Outcome<unknown>, epoch = projectEpoch, projectId: string | null = app.currentId): void {
  // 环境变量不生效的提醒随每条命令带回：只在设置的“性能”分区里显示（取自自检），不进提示区。
  const advice = (outcome.advice ?? []).filter((entry) => {
    if (entry.code === MEMORY_PROTECTION_UNREADABLE) {
      // 坏配置按开着保护运行的提示，核心给每条用到库的命令都带上：同一句只提醒一次，关掉了不再冒出来。设置页里一直写着。
      const seen = protectionNotice === entry.message;
      protectionNotice = entry.message;
      return !seen;
    }
    return entry.code !== MEMORY_PROTECTION_ENV;
  });
  // 先放带代码的提示，再放普通文字提示；下一步建议只放界面有按钮的（只有说明的不打扰）
  const shown: PresentedNotice[] = [
    ...advice.map(presentAdvice),
    ...outcome.notices.map(presentNotice),
    // 下一步建议是顺带一提：过一会儿自己消失
    ...(outcome.next_advice ?? [])
      .map(presentAdvice)
      .filter((entry) => entry.action !== undefined)
      .map((entry) => ({ ...entry, sticky: false })),
  ];
  for (const entry of shown) {
    // 发出之后切换了项目：旧项目那些过一会儿就消失的建议不推到新项目上；sticky 的（全局的一次性提醒）照常显示
    if (epoch !== projectEpoch && !entry.sticky) {
      continue;
    }
    // 核心来的：没有归类键的按原文归类，同一句同时只留一条（UI-BATCH-2：曾叠成 3 条“部分内容无法核对……”）
    const key = entry.key ?? `core:${entry.text}`;
    if (entry.action && projectScoped(entry.action)) {
      // 项目级的动作：请求发出后切了项目，就不带按钮、标上一个项目，免得按钮作用到新项目
      if (projectId !== app.currentId) {
        pushNotice(staleProjectText(projectId, entry.text), { sticky: entry.sticky, key: staleProjectKey(projectId, key), core: true });
      } else {
        pushNotice(entry.text, { sticky: entry.sticky, key, action: noticeAction(entry.action), core: true, projectId });
      }
      continue;
    }
    const action = entry.action ? noticeAction(entry.action) : undefined;
    pushNotice(entry.text, { sticky: entry.sticky, key, action, core: true });
  }
}

/** 人工处理过的实体失效的名单与留着没重新解析的资料（RegisteredDialog 显示）；切换项目后不显示。 */
export const registeredView = $state({ projectId: null as string | null, loss: null as RegisteredLoss | null, seen: false });

function registeredNotice(loss: RegisteredLoss): string {
  const selections = loss.selections?.length ?? 0;
  if (selections === 0) {
    return t("registered.notice", { count: loss.total });
  }
  return loss.total > 0
    ? t("registered.notice.both", { count: loss.total, selections })
    : t("registered.notice.selections", { selections });
}

/**
 * 任何命令（含后台推进）的结果里带了 `registered_loss`：失效了的给一条不自动消失的提示，点开看怎么重新登记；
 * 用户自己点出来的命令留下了资料时，直接打开名单等他确认。
 */
function showRegistered(name: CommandName, params: object, outcome: Outcome<unknown>, epoch: number, projectId: string | null, background: boolean): void {
  const loss = lossOf(outcome.data);
  // 只列名单的查询由名单自己处理，不弹出来。
  if (!loss || (params as { list_registered?: boolean }).list_registered) {
    return;
  }
  if (epoch !== projectEpoch) {
    if (hasLoss(loss)) {
      pushNotice(staleProjectText(projectId, registeredNotice(loss)), { key: `registered:${projectId ?? ""}` });
    }
    return;
  }
  // 失效了的还没看过就并在一起；留着没做的，新结果没提就还留着。
  const before = registeredView.projectId === projectId ? registeredView.loss : null;
  const merged = mergeLoss(before && !registeredView.seen ? { ...before, held: undefined } : null, loss);
  registeredView.loss = { ...merged, held: heldAfter(before?.held, loss.held, name === "doc.reparse") };
  registeredView.projectId = projectId;
  registeredView.seen = false;
  if (loss.kept && !hasLoss(loss)) {
    // 后台每推进一轮都可能有一条：同一项目只留最新的，过一会儿自己消失。
    pushNotice(t("registered.kept", { count: loss.kept }), { sticky: false, key: `registered-kept:${projectId ?? ""}`, projectId });
  }
  if (loss.held && !background) {
    openOverlay("registered");
  }
  if (hasLoss(loss)) {
    pushNotice(registeredNotice(registeredView.loss), {
      key: `registered:${projectId ?? ""}`,
      projectId,
      action: { label: t("registered.view"), run: () => openOverlay("registered") },
    });
  }
}

/**
 * 一条命令回来以后显示它带的提示与回执（`name` 是给用户看的命令名或功能名）。显示时出错不往外抛：命令已经做完，结果照样要交回，后台循环也不能因此停；
 * 但要说一声，不然用户以为什么都没发生。出错的原文只进控制台。
 */
function present(name: string, epoch: number, projectId: string | null, show: () => void): void {
  try {
    show();
  } catch (error) {
    console.error(name, error);
    const text = t("notice.show_failed", { command: name.replace(".", " ") });
    pushNotice(epoch === projectEpoch ? text : staleProjectText(projectId, text), { key: `show_failed:${name}:${projectId ?? ""}` });
  }
}

/** 提示条按钮做的事；做不了（命令不在清单里）的不放按钮。 */
/** 别的项目的提示的写法：文字前标“上一个项目（称呼）：”。 */
function staleProjectText(projectId: string | null, text: string): string {
  return t("notice.other_project", { name: projectLabelById(projectId), text });
}

/** 别的项目的提示另立归类键：新项目里同类的提示不顶掉它，它也不顶掉新项目的。 */
function staleProjectKey(projectId: string | null, key: string | undefined): string | undefined {
  return key === undefined ? undefined : `${key}@${projectId ?? ""}`;
}

/** 切到别的项目：带项目级动作、又不是这个项目的提示去掉按钮，文字标上一个项目，提示留到用户关掉。 */
function retireProjectNotices(next: string | null): void {
  app.notices = app.notices.map((notice) =>
    notice.projectId !== undefined && notice.projectId !== next && notice.action
      ? { ...notice, action: undefined, text: staleProjectText(notice.projectId, notice.text), key: staleProjectKey(notice.projectId, notice.key) }
      : notice,
  );
}

function noticeAction(action: NoticeAction): Notice["action"] {
  const label = t(actionLabel(action));
  switch (action.kind) {
    case "extract":
      return available("extract.run") ? { label, run: () => void startExtract(action.stale ? { stale: true } : {}) } : undefined;
    case "backfill":
      return available("extract.run") ? { label, run: () => void startExtract({ all: true }) } : undefined;
    case "retry_failed":
      return available("extract.run") ? { label, run: () => void startExtract({ retry_failed: true }) } : undefined;
    case "graph_failures":
      return availableAll(["pipeline.status", "pipeline.failures", "pipeline.retry"]) ? { label, run: () => openGraphFailures() } : undefined;
    case "models":
      return available("llm.config-list") ? { label, route: { page: "settings", section: "models", ...(action.config ? { target: action.config } : {}) } } : undefined;
    case "test":
      return available("llm.test")
        ? { label, route: { page: "settings", section: "models", ...(action.config ? { target: action.config } : {}), run: action.quick ? "quick" : "full" } }
        : undefined;
  }
}

/** 调用一条命令；核心的一次性提示进提示栏。通道本身出错时给固定文案，不带任何细节。 */
/**
 * 前台只登记（ADR-0052 D174 第 4 点）：有后台推进时，导入、重新解析、填口令只登记（`until = none`），处理交给后台；
 * 核心不接受这个参数或没有后台推进时不加，命令照旧接着跑完。
 */
export function registerOnly(name: CommandName): { until?: "none" } {
  return availableAll(["pipeline.run", "pipeline.status"]) && hasArg(name, "until") ? { until: "none" } : {};
}

/** 记一条的“只登记”：有后台推进且核心接受 `no_parse` 时不在前台解析。 */
export function noteRegisterOnly(): { no_parse?: true } {
  return availableAll(["pipeline.run", "pipeline.status"]) && hasArg("note.add", "no_parse") ? { no_parse: true } : {};
}

// 本窗口的写命令完成后唤醒后台推进（ADR-0052 D174 第 4 点）：只按命令清单里的副作用判断，不看结果。
const writeListeners = new Set<() => void>();

/** 登记“写命令完成”的监听；返回注销函数。 */
export function onWriteDone(listener: () => void): () => void {
  writeListeners.add(listener);
  return () => writeListeners.delete(listener);
}

/** 本窗口在跑的前台写命令数（后台推进本身不算）。 */
let foregroundWrites = 0;

function isForegroundWrite(name: string): boolean {
  const effect = manifest.get(name)?.effect;
  return effect !== undefined && effect !== "read_only" && name !== "pipeline.run";
}

/**
 * 本窗口有没有前台写命令在跑（BUG-11）：有就不发后台推进的调用。Rust 一侧在写命令开始时已经让后台让行，
 * 这时再发只会一开始就让行返回，白白开一次项目库、和前台争用；写命令结束时 [`onWriteDone`] 唤醒后台。
 */
export function foregroundBusy(): boolean {
  return foregroundWrites > 0;
}

/** 写命令开始：计入前台；返回结束时调用的函数（出前台并唤醒后台推进）。 */
function beforeCommand(name: string): () => void {
  if (!isForegroundWrite(name)) {
    return () => {};
  }
  foregroundWrites += 1;
  return () => {
    foregroundWrites = Math.max(0, foregroundWrites - 1);
    for (const listener of writeListeners) {
      listener();
    }
  };
}

export async function call<T>(name: CommandName, params: object, token?: string): Promise<Outcome<T>> {
  return callWith<T>(name, params, token, false, false);
}

/**
 * 界面定时发的查询（负责人 2026-12-17 定）：后台循环里的 `pipeline status` 与后台推进、面板与语义分析页的定时刷新。不是用户发起的，
 * 不让后端引擎池的闲置计时重新开始；不然窗口开着，主密钥就永远不会因闲置而释放。用户点出来的调用一律用 `call`。
 */
export async function callBackground<T>(name: CommandName, params: object, token?: string): Promise<Outcome<T>> {
  return callWith<T>(name, params, token, false, true);
}

/** 用户正等着看的只读调用（BUG-14）：在后端的只读队列里排到队首。预览、回资料页的名单、新页面的第一批读取用它。 */
export async function callUrgent<T>(name: CommandName, params: object): Promise<Outcome<T>> {
  return callWith<T>(name, params, undefined, true, false);
}

/**
 * 这一页的普通读取（BUG-29）：带上当前页面的队列标签。离开页面（换页、换打开的资料）时，后端把这一页排着、还没开始的
 * 摘掉，不再做；已经开始的照常做完。只给页面自己的、离开就没用了的读取用（阅读器的逐条定位、子件实体、检索的文件名），
 * 全局的读取（顶栏、统计、后台循环）用 `call`，不会被摘掉。摘掉的那条返回失败，调用方这时已离开页面，照常丢弃结果即可。
 */
export async function callPage<T>(name: CommandName, params: object): Promise<Outcome<T>> {
  const tag = pageQueue;
  const outcome = await callWith<T>(name, params, undefined, false, false, tag);
  // 离开页面时被后端摘掉的（标签已换掉、后端回“已离开页面”）：整条吞掉，不带错误、不进提示条，
  // 免得用户一换页就看到报错（验收 12-17）。调用方这时已离开页面，照常丢弃结果。
  if (!outcome.ok && outcome.error?.code === "CONFLICT" && tag !== pageQueue) {
    return { ok: false, dropped: true, notices: [], suggestions: [] };
  }
  return outcome;
}

/** 一轮能整轮摘掉的普通读取（见 [`readRound`]）。 */
export interface ReadRound {
  call<T>(name: CommandName, params: object): Promise<Outcome<T>>;
  /** 摘掉这一轮排着、还没开始的，之后再用这一轮发的也不执行；已经开始的照常做完。 */
  drop(): void;
}

let roundSeq = 0;

/**
 * 页内也要能摘的普通读取：换了选中的一条、换了筛选，页面没变，[`callPage`] 的标签不会换。自成一轮，带自己的队列标签，
 * 不要了就 `drop()`。被摘掉的返回 `dropped`，不带错误、不进提示条。离开页面时由用它的页面自己 `drop()`。
 */
export function readRound(): ReadRound {
  roundSeq += 1;
  const tag = `round-${roundSeq}`;
  let open = 0;
  let dropped = false;
  const gone = <T>(): Outcome<T> => ({ ok: false, dropped: true, notices: [], suggestions: [] });
  return {
    async call<T>(name: CommandName, params: object): Promise<Outcome<T>> {
      if (dropped) {
        return gone<T>();
      }
      open += 1;
      const outcome = await callWith<T>(name, params, undefined, false, false, tag);
      open -= 1;
      return dropped && !outcome.ok && outcome.error?.code === "CONFLICT" ? gone<T>() : outcome;
    },
    drop(): void {
      if (!dropped && open > 0) {
        void cancelCommand(tag).catch(() => false);
      }
      dropped = true;
    },
  };
}

/** 当前页面的队列标签。 */
let pageQueue = "page-0";
let pageSeq = 0;

/** 当前页面的队列标签（测试用）。 */
export function currentPageQueue(): string {
  return pageQueue;
}

/** 路由换了页、或换了打开的资料：换一个队列标签，并摘掉上一页排着的读取（BUG-29）。 */
function leavePageIfChanged(previous: Route, next: Route): void {
  const docOf = (route: Route): string | undefined => (route.page === "docs" ? route.doc : undefined);
  if (previous.page !== next.page || docOf(previous) !== docOf(next)) {
    rotatePageQueue();
  }
}

/** 换一个队列标签，并摘掉上一页排着的读取（切换项目时不管页面变没变都换）。 */
function rotatePageQueue(): void {
  // 切页（换页、换打开的资料、切换项目）：核心随上一页的命令发来的、不 sticky 的提示条收掉（UI-BATCH-2）；
  // sticky 的留到用户关掉（可能只发一次，如启动时的主密钥提醒），界面自己发的不动。
  app.notices = app.notices.filter((notice) => !(notice.core && !notice.sticky));
  const left = pageQueue;
  pageSeq += 1;
  pageQueue = `page-${pageSeq}`;
  void cancelCommand(left).catch(() => false);
}

/** 本窗口还没回来的读取（定时的、`giveWay` 的不算），和最近一条什么时候回来的。 */
let readsOpen = 0;
let readEndedAt = 0;
/** 别的读取歇下来这么久，才接着翻页：页面的几条读取常常一条接一条，中间的空当不算歇下来。 */
const QUIET_MS = 200;

/** 等本窗口别的读取都回来、并且歇下来；`stop` 为真就不等了。 */
async function readsQuiet(stop: () => boolean): Promise<void> {
  while (!stop() && (readsOpen > 0 || Date.now() - readEndedAt < QUIET_MS)) {
    await new Promise((resolve) => setTimeout(resolve, QUIET_MS / 4));
  }
}

/** `giveWay`：这条是给别的读取让路的翻页，不算在“还没回来的读取”里。 */
async function callWith<T>(name: CommandName, params: object, token: string | undefined, urgent: boolean, background: boolean, queue?: string, giveWay = false): Promise<Outcome<T>> {
  const epoch = projectEpoch;
  const projectId = app.currentId;
  const written = beforeCommand(name);
  const counted = !background && !giveWay && manifest.get(name)?.effect === "read_only";
  readsOpen += counted ? 1 : 0;
  const done = (): void => {
    if (counted) {
      readsOpen -= 1;
      readEndedAt = Date.now();
    }
    written();
  };
  let outcome: Outcome<T>;
  try {
    outcome = await run<T>(name, params, token, urgent, background, queue);
  } catch {
    outcome = channelError<T>();
  }
  try {
    // 分两次：前一个出错，后一个照样显示。失效回执核心只给一次，丢了就找不回来。
    present(name, epoch, projectId, () => pushCoreNotices(outcome, epoch, projectId));
    present(name, epoch, projectId, () => showRegistered(name, params, outcome, epoch, projectId, background));
  } finally {
    done();
  }
  return outcome;
}

/** 处理已发起的专用流调用，在发起项目的提示区交付核心提示。 */
export async function withStreamNotices<T>(request: Promise<Outcome<T>>): Promise<Outcome<T>> {
  const epoch = projectEpoch;
  const projectId = app.currentId;
  let outcome: Outcome<T>;
  try {
    outcome = await request;
  } catch {
    outcome = channelError<T>();
  }
  present(t("nav.qa"), epoch, projectId, () => pushCoreNotices(outcome, epoch, projectId));
  return outcome;
}

/** 带口令调用（PRS-006）：口令只经过这一次调用，不留在任何状态里。 */
export async function callWithPassword<T>(name: CommandName, params: object, password: string): Promise<Outcome<T>> {
  const epoch = projectEpoch;
  const projectId = app.currentId;
  const done = beforeCommand(name);
  let outcome: Outcome<T>;
  try {
    outcome = await runWithPassword<T>(name, params, password);
  } catch {
    outcome = channelError<T>();
  }
  try {
    present(name, epoch, projectId, () => pushCoreNotices(outcome, epoch, projectId));
    present(name, epoch, projectId, () => showRegistered(name, params, outcome, epoch, projectId, false));
  } finally {
    done();
  }
  return outcome;
}

/** 项目作用域的命令带上界面当前的项目。 */
export function withProject<T extends object>(params: T): T & { project?: string } {
  return app.currentId ? { ...params, project: app.currentId } : params;
}

/** 要实体总数的一处页面。 */
export interface TotalsReader {
  /** 首页是否走高优先。省略时沿用原来的首页与从头重试策略。 */
  urgentFirst?: boolean;
  /** 后台还在往下做，数还会变：头 `STATS_ENOUGH` 个就够了，做完了由页面再要一次。 */
  moving?: () => boolean;
  /** 页面还在不在：要这个数的页面都走了，就不再往下翻。 */
  alive?: () => boolean;
  /** 翻过头 `STATS_ENOUGH` 个以后，每翻完一页、后面还有时，交出目前数到的。 */
  partial?: (soFar: EntityTotals) => void;
}

/** 正在翻的那一条：同一个项目同时只翻一条，后来的加进来一起等。`stopped`：没翻完就停了。 */
let totalsRun: { project: string | null; readers: TotalsReader[]; soFar: EntityTotals | null; stopped: boolean; result: Promise<EntityTotals | null> } | null = null;

/**
 * 当前项目的实体计数（概览与实体子导航用）：沿 `entity stats` 的游标链逐页求和；没有这条命令或取不到时为 null。
 * 实体上万的项目要翻几十页，每页都占着读取的位子，所以：只有第一页算急用；后面的页等本窗口别的读取歇下来才翻，
 * 别的读取至多被它挡一页。还要不要往下翻，每一页都问一遍在等的页面。
 */
export async function entityTotals(reader: TotalsReader = {}): Promise<EntityTotals | null> {
  const project = app.currentId;
  if (!available("entity.stats")) {
    return null;
  }
  const here = (each: TotalsReader): boolean => app.currentId === project && each.alive?.() !== false;
  const wanted = (each: TotalsReader): boolean => here(each) && each.moving?.() !== true;
  if (totalsRun?.project === project) {
    const run = totalsRun;
    run.readers.push(reader);
    if (run.soFar) {
      reader.partial?.(run.soFar);
    }
    const joined = await run.result;
    // 刚决定停下时才加进来的：自己再翻
    return run.stopped && wanted(reader) ? entityTotals(reader) : joined;
  }
  const readers = [reader];
  const gone = (): boolean => !readers.some(here);
  const run: NonNullable<typeof totalsRun> = { project, readers, soFar: null, stopped: false, result: Promise.resolve(null) };
  const stop = (stopping: boolean): boolean => {
    run.stopped ||= stopping;
    return stopping;
  };
  /** 读成的几页一共问了多少个；数到的会少几个，有的页带着不算的。 */
  let asked = 0;
  let failed = false;
  const read = async (limit: number, cursor?: string): Promise<EntityStats | null> => {
    const params = withProject({ limit, ...(cursor ? { cursor } : {}) });
    const urgent = !cursor && (reader.urgentFirst === undefined || (reader.urgentFirst && asked === 0));
    const outcome = await (urgent
      ? callUrgent<EntityStats>("entity.stats", params)
      : callWith<EntityStats>("entity.stats", params, undefined, false, false, undefined, Boolean(cursor)));
    failed = !outcome.ok;
    asked += outcome.ok ? limit : 0;
    return outcome.ok ? (outcome.data ?? null) : null;
  };
  const count = async (): Promise<EntityTotals | null> => {
    const totals = await sumEntityStats(
      async (cursor) => {
        if (cursor) {
          await readsQuiet(gone);
        }
        if (stop(gone())) {
          return null;
        }
        // 概览首读先取够可显示的数。后台还在做时也先取够，免得图谱一变就翻不下去。
        return read(!cursor && (reader.urgentFirst || !readers.some(wanted)) ? STATS_ENOUGH : STATS_PAGE, cursor);
      },
      undefined,
      (soFar) => {
        const plenty = asked >= STATS_ENOUGH;
        if (stop(plenty ? !readers.some(wanted) : gone())) {
          return true;
        }
        if (!plenty) {
          return false;
        }
        run.soFar = { ...soFar, byType: new Map(soFar.byType), complete: false, counting: true };
        for (const each of readers.filter(here)) {
          each.partial?.(run.soFar);
        }
        return false;
      },
    );
    if (totals && failed && asked < STATS_ENOUGH && !gone()) {
      // 头几页翻到一半图谱变了：不写“250+”这种半截数，一次取够头一批
      return sumEntityStats(() => read(STATS_ENOUGH), 1);
    }
    return totals;
  };
  run.result = count().finally(() => {
    if (totalsRun === run) {
      totalsRun = null;
    }
  });
  totalsRun = run;
  return run.result;
}

export function currentProject(): ProjectSummary | null {
  return app.projects.find((project) => project.id === app.currentId) ?? null;
}

export function projectById(id: string | null): ProjectSummary | null {
  return app.projects.find((project) => project.id === id) ?? null;
}

/**
 * 项目的短称呼（顶栏、切换器的粗体那部分，项目名另行显示）：简称，其次公司名；都没有时（初始化时自动建的默认项目）
 * 叫“默认项目”，再不然用项目名或“未命名项目”。任何情况都不显示项目 ID（gui.md 5.3，#112）。
 */
export function projectTitle(project: ProjectSummary): string {
  return (
    project.short_name ??
    project.company_name ??
    (project.is_default ? t("project.default.name") : (project.project_name ?? t("project.unnamed")))
  );
}

/** 不带公司全称的称呼：简称（没有时公司名）· 项目名，相同只写一次。 */
function projectBaseLabel(project: ProjectSummary): string {
  const base = projectTitle(project);
  const name = project.project_name;
  return name && name !== base ? `${base} · ${name}` : base;
}

/**
 * 项目的称呼（#112、#129）：“简称 · 项目名”，相同只写一次；没简称用公司名；默认项目照旧叫“默认项目”。
 * 清单里还有别的项目同名时加公司全称；连公司全称也相同就到此为止。任何情况都不显示项目 ID（gui.md 5.3）。
 */
export function projectLabel(project: ProjectSummary, all: readonly ProjectSummary[] = app.projects): string {
  const base = projectBaseLabel(project);
  const company = project.company_name;
  const twins = all.filter((other) => other.id !== project.id && projectBaseLabel(other) === base);
  if (twins.length === 0 || !company || company === projectTitle(project) || twins.every((other) => other.company_name === company)) {
    return base;
  }
  return `${base}（${company}）`;
}

/** 按 ID 取称呼；清单里没有这个项目时写“别的项目”，不显示 ID。 */
export function projectLabelById(id: string | null): string {
  const project = projectById(id);
  return project ? projectLabel(project) : t("project.unknown");
}

export function projectArchived(): boolean {
  return currentProject()?.status === "archived";
}

/** 只重读项目清单（#113）：只写 `app.projects`，不动窗口的当前项目；失败时清单不变，返回错误。 */
export async function loadProjectList(): Promise<Outcome<ProjectList>> {
  const outcome = await call<ProjectList>("project.list", {});
  if (outcome.ok && outcome.data) {
    app.projects = outcome.data.projects;
  }
  return outcome;
}

/**
 * 重读项目清单，并定下窗口的当前项目：启动时（窗口还没有项目）取核心的当前项目；之后窗口的项目还在清单里就不换，
 * 命令行 `project use` 换了核心的当前项目，窗口也不跟着换（验收 12-20）；窗口的项目已经不在（被删）时，
 * 换到核心的当前项目并回概览，和切换项目走同一处（#271、#274）。
 */
export async function refreshProjects(): Promise<Outcome<ProjectList>> {
  const outcome = await loadProjectList();
  if (outcome.ok && outcome.data) {
    const coreCurrent = outcome.data.current_id ?? null;
    if (app.currentId === null) {
      app.currentId = coreCurrent;
      // 同一步就标上“还没放出来”：后台推进一见到当前项目就会动手，不能抢在升级前面。
      opening = openProject(coreCurrent);
    } else if (!app.projects.some((project) => project.id === app.currentId)) {
      enterProject(coreCurrent);
    }
  }
  return outcome;
}

/**
 * 窗口换到另一个项目（#271、#274）：先同步回概览、关浮层、清空资料页的记忆，最后才写当前项目。
 * 各页按当前项目重挂（App.svelte 的 `{#key app.currentId}`），写当前项目时路由已经是概览，旧的资料路由不会被记成新项目的。
 */
function enterProject(id: string | null): void {
  // 切换项目（UI-BATCH-2）：旧项目不 sticky 的核心提示收掉（rotatePageQueue），切换前发出、之后才回来的调用不再推它们
  projectEpoch += 1;
  rotatePageQueue();
  app.route = { page: "overview" };
  app.overlay = null;
  docsMemory.project = null;
  docsMemory.route = null;
  docsMemory.key = "";
  docsMemory.offset = 0;
  docsMemory.scroll = 0;
  retireProjectNotices(id);
  app.stats = null;
  app.currentId = id;
  app.historyTick += 1;
  opening = openProject(id);
}

/** 最近一次打开项目；又换了项目时，前一次的结果作废。 */
let opening: Promise<void> = Promise.resolve();
let openSeq = 0;
/** 核心用提示代码区分打不开项目库的几种情形，不按错误码或说明文字猜。 */
const OPEN_FAILURES: Record<string, NonNullable<ProjectOpening["reason"]>> = {
  "database.newer": "newer",
  "database.backup_failed": "backup",
  "database.damaged": "damaged",
};
function openFailure(error: NonNullable<Outcome<unknown>["error"]> | undefined): NonNullable<ProjectOpening["reason"]> | undefined {
  return error?.advice && OPEN_FAILURES[error.advice.code];
}
/** 核版本用的资料编号：不对应任何资料。 */
const NO_DOCUMENT = `doc_${"0".repeat(32)}`;
/** 项目库被别的程序占着时：先隔 2 秒试几次，之后每半分钟一次，直到打开或换走。 */
const BUSY_RETRY_MS = 2000;
const BUSY_LATER_MS = 30_000;
const QUICK_TRIES = 6;
/** 核心等写锁至多 5 秒（crates/clairmap-core/src/infra/db），留一点起步的时间。 */
const LOCK_WAIT_MS = 7000;

/** 正在跑的升级，按项目记：切走再切回时接着等同一次。同一个库升级两次，后一次等不到写锁，会误报失败。 */
const upgrades = new Map<string, Promise<Outcome<ProjectStats>>>();

/**
 * 升级项目库：`project.stats` 打开项目库时升级。带上进度标记就不从引擎池借位子（crates/clairmap-gui/src/app.rs 的
 * `run_command`）：普通读取只有一个位子，升级占住它，换到别的项目也什么都读不出来。
 */
function upgradeProject(id: string): Promise<Outcome<ProjectStats>> {
  const running = upgrades.get(id);
  if (running) {
    return running;
  }
  const started = call<ProjectStats>("project.stats", { project: id }, newToken()).finally(() => upgrades.delete(id));
  upgrades.set(id, started);
  return started;
}

/**
 * 换新版后头一次打开旧项目，先升级项目库再放出页面：发现、实体、检索这些只读命令不升级，版本旧就报冲突，各页也不会自己重取。
 * 平时只多核一次版本（`finding.marks` 先核版本，再按主键查一行），排在高优先的一道，不等上一页没读完的，也不等统计；
 * 报冲突的才用 `project.stats` 升级并等它做完。
 */
async function openProject(id: string | null): Promise<void> {
  openSeq += 1;
  const mine = openSeq;
  if (id === null || !availableAll(["finding.marks", "project.stats"])) {
    app.opening = null;
    return;
  }
  // 这个项目正在升级（切走又切回）：不必再核。
  let phase: "checking" | "upgrading" = "upgrading";
  if (!upgrades.has(id)) {
    app.opening = { projectId: id, phase: "checking", error: null };
    const checked = await callUrgent("finding.marks", { project: id, doc: [NO_DOCUMENT] });
    if (mine !== openSeq) {
      return;
    }
    const reason = openFailure(checked.error);
    if (checked.error && reason) {
      // 升级帮不上：照实说，不去试。
      app.opening = { projectId: id, phase: "failed", reason, error: checked.error };
      closeBlockedOverlay();
      app.ready = true;
      return;
    }
    if (checked.ok || checked.error?.code !== "CONFLICT") {
      app.opening = null;
      return;
    }
    // 版本旧才是要升级；其余冲突是正忙，不先写“正在升级”。
    phase = checked.error.advice?.code === "database.behind" ? "upgrading" : "checking";
  }
  app.opening = { projectId: id, phase, error: null };
  closeBlockedOverlay();
  // 启动时直接打开旧项目：界面先出来，升级期间也能换到别的项目。
  app.ready = true;
  for (let tries = 1; ; tries += 1) {
    // 等不到写锁的几秒就报忙；过了还没回来，就是轮到自己在升级了。
    const turn = setTimeout(() => {
      if (mine === openSeq) {
        app.opening = { projectId: id, phase: "upgrading", error: null };
      }
    }, LOCK_WAIT_MS);
    const upgraded = await upgradeProject(id);
    clearTimeout(turn);
    if (mine !== openSeq) {
      return;
    }
    if (upgraded.ok) {
      app.stats = upgraded.data ?? null;
      app.opening = null;
      return;
    }
    const error = upgraded.error ?? { code: "INTERNAL", message: t("error.ipc") };
    // 冲突有两种：被别的程序占着，或项目正在别处删除。看项目清单分清，不按说明文字猜。
    const reason = openFailure(error);
    const gone = error.code === "NOT_FOUND" || (error.code === "CONFLICT" && !reason && !(await stillListed(id)));
    if (mine !== openSeq) {
      return;
    }
    if (gone) {
      app.opening = { projectId: id, phase: "failed", reason: "gone", error: null };
      return;
    }
    if (reason || error.code !== "CONFLICT") {
      app.opening = { projectId: id, phase: "failed", reason: reason ?? "error", error };
      return;
    }
    app.opening = { projectId: id, phase: "waiting", error: null };
    await new Promise((resolve) => setTimeout(resolve, tries < QUICK_TRIES ? BUSY_RETRY_MS : BUSY_LATER_MS));
    if (mine !== openSeq) {
      return;
    }
  }
}

/** 项目还在清单里、没有在删除。清单读不到时当作还在。 */
async function stillListed(id: string): Promise<boolean> {
  const listed = (await callUrgent<ProjectList>("project.list", {})).data;
  return !listed || listed.projects.some((project) => project.id === id && project.status !== "deleting");
}

/** 项目库没升级好之前打不开的浮层：都要读写当前项目，这时只会报忙或版本不匹配。 */
const PROJECT_OVERLAYS: readonly Overlay[] = ["import", "note", "palette", "classify", "reading-updates"];

/** 这个浮层现在能不能开；不能时说明原因。核版本只要一小会儿，不拦。 */
function overlayAllowed(overlay: Overlay): boolean {
  if (app.opening === null || app.opening.phase === "checking" || !PROJECT_OVERLAYS.includes(overlay)) {
    return true;
  }
  pushNotice(t("opening.blocked"), { key: "opening.blocked", sticky: false });
  return false;
}

function closeBlockedOverlay(): void {
  if (PROJECT_OVERLAYS.includes(app.overlay)) {
    app.overlay = null;
  }
}

/** 升级失败后重试。 */
export function retryOpening(): Promise<void> {
  opening = openProject(app.currentId);
  return opening;
}

/** 重新取当前项目的统计（概览与左栏的待处理数）。命令不可用或取不到时为 null。 */
export async function refreshStats(urgent = false): Promise<void> {
  let seen: Promise<void>;
  do {
    seen = opening;
    await seen;
  } while (seen !== opening);
  const id = app.currentId;
  if (!available("project.stats") || !id || app.opening) {
    app.stats = null;
    return;
  }
  const outcome = await (urgent ? callUrgent : call)<ProjectStats>("project.stats", withProject({}));
  // 等的时候换了项目：旧项目的数字不盖过去。
  if (app.currentId === id) {
    app.stats = outcome.data ?? null;
  }
}

/** 待处理的总数（左栏的角标）。 */
export function pendingTotal(): number {
  const attention = app.stats?.attention;
  return attention ? attention.awaiting_password + attention.parse_failed + attention.held : 0;
}

/** 切换当前项目：清空当前位置与浮层，回到概览（第 6.2 节）。 */
export async function switchProject(id: string): Promise<Outcome<unknown>> {
  const outcome = await call("project.use", { project: id });
  // 核心没换成（如项目刚被别处删掉）：窗口也不换，调用方显示错误
  if (outcome.ok) {
    enterProject(id);
  }
  await refreshProjects();
  await refreshStats();
  return outcome;
}

export async function refreshMask(): Promise<void> {
  const outcome = await call<ConfigEntry>("config.get", { key: MASK_KEY });
  app.mask = outcome.data ? outcome.data.value === true : null;
}

/** 切换遮挡模式（SEC-012）：改全局配置，核心照常记审计；改完重新读生效值（项目层或环境变量可能仍然要求遮挡）。 */
export async function setMask(enabled: boolean): Promise<Outcome<ConfigChange>> {
  const outcome = await call<ConfigChange>("config.set", {
    key: MASK_KEY,
    value: enabled ? "true" : "false",
  });
  await refreshMask();
  return outcome;
}

/** 启动：先取显示规则与命令清单，再取遮挡模式、项目（旧项目先升级）与统计。 */
export async function start(): Promise<void> {
  try {
    rules = await displayRules();
    manifest = new Map((await commandManifest()).map((entry) => [entry.name, entry]));
  } catch {
    app.fatal = t("error.start");
    return;
  }
  if (rules.names.length === 0 || rules.content.length === 0) {
    app.fatal = t("error.start");
    return;
  }
  // 升级可能要等很久，设置页这期间能打开：遮挡设置先取，它不看项目。
  await refreshMask();
  const projects = await refreshProjects();
  if (!projects.ok) {
    const { message, hint } = projects.error ?? { message: t("error.start") };
    app.fatal = hint ? `${message}。${hint}` : message;
    return;
  }
  // 统计先等项目打开完。
  await refreshStats();
  app.ready = true;
}

/**
 * 运行一个长操作：同一时间只有一个，进度事件按标记对到它上面。连同开始时的项目一起返回：
 * 途中切了项目，回执仍记在开始时的项目名下（#112、#129）。
 */
async function runJob<T>(kind: Job["kind"], name: CommandName, params: object): Promise<{ outcome: Outcome<T>; projectId: string | null }> {
  const token = newToken();
  const projectId = app.currentId;
  app.job = { kind, token, progress: null, projectId, startedAt: Date.now() };
  try {
    return { outcome: await call<T>(name, params, token), projectId };
  } finally {
    app.job = null;
  }
}

export function applyProgress(progress: Progress): void {
  if (app.job && app.job.token === progress.token) {
    app.job.progress = progress;
  }
  progressWatchers.get(progress.token)?.(progress);
}

/** 不占“长操作”位置的调用（如模型测试）自己看进度：按标记登记，返回注销函数。 */
const progressWatchers = new Map<string, (progress: Progress) => void>();

export function watchProgress(token: string, handler: (progress: Progress) => void): () => void {
  progressWatchers.set(token, handler);
  return () => progressWatchers.delete(token);
}

/** 请求取消一次带进度标记的调用；通道出错时当作没找到。 */
export async function cancelCall(token: string): Promise<boolean> {
  try {
    return await cancelCommand(token);
  } catch {
    return false;
  }
}

export interface ImportOptions {
  recursive: boolean;
  source: string;
  depth?: number | null;
  include?: string[];
  exclude?: string[];
  maxSize?: string;
  skipHidden?: boolean;
  noOcr?: boolean;
  /** 制表符分隔的 .txt 按表格读（D201）；不勾不传，界面不传 `auto`。 */
  readAsTable?: boolean;
  /** 按批次的人工类别（分类表里的 ID）与标签（ING-017）；核心的 import 接受这两个参数时才给。 */
  category?: string;
  tags?: string[];
}

/** 导入待导入列表里的路径（ING-001）；完成后提示计数，点提示把资料筛到这一批。 */
export async function startImport(options: ImportOptions): Promise<Outcome<ImportReport> | null> {
  const paths = [...app.staged];
  if (paths.length === 0 || app.job) {
    return null;
  }
  const source = options.source.trim();
  const maxSize = options.maxSize?.trim() ?? "";
  app.overlay = null;
  const { outcome, projectId } = await runJob<ImportReport>(
    "import",
    "import",
    withProject({
      paths,
      recursive: options.recursive,
      max_items: 200,
      ...(source === "" ? {} : { source }),
      ...(options.depth != null ? { depth: options.depth } : {}),
      ...(options.include && options.include.length > 0 ? { include: options.include } : {}),
      ...(options.exclude && options.exclude.length > 0 ? { exclude: options.exclude } : {}),
      ...(maxSize === "" ? {} : { max_size: maxSize }),
      ...(options.skipHidden ? { skip_hidden: true } : {}),
      ...(options.noOcr ? { no_ocr: true } : {}),
      ...(options.readAsTable ? { read_as: "table" } : {}),
      ...(options.category ? { category: options.category } : {}),
      ...(options.tags?.length ? { tag: options.tags } : {}),
      ...registerOnly("import"),
    }),
  );
  const report = outcome.data;
  if (report) {
    app.staged = [];
    const text = importDoneText(report.counts, report.category?.kept);
    const route: Route = { page: "docs", filters: { batch: report.batch.batch_id } };
    pushActivity({ kind: "import", ok: outcome.ok, text, route }, projectId);
    // 途中切了项目：“查看这一批”会在别的项目里找这一批，不带按钮，写明是哪个项目的
    if (projectId === app.currentId) {
      pushNotice(text, { action: { label: t("activity.import.view"), route }, sticky: false });
    } else {
      pushNotice(t("notice.other_project", { name: projectLabelById(projectId), text }), { sticky: false });
    }
  } else {
    pushActivity({ kind: "import", ok: false, text: outcome.error?.message ?? t("error.ipc") }, projectId);
  }
  await refreshStats();
  return outcome;
}

/** 接着解析队列里的任务（解析是后台过程，进度在活动中心）。 */
export async function startParse(params: object = {}): Promise<Outcome<ParseRun> | null> {
  if (app.job) {
    return null;
  }
  const { outcome, projectId } = await runJob<ParseRun>("parse", "parse.run", withProject(params));
  const summary = outcome.data;
  if (summary) {
    pushActivity({
      kind: "parse",
      ok: outcome.ok,
      text: t("activity.parse.done", { done: summary.done, failed: summary.failed }),
      route: { page: "docs", filters: {} },
    }, projectId);
  } else {
    pushActivity({ kind: "parse", ok: false, text: outcome.error?.message ?? t("error.ipc") }, projectId);
  }
  await refreshStats();
  return outcome;
}

/** 抽取（extract.run）：缺省只处理队列；`stale` 按新规则重抽，`retry_failed` 重试失败的，`doc` 只抽一份。 */
export async function startExtract(params: object = {}): Promise<Outcome<ExtractRun> | null> {
  if (app.job) {
    return null;
  }
  if (app.findingRun?.projectId === app.currentId) {
    // 上一次风险分析的回执说的是重抽之前的事
    app.findingRun = null;
  }
  const { outcome, projectId } = await runJob<ExtractRun>("extract", "extract.run", withProject(params));
  const summary = outcome.data;
  if (summary) {
    pushActivity({
      kind: "extract",
      ok: outcome.ok,
      text: t("activity.extract.done", { done: summary.done, failed: summary.failed, added: summary.mentions_new }),
    }, projectId);
  } else {
    pushActivity({ kind: "extract", ok: false, text: outcome.error?.message ?? t("error.ipc") }, projectId);
  }
  return outcome;
}

let findingRunSeq = 0;

/** 当前项目的风险分析是不是正在本窗口里跑（发现页的按钮与提示据此显示，离开页面再回来也在）。 */
export function findingRunning(): boolean {
  return app.job?.kind === "finding" && app.job.projectId === app.currentId;
}

/**
 * 风险分析（finding.run，BUG-11）：按前台长任务跑（gui.md 第 6.16 节），活动中心里占一行、能停止，
 * 完成后收进“刚完成”。结果留在 `app.findingRun`，离开发现页再回来仍在。另有长操作在跑时不开始，返回 null。
 */
/**
 * 一次风险分析结果的说明（BUG-11）。停下、让开、没做完时照实写保存了几份、还剩几份；
 * “后台会接着做”只在后台流水线真会接着做风险分析时写（`backgroundRisk`，见 pipeline.ts 的 `backgroundDoesRisk`），
 * 否则写明要点“继续风险分析”。
 */
export function findingRunText(data: FindingRunResult, backgroundRisk: boolean): string {
  const ids = data.count_only ?? [];
  // 没处理完的份数、还在清理，不管这次是怎么停的都写，而且写在最前面
  const queued = `${data.unfinished ? unfinishedText(data.unfinished, data.unfinished_sandbox) : ""}${data.cleaning ? t("findings.cleaning") : ""}`;
  const text = `${queued}${findingRunProgress(data, backgroundRisk)}${data.caveats?.includes("partly_read") ? t("findings.partly_read") : ""}`;
  return ids.length === 0 ? text : `${text}${t("findings.run.count_only", { count: ids.length, ids: ids.join("、") })}`;
}

function findingRunProgress(data: FindingRunResult, backgroundRisk: boolean): string {
  // 资料要先重抽：接着算也是 0 份，只说重抽。
  const lead = data.documents > 0 ? t("findings.run.saved", { documents: data.documents }) : "";
  if (data.reextracting) {
    return `${lead}${t("findings.run.reextracting", { count: data.reextracting.toLocaleString() })}`;
  }
  if (data.reextract_first) {
    return `${lead}${t("findings.run.reextract", { count: data.reextract_first.toLocaleString() })}`;
  }
  // 另有一句写还有几份没处理完时，这里不再报别的剩余数
  const counted = Boolean(data.unfinished || data.cleaning);
  if (data.interrupted) {
    return t(data.pending === 0 || counted ? "findings.run.stopped.saved" : "findings.run.stopped", { documents: data.documents, pending: data.pending });
  }
  if (data.yielded && !data.caught_up && !backgroundRisk) {
    return t(data.pending === 0 || counted ? "findings.run.yielded.saved" : "findings.run.yielded", { documents: data.documents, pending: data.pending });
  }
  const done = t(data.findings_gone > 0 ? "findings.run.done.gone" : "findings.run.done", {
    documents: data.documents,
    new: data.findings_new,
    changed: data.findings_changed,
    gone: data.findings_gone,
    pending: data.unfinished ?? data.pending,
  });
  if (data.caught_up) {
    return `${done}${unreadText(data)}`;
  }
  // 这次该做的做完了，没追平另有原因：失败的、图谱放不下的、旧结果还没按新规则重算的，有几样写几样。
  if (data.pending === 0 || counted) {
    const rules = data.rules_changed && !data.rules_changed.recalculating ? data.rules_changed : null;
    const reasons = [
      data.failed > 0 ? t("findings.run.failures", { count: data.failed }) : "",
      unreadText(data),
      rules ? t("findings.run.rules", { count: rules.documents.toLocaleString() }) : "",
      data.waiting_upstream && data.upstream_failed ? t("findings.run.blocked") : data.waiting_upstream && !data.unpublished ? t("findings.run.waiting", { count: data.waiting_upstream.toLocaleString() }) : "",
      data.shared_pending ? t(backgroundRisk ? "findings.run.more" : "findings.run.shared") : "",
    ].join("");
    if (reasons !== "" || counted) {
      return `${done}${reasons}`;
    }
  }
  if (backgroundRisk) {
    return `${done}${t("findings.run.more")}`;
  }
  return `${done}${data.pending === 0 ? t("findings.run.incomplete") : t("findings.run.more_manual", { pending: data.pending })}`;
}

/**
 * 风险分析（finding.run）作为前台的长操作。`{}` 是继续：接着做上次停下或没做完的（核心保留了那次的计划）。
 * `backgroundRisk` 在结束时问一次后台会不会接着做风险分析，决定说明怎么写；不给时按不会。
 */
export async function startFindingRun(
  params: { all?: true; stale?: true; retry_failed?: true },
  backgroundRisk: () => boolean = () => false,
): Promise<Outcome<FindingRunResult> | null> {
  if (app.job) {
    return null;
  }
  const projectId = app.currentId;
  if (app.findingRun?.projectId === projectId) {
    app.findingRun = null;
  }
  const { outcome } = await runJob<FindingRunResult>("finding", "finding.run", withProject(params));
  const data = outcome.data;
  let text: string;
  if (data) {
    text = findingRunText(data, backgroundRisk());
  } else {
    text = outcome.error?.message ?? t("error.ipc");
  }
  const ok = outcome.ok && data !== undefined && data !== null;
  findingRunSeq += 1;
  app.findingRun = { projectId, ok, text, stamp: findingRunSeq, reextract: Boolean(data?.reextract_first || data?.reextracting) };
  activitySeq += 1;
  app.activity.unshift({ kind: "finding", ok, text, id: activitySeq, projectId, route: { page: "findings", filters: {} } });
  if (app.activity.length > 20) {
    app.activity.length = 20;
  }
  if (ok) {
    pushNotice(text, { sticky: false, key: "findings.run" });
  }
  return outcome;
}

/** 模型服务用不了而停下时的说明与接着跑的办法。 */
function stoppedText(report: Pick<LlmRunReport, "stopped">): string {
  return report.stopped ? report.stopped.message + t("activity.llm.stopped.resume") : "";
}

/** 语义分析（llm.run）：入队后逐块处理，进度在活动中心；结束后记一条活动。 */
export async function startAnalysis(params: object = {}): Promise<Outcome<LlmRunReport> | null> {
  if (app.job) {
    return null;
  }
  const { outcome, projectId } = await runJob<LlmRunReport>("llm", "llm.run", withProject(params));
  const report = outcome.data;
  if (report) {
    // 失败的任务（如块数超限）本轮未发布：不算完成，另起一句写明（#180）；命中判断的三种结论单独一句（#212）。
    const counts = runCounts(report.results);
    const text = (report.paused
      ? t("activity.llm.paused", { done: counts.done, remaining: report.remaining })
      : t("activity.llm.done", { done: counts.done, accepted: counts.accepted, skipped: report.skipped?.length ?? 0 })
        + (counts.judged > 0 ? t("activity.llm.done.judged", { yes: counts.judgedTrue, no: counts.judgedFalse, uncertain: counts.uncertain }) : ""))
      + (counts.partial > 0 ? t("activity.llm.done.partial", { count: counts.partial, judged: counts.partialJudged, missed: counts.partialMissed }) : "")
      + (counts.failed > 0 ? t("activity.llm.done.failed", { failed: counts.failed }) : "")
      + stoppedText(report);
    pushActivity({ kind: "llm", ok: outcome.ok && !report.stopped, text, route: { page: "analysis" } }, projectId);
  } else {
    pushActivity({ kind: "llm", ok: false, text: outcome.error?.message ?? t("error.ipc") }, projectId);
  }
  return outcome;
}

/** 恢复队列并接着处理（llm.queue-resume）：同样是活动中心里的长操作；结果是处理之后的队列。 */
export async function resumeAnalysis(): Promise<Outcome<LlmQueueReport> | null> {
  if (app.job) {
    return null;
  }
  const { outcome, projectId } = await runJob<LlmQueueReport>("llm", "llm.queue-resume", withProject({}));
  const report = outcome.data;
  if (report) {
    const open = report.jobs.filter((job) => job.state === "queued" || job.state === "running" || job.state === "paused").length;
    const text = report.stopped
      ? stoppedText(report)
      : report.paused ? t("activity.llm.resume.paused", { remaining: open }) : t("activity.llm.resumed", { remaining: open });
    pushActivity({ kind: "llm", ok: outcome.ok && !report.stopped, text, route: { page: "analysis" } }, projectId);
  } else {
    pushActivity({ kind: "llm", ok: false, text: outcome.error?.message ?? t("error.ipc") }, projectId);
  }
  return outcome;
}

/** 把路径加入待导入列表（去重，保持先后），并打开导入面板（D131：先出面板，点“开始导入”才导入）。 */
export function stage(paths: string[]): void {
  if (paths.length > 0 && !overlayAllowed("import")) {
    return;
  }
  for (const path of paths) {
    if (!app.staged.includes(path)) {
      app.staged.push(path);
    }
  }
  if (paths.length > 0) {
    app.overlay = "import";
  }
}

/** 打开“记一条”，可以预填内容（粘贴的文字）。 */
export function openNote(prefill = ""): void {
  if (!overlayAllowed("note")) {
    return;
  }
  app.notePrefill = prefill;
  app.overlay = "note";
}
