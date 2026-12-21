// 资料导航与分类（gui.md 第 6.4、6.17 节，ADR-0052 D177，command-api.md 第 12.3 节）：契约的形状、筛选与路由的换算，以及数据来源。
//
// - 核心：`doc.facets`、`class.list`、`doc.classify`（已登记进 `COMMANDS`；三条都提供时 `navigation-state.svelte.ts` 用 `coreSource`）。
//   `doc.list` 的新筛选（格式大类、目录、所含实体、标签、类别、敏感级别）按参数级能力发现（`hasArg`）逐个接上，没开放的不传。
// - 模拟：只在 `vite build --mode nav-mock` 的走查构建里可用（__NAV_MOCK__），正常构建里被摇树去掉。
// 都没有时没有来源：导航栏与“设置分类…”不出现，导入面板不显示类别与标签。

import type { Outcome } from "./ipc";

export type FormatGroup =
  | "document"
  | "spreadsheet"
  | "config"
  | "code"
  | "log"
  | "image"
  | "archive"
  | "email"
  | "key_cert"
  | "other"
  | "note";

export type DocFacetKind = "format" | "dir" | "source" | "batch" | "entity" | "tag" | "status" | "category" | "sensitivity";

/** 导航栏里分面的顺序（目录树单独在上面）。 */
export const FACET_ORDER: readonly DocFacetKind[] = ["format", "entity", "tag", "category", "sensitivity", "source", "batch", "status"];

export interface FacetValue {
  /** 筛选用的值；来源与标签是资料里的原文（不可信，只经 SafeText）。 */
  value: string;
  /** 显示名（目录名、批次时间、类别名等；不可信）；与 value 相同时省略。 */
  label?: string;
  count: number;
  /** 目录分面的导入根：完整路径（不可信）。 */
  path?: string;
  has_children?: boolean;
  /** 实体分面：这个大类下各类型。 */
  types?: FacetValue[];
}

export interface Facet {
  facet: DocFacetKind;
  values: FacetValue[];
  more?: boolean;
  unavailable?: boolean;
}

export interface DocFacets {
  total: number;
  facets: Facet[];
  summary_incomplete?: boolean;
}

export type Sensitivity = "normal" | "important" | "core";
export type SensitivityFilter = Sensitivity | "unjudged";

export interface ClassCategory {
  id: string;
  /** 显示名；自定义类别的名字是用户写的文字。 */
  name: string;
  description?: string;
  layer: "builtin" | "app" | "project";
}

export interface ClassList {
  categories: ClassCategory[];
  sensitivities: { id: Sensitivity; name: string }[];
}

export interface DocClassifyParams {
  documents?: string[];
  batch?: string;
  category?: string;
  clear_category?: boolean;
  sensitivity?: Sensitivity;
  clear_sensitivity?: boolean;
  tag?: string[];
  untag?: string[];
}

export interface DocClassifyResult {
  documents: number;
  category_changed: number;
  sensitivity_changed: number;
  tags_added: number;
  tags_removed: number;
}

// —— 筛选 ——

/** 导航带来的筛选（写进资料页的路由）：多选的分面是数组，目录、来源、批次是单值。 */
export interface NavFilters {
  format_group?: string[];
  dir?: string;
  dir_direct?: boolean;
  entity_category?: string[];
  entity_type?: string[];
  tag?: string[];
  category?: string[];
  sensitivity?: string[];
  source?: string;
  batch?: string;
  status?: string[];
}

/** 分面对应的筛选字段与是否多选。 */
export const FACET_FIELD: Record<DocFacetKind, { field: keyof NavFilters; multi: boolean }> = {
  format: { field: "format_group", multi: true },
  dir: { field: "dir", multi: false },
  source: { field: "source", multi: false },
  batch: { field: "batch", multi: false },
  entity: { field: "entity_category", multi: true },
  tag: { field: "tag", multi: true },
  status: { field: "status", multi: true },
  category: { field: "category", multi: true },
  sensitivity: { field: "sensitivity", multi: true },
};

