// 界面的注册表（gui.md 第 10 节）：页面、动作、对象类型、待处理类别。外壳（导航、命令框、快捷键、右键菜单、待处理页）只读这里；
// 核心多一组能力时，在这里登记它的页面与动作，不改外壳。
// 每项声明依赖的命令；依赖的命令不在核心的命令清单里就不出现（能力发现，D126）。
// 确认与否不在这里登记：由核心的命令定义决定，确认框只在 Rust 一侧弹（第 7.3 节）。

import type { CommandName, DocumentSummary } from "./commands";
import type { MessageKey } from "./i18n";
import type { IconName } from "./icons";
import {
  app,
  availableAll,
  goBack,
  goForward,
  lastDocsRoute,
  navigate,
  openNote,
  openOverlay,
  projectArchived,
  setInspectorOpen,
  setSidebarCollapsed,
  stage,
  startParse,
  type PageId,
  type Route,
} from "./state.svelte";
import { pickPaths } from "./ipc";
import { qa, qaReady, toggleQaPanel } from "./qa-state.svelte";

// —— 页面 ——

export interface PageDef {
  id: PageId;
  /** 所在层：应用层（与项目无关）或项目层。 */
  layer: "app" | "project";
  /** 左栏分组；不进左栏的页面（项目管理、应用设置）为 null。 */
  group: "work" | "analysis" | "todo" | "bottom" | null;
  order: number;
  icon: IconName;
  title: MessageKey;
  requires: readonly CommandName[];
  route: () => Route;
  /** Ctrl+数字（第 7.7 节）。 */
  digit?: number;
  /** 命令之外的出现条件（如问答：核心的 qa.* 或走查构建的模拟数据源）。 */
  when?: () => boolean;
}

export const PAGES: readonly PageDef[] = [
  {
    id: "overview",
    layer: "project",
    group: "work",
    order: 10,
    icon: "overview",
    title: "nav.overview",
    requires: ["project.show"],
    route: () => ({ page: "overview" }),
    digit: 1,
  },
  {
    id: "docs",
    layer: "project",
    group: "work",
    order: 20,
    icon: "docs",
    title: "nav.docs",
    requires: ["doc.list", "doc.show"],
    // 回到上次离开时的筛选与位置（试用评测第 4 节第 6 条）
    route: () => lastDocsRoute(),
    digit: 2,
  },
  {
    id: "search",
    layer: "project",
    group: "work",
    order: 30,
    icon: "search",
    title: "nav.search",
    requires: ["search.text"],
    route: () => ({ page: "search" }),
    digit: 3,
  },
  {
    id: "entities",
    layer: "project",
    group: "analysis",
    order: 10,
    icon: "entities",
    title: "nav.entities",
    requires: ["entity.list", "entity.show"],
    route: () => ({ page: "entities" }),
    digit: 4,
  },
  {
    id: "graph",
    layer: "project",
    group: "analysis",
    order: 20,
    icon: "graph",
    title: "nav.graph",
    requires: ["entity.show", "relation.list"],
    route: () => ({ page: "graph" }),
    digit: 5,
  },
  {
    id: "findings",
    layer: "project",
    group: "analysis",
    order: 25,
    icon: "risk",
    title: "nav.findings",
    requires: ["finding.list", "finding.show"],
    route: () => ({ page: "findings", filters: {} }),
    digit: 6,
  },
  {
    id: "analysis",
    layer: "project",
    group: "analysis",
    order: 30,
    icon: "spark",
    title: "nav.analysis",
    requires: ["llm.queue", "llm.config-list"],
    route: () => ({ page: "analysis" }),
  },
  {
    id: "qa",
    layer: "project",
    group: "analysis",
    order: 40,
    icon: "spark",
    title: "nav.qa",
    requires: [],
    when: qaReady,
    route: () => ({ page: "qa" }),
  },
  {
    id: "pending",
    layer: "project",
    group: "todo",
    order: 10,
    icon: "pending",
    title: "nav.pending",
    requires: ["project.stats", "parse.status"],
    route: () => ({ page: "pending" }),
    digit: 7,
  },
  {
    id: "audit",
    layer: "project",
    group: "bottom",
    order: 20,
    icon: "audit",
    title: "nav.audit",
    requires: ["log.query"],
    route: () => ({ page: "audit" }),
  },
  {
    id: "project-settings",
    layer: "project",
    group: "bottom",
    order: 30,
    icon: "psettings",
    title: "nav.psettings",
    requires: ["project.show", "project.set"],
    route: () => ({ page: "project-settings" }),
  },
  {
    id: "projects",
    layer: "app",
    group: null,
    order: 0,
    icon: "projects",
    title: "nav.projects",
    requires: ["project.list", "project.use"],
    route: () => ({ page: "projects" }),
  },
  {
    id: "settings",
    layer: "app",
    group: null,
    order: 0,
    icon: "settings",
    title: "nav.settings",
    requires: ["config.get"],
    route: () => ({ page: "settings" }),
  },
];

