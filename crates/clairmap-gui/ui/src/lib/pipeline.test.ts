import { describe, expect, it } from "vitest";

import {
  afterRun,
  backgroundDoesRisk,
  chainLeft,
  attemptTime,
  coreSource,
  etaParts,
  graphBehind,
  hasWork,
  indexPercent,
  mockSource,
  nextBackoff,
  overall,
  overallMessage,
  reextractText,
  rulesChanged,
  shownSegments,
  shownState,
  summaryPending,
  notReadText,
  ocrSkippedText,
  splitText,
  unpublishedText,
  waitAction,
  type PipelineRun,
  type PipelineStatus,
  type PipelineSegment,
  type SegmentStatus,
} from "./pipeline";

function seg(partial: Partial<SegmentStatus> & Pick<SegmentStatus, "segment">): SegmentStatus {
  return { unit: "document", state: "running", total: 0, done: 0, running: 0, pending: 0, failed: 0, ...partial };
}

const status: PipelineStatus = {
  caught_up: false,
  segments: [
    seg({ segment: "parse", total: 3600, done: 3600, failed: 4, state: "idle" }),
    seg({ segment: "extract", total: 3600, done: 3000, running: 10, pending: 590 }),
    seg({ segment: "graph", total: 3600, done: 2400, running: 0, pending: 1200 }),
    seg({ segment: "index", unit: "index_target", total: 9000, done: 6000, running: 20, pending: 2980, failed: 2 }),
    seg({ segment: "llm", unit: "llm_job", state: "disabled", total: 50, done: 10, pending: 40 }),
  ],
};