/** 这个取值现在选中了没有。 */
export function isPicked(filters: NavFilters, facet: DocFacetKind, value: string): boolean {
  const { field, multi } = FACET_FIELD[facet];
  const current = filters[field];
  return multi ? Array.isArray(current) && current.includes(value) : current === value;
}

/** 点选一个取值：多选的分面加入或去掉，单选的分面选中或取消。返回新的筛选（不改原对象）。 */
export function toggleFacet(filters: NavFilters, facet: DocFacetKind, value: string): NavFilters {
  const { field, multi } = FACET_FIELD[facet];
  const next: NavFilters = { ...filters };
  if (multi) {
    const current = (filters[field] as string[] | undefined) ?? [];
    const updated = current.includes(value) ? current.filter((item) => item !== value) : [...current, value];
    (next as Record<string, unknown>)[field] = updated.length > 0 ? updated : undefined;
  } else {
    (next as Record<string, unknown>)[field] = filters[field] === value ? undefined : value;
  }
  if (facet === "dir") {
    next.dir_direct = undefined;
  }
  return next;
}

/** 实体类型（实体分面展开后的一项）的点选。 */
export function toggleEntityType(filters: NavFilters, type: string): NavFilters {
  const current = filters.entity_type ?? [];
  const updated = current.includes(type) ? current.filter((item) => item !== type) : [...current, type];
  return { ...filters, entity_type: updated.length > 0 ? updated : undefined };
}

/** `doc.list` 与 `doc.facets` 的新筛选字段（D177）：只有核心开放了的才传（参数级能力发现）。 */
export const NEW_LIST_FIELDS = ["format_group", "dir", "dir_direct", "entity_category", "entity_type", "tag", "category", "sensitivity"] as const;

/** 一条生效的导航条件（#272）：多选的分面每个取值一条。导航收起时列表上方据此列出胶囊，可逐条去掉。 */
export interface ActiveNavFilter {
  field: (typeof NEW_LIST_FIELDS)[number];
  value: string;
}

/** 生效的导航条件，按导航字段的先后（批次另有自己的胶囊，不在这里）。 */
export function activeNavFilters(filters: NavFilters): ActiveNavFilter[] {
  const active: ActiveNavFilter[] = [];
  for (const field of NEW_LIST_FIELDS) {
    const value = filters[field];
    if (Array.isArray(value)) {
      for (const item of value) {
        active.push({ field, value: item });
      }
    } else if (typeof value === "string" && value !== "") {
      active.push({ field, value });
    } else if (value === true) {
      active.push({ field, value: "true" });
    }
  }
  return active;
}

/** 去掉一条导航条件，返回新的筛选（不改原对象）；去掉目录时连“只看本层”一起去掉。 */
export function removeNavFilter<T extends NavFilters>(filters: T, item: ActiveNavFilter): T {
  const next: T = { ...filters };
  const current = filters[item.field];
  if (Array.isArray(current)) {
    const rest = current.filter((value) => value !== item.value);
    (next as Record<string, unknown>)[item.field] = rest.length > 0 ? rest : undefined;
  } else {
    (next as Record<string, unknown>)[item.field] = undefined;
  }
  if (item.field === "dir") {
    next.dir_direct = undefined;
  }
  return next;
}

/** 列表算不算“筛选了”（#272）：种类、状态、类型、来源、名称之外，导航条件与批次任一生效也算；空状态据此写“没有符合筛选条件的资料”。 */
export function listFiltered(filters: NavFilters & { kind?: string; type?: string[]; name?: string }): boolean {
  return Boolean(
    filters.kind ||
      filters.status?.length ||
      filters.type?.length ||
      filters.source ||
      filters.name ||
      filters.batch ||
      activeNavFilters(filters).length > 0,
  );
}