export const NAV_GROUPS = ["work", "analysis", "todo", "bottom"] as const;

export function visiblePages(): PageDef[] {
  return PAGES.filter((page) => availableAll(page.requires) && (page.when?.() ?? true));
}

export function navPages(group: (typeof NAV_GROUPS)[number]): PageDef[] {
  return visiblePages()
    .filter((page) => page.group === group)
    .sort((a, b) => a.order - b.order);
}

// —— 动作 ——

export interface ActionDef {
  id: string;
  title: MessageKey;
  icon?: IconName;
  /** 显示用的快捷键写法；按键匹配在 `matches`。 */
  shortcut?: string;
  matches?: (event: KeyboardEvent) => boolean;
  requires: readonly CommandName[];
  /** 命令框里的分组。 */
  group: "go" | "do" | "view";
  /** 命令之外的出现条件。 */
  when?: () => boolean;
  /** 当前能不能做；不能做时 `blocked` 给出原因（如项目已归档）。 */
  blocked?: () => MessageKey | null;
  run: () => void | Promise<void>;
}

function ctrl(event: KeyboardEvent): boolean {
  return event.ctrlKey || event.metaKey;
}

function archivedReason(): MessageKey | null {
  return projectArchived() ? "action.blocked.archived" : null;
}

async function pickAndStage(kind: "files" | "folders"): Promise<void> {
  const paths = await pickPaths(kind);
  if (paths.length > 0) {
    stage(paths);
  }
}

const pageActions: ActionDef[] = PAGES.map((page) => ({
  id: `go.${page.id}`,
  title: page.title,
  icon: page.icon,
  shortcut: page.id === "search" ? "Ctrl+Shift+F" : page.digit ? `Ctrl+${page.digit}` : page.id === "settings" ? "Ctrl+," : undefined,
  // 检索另有 Ctrl+Shift+F（第 7.7 节）；Ctrl+3 照样能用。
  matches: page.digit
    ? (event: KeyboardEvent) =>
        ctrl(event) &&
        ((!event.shiftKey && event.key === String(page.digit)) ||
          (page.id === "search" && event.shiftKey && event.key.toLowerCase() === "f"))
    : page.id === "settings"
      ? (event: KeyboardEvent) => ctrl(event) && event.key === ","
      : undefined,
  requires: page.requires,
  ...(page.when ? { when: page.when } : {}),
  group: "go" as const,
  run: () => navigate(page.route()),
}));