describe("后台流水线的换算", () => {
  it("总进度不算不适用的段，失败相加，是否还有待办看 caught_up", () => {
    expect(overall(status)).toEqual({ done: 15000, total: 19800, failed: 6, active: true, consent: 0, upkeep: [] });
    expect(overall({ ...status, caught_up: true }).active).toBe(false);
  });

  it("只剩图谱放不下的资料时，不写处理中也不写已全部处理完，说明是几份、连累几份", () => {
    const unpublished = { total: 3, tables: 1, waiting_risk: 2, documents: [] };
    const segments = [seg({ segment: "graph", total: 3, done: 2, failed: 1, state: "waiting" })];
    const held = overall({ caught_up: false, segments, unpublished });
    expect(held).toMatchObject({ active: false, held: true });
    expect(overallMessage(held, false).key).toBe("pipeline.held");
    // 不是指定读法造成的，核心照旧算追平，界面也不写已全部处理完
    const other = overall({ caught_up: true, segments, unpublished: { ...unpublished, tables: 0 } });
    expect(overallMessage(other, false).key).toBe("pipeline.held");
    // 风险规则也变了时，两个原因都写
    const rules = seg({ segment: "risk" as PipelineSegment, total: 3, done: 0, state: "waiting", waiting: [{ condition: "rules_changed", count: 3 }] });
    expect(overallMessage(overall({ caught_up: false, segments: [...segments, rules], unpublished }), false).key).toBe("pipeline.held_and_rules");
    // 别的段还有活时照旧写处理中
    expect(overall({ ...status, unpublished }).active).toBe(true);
    const text = unpublishedText(unpublished);
    for (const part of ["其中 1 份是按表格读", "3 份资料没能更新到图谱", "另外 2 份资料"]) {
      expect(text).toContain(part);
    }
    expect(unpublishedText(undefined)).toBe("");
    // 正在重新处理的单独说，不算进“没能更新”
    const again = unpublishedText({ total: 1, tables: 0, reprocessing: 1, waiting_risk: 0, documents: [] });
    expect(again).toBe("1 份资料正在重新处理。");
  });

  it("拆表的办法：没抽取完时说明到时可能要再少", () => {
    const split = { cells: 19_999, columns: 5, rows: 3_900 };
    expect(splitText(split)).toContain("每份大约 3,900 行以内");
    expect(splitText(split)).not.toContain("抽取完");
    expect(splitText({ ...split, estimated: true })).toContain("可能要再少一些");
  });

  it("活都做完但有资料没算风险或图片没识别时，不写已全部处理完，两种分开说", () => {
    const segments = [seg({ segment: "graph", total: 3, done: 3, state: "idle" })];
    const unpublished = { total: 3, tables: 0, not_analyzed: 2, not_analyzed_by_cause: [{ cause: "value_too_frequent", count: 1 }, { cause: "something_new", count: 1 }], waiting_risk: 0, documents: [] };
    const ocr = { total: 4, documents: [], command: "clairmap parse run --ocr-pending --project prj_x" };
    expect(overallMessage(overall({ caught_up: true, segments, unpublished }), false).key).toBe("pipeline.held");
    expect(overallMessage(overall({ caught_up: true, segments, ocr_skipped: ocr }), false).key).toBe("pipeline.incomplete");
    expect(overallMessage(overall({ caught_up: true, segments }), false).key).toBe("pipeline.caught_up");
    expect(unpublishedText(unpublished)).toBe("有 2 份资料没有算风险：1 份里有一个值出现得太多，图谱放不下；1 份因为别的原因。1 份资料没能更新到图谱，它们的风险停在上一次。");
    expect(ocrSkippedText(ocr)).toContain("4 份资料的图片没有识别");
    const failed = { total: 3, awaiting_password: 2, unreadable: 1, unsupported: 5, command: "" };
    expect(notReadText(failed)).toBe("有 3 份资料没读成，没有算风险：等口令 2 份、加密或分卷，读不了 1 份。加密或分卷的，先自己解开或合并，再导入。");
    expect(notReadText({ total: 1, unreadable: 1, macros_only: 1, command: "" })).toContain("其中 1 份只读到了宏代码。");
    expect(overallMessage(overall({ caught_up: true, segments, not_read: failed }), false).key).toBe("pipeline.incomplete");
    // 只有还不支持的格式、别的都读成时，不算没读全；一份都没读成时算。
    const unsupported = { total: 0, unsupported: 1, command: "" };
    expect(overallMessage(overall({ caught_up: true, segments, not_read: unsupported }), false).key).toBe("pipeline.caught_up");
    expect(overallMessage(overall({ caught_up: true, segments, not_read: { ...unsupported, nothing_read: true } }), false).key).toBe("pipeline.incomplete");
  });

  it("索引进度 = 已发布 /（已发布 + 待办 + 进行中），向下取整，追平或不适用时不提示", () => {
    expect(indexPercent(status)).toBe(66);
    // 只差一点时也不显示 100%
    const almost = { caught_up: false, segments: [seg({ segment: "index", total: 1000, done: 999, pending: 1 })] };
    expect(indexPercent(almost)).toBe(99);
    const done = { caught_up: true, segments: [seg({ segment: "index", total: 1000, done: 998, failed: 2, state: "idle" })] };
    expect(indexPercent(done)).toBeNull();
    expect(indexPercent({ caught_up: false, segments: [seg({ segment: "index", state: "disabled", pending: 3 })] })).toBeNull();
    expect(indexPercent(null)).toBeNull();
  });

  it("图谱未追平时给出还剩多少份资料，追平时为 null", () => {
    expect(graphBehind(status)).toEqual({ left: 1200, done: 2400, total: 3600 });
    expect(graphBehind({ caught_up: true, segments: [seg({ segment: "graph", total: 10, done: 10, state: "idle" })] })).toBeNull();
  });

  it("本窗口暂停的段显示为已暂停；等锁与不适用照实显示", () => {
    expect(shownState(seg({ segment: "parse" }), true)).toBe("paused");
    expect(shownState(seg({ segment: "parse", state: "idle" }), true)).toBe("paused");
    expect(shownState(seg({ segment: "parse", state: "waiting_lock" }), true)).toBe("waiting_lock");
    expect(shownState(seg({ segment: "llm", state: "disabled" }), true)).toBe("disabled");
    expect(shownState(seg({ segment: "parse" }), false)).toBe("running");
    // 核心的 idle 只是“没在推进”：还有待办时是排队中，没有待办才是已追平
    expect(shownState(seg({ segment: "index", state: "idle", pending: 182 }), false)).toBe("queued");
    expect(shownState(seg({ segment: "index", state: "idle", total: 9, done: 9 }), false)).toBe("idle");
  });

  it("规则变更与回填要用户同意：核心算作已追平，界面单独数出来", () => {
    const changed: PipelineStatus = {
      caught_up: true,
      segments: [
        seg({ segment: "extract", state: "waiting", total: 343, done: 0, waiting: [{ condition: "rules_changed", count: 343 }] }),
        seg({ segment: "graph", state: "waiting", total: 343, done: 343, waiting: [{ condition: "backfill_required", count: 2 }] }),
        seg({ segment: "parse", state: "waiting", total: 10, done: 2, waiting: [{ condition: "awaiting_password", count: 8 }] }),
      ],
    };
    expect(overall(changed)).toMatchObject({ active: false, consent: 345 });
    // 图谱段在等的就是抽取段那些，不重复数。
    const both = { ...changed, segments: changed.segments.map((row) => (row.segment === "graph" ? { ...row, waiting: [{ condition: "rules_changed" as const, count: 343 }] } : row)) };
    expect(overall(both).consent).toBe(343);
    expect(rulesChanged(changed)).toBe(343);
    expect(rulesChanged(status)).toBe(0);
    expect(rulesChanged(null)).toBe(0);
  });

  it("plt_019 换新版以前图谱没做完、在等人点重抽：核心不报追平，也不写处理中；点了以后照旧", () => {
    const rules = [{ condition: "rules_changed" as const, count: 2032 }];
    const old = (extract: Partial<SegmentStatus>, graph: Partial<SegmentStatus> = {}, riskState: Partial<SegmentStatus> = {}): PipelineStatus => ({
      caught_up: false,
      segments: [
        seg({ segment: "parse", state: "idle", total: 2032, done: 2032 }),
        seg({ segment: "extract", state: "waiting", total: 2032, done: 0, waiting: rules, ...extract }),
        seg({ segment: "graph", state: "waiting", total: 2032, done: 104, waiting: rules, ...graph }),
        seg({ segment: "index", state: "idle", total: 4064, done: 4064 }),
        { ...seg({ segment: "parse", state: "waiting", total: 2032, done: 0, waiting: [{ condition: "upstream_publication" as "held", count: 2032 }] }), segment: "risk" as PipelineSegment, ...riskState },
      ],
    });
    expect(overall(old({}))).toMatchObject({ active: false, consent: 2032 });
    expect(overallMessage(overall(old({})), false)).toEqual({ key: "pipeline.consent", vars: { count: (2032).toLocaleString() } });
    // 有一段在做、有可做的，照旧写处理中
    for (const busy of [
      old({ state: "queued", pending: 2032, waiting: [] }),
      old({ state: "running", running: 1, pending: 9 }),
      old({}, { state: "queued", pending: 3 }),
      old({}, {}, { state: "queued", pending: 5 }),
      old({}, {}, { state: "waiting", pending: 5 }),
      old({}, { state: "waiting_lock" }),
    ]) {
      expect(overall(busy).active).toBe(true);
    }
    // 全部暂停：照旧写已暂停
    expect(overall(old({}), { allPaused: true }).active).toBe(true);
    expect(overallMessage(overall(old({}), { allPaused: true }), true).key).toBe("pipeline.overall.paused");
    // 只停了一段：没有在做的，照样写等同意
    expect(overall(old({}), { paused: true }).active).toBe(false);
    // 没有要同意的、只是没追平：照旧
    expect(overall(old({ waiting: [] }, { waiting: [] })).active).toBe(true);
  });

  it("plt_019 等人同意的同时还有别的在等处理：写出来，不当成只等同意；失败数照旧带着", () => {
    const rules = [{ condition: "rules_changed" as const, count: 5 }];
    const mixed = (extra: SegmentStatus): PipelineStatus => ({ caught_up: false, segments: [seg({ segment: "extract", state: "waiting", total: 9, done: 4, waiting: rules }), extra] });
    for (const [segment, condition] of [["parse", "awaiting_password"], ["parse", "sandbox_unavailable"], ["parse", "held"], ["llm", "llm_stopped"], ["llm", "llm_paused"]] as const) {
      const total = overall(mixed(seg({ segment, state: "waiting", total: 9, done: 2, waiting: [{ condition, count: 7 }] })));
      expect(total.active, condition).toBe(false);
      expect(overallMessage(total, false), condition).toEqual({ key: "pipeline.consent_and_others", vars: { count: "5" } });
    }
    // 等上游做完的、没开模型分析的，不用人处理
    for (const condition of ["upstream_publication", "llm_disabled", "llm_untested"] as const) {
      expect(overallMessage(overall(mixed(seg({ segment: "llm", state: "waiting", total: 9, waiting: [{ condition, count: 7 }] }))), false).key, condition).toBe("pipeline.consent");
    }
    expect(overall(mixed(seg({ segment: "parse", state: "idle", total: 9, done: 6, failed: 3 })))).toMatchObject({ active: false, consent: 5, failed: 3 });
  });

  it("等待条件对应的动作：回填与重抽要用户点“开始”", () => {
    expect(waitAction("backfill_required")).toBe("backfill");
    expect(waitAction("rules_changed")).toBe("restale");
    expect(waitAction("awaiting_password")).toBe("password");
    expect(waitAction("held")).toBe("held");
    expect(waitAction("upstream_publication")).toBeNull();
    expect(waitAction("sandbox_unavailable")).toBe("doctor");
    expect(waitAction("llm_disabled")).toBe("llm_settings");
    expect(waitAction("llm_untested")).toBe("llm_settings");
  });

  it("只剩摘要补齐或索引扫描时不写“处理中 N / N”，按段写在做什么", () => {
    const graphSummary: PipelineStatus = {
      caught_up: false,
      segments: [
        seg({ segment: "parse", state: "idle", total: 526, done: 526 }),
        seg({ segment: "extract", state: "idle", total: 526, done: 526 }),
        seg({ segment: "graph", state: "running", total: 526, done: 526, summary_pending: true }),
        seg({ segment: "llm", state: "disabled" }),
      ],
    };
    expect(overall(graphSummary).upkeep).toEqual(["graph"]);
    expect(overallMessage(overall(graphSummary), false).key).toBe("pipeline.upkeep.graph");
    // 暂停时照旧写“已暂停 N / N”
    expect(overallMessage(overall(graphSummary), true).key).toBe("pipeline.overall.paused");
    const navSummary: PipelineStatus = { caught_up: false, segments: [seg({ segment: "extract", state: "queued", total: 9, done: 9, summary_pending: true })] };
    expect(overallMessage(overall(navSummary), false).key).toBe("pipeline.upkeep.extract");
    const indexScan: PipelineStatus = { caught_up: false, segments: [seg({ segment: "index", unit: "index_target", state: "running", total: 10, done: 10 })] };
    expect(overallMessage(overall(indexScan), false).key).toBe("pipeline.upkeep.index");
    const both: PipelineStatus = { caught_up: false, segments: [...graphSummary.segments, seg({ segment: "index", state: "queued", total: 10, done: 10 })] };
    expect(overallMessage(overall(both), false).key).toBe("pipeline.upkeep.many");
    // 还有待办时照旧写进度
    const busy: PipelineStatus = { caught_up: false, segments: [...graphSummary.segments, seg({ segment: "index", pending: 3, total: 10, done: 7 })] };
    expect(overall(busy).upkeep).toEqual([]);
    expect(overallMessage(overall(busy), false)).toEqual({ key: "pipeline.overall", vars: { done: (1578 + 7).toLocaleString(), total: (1578 + 10).toLocaleString() } });
    expect(overallMessage(overall({ caught_up: true, segments: [] }), false).key).toBe("pipeline.caught_up");
  });

  it("失败项的时间：纪元零点（核心没记下）不显示", () => {
    expect(attemptTime("1970-01-01T00:00:00.000Z")).toBeNull();
    expect(attemptTime("坏的时间")).toBeNull();
    expect(attemptTime("2026-12-13T15:27:49.868Z")).toBe("2026-12-13T15:27:49.868Z");
  });

  it("预计剩余：核心没给就不显示，不猜", () => {
    expect(etaParts(undefined)).toBeNull();
    expect(etaParts(30)).toEqual({ unit: "lt_minute", value: 0 });
    expect(etaParts(600)).toEqual({ unit: "minutes", value: 10 });
    expect(etaParts(5400)).toEqual({ unit: "hours", value: 1.5 });
  });
});

