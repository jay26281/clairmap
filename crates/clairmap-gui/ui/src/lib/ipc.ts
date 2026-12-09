// 与 Rust 一侧通信的唯一出口：整个前端只有这个文件调用 invoke 与 listen。
// 界面登记的进程内命令只有三个：通用命令入口、显示规则、系统的文件选择框（crates/clairmap-gui/src/app.rs）。

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { DisplayRules } from "./safe-text";

/** 一次命令调用的结果：前三个字段与 cli.envelope 相同。 */
export interface Outcome<T> {
  ok: boolean;
  data?: T;
  error?: { code: string; message: string; hint?: string };
  /** 核心的一次性提示。 */
  notices: string[];
  /** 注册表声明的下一步建议（命令行写法）。 */
  suggestions: string[];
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

export function runCommand<T>(name: string, params: object, token?: string): Promise<Outcome<T>> {
  return invoke<Outcome<T>>("run_command", { name, params, token: token ?? null });
}

export function displayRules(): Promise<DisplayRules> {
  return invoke<DisplayRules>("display_rules");
}

export function pickPaths(kind: "files" | "folders"): Promise<string[]> {
  return invoke<string[]>("pick_paths", { kind });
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
