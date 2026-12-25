// 一批导入的份数怎么说。`restored` 是 `duplicate` 的一部分：显示的“重复”不含它，几项不会重着算。
import type { ImportCounts } from "./commands";
import { t } from "./i18n";

function parts(counts: ImportCounts): Record<string, string | number> {
  const restored = counts.restored ?? 0;
  return {
    imported: counts.imported,
    restored: restored > 0 ? t("batch.counts.restored", { count: restored }) : "",
    duplicate: counts.duplicate - restored,
    unknown: counts.restored_unknown ? t("batch.counts.restored_unknown") : "",
    failed: counts.failed,
  };
}

/** 批次列表、概览与活动中心的一行。 */
export function batchCountsText(counts: ImportCounts): string {
  return t("overview.batch.counts", parts(counts));
}

/** 导入结束的提示与回执；有重新登记的，另说一句风险会回来；有保留了原来类别的，说有几份。 */
export function importDoneText(counts: ImportCounts, kept = 0): string {
  let text = t("activity.import.done", parts(counts));
  if ((counts.restored ?? 0) > 0) {
    text += t("activity.import.restored");
  }
  return kept > 0 ? text + t("activity.import.kept", { count: kept }) : text;
}