describe("重抽提示", () => {
  const person = { id: "clairmap.model-dictionary.person", name: "模型词表（姓名）" };

  it("写明哪份词表变了、多少份在等，做完就没有", () => {
    expect(reextractText({ rules_changed: 12, missing_model_terms: 2, changed: [person], waiting_risk: 1 })).toBe(
      "模型词表（姓名）变过，12 份资料要重抽。1 份资料的风险在等它们。还有 2 份没用上模型词表，重抽后可能认出更多。",
    );
    expect(reextractText(undefined)).toBe("");
    // 有旧版的模型判断、又没有可用的模型：先提醒别急着重抽
    const hold = reextractText({ rules_changed: 5, missing_model_terms: 0, waiting_risk: 0, judgements_at_risk: true });
    expect(hold).toContain("5 份资料要重抽");
    expect(hold).toContain("先配好模型并测试，再重抽");
    expect(hold).toContain("clairmap extract status --outdated-judgements");
  });

  it("只是没用上词表时不写规则变过，也不写在等", () => {
    expect(reextractText({ rules_changed: 0, missing_model_terms: 3, waiting_risk: 0 })).toBe("还有 3 份没用上模型词表，重抽后可能认出更多。");
  });

  it("找不到是哪一份时写规则", () => {
    expect(reextractText({ rules_changed: 5, missing_model_terms: 0, waiting_risk: 0 })).toBe("规则变过，5 份资料要重抽。");
  });

  it("名称只列前三个", () => {
    const changed = (count: number) => Array.from({ length: count }, (_, n) => ({ id: `example.d${n + 1}` }));
    const text = (count: number) => reextractText({ rules_changed: 1, missing_model_terms: 0, changed: changed(count), waiting_risk: 0 });
    expect(text(3)).toBe("example.d1、example.d2、example.d3变过，1 份资料要重抽。");
    expect(text(5)).toBe("example.d1、example.d2、example.d3等 5 项变过，1 份资料要重抽。");
  });

  it("词表读不出来时不叫人重抽", () => {
    expect(reextractText({ rules_changed: 1, missing_model_terms: 3, waiting_risk: 0, dictionary_unreadable: true })).toBe(
      "规则变过，1 份资料要重抽。模型词表读不出来，现在不能重抽。由更新的程序写入时先升级；确认损坏时整层撤销词表，再重新收集。",
    );
  });
});