export const ACTIONS: readonly ActionDef[] = [
  ...pageActions,
  {
    id: "import.open",
    title: "action.import",
    icon: "import",
    requires: ["import"],
    group: "do",
    blocked: archivedReason,
    run: () => openOverlay("import"),
  },
  {
    id: "import.files",
    title: "action.import.files",
    icon: "import",
    shortcut: "Ctrl+O",
    matches: (event) => ctrl(event) && !event.shiftKey && event.key.toLowerCase() === "o",
    requires: ["import"],
    group: "do",
    blocked: archivedReason,
    run: () => pickAndStage("files"),
  },
  {
    id: "import.folders",
    title: "action.import.folders",
    icon: "import",
    shortcut: "Ctrl+Shift+O",
    matches: (event) => ctrl(event) && event.shiftKey && event.key.toLowerCase() === "o",
    requires: ["import"],
    group: "do",
    blocked: archivedReason,
    run: () => pickAndStage("folders"),
  },
  {
    id: "note.add",
    title: "action.note",
    icon: "note",
    shortcut: "Ctrl+N",
    matches: (event) => ctrl(event) && !event.shiftKey && event.key.toLowerCase() === "n",
    requires: ["note.add"],
    group: "do",
    blocked: archivedReason,
    run: () => openNote(),
  },
  {
    id: "parse.run",
    title: "action.parse",
    icon: "parse",
    requires: ["parse.run"],
    group: "do",
    blocked: () => archivedReason() ?? (app.job ? "action.blocked.busy" : null),
    run: async () => {
      await startParse();
    },
  },
  {
    id: "project.switch",
    title: "action.switch",
    icon: "projects",
    shortcut: "Ctrl+P",
    matches: (event) => ctrl(event) && !event.shiftKey && event.key.toLowerCase() === "p",
    requires: ["project.list", "project.use"],
    group: "do",
    run: () => openOverlay("switcher"),
  },
  {
    id: "palette",
    title: "action.palette",
    icon: "search",
    shortcut: "Ctrl+K",
    matches: (event) => ctrl(event) && !event.shiftKey && event.key.toLowerCase() === "k",
    requires: [],
    group: "view",
    run: () => openOverlay("palette"),
  },
  {
    id: "activity",
    title: "action.activity",
    icon: "activity",
    requires: [],
    group: "view",
    run: () => openOverlay("activity"),
  },
  {
    id: "qa.panel",
    title: "action.qa",
    icon: "spark",
    shortcut: "Ctrl+J",
    matches: (event) => ctrl(event) && !event.shiftKey && event.key.toLowerCase() === "j",
    requires: [],
    when: qaReady,
    group: "view",
    run: () => toggleQaPanel(!qa.panel),
  },
  {
    id: "inspector.toggle",
    title: "action.inspector",
    icon: "inspector",
    shortcut: "Ctrl+I",
    matches: (event) => ctrl(event) && !event.shiftKey && event.key.toLowerCase() === "i",
    requires: [],
    group: "view",
    run: () => setInspectorOpen(!app.inspectorOpen),
  },
  {
    id: "sidebar.toggle",
    title: "action.sidebar",
    icon: "sidebar",
    requires: [],
    group: "view",
    run: () => setSidebarCollapsed(!app.sidebarCollapsed),
  },
  {
    id: "history.back",
    title: "action.back",
    shortcut: "Alt+←",
    matches: (event) => event.altKey && event.key === "ArrowLeft",
    requires: [],
    group: "view",
    run: goBack,
  },
  {
    id: "history.forward",
    title: "action.forward",
    shortcut: "Alt+→",
    matches: (event) => event.altKey && event.key === "ArrowRight",
    requires: [],
    group: "view",
    run: goForward,
  },
];

export function visibleActions(): ActionDef[] {
  return ACTIONS.filter((action) => availableAll(action.requires) && (action.when?.() ?? true));
}

/** 按快捷键找动作（只找可用的）。 */
export function actionForKey(event: KeyboardEvent): ActionDef | null {
  return visibleActions().find((action) => action.matches?.(event)) ?? null;
}

// —— 对象类型 ——

export interface ObjectTypeDef<T> {
  type: string;
  icon: IconName;
  /** 显示名：来自资料的文本，调用方经 SafeText 渲染。 */
  name: (object: T) => string;
  /** 缺省动作：打开。 */
  open: (object: T) => void;
}

export const DOCUMENT_TYPE: ObjectTypeDef<Pick<DocumentSummary, "document_id" | "first_file_name" | "first_method">> = {
  type: "document",
  icon: "docs",
  name: (doc) => doc.first_file_name ?? (doc.first_method === "note" ? "" : doc.document_id),
  open: (doc) => navigate({ page: "docs", filters: {}, doc: doc.document_id }),
};

export const BATCH_TYPE: ObjectTypeDef<{ batch_id: string }> = {
  type: "batch",
  icon: "batch",
  name: (batch) => batch.batch_id,
  open: (batch) => navigate({ page: "docs", filters: { batch: batch.batch_id } }),
};

export const OBJECT_TYPES = [DOCUMENT_TYPE, BATCH_TYPE] as const;

// —— 待处理类别（第 6.10、10.9 节） ——

export interface PendingCategory {
  id: "password" | "failed" | "held";
  icon: IconName;
  title: MessageKey;
  hint: MessageKey;
  requires: readonly CommandName[];
  /** 从项目统计取件数。 */
  count: (attention: { awaiting_password: number; parse_failed: number; held: number }) => number;
  /** 对应的解析状态（资料列表据此筛选）。 */
  status: string;
}

export const PENDING: readonly PendingCategory[] = [
  {
    id: "password",
    icon: "lock",
    title: "pending.password.title",
    hint: "pending.password.hint",
    requires: ["password.add", "doc.list"],
    count: (attention) => attention.awaiting_password,
    status: "blocked",
  },
  {
    id: "failed",
    icon: "xfile",
    title: "pending.failed.title",
    hint: "pending.failed.hint",
    requires: ["parse.run", "doc.list"],
    count: (attention) => attention.parse_failed,
    status: "failed",
  },
  {
    id: "held",
    icon: "inbox",
    title: "pending.held.title",
    hint: "pending.held.hint",
    requires: ["parse.run", "doc.list"],
    count: (attention) => attention.held,
    status: "held",
  },
];

export function visiblePending(): PendingCategory[] {
  return PENDING.filter((category) => availableAll(category.requires));
}
