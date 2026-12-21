import { describe, expect, it } from "vitest";

import type { DeleteResult, DocGcResult } from "./commands";
import { deleteSummary, gcSummary, hlcTime, writeEnding } from "./lifecycle";

function result(over: Partial<DeleteResult>): DeleteResult {
  return { versions: 0, provenances: 1, deleted: 1, retained: 0, retained_for_note: 0, gc_pending: 1, ...over };
}

function gc(over: Partial<DocGcResult>): DocGcResult {
  return { op_id: "op", dry_run: true, scanned: 0, reclaimable: 0, removed: 0, bytes_reclaimed: 0, skipped_busy: 0, failed: 0, more: false, ...over };
}

describe("删除结果的说明", () => {
  // REQ: NTE-003
  it("只写不为 0 的项，加密对象只说待回收", () => {
    const text = deleteSummary(result({}));
    expect(text).toBe("注销了 1 条出处；1 份资料随之删除；1 个加密对象等待回收。");
  });

  it("因共享而保留的部分单独说，并说出其中几份有笔记在用", () => {
    const shared = result({ provenances: 1, deleted: 0, retained: 2, retained_for_note: 1, gc_pending: 0 });
    expect(deleteSummary(shared)).toBe("注销了 1 条出处；2 份资料因还有别的出处而保留（其中 1 份有笔记在用）。");
    expect(deleteSummary(result({ deleted: 0, retained: 1, gc_pending: 0 }))).toBe("注销了 1 条出处；1 份资料因还有别的出处而保留。");
  });

  it("笔记删除带版本数", () => {
    expect(deleteSummary(result({ versions: 3, provenances: 3, deleted: 3, gc_pending: 3 }))).toMatch(/^注销了 3 个笔记版本；/);
  });

  // REQ: LLM-006
  it("显示注销停用与未知词条计数并带上撤销项目，零时省略", () => {
    const notice = {
      count: 2,
      message: "2 条旧词条来源未知，注销资料不会停用它们。",
      fix: "只停用这些旧词条，请运行 clairmap llm dictionary-revoke --project project-b --unknown-only 并确认。",
    };
    const receipt = { ...result({}), model_dictionary_stopped: 1, model_dictionary_notice: notice };
    expect(deleteSummary(receipt)).toContain("从这份资料收进模型词表的 1 条词条已停用。");
    expect(deleteSummary(receipt)).toContain(notice.message + notice.fix);
    expect(deleteSummary({ ...receipt, model_dictionary_stopped: 0, model_dictionary_notice: undefined })).toBe(deleteSummary(result({})));
  });
});

describe("回收预览", () => {
  it("没有候选、查完与没查完三种说法", () => {
    expect(gcSummary(gc({}))).toBe("没有待回收的对象。");
    expect(gcSummary(gc({ scanned: 4, reclaimable: 3 }))).toBe("查了 4 项待回收的对象，其中 3 项可以回收。");
    expect(gcSummary(gc({ scanned: 100, reclaimable: 90, more: true }))).toContain("还有更多");
  });
});

describe("写命令的结局", () => {
  it("确认框里取消不算错误，版本冲突单独处理", () => {
    expect(writeEnding({ ok: true, notices: [], suggestions: [] })).toBe("done");
    expect(writeEnding({ ok: false, error: { code: "DENIED", message: "已取消" }, notices: [], suggestions: [] })).toBe("cancelled");
    expect(writeEnding({ ok: false, error: { code: "CONFLICT", message: "x" }, notices: [], suggestions: [] })).toBe("conflict");
    expect(writeEnding({ ok: false, error: { code: "INTERNAL", message: "x" }, notices: [], suggestions: [] })).toBe("failed");
  });

  it("投影进行中是成功：没有数据也不当成错误", () => {
    expect(writeEnding({ ok: true, projection: { state: "pending", pending: 2 }, notices: [], suggestions: [] })).toBe("done");
  });
});

describe("版本时间", () => {
  it("按 HLC 的墙钟显示本地时间", () => {
    expect(hlcTime({ wall_ms: Date.UTC(2026, 11, 10, 8, 0, 0), counter: 3 })).toMatch(/^2026-12-1[01] \d\d:00:00$/);
  });
});
