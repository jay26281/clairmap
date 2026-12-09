// 界面的全局状态：当前页面、项目、提示、遮挡模式、待导入的路径与正在进行的长操作。
// 长操作（导入、解析）的状态放在这里而不是页面里，切换页面时不丢。

import {
  run,
  type CommandName,
  type ConfigChange,
  type ConfigEntry,
  type ImportReport,
  type ParseRun,
  type ProjectList,
  type ProjectSummary,
} from "./commands";
import { newToken } from "./format";
import { t } from "./i18n";
import { displayRules, type Outcome, type Progress } from "./ipc";
import type { DisplayRules } from "./safe-text";

export type Route =
  | { page: "projects" }
  | { page: "import" }
  | { page: "parse" }
  | { page: "docs"; batch?: string; parent?: string }
  | { page: "doc"; id: string; back: Route }
  | { page: "notes" }
  | { page: "audit" };

export interface Job {
  kind: "import" | "parse";
  token: string;
  progress: Progress | null;
}

export interface Notice {
  id: number;
  text: string;
}

const MASK_KEY = "display.mask_secrets";

export const app = $state({
  /** 显示规则与项目列表都取到之后为真；之前不渲染任何来自资料的文本。 */
  ready: false,
  /** 启动失败的说明（固定文案）。 */
  fatal: null as string | null,
  route: { page: "projects" } as Route,
  projects: [] as ProjectSummary[],
  currentId: null as string | null,
  notices: [] as Notice[],
  /** 遮挡模式的生效值；还没取到时为 null。 */
  mask: null as boolean | null,
  /** 待导入的路径（选择或拖入）。 */
  staged: [] as string[],
  job: null as Job | null,
  lastImport: null as Outcome<ImportReport> | null,
  lastParse: null as Outcome<ParseRun> | null,
});

let rules: DisplayRules = { names: [], content: [] };
let noticeSeq = 0;

/** 显示规则（启动时取到；取到之前界面不渲染资料文本）。 */
export function currentRules(): DisplayRules {
  return rules;
}

export function navigate(route: Route): void {
  app.route = route;
}

export function pushNotice(text: string): void {
  noticeSeq += 1;
  app.notices.push({ id: noticeSeq, text });
}

export function dismissNotice(id: number): void {
  app.notices = app.notices.filter((notice) => notice.id !== id);
}

/** 调用一条命令；核心的一次性提示进提示栏。通道本身出错时给固定文案，不带任何细节。 */
export async function call<T>(name: CommandName, params: object, token?: string): Promise<Outcome<T>> {
  let outcome: Outcome<T>;
  try {
    outcome = await run<T>(name, params, token);
  } catch {
    outcome = {
      ok: false,
      error: { code: "INTERNAL", message: t("error.ipc") },
      notices: [],
      suggestions: [],
    };
  }
  for (const text of outcome.notices) {
    pushNotice(text);
  }
  return outcome;
}

/** 项目作用域的命令带上界面当前的项目。 */
export function withProject<T extends object>(params: T): T & { project?: string } {
  return app.currentId ? { ...params, project: app.currentId } : params;
}

export function currentProject(): ProjectSummary | null {
  return app.projects.find((project) => project.id === app.currentId) ?? null;
}

/** 项目的称呼：简称，其次公司名；都没有时（初始化时自动建的默认项目）叫“默认项目”，再不然用 ID。 */
export function projectTitle(project: ProjectSummary): string {
  return (
    project.short_name ??
    project.company_name ??
    (project.is_default ? t("project.default.name") : project.id)
  );
}

export async function refreshProjects(): Promise<Outcome<ProjectList>> {
  const outcome = await call<ProjectList>("project.list", {});
  if (outcome.data) {
    app.projects = outcome.data.projects;
    app.currentId = outcome.data.current_id ?? null;
  }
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

/** 启动：先取显示规则，再取项目与遮挡模式。 */
export async function start(): Promise<void> {
  try {
    rules = await displayRules();
  } catch {
    app.fatal = t("error.start");
    return;
  }
  if (rules.names.length === 0 || rules.content.length === 0) {
    app.fatal = t("error.start");
    return;
  }
  const projects = await refreshProjects();
  if (!projects.ok) {
    app.fatal = projects.error?.message ?? t("error.start");
    return;
  }
  await refreshMask();
  app.ready = true;
}

/** 运行一个长操作：同一时间只有一个，进度事件按标记对到它上面。 */
async function runJob<T>(kind: Job["kind"], name: CommandName, params: object): Promise<Outcome<T>> {
  const token = newToken();
  app.job = { kind, token, progress: null };
  try {
    return await call<T>(name, params, token);
  } finally {
    app.job = null;
  }
}

export function applyProgress(progress: Progress): void {
  if (app.job && app.job.token === progress.token) {
    app.job.progress = progress;
  }
}

export async function startImport(options: { recursive: boolean; source: string }): Promise<void> {
  const paths = [...app.staged];
  if (paths.length === 0 || app.job) {
    return;
  }
  app.lastImport = null;
  const source = options.source.trim();
  app.lastImport = await runJob<ImportReport>(
    "import",
    "import",
    withProject({
      paths,
      recursive: options.recursive,
      max_items: 200,
      ...(source === "" ? {} : { source }),
    }),
  );
  if (app.lastImport.data) {
    app.staged = [];
  }
}

export async function startParse(): Promise<void> {
  if (app.job) {
    return;
  }
  app.lastParse = null;
  app.lastParse = await runJob<ParseRun>("parse", "parse.run", withProject({}));
}

/** 把路径加入待导入列表（去重，保持先后）。 */
export function stage(paths: string[]): void {
  for (const path of paths) {
    if (!app.staged.includes(path)) {
      app.staged.push(path);
    }
  }
}