describe("后台推进的节奏", () => {
  it("没暂停的段里还有待办才推进；等锁、不适用、已暂停的段不算", () => {
    const none = (): boolean => false;
    expect(hasWork(status, none)).toBe(true);
    const onlyGraphLeft: PipelineStatus = { caught_up: false, segments: [seg({ segment: "parse", state: "idle" }), seg({ segment: "graph", pending: 3 })] };
    expect(hasWork(onlyGraphLeft, (segment) => segment === "graph")).toBe(false);
    expect(hasWork({ caught_up: false, segments: [seg({ segment: "index", state: "waiting_lock", pending: 9 })] }, none)).toBe(false);
    expect(hasWork({ caught_up: false, segments: [seg({ segment: "llm", state: "disabled", pending: 9 })] }, none)).toBe(false);
    // 停在模型服务用不了上：歇着时不推进，歇够了再推进一次。
    const stopped = { segment: "llm", state: "waiting", waiting: [{ condition: "llm_stopped", count: 3 }] } as const;
    expect(hasWork({ caught_up: true, segments: [seg({ ...stopped, waiting: [...stopped.waiting] })] }, none)).toBe(false);
    expect(hasWork({ caught_up: true, segments: [seg({ ...stopped, waiting: [...stopped.waiting], resumable: true })] }, none)).toBe(true);
    expect(hasWork(null, none)).toBe(false);
    // 老项目只剩导航摘要待补齐：待办与进行中都是 0，也要推进；暂停、等锁、不适用照旧不推
    const summary = seg({ segment: "extract", state: "queued", total: 343, done: 343, summary_pending: true });
    expect(hasWork({ caught_up: false, segments: [summary] }, none)).toBe(true);
    expect(hasWork({ caught_up: false, segments: [summary] }, (segment) => segment === "extract")).toBe(false);
    expect(hasWork({ caught_up: false, segments: [{ ...summary, state: "waiting_lock" }] }, none)).toBe(false);
    expect(summaryPending({ caught_up: false, segments: [summary] })).toBe(true);
    expect(summaryPending({ caught_up: true, segments: [{ ...summary, summary_pending: false }] })).toBe(false);
    expect(summaryPending(null)).toBe(false);
  });

  it("plt_019 后台会不会接着做风险分析，只看核心报不报风险段（BUG-11）", () => {
    const riskSeg = (state: SegmentStatus["state"], waiting?: SegmentStatus["waiting"]): SegmentStatus =>
      ({ segment: "risk" as PipelineSegment, unit: "document", state, total: 9, done: 0, running: 0, pending: 9, failed: 0, waiting }) as SegmentStatus;
    const parse: SegmentStatus = { segment: "parse", unit: "document", state: "running", total: 9, done: 0, running: 1, pending: 8, failed: 0 };
    // 状态没取到、核心不报风险段（PR 144 之前的 main）：不会
    expect(backgroundDoesRisk(null)).toBe(false);
    expect(backgroundDoesRisk({ caught_up: false, segments: [parse] })).toBe(false);
    // 报了风险段、在推进或排着：会
    expect(backgroundDoesRisk({ caught_up: false, segments: [parse, riskSeg("running")] })).toBe(true);
    expect(backgroundDoesRisk({ caught_up: false, segments: [riskSeg("queued")] })).toBe(true);
    // 关掉了、或在等用户点（授权、规则更新）：不会
    expect(backgroundDoesRisk({ caught_up: false, segments: [riskSeg("disabled")] })).toBe(false);
    expect(backgroundDoesRisk({ caught_up: false, segments: [riskSeg("waiting", [{ condition: "backfill_required", count: 9 }])] })).toBe(false);
    expect(backgroundDoesRisk({ caught_up: false, segments: [riskSeg("idle", [{ condition: "rules_changed", count: 9 }])] })).toBe(false);
    // 全部重算中途停下：剩下的都在待办里，后台会接着做；另有要用户点的就不会
    expect(backgroundDoesRisk({ caught_up: false, segments: [riskSeg("queued", [{ condition: "rules_changed", count: 0 }])] })).toBe(true);
    expect(backgroundDoesRisk({ caught_up: false, segments: [riskSeg("queued", [{ condition: "rules_changed", count: 0 }, { condition: "backfill_required", count: 2 }])] })).toBe(false);
  });

  it("plt_019 让行是等待、不是失败：收到让行不马上重发，等前台写命令结束（BUG-11）", () => {
    const run = (partial: Partial<PipelineRun>): PipelineRun => ({ segments: [], caught_up: false, ...partial });
    // 让行：等前台写命令结束的唤醒，不重发、不算失败（不加退避）
    expect(afterRun(true, run({ yielded: true }))).toBe("wait_foreground");
    expect(afterRun(true, run({ yielded: true, interrupted: true }))).toBe("wait_foreground");
    expect(afterRun(true, run({ yielded: true, segments: [{ segment: "graph", processed: 3, failed: 0, remaining: 9, state: "running" }] }))).toBe("wait_foreground");
    // 取消（切换项目）：回到循环开头改跟新项目
    expect(afterRun(true, run({ interrupted: true }))).toBe("again");
    // 有推进、没追平：直接发下一次；追平与零进展的走法见 pipeline-loop.test.ts（BUG-28）
    expect(afterRun(true, run({ segments: [{ segment: "graph", processed: 3, failed: 0, remaining: 9, state: "running" }] }))).toBe("again");
    // 调用失败或什么也没推进（锁被别的程序占着）：退避
    expect(afterRun(false, null)).toBe("backoff");
    expect(afterRun(true, run({}))).toBe("backoff");
  });

  it("退避 5 秒起，翻倍，至多 60 秒", () => {
    const steps = [nextBackoff(0)];
    for (let index = 0; index < 6; index += 1) {
      steps.push(nextBackoff(steps[steps.length - 1]!));
    }
    expect(steps).toEqual([5000, 10000, 20000, 40000, 60000, 60000, 60000]);
  });
});