/** 把导航筛选换成命令参数：`supported` 判断某个新字段核心开放了没有；没开放的新字段不传，记进 `skipped`。 */
export function navParams(filters: NavFilters, supported: (field: string) => boolean): { params: Record<string, unknown>; skipped: string[] } {
  const params: Record<string, unknown> = {};
  const skipped: string[] = [];
  for (const field of NEW_LIST_FIELDS) {
    const value = filters[field];
    if (value === undefined || value === false || (Array.isArray(value) && value.length === 0)) {
      continue;
    }
    if (supported(field)) {
      params[field] = value;
    } else if (field !== "dir_direct") {
      skipped.push(field);
    }
  }
  return { params, skipped };
}

/**
 * 批次分面显示名里的导入时间：核心写“导入于 <UTC 的 RFC 3339 时间>”，界面换成本地时间显示。
 * 不是这个写法、或时间读不出时返回 null，照原样显示核心的显示名。
 */
export function batchLabelTime(label: string | undefined): string | null {
  const match = /^导入于 (\S+)$/.exec(label ?? "");
  return match?.[1] && Number.isFinite(Date.parse(match[1])) ? match[1] : null;
}

/** 分面的取值显示什么：有显示名用显示名，否则用值。 */
export function facetText(value: FacetValue): string {
  return value.label ?? value.value;
}

// —— 数据来源 ——

export interface NavigationSource {
  kind: "core" | "mock";
  /** `background`：不是用户发起的重取（后台补齐摘要后自动重取），不让后端引擎池的闲置计时重新开始。 */
  facets(params: Record<string, unknown>, background?: boolean): Promise<Outcome<DocFacets>>;
  classes(): Promise<Outcome<ClassList>>;
  /** 写命令：只改人工的分类，规则与模型的判断不受影响。 */
  classify(params: DocClassifyParams): Promise<Outcome<DocClassifyResult>>;
}

export const NAVIGATION_COMMANDS = ["doc.facets", "class.list", "doc.classify"] as const;

type Call = <T>(name: (typeof NAVIGATION_COMMANDS)[number], params: object) => Promise<Outcome<T>>;

/** 核心来源。`poll` 给不是用户发起的重取用（见 `NavigationSource.facets` 的 `background`）。 */
export function coreSource(call: Call, scope: <P extends object>(params: P) => P, poll: Call = call): NavigationSource {
  return {
    kind: "core",
    facets: (params, background = false) => (background ? poll : call)<DocFacets>("doc.facets", scope({ ...params })),
    classes: () => call<ClassList>("class.list", scope({})),
    classify: (params) => call<DocClassifyResult>("doc.classify", scope({ ...params })),
  };
}

/**
 * 资料导航这次重取分面是不是后台的：筛选与其余条件（`view`）和上次一样，只是后台补齐摘要的状态翻转了，就是后台的；
 * 第一次取、或用户改了筛选，是用户发起的。
 */
export function facetsRefetchIsBackground(previousView: string | null, view: string): boolean {
  return previousView === view;
}

// —— 模拟（只在走查构建里） ——

function ok<T>(data: T): Outcome<T> {
  return { ok: true, data, notices: [], suggestions: [] };
}

/** 内置分类表（gui.md 第 6.17 节）；模拟用，真分类表由核心给出。 */
const MOCK_CATEGORIES: [string, string][] = [
  ["credentials", "账号与凭据"],
  ["network_assets", "网络与资产"],
  ["config_code", "配置与代码"],
  ["logs", "日志与记录"],
  ["policies", "制度与流程"],
  ["designs", "方案与设计"],
  ["notices", "通知与公文"],
  ["people", "人员与组织"],
  ["business_data", "业务数据"],
  ["interviews", "访谈与笔记"],
  ["reports", "报告与评估"],
  ["contracts", "合同与采购"],
];

