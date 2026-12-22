// 与 Rust 一侧通信的通用出口。问答发送另走 qa-send.ts 的专属通道。
// 界面登记的进程内命令只有六个：通用命令入口、带口令的通用入口、命令清单（能力发现）、显示规则、系统的文件选择框、
// 取消一次进行中的调用（crates/clairmap-gui/src/app.rs）。

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import { COMMANDS, type CommandName } from "./command-names";
import type { ProjectionStatus } from "./commands";
import type { DisplayRules } from "./safe-text";

/** 一次命令调用的结果：前三个字段与 cli.envelope 相同。 */
export interface Outcome<T> {
  ok: boolean;
  data?: T;
  error?: { code: string; message: string; hint?: string; advice?: CommandAdvice };
  /** 图谱详情或邻域尚待确认（投影进行中）：成功而没有 data，界面按“投影进行中”显示，不当成错误或“不存在”。 */
  projection?: ProjectionStatus;
  /** 核心的一次性提示。 */
  notices: string[];
  /** 离开页面时被摘掉的页面读取（BUG-29）：没有执行，也不当成错误。 */
  dropped?: boolean;
  /** 注册表声明的下一步建议（命令行写法）。 */
  suggestions: string[];
  /** 核心的结构化一次性提示（如图谱投影的结果与下一步）；界面按代码显示（lib/notices.ts）。 */
  advice?: CommandAdvice[];
  /** 注册表按结果给出的结构化下一步建议。 */
  next_advice?: CommandAdvice[];
}

/** 与入口无关的提示（`cli.command-advice`）：代码、中文说明、动作要的参数。认不出的代码显示 message。 */
export interface CommandAdvice {
  code: string;
  message: string;
  params?: Record<string, string | number | boolean>;
}

/** 进度事件：只有阶段与计数。 */
export interface Progress {
  token: string;
  phase:
    | "scanning"
    | "resuming"
    | "importing"
    | "finishing"
    | "parsing"
    | "extracting"
    | "analyzing";
  batch_id: string;
  files_seen: number;
  completed: number;
  bytes_done: number;
  stalled: number;
  resumed?: number;
  remaining_secs?: number;
}

/** 拖放事件的载荷：系统给出的路径。 */
interface DropPayload {
  paths?: string[];
}

const ordinaryCommands = new Set<string>(COMMANDS);

function refusedCommand<T>(): Promise<Outcome<T>> {
  return Promise.resolve({
    ok: false, error: { code: "USAGE", message: "这条命令不接受通用调用。" }, notices: [], suggestions: [],
  });
}

/**
 * `urgent`：只读调用在后端排队（BUG-14），为真时排到队首。只给用户正等着看的读取用：预览、回资料页的名单、新页面的第一批读取。
 * `background`：界面定时发的查询，不是用户发起的；不让后端引擎池的闲置计时重新开始（负责人 2026-12-17 定，闲置 30 分钟释放主密钥）。
 * `queue`：普通读取的队列标签（BUG-29，按页面给）；离开页面时用 `cancelCommand(标签)` 摘掉这一页排着、还没开始的读取。
 * 这几样都是适配层的提示，不是命令参数，不交给核心。
 */
export function runCommand<T>(name: CommandName, params: object, token?: string, urgent = false, background = false, queue?: string): Promise<Outcome<T>> {
  if (!ordinaryCommands.has(name)) return refusedCommand();
  return invoke<Outcome<T>>("run_command", { name, params, token: token ?? null, urgent, background, queue: queue ?? null });
}

/** 带口令执行（PRS-006）：口令只经这一个调用交给 Rust 一侧，调用方不得把它存进任何状态。只有命令清单里标着要口令的命令接受。 */
export function runCommandWithPassword<T>(
  name: CommandName,
  params: object,
  password: string,
  token?: string,
): Promise<Outcome<T>> {
  if (!ordinaryCommands.has(name)) return refusedCommand();
  return invoke<Outcome<T>>("run_command_with_password", { name, params, password, token: token ?? null });
}

/** 命令清单的一项（能力发现，D126）。 */
export interface ManifestEntry {
  name: string;
  effect: "read_only" | "write" | "destructive";
  scope: "global" | "project";
  params?: string;
  output?: string;
  password_input: boolean;
  /** 参数的字段名（参数级的能力发现，如 search.text 的 all_projects）。 */
  args?: string[];
}

export function commandManifest(): Promise<ManifestEntry[]> {
  return invoke<ManifestEntry[]>("command_manifest");
}

export function displayRules(): Promise<DisplayRules> {
  return invoke<DisplayRules>("display_rules");
}

/** 系统的文件选择框；`save-*` 是“另存为”框（至多一个路径，取消时为空）。 */
export function pickPaths(kind: "files" | "folders" | "save-csv" | "save-json"): Promise<string[]> {
  return invoke<string[]>("pick_paths", { kind });
}

/** 请求取消一次进行中的调用（按发起时给的进度标记）；返回是否找到这次调用。支持中断的命令自己收尾。 */
export function cancelCommand(token: string): Promise<boolean> {
  return invoke<boolean>("cancel_command", { token });
}

export function onProgress(handler: (progress: Progress) => void): Promise<UnlistenFn> {
  return listen<Progress>("progress", (event) => handler(event.payload));
}

/** 文件或文件夹被拖进窗口、悬停、离开、放下。放下时给出路径。 */
export function onDragDrop(handlers: {
  enter: () => void;
  leave: () => void;
  drop: (paths: string[]) => void;
}): Promise<UnlistenFn[]> {
  return Promise.all([
    listen("tauri://drag-enter", () => handlers.enter()),
    listen("tauri://drag-leave", () => handlers.leave()),
    listen<DropPayload>("tauri://drag-drop", (event) => handlers.drop(event.payload.paths ?? [])),
  ]);
}