describe("流水线的数据来源", () => {
  it("核心来源按契约的参数调用 pipeline.*，并带上项目", async () => {
    const calls: [string, object, string | undefined][] = [];
    const call = async <T,>(name: string, params: object, token?: string) => {
      calls.push([name, params, token]);
      return { ok: true, notices: [], suggestions: [] } as { ok: boolean; data?: T; notices: string[]; suggestions: string[] };
    };
    const source = coreSource(call, (params) => ({ ...params, project: "p1" }));
    await source.status();
    await source.run({ budget_secs: 30, segment: ["parse", "index"] }, "tok");
    await source.failures({ segment: "graph", reason: ["failed"], limit: 50 });
    await source.retry({ segment: "index", doc: ["doc_1"] });
    expect(calls).toEqual([
      ["pipeline.status", { project: "p1" }, undefined],
      ["pipeline.run", { budget_secs: 30, segment: ["parse", "index"], project: "p1" }, "tok"],
      ["pipeline.failures", { segment: "graph", reason: ["failed"], limit: 50, project: "p1" }, undefined],
      ["pipeline.retry", { segment: "index", doc: ["doc_1"], project: "p1" }, undefined],
    ]);
  });

  it("sec_006_background_polls_do_not_count_as_user_calls：状态查询与后台推进走后台调用，失败项与重试算用户发起（负责人 2026-12-17 定）", async () => {
    const kinds: [string, "user" | "poll"][] = [];
    const reply = { ok: true, notices: [], suggestions: [] };
    const call = async (name: string) => {
      kinds.push([name, "user"]);
      return reply as never;
    };
    const poll = async (name: string) => {
      kinds.push([name, "poll"]);
      return reply as never;
    };
    const source = coreSource(call, (params) => params, poll);
    await source.status();
    await source.run({ budget_secs: 30 }, "tok");
    await source.failures({ segment: "graph", reason: ["failed"], limit: 50 });
    await source.retry({ segment: "index", doc: ["doc_1"] });
    expect(kinds).toEqual([
      ["pipeline.status", "poll"],
      ["pipeline.run", "poll"],
      ["pipeline.failures", "user"],
      ["pipeline.retry", "user"],
    ]);
  });

  it("模拟来源逐步推进到追平，暂停的段不动，失败项可以重试", async () => {
    const source = mockSource(0);
    const first = (await source.status()).data!;
    expect(first.caught_up).toBe(false);
    // 只推进索引：解析不动
    const parseBefore = first.segments.find((entry) => entry.segment === "parse")!.done;
    await source.run({ segment: ["index"] });
    const afterIndexOnly = (await source.status()).data!;
    expect(afterIndexOnly.segments.find((entry) => entry.segment === "parse")!.done).toBe(parseBefore);
    expect(afterIndexOnly.segments.find((entry) => entry.segment === "index")!.done).toBeGreaterThan(
      first.segments.find((entry) => entry.segment === "index")!.done,
    );
    // 失败项：名字里有不可信的文字（界面只经 SafeText 显示）；重试一项后少一项
    const failures = (await source.failures({ segment: "parse" })).data!;
    expect(failures.items.some((item) => item.file_name?.includes("<script>"))).toBe(true);
    const retried = (await source.retry({ segment: "parse", doc: [failures.items[0]!.document_id] })).data!;
    expect(retried.requeued).toBe(1);
    expect((await source.failures({ segment: "parse" })).data!.items.length).toBe(failures.items.length - 1);
    // 一直推进，最后追平
    for (let round = 0; round < 40 && !(await source.status()).data!.caught_up; round += 1) {
      await source.run({});
    }
    expect((await source.status()).data!.caught_up).toBe(true);
  });
});

