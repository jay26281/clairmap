// 已经打开的资料在别处（CLI、另一个窗口）被改过：删除后重新导入、重新解析、追加出处。
// 核心不向界面推送资料变化，所以在窗口重新获得焦点时比一次“指纹”：解析代次与状态、出处数，以及第一块的资料修订
// （`doc locate` 给的 `doc_epoch`，删除后重新导入会变）。不同就提示“资料已更新，点此重新载入”，不自动重载（用户可能正在读）。

import type { DocDetail } from "./commands";

export interface DocEpoch {
  hlc: { wall_ms: number; counter: number };
  client_id: string;
}

/** 资料的指纹：任何一项变了都算资料已更新。 */
export function docFingerprint(detail: Pick<DocDetail, "document" | "parse">, epoch: DocEpoch | null | undefined): string {
  const parse = detail.parse;
  return JSON.stringify([
    parse?.generation ?? null,
    parse?.state ?? null,
    detail.document.provenance_count,
    epoch ? [epoch.hlc.wall_ms, epoch.hlc.counter, epoch.client_id] : null,
  ]);
}

/** 两次检查之间至少隔多久（窗口焦点来回切换时不连发）。 */
export const CHECK_INTERVAL_MS = 3000;
