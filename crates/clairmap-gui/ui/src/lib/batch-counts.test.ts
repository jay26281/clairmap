// 重新登记的份数单独说，显示的“重复”不含它；旧版没有记录的照实写，不写 0。
// REQ: ING-004
import { describe, expect, it } from "vitest";
import { batchCountsText, importDoneText } from "./batch-counts";
import type { ImportCounts } from "./commands";

const counts = (fields: Partial<ImportCounts>): ImportCounts => ({
  files_seen: 0, imported: 0, duplicate: 0, failed: 0, skipped: 0, bytes_new: 0, ...fields,
});

describe("一批导入的份数", () => {
  it("ing_004 只有重复时写法不变", () => {
    expect(batchCountsText(counts({ duplicate: 2 }))).toBe("导入 0，重复 2，失败 0");
    expect(importDoneText(counts({ duplicate: 2 }))).toBe("导入 0 个，重复 2 个，失败 0 个");
  });

  it("ing_004 重新登记的单独写，几项加起来等于看过的", () => {
    const mixed = counts({ files_seen: 5, imported: 1, duplicate: 3, restored: 2, failed: 1 });
    const text = batchCountsText(mixed);
    expect(text).toBe("导入 1，重新登记 2 份，重复 1，失败 1");
    const shown = [...text.matchAll(/\d+/g)].reduce((sum, [digits]) => sum + Number(digits), 0);
    expect(shown).toBe(mixed.files_seen);
    expect(importDoneText(mixed)).toContain("重新登记 2 份，重复 1 个");
    expect(importDoneText(mixed)).toContain("风险处理完后会重新列出");
    expect(importDoneText(mixed)).not.toContain("类别");
    expect(importDoneText(mixed, 2)).toContain("2 份已有人工类别，没有改");
  });

  it("ing_004 旧版没有记录的照实写", () => {
    expect(batchCountsText(counts({ duplicate: 1, restored_unknown: true }))).toBe(
      "导入 0，重复 1（旧版没有记录其中有没有重新登记的），失败 0",
    );
  });
});
