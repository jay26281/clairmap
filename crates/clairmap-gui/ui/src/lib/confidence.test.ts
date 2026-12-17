// 置信度档位与主要信号、同一记录的证据（ADR-0051 D173，structured-extraction.md）。

import { describe, expect, it } from "vitest";

import { confidenceText, onlyStoredScore, relationBand, STRONGEST_LOOKUPS, strongestEvidence, BAND_THRESHOLDS, bandOf, bandOfScore, CONFIDENCE_SIGNALS, internalAttribute, recordInfo, recordSiblings, topSignals, type ConfidenceEvidence } from "./confidence";
import { label } from "./i18n";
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
  it("实体按 BAND_THRESHOLDS 归档：0.80 归高，0.50 归中（两个边界钉住）", () => {
    expect(BAND_THRESHOLDS).toEqual({ high: 0.8, medium: 0.5 });
    expect(bandOfScore(0.8)).toBe("high");
    expect(bandOfScore(0.7999)).toBe("medium");
    expect(bandOfScore(0.5)).toBe("medium");
    expect(bandOfScore(0.4999)).toBe("low");
  });

  it("提及只认核心给的档位，没有明细时不分档（不自己算）", () => {
    expect(bandOf(evidence)).toBe("high");
    expect(bandOf(undefined)).toBeNull();
    expect(bandOf(null)).toBeNull();
  });

  it("置信度显示三位小数，只有四舍五入会换档时才多保留几位；档位按原值判", () => {
    expect(confidenceText(0.7991)).toBe("0.799");
    expect(confidenceText(0.7999)).toBe("0.7999");
    expect(confidenceText(0.79999)).toBe("0.79999");
    expect(confidenceText(0.8)).toBe("0.800");
    expect(confidenceText(0.4999)).toBe("0.4999");
    expect(confidenceText(0.5)).toBe("0.500");
    expect(confidenceText(0.93)).toBe("0.930");
    expect(confidenceText(0.12345)).toBe("0.123");
    expect(bandOfScore(0.7999)).toBe("medium");
  });

  it("关系有明细用核心的档位，没有按阈值算（与实体相同）", () => {
    expect(relationBand(0.3, evidence)).toBe("high");
    expect(relationBand(0.8, undefined)).toBe("high");
    expect(relationBand(0.5, null)).toBe("medium");
  });

  it("旧结果只有历史分数：认得出来，不当作逐项信号", () => {
    const stored: ConfidenceEvidence = { ...evidence, contributions: [{ signal: "stored_score", delta: 0 }] };
    expect(onlyStoredScore(stored)).toBe(true);
    expect(onlyStoredScore(evidence)).toBe(false);
    expect(onlyStoredScore(undefined)).toBe(false);
    expect(topSignals(stored)).toEqual([]);
  });

  it("评分版本兼容：v1、v2、v4 都照名字显示，认不出的信号名显示原名，不报错", () => {
    const v2: ConfidenceEvidence = { ...evidence, version: 2, contributions: [{ signal: "model_column_v2", delta: 0.9 }, { signal: "label_exact", delta: 0.4 }] };
    const top = topSignals(v2);
    expect(top.map((entry) => entry.signal)).toEqual(["model_column_v2", "label_exact"]);
    expect(label("confidence.signal", "model_column_v2")).toBe("model_column_v2");
    expect(label("confidence.signal", "label_exact")).toBe("标签精确");
    expect(topSignals({ ...evidence, version: 1 }).length).toBe(3);
    const v4: ConfidenceEvidence = { ...evidence, version: 4, contributions: [{ signal: "column_model", delta: 0.75 }, { signal: "record_role", delta: 0.48 }] };
    expect(topSignals(v4).map((entry) => label("confidence.signal", entry.signal))).toEqual(["已准入的列判断", "同记录互补角色"]);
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
    for (const basis of ["structure", "sibling_keys"]) {
      expect(`relation.record.basis.${basis}` in zhCN, basis).toBe(true);
    }
    for (const reason of ["sheet", "very_hidden_sheet", "row", "column", "slide", "text", "other", "revision"]) {
      expect(`hidden.reason.${reason}` in zhCN, reason).toBe(true);
    }
  });
});

describe("实体的主要信号", () => {
  const ev = (band: "high" | "medium" | "low"): ConfidenceEvidence => ({ ...evidence, band });

  it("取到分数等于实体分数的那条就停：通常只调一次", async () => {
    const calls: string[] = [];
    const found = await strongestEvidence(0.9, ["m1", "m2", "m3"], async (id) => {
      calls.push(id);
      return { confidence: id === "m1" ? 0.9 : 0.5, evidence: ev("high") };
    });
    expect(calls).toEqual(["m1"]);
    expect(found?.band).toBe("high");
  });

  it("前面的不是最强时接着找，至多看几条；最强那条没有明细（旧结果）时不给信号", async () => {
    const calls: string[] = [];
    const found = await strongestEvidence(0.95, ["a", "b", "c"], async (id) => {
      calls.push(id);
      return id === "b" ? { confidence: 0.95 } : { confidence: 0.6, evidence: ev("medium") };
    });
    expect(calls).toEqual(["a", "b"]);
    expect(found).toBeNull();
    const many = Array.from({ length: 10 }, (_, index) => `x${index}`);
    let count = 0;
    await strongestEvidence(1, many, async () => ((count += 1), { confidence: 0.2, evidence: ev("low") }));
    expect(count).toBe(STRONGEST_LOOKUPS);
  });
});

describe("主要信号在离开实体页后停下（BUG-10）", () => {
  it("prv_004_strongest_evidence_stops_when_left：页面关了就不再取下一条 mention.show", async () => {
    const calls: string[] = [];
    let alive = true;
    const found = await strongestEvidence(
      0.99,
      ["a", "b", "c", "d"],
      async (id) => {
        calls.push(id);
        alive = false; // 第一条回来之前页面就关了
        return { confidence: 0.5 };
      },
      () => alive,
    );
    expect(calls).toEqual(["a"]);
    expect(found).toBe(null);
  });
});