describe("风险段先不画（R1-1，PR 144 合并前的防护）", () => {
  const risk = (partial: Partial<SegmentStatus>): SegmentStatus =>
    ({ segment: "risk" as PipelineSegment, unit: "document", state: "waiting", total: 40, done: 10, running: 0, pending: 30, failed: 2, ...partial }) as SegmentStatus;
  const riskWaits: SegmentStatus["waiting"] = [
    { condition: "backfill_required", count: 7 },
    { condition: "rules_changed", count: 5 },
    { condition: "upstream_publication" as "held", count: 3 },
  ];
  const withRisk: PipelineStatus = {
    caught_up: false,
    segments: [
      seg({ segment: "parse", total: 9, done: 9, state: "idle" }),
      seg({ segment: "extract", total: 9, done: 9, state: "idle", waiting: [{ condition: "rules_changed", count: 2 }] }),
      risk({ waiting: riskWaits }),
    ],
  };

  it("plt_019_risk_segment_has_no_row_and_no_actions：面板不出风险行，也没有回填、重抽、模型设置的按钮", () => {
    const shown = shownSegments(withRisk);
    expect(shown.map((segment) => segment.segment)).toEqual(["parse", "extract"]);
    const actions = shown.flatMap((segment) => (segment.waiting ?? []).map((wait) => waitAction(wait.condition)));
    // 抽取段自己的规则更新照旧给“开始重抽”；风险段的三种等待一个动作也不出
    expect(actions).toEqual(["restale"]);
  });

  it("plt_019_risk_segment_not_counted_in_top_bar：顶栏的同意数、进度与失败数都不数风险段，转圈照核心的 caught_up", () => {
    const total = overall(withRisk);
    expect(total.consent).toBe(2);
    expect(total.done).toBe(18);
    expect(total.total).toBe(18);
    expect(total.failed).toBe(0);
    expect(total.active).toBe(true);
    expect(total.upkeep).toEqual([]);
    // 风险段在收尾整理也不写进顶栏的一句话
    const upkeep = overall({ caught_up: false, segments: [seg({ segment: "parse", total: 1, done: 1, state: "idle" }), risk({ state: "running", pending: 0, summary_pending: true })] });
    expect(upkeep.upkeep).toEqual([]);
  });

  /** 前几段都做完了、图谱还在整理总览，风险在算。 */
  const computing = (riskState: Partial<SegmentStatus> = {}, graph: Partial<SegmentStatus> = {}): PipelineStatus => ({
    caught_up: false,
    segments: [
      seg({ segment: "parse", total: 2032, done: 2032, state: "idle" }),
      seg({ segment: "extract", total: 2032, done: 2032, state: "idle" }),
      seg({ segment: "graph", total: 2032, done: 2032, state: "queued", summary_pending: true, ...graph }),
      seg({ segment: "index", total: 4064, done: 4064, state: "idle" }),
      risk({ state: "queued", total: 2032, done: 1515, pending: 517, failed: 0, ...riskState }),
    ],
  });
  const said = (status: PipelineStatus, halt = {}): string => overallMessage(overall(status, halt), false).key;

  it("plt_019 轮到算风险：写做到第几份，两个数就是核心风险段的", () => {
    const counts = { key: "pipeline.overall.risk", vars: { done: (1515).toLocaleString(), total: (2032).toLocaleString() } };
    expect(overallMessage(overall(computing({}, { state: "idle", summary_pending: false })), false)).toEqual(counts);
    expect(overallMessage(overall(computing({ state: "running", running: 4, pending: 513 })), false)).toEqual(counts);
    // 模型任务还排着，不挡
    const withModel = computing();
    withModel.segments.push(seg({ segment: "llm", unit: "llm_job", total: 90, done: 3, pending: 87, state: "queued" }));
    expect(said(withModel)).toBe("pipeline.overall.risk");
    // 风险算完、只剩模型的，写回原来的话
    withModel.segments = withModel.segments.map((segment) => (segment.segment === ("risk" as PipelineSegment) ? { ...segment, state: "idle", done: 2032, pending: 0 } : segment));
    expect(said(withModel)).toBe("pipeline.overall");
  });

  it("plt_019 同时还在整理图谱总览：写算风险；风险做完只剩整理，写回原来那句", () => {
    expect(said(computing())).toBe("pipeline.overall.risk");
    expect(said(computing({ state: "idle", done: 2032, pending: 0 }))).toBe("pipeline.upkeep.graph");
  });

  it("plt_019 索引还在核对、导航还在补齐：待办是零也算前几段没做完，不写算风险；一份资料都没有也不写", () => {
    for (const [at, state] of [[3, "queued"], [3, "running"], [1, "queued"], [0, "running"]] as const) {
      const busy = computing();
      busy.segments[at] = { ...busy.segments[at]!, state };
      expect(overall(busy).risk, `${busy.segments[at]!.segment} ${state}`).toBeUndefined();
    }
    expect(overall(computing({ total: 0, done: 0, pending: 0, state: "queued" })).risk).toBeUndefined();
  });

  it("plt_019 前几段还在做：照旧写处理中，两个数里没有风险", () => {
    const busy = overall(computing({}, { done: 2000, pending: 32, state: "running" }));
    expect(overallMessage(busy, false)).toEqual({ key: "pipeline.overall", vars: { done: (2032 * 2 + 2000 + 4064).toLocaleString(), total: (2032 * 3 + 4064).toLocaleString() } });
    expect(busy.risk).toBeUndefined();
  });

  it("plt_019 没在算就不写算风险：暂停、歇着、等人点、剩下的都失败、全部做完", () => {
    expect(said(computing(), { paused: true })).toBe("pipeline.upkeep.graph");
    expect(said(computing({ state: "running", running: 1 }), { paused: true })).toBe("pipeline.upkeep.graph");
    expect(overallMessage(overall(computing()), true).key).toBe("pipeline.overall.paused");
    expect(said(computing(), { resting: true })).toBe("pipeline.upkeep.graph");
    expect(said(computing({ state: "running", running: 1 }), { resting: true, ownRun: true })).toBe("pipeline.upkeep.graph");
    for (const condition of ["rules_changed", "backfill_required", "upstream_publication"]) {
      expect(said(computing({ state: "waiting", pending: 0, waiting: [{ condition: condition as "rules_changed", count: 517 }] })), condition).toBe("pipeline.upkeep.graph");
    }
    expect(said(computing({ state: "idle", pending: 0, failed: 517 }))).toBe("pipeline.upkeep.graph");
    const done = computing({ state: "idle", done: 2032, pending: 0 }, { state: "idle", summary_pending: false });
    expect(said({ ...done, caught_up: true })).toBe("pipeline.caught_up");
  });

  it("plt_019_risk_waits_raise_no_notice：风险段的规则更新不触发“规则已变、待重抽”的提示", () => {
    expect(rulesChanged({ caught_up: false, segments: [risk({ waiting: [{ condition: "rules_changed", count: 5 }] })] })).toBe(0);
  });

  it("llm_009_stopped_model_segment_is_not_all_done：模型服务用不了、还有没做的，顶上不写“已全部处理完”", () => {
    const parse = seg({ segment: "parse", total: 9, done: 9, state: "idle" });
    const llm = (condition: "llm_stopped" | "llm_paused", count: number, pending = 0): PipelineStatus => ({
      caught_up: pending === 0,
      segments: [parse, seg({ segment: "llm", total: 9, done: 5, state: "waiting", pending, waiting: [{ condition, count }] })],
    });
    expect(overallMessage(overall(llm("llm_stopped", 4)), false)).toEqual({ key: "pipeline.overall.llm_stopped", vars: { count: "4" } });
    // 没有剩下的、别处还有活的，照旧
    expect(overallMessage(overall(llm("llm_stopped", 0)), false).key).toBe("pipeline.caught_up");
    expect(overallMessage(overall(llm("llm_stopped", 4, 1)), false).key).toBe("pipeline.overall");
  });

  it("llm_009_paused_model_queue_is_not_all_done：模型队列暂停、还有没做的，顶上写已暂停和份数", () => {
    const status: PipelineStatus = { caught_up: true, segments: [seg({ segment: "llm", total: 9, done: 5, state: "waiting", pending: 0, waiting: [{ condition: "llm_paused", count: 4 }] })] };
    expect(overallMessage(overall(status), false)).toEqual({ key: "pipeline.overall.llm_paused", vars: { count: "4" } });
  });

  it("grf_008_changed_risk_rules_are_not_all_done：风险规则变了，面板不写“已全部处理完”，也不多出风险行和按钮", () => {
    const parse = seg({ segment: "parse", total: 9, done: 9, state: "idle" });
    const changed: PipelineStatus = { caught_up: true, segments: [parse, risk({ state: "waiting", pending: 0, waiting: [{ condition: "rules_changed", count: 9 }] })] };
    expect(overallMessage(overall(changed), false).key).toBe("pipeline.risk_rules");
    expect(overall(changed).consent).toBe(0);
    expect(shownSegments(changed)).toEqual([parse]);
    const done: PipelineStatus = { caught_up: true, segments: [parse, risk({ state: "idle", pending: 0, waiting: [] })] };
    expect(overallMessage(overall(done), false).key).toBe("pipeline.caught_up");
  });

  it("plt_019_background_still_advances_risk：只有风险段有活时，后台照常推进（不带 segment）", () => {
    const onlyRisk: PipelineStatus = {
      caught_up: false,
      segments: [seg({ segment: "parse", total: 9, done: 9, state: "idle" }), risk({ state: "queued", waiting: [] })],
    };
    expect(hasWork(onlyRisk, () => false)).toBe(true);
    expect(backgroundDoesRisk(onlyRisk)).toBe(true);
  });

  it("plt_019 页面说在做的，后台必须真有活；活没做完而页面不说在做的，一定是暂停了或正在歇着", () => {
    let checked = 0;
    const pausable = ["extract", "graph", "index"];
    for (const segment of ["extract", "graph", "risk"]) {
      for (const state of ["queued", "idle", "waiting", "disabled", "running", "waiting_lock"] as const) {
        for (const pending of [0, 3]) {
          for (const summary of [false, true]) {
            for (const pausedOne of [null, ...pausable]) {
              for (const resting of [false, true]) {
                const status = {
                  caught_up: false,
                  segments: [{ ...seg({ segment: "extract", state, pending, running: 0 }), segment, ...(summary ? { summary_pending: true } : {}) }],
                } as unknown as PipelineStatus;
                const paused = (name: string): boolean => (name === "risk" ? pausedOne !== null : name === pausedOne);
                const left = chainLeft(status, paused, pausedOne !== null, { resting });
                const others = state === "running" || state === "waiting_lock";
                const tag = JSON.stringify({ segment, state, pending, summary, pausedOne, resting });
                if (left !== null && !others) {
                  expect(hasWork(status, paused), tag).toBe(true);
                }
                if (left === null && chainLeft(status, () => false, false) !== null) {
                  expect(paused(segment) || resting, tag).toBe(true);
                }
                checked += 1;
              }
            }
          }
        }
      }
    }
    expect(checked).toBeGreaterThan(500);
  });

  it("plt_019 索引正在重建、待办还是 0：核心说在排队，后台也去做", () => {
    expect(hasWork({ caught_up: false, segments: [seg({ segment: "index", state: "queued", pending: 0, running: 0 })] }, () => false)).toBe(true);
  });

  it("plt_019_paused_segment_means_background_does_not_do_risk：暂停了任意一段，发现页不写“后台会接着做”", () => {
    const running: PipelineStatus = { caught_up: false, segments: [risk({ state: "running", waiting: [] })] };
    expect(backgroundDoesRisk(running, false)).toBe(true);
    expect(backgroundDoesRisk(running, true)).toBe(false);
  });

  it("plt_019_no_risk_segment_unchanged：没有风险段时，面板与顶栏和改前一样", () => {
    expect(shownSegments(status)).toEqual(status.segments);
    expect(overall(status)).toEqual({ done: 15000, total: 19800, failed: 6, active: true, consent: 0, upkeep: [] });
    expect(shownSegments(null)).toEqual([]);
  });
});

// REQ: ACC-413
it("只剩读法更新时显示名单份数，不再把流水线标成处理中", () => {
  const reparse_changed = { checking: false, counts: { documents: 27 } };
  const parse = seg({ segment: "parse", state: "idle" });
  const reading = overall({ caught_up: false, segments: [parse], reparse_changed });
  expect(reading.active).toBe(false);
  expect(overallMessage(reading, false)).toEqual({ key: "readingUpdates.count", vars: { count: "27" } });
  expect(afterRun(true, { caught_up: false, segments: [], reparse_changed })).toBe("idle");
  const checking = overall({ caught_up: false, segments: [parse], reparse_changed: { checking: true } });
  expect(overallMessage(checking, false).key).toBe("readingUpdates.checking");
});

it("旧版抽了等口令的结果时说明按最后成功的结果重抽", () => {
  expect(reextractText({
    rules_changed: 1, parse_generation_changed: 1, missing_model_terms: 0, waiting_risk: 0,
  })).toBe("有 1 份资料要用最后读成功的结果重抽。");
});
