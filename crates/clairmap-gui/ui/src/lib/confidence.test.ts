// 置信度档位与主要信号、同一记录的证据（ADR-0051 D173，structured-extraction.md）。

import { describe, expect, it } from "vitest";

import { bandOf, bandOfScore, CONFIDENCE_SIGNALS, internalAttribute, recordInfo, recordSiblings, topSignals, type ConfidenceEvidence } from "./confidence";
import { zhCN } from "./messages/zh-CN";

const evidence: ConfidenceEvidence = {
  version: 1,
  prior: 0.6,
  band: "high",
  contributions: [
    { signal: "value_shape", delta: 0.4 },
    { signal: "label_exact", delta: 1.2 },
    { signal: "hidden", delta: 0 },
    { signal: "column_consistency", delta: -0.7 },
    { signal: "record_role", delta: 0.3 },
  ],
  example_capped: false,
};

describe("置信度档位", () => {
  it("按建议阈值归档：≥0.80 高，0.50–0.80 中，<0.50 低", () => {
    expect(bandOfScore(0.8)).toBe("high");
    expect(bandOfScore(0.79)).toBe("medium");
    expect(bandOfScore(0.5)).toBe("medium");
    expect(bandOfScore(0.49)).toBe("low");
  });

  it("有明细用核心给的档位，旧结果没有明细时按分数算，不报错", () => {
    expect(bandOf(0.3, evidence)).toBe("high");
    expect(bandOf(0.3, undefined)).toBe("low");
    expect(bandOf(0.9, null)).toBe("high");
  });

  it("主要信号按贡献绝对值从大到小，不列为 0 的，最多三个", () => {
    expect(topSignals(evidence).map((entry) => entry.signal)).toEqual(["label_exact", "column_consistency", "value_shape"]);
    expect(topSignals(undefined)).toEqual([]);
  });

  it("每个信号与档位都有中文名", () => {
    for (const signal of CONFIDENCE_SIGNALS) {
      expect(`confidence.signal.${signal}` in zhCN, signal).toBe(true);
    }
    for (const band of ["high", "medium", "low"]) {
      expect(`confidence.band.${band}` in zhCN, band).toBe(true);
    }
  });
});

describe("同一行或同一表单的证据", () => {
  const located = {
    a: { id: "a", attributes: [{ name: "_record_group", value: "g1" }, { name: "_record_role", value: "account" }] },
    b: { id: "b", attributes: [{ name: "_record_group", value: "g1" }, { name: "_record_role", value: "credential" }, { name: "hidden", value: "row" }] },
    c: { id: "c", attributes: [{ name: "_record_group", value: "g2" }, { name: "_record_role", value: "host" }] },
    d: { id: "d", attributes: [] },
  };

  it("取记录分组、角色、标签格与隐藏原因；没有时为 null", () => {
    expect(recordInfo(located.b.attributes)).toEqual({ group: "g1", role: "credential", labelBlock: null, hidden: "row" });
    expect(recordInfo(undefined)).toEqual({ group: null, role: null, labelBlock: null, hidden: null });
  });

  it("同一记录的其他提及按角色排，不含自己；没有记录分组时为空", () => {
    expect(recordSiblings("a", located)).toEqual([{ id: "b", role: "credential" }]);
    expect(recordSiblings("c", located)).toEqual([]);
    expect(recordSiblings("d", located)).toEqual([]);
  });

  it("引擎内部属性不原样列出", () => {
    expect(internalAttribute("_record_group")).toBe(true);
    expect(internalAttribute("scope")).toBe(false);
  });

  it("每个记录角色与隐藏原因都有中文名", () => {
    for (const role of ["host", "ip", "domain", "url", "port", "account", "credential", "password_hash", "access_key_id", "access_key_secret", "person", "department", "organization", "system", "phone", "email", "id_card"]) {
      expect(`record.role.${role}` in zhCN, role).toBe(true);
    }
    for (const reason of ["sheet", "very_hidden_sheet", "row", "column", "slide", "text", "other", "revision"]) {
      expect(`hidden.reason.${reason}` in zhCN, reason).toBe(true);
    }
  });
});