const MOCK_DIRS: Record<string, FacetValue[]> = {
  "": [
    { value: "dir_root1", label: "客户资料-2026", path: "D:/收资/客户资料-2026", count: 1840, has_children: true },
    { value: "dir_root2", label: "网管导出", path: "E:/网管导出", count: 620, has_children: true },
  ],
  dir_root1: [
    { value: "dir_r1_a", label: "01-网络", count: 412, has_children: true },
    { value: "dir_r1_b", label: "02-系统<b>粗体</b>", count: 388, has_children: false },
    { value: "dir_r1_c", label: "03-账号", count: 96, has_children: false },
  ],
  dir_r1_a: [
    { value: "dir_r1_a_1", label: "核心交换", count: 120, has_children: false },
    { value: "dir_r1_a_2", label: "防火墙", count: 75, has_children: false },
  ],
  dir_root2: [{ value: "dir_r2_a", label: "2026-11", count: 620, has_children: false }],
};

export function mockSource(): NavigationSource {
  const classified = new Map<string, DocClassifyParams>();
  return {
    kind: "mock",
    facets: async (params) => {
      const dir = typeof params.dir === "string" ? params.dir : "";
      // 已选的分面越多，计数越少：模拟“按其余条件计数”的效果。
      const narrowing = Object.keys(params).filter((key) => key !== "dir" && key !== "dir_direct" && key !== "facet").length;
      const scale = (count: number): number => Math.max(1, Math.round(count / (1 + narrowing)));
      const values = (list: [string, number, string?][]): FacetValue[] =>
        list.map(([value, count, label]) => ({ value, count: scale(count), ...(label ? { label } : {}) }));
      const facets: Facet[] = [
        { facet: "dir", values: (MOCK_DIRS[dir] ?? []).map((entry) => ({ ...entry, count: scale(entry.count) })) },
        {
          facet: "format",
          values: values([
            ["document", 980],
            ["spreadsheet", 610],
            ["config", 402],
            ["log", 330],
            ["archive", 88],
            ["key_cert", 41],
            ["note", 12],
            ["other", 57],
          ]),
        },
        {
          facet: "entity",
          values: [
            { value: "credential", count: scale(214), types: values([["credential", 160], ["access_key", 31], ["private_key", 23]]) },
            { value: "network", count: scale(1220), types: values([["ip", 1100], ["domain", 420], ["url", 210]]) },
            { value: "identity", count: scale(301), types: values([["account", 290]]) },
          ],
        },
        { facet: "tag", values: values([["含口令", 160], ["隐藏工作表", 14], ["webshell", 2], ["<img src=x onerror=alert(1)>", 1]]), more: true },
        { facet: "category", values: values(MOCK_CATEGORIES.slice(0, 6).map(([id, name], index) => [id, 400 - index * 50, name] as [string, number, string]).concat([["uncategorized", 1200, "未分类"]])) },
        { facet: "sensitivity", values: values([["important", 214, "重要"], ["normal", 900, "一般"], ["unjudged", 1346, "未判断"]]) },
        { facet: "source", values: values([["客户提供 U 盘", 1840], ["网管平台导出", 620]]) },
        { facet: "batch", values: values([["01a2b3c4-0000-7000-8000-000000000001", 1840, "2026-12-10 14:20"], ["01a2b3c4-0000-7000-8000-000000000002", 620, "2026-12-12 09:05"]]) },
        { facet: "status", values: values([["parsed", 2380], ["failed", 31], ["blocked", 3], ["unsupported", 46]]) },
      ];
      return ok({ total: scale(2460), facets, summary_incomplete: dir === "" && narrowing === 0 });
    },
    classes: async () =>
      ok({
        categories: MOCK_CATEGORIES.map(([id, name]) => ({ id, name, layer: "builtin" as const })),
        sensitivities: [
          { id: "normal" as const, name: "一般" },
          { id: "important" as const, name: "重要" },
          { id: "core" as const, name: "核心" },
        ],
      }),
    classify: async (params) => {
      const documents = params.documents ?? [];
      for (const document of documents) {
        classified.set(document, params);
      }
      return ok({
        documents: documents.length,
        category_changed: params.category || params.clear_category ? documents.length : 0,
        sensitivity_changed: params.sensitivity || params.clear_sensitivity ? documents.length : 0,
        tags_added: params.tag?.length ? documents.length : 0,
        tags_removed: params.untag?.length ? documents.length : 0,
      });
    },
  };
}
