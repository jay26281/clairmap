// 资料与笔记的写命令（10b）：删除结果的处置计数、回收预览、笔记编辑的冲突判断。只有纯函数，页面负责调用与刷新。

import type { DeleteResult, DocGcResult, Hlc } from "./commands";
import { timeText } from "./format";
import { t } from "./i18n";
import type { Outcome } from "./ipc";

/**
 * 删除结果的说明：注销了几条出处、几份资料随之删除；因为还有别的出处或笔记引用而保留的分开说，
 * 保留的里面有几份是笔记在用；加密对象只登记为待回收（物理回收另做）。为 0 的项不写。
 */
export function deleteSummary(result: DeleteResult): string {
  const parts: string[] = [];
  if (result.versions > 0) {
    parts.push(t("delete.summary.versions", { count: result.versions }));
  }
  parts.push(t("delete.summary.provenances", { count: result.provenances }));
  if (result.deleted > 0) {
    parts.push(t("delete.summary.deleted", { count: result.deleted }));
  }
  if (result.retained > 0) {
    parts.push(
      result.retained_for_note > 0
        ? t("delete.summary.retained.note", { count: result.retained, note: result.retained_for_note })
        : t("delete.summary.retained", { count: result.retained }),
    );
  }
  if (result.gc_pending > 0) {
    parts.push(t("delete.summary.gc", { count: result.gc_pending }));
  }
  const summary = [parts.join("；") + "。"];
  const stopped = result.model_dictionary_stopped ?? 0;
  if (stopped > 0) {
    summary.push(t("delete.summary.dictionary.stopped", { count: stopped }));
  }
  const stranded = result.stranded ?? [];
  if (stranded.length > 0) {
    summary.push(t("delete.summary.stranded", { count: stranded.length + (result.stranded_omitted ?? 0) }));
  }
  const notice = result.model_dictionary_notice;
  if (notice && notice.count > 0) {
    summary.push(notice.message + notice.fix);
  }
  return summary.join(" ");
}

/** 回收预览的说明：查了几项、可回收几项；没查完（`more`）时说“至少”。 */
export function gcSummary(result: DocGcResult): string {
  if (result.scanned === 0) {
    return t("gc.none");
  }
  return t(result.more ? "gc.summary.more" : "gc.summary", { scanned: result.scanned, reclaimable: result.reclaimable });
}

/** 调用的结局：在 Rust 一侧的确认框里点了取消（`DENIED`）不算错误，只说一声。 */
export type WriteEnding = "done" | "cancelled" | "conflict" | "failed";

export function writeEnding(outcome: Outcome<unknown>): WriteEnding {
  if (outcome.ok) {
    return "done";
  }
  switch (outcome.error?.code) {
    case "DENIED":
      return "cancelled";
    case "CONFLICT":
      return "conflict";
    default:
      return "failed";
  }
}

/** 版本的时间：HLC 的墙钟部分（Unix 毫秒）按本地时间显示。 */
export function hlcTime(hlc: Hlc): string {
  return timeText(new Date(hlc.wall_ms).toISOString());
}
