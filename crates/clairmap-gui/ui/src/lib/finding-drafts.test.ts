// 发现页处置小批（试用反馈 #281、#282、#283、#285、#284、#301、#303、#305、#308、#270）。
// 这里测 lib/finding-drafts.ts 的纯函数，少数模板与事件挂载读源码来测；页面上的先后次序与接线在 findings-disposition.component.test.ts 里渲染组件来测。
// REQ: GRF-007
import { describe, expect, it } from "vitest";

import { decideParams, type FindingItem, type FindingList, type FindingShow, type FindingStats } from "./findings";
import {
  applyDecided,
  auditFindingRoute,
  batchDraftAfterPicks,
  detailMatches,
  draftAfterDecide,
  draftForAction,
  draftsOnSelect,
  decideNoticeKey,
  goneEmptyHint,
  initialDraft,
  jumpStillCurrent,
  listAfterLoad,
  newEvidenceCount,
  newEvidenceHint,
  offPageCount,
  pickedIds,
  rememberChanges,
  removePicked,
  sameDraft,
  syncRowFromDetail,
  togglePicked,
  type DecideDrafts,
} from "./finding-drafts";
import { t } from "./i18n";

async function readText(relative: string): Promise<string> {
  const name = "node:fs";
  const fs = (await import(/* @vite-ignore */ name)) as { readFileSync(path: URL, encoding: "utf8"): string };
  return fs.readFileSync(new URL(relative, import.meta.url), "utf8");
}

const time = { time: "2026-12-20T00:00:00Z", operation_id: "op" };

function item(id: string, patch: Partial<FindingItem> = {}): FindingItem {
  return {
    id,
    type: "password_reuse",
    subkind: "same_password",
    rule: "r",
    title: `标题 ${id}`,
    severity: "high",
    score: 1,
    confidence: 0.9,
    band: "high",
    state: "new",
    subject: { kind: "project" },
    evidence_count: 1,
    document_count: 1,
    impact_count: 0,
    first_seen: time,
    last_seen: time,
    model_only: false,
    stale: false,
    ...patch,
  } as FindingItem;
}

describe("#281 批量名单与“其他发现”", () => {
  it("“其他发现”不画复选框，主列表照旧画", async () => {
    const source = await readText("../pages/Findings.svelte");
    const related = source.slice(source.indexOf("{#each detail.related as item"));
    expect(related).toMatch(/\{@render findingRow\(item, false\)\}/);
    const main = source.slice(source.indexOf("{#each list?.items ?? [] as item"));
    expect(main).toMatch(/\{@render findingRow\(item, true\)\}/);
  });

  it("名单记下勾选时的等级、标题、编号与状态，可逐条移除", () => {
    let list = togglePicked([], item("f1", { severity: "critical", state: "confirmed" }));
    list = togglePicked(list, item("f2"));
    expect(list[0]).toMatchObject({ id: "f1", severity: "critical", title: "标题 f1", state: "confirmed" });
    expect(pickedIds(removePicked(list, "f1"))).toEqual(["f2"]);
    expect(pickedIds(togglePicked(list, item("f2")))).toEqual(["f1"]);
  });

  it("写出几条不在本页", () => {
    const list = [item("f1"), item("f2"), item("f3")].reduce((acc, entry) => togglePicked(acc, entry), [] as ReturnType<typeof togglePicked>);
    expect(offPageCount(list, [item("f1")])).toBe(2);
    expect(offPageCount(list, [item("f1"), item("f2"), item("f3")])).toBe(0);
    expect(offPageCount(list, undefined)).toBe(3);
  });

  it("跨页名单照旧能发，参数只有编号（不加“页外核不全就不发”）", () => {
    const list = [item("f1"), item("f9")].reduce((acc, entry) => togglePicked(acc, entry), [] as ReturnType<typeof togglePicked>);
    expect(offPageCount(list, [item("f1")])).toBe(1);
    expect(decideParams(pickedIds(list), "confirmed", {})).toEqual({ id: ["f1", "f9"], as: "confirmed" });
  });
});

describe("#282 #283 #285 单条与批量各用各的草稿", () => {
  function drafts(): DecideDrafts {
    return { single: initialDraft(), batch: draftForAction(initialDraft(), "accepted") };
  }

  it("#282 #283 批量选了“接受风险”不填原因，换详情后仍是“接受风险”、仍不可提交", () => {
    const next = draftsOnSelect(drafts());
    expect(next.batch.action).toBe("accepted");
    expect(decideParams(["f1", "f2"], next.batch.action, next.batch)).toBeNull();
    expect(next.single).toEqual(initialDraft());
  });

  it("两份草稿互不影响", () => {
    const next = draftsOnSelect(drafts());
    next.single.action = "fixed";
    next.single.note = "单条的备注";
    expect(next.batch.action).toBe("accepted");
    expect(next.batch.note).toBe("");
  });

  it("#285 名单清空（含换筛选、取消选择）后批量草稿回初始，增减成员不重置", () => {
    const draft = { ...draftForAction(initialDraft(), "accepted"), reason: "business_need" as const, note: "批注", until: "2027-03-31" };
    const one = togglePicked([], item("f1"));
    const two = togglePicked(one, item("f2"));
    expect(batchDraftAfterPicks(draft, two)).toEqual(draft);
    expect(batchDraftAfterPicks(draft, removePicked(two, "f2"))).toEqual(draft);
    expect(batchDraftAfterPicks(draft, [])).toEqual(initialDraft());
  });

  it("批量提交成功后批量草稿回初始；单条提交后保留动作、清掉其余", () => {
    const draft = { ...draftForAction(initialDraft(), "accepted"), reason: "business_need" as const, note: "批注", until: "2027-03-31" };
    expect(draftAfterDecide(draft, "batch")).toEqual(initialDraft());
    expect(draftAfterDecide(draft, "single")).toEqual({ action: "accepted", reason: "", note: "", until: "" });
  });

  it("等回执期间有没有改过草稿，四项都比", () => {
    const draft = { ...draftForAction(initialDraft(), "accepted"), reason: "business_need" as const, note: "批注", until: "2027-03-31" };
    expect(sameDraft(draft, { ...draft })).toBe(true);
    for (const patch of [{ action: "fixed" }, { reason: "" }, { note: "改过" }, { until: "" }] as const) {
      expect(sameDraft(draft, { ...draft, ...patch })).toBe(false);
    }
  });

  it("按钮写“处置这一条”“处置已选的 N 条”", () => {
    expect(t("findings.decide.submit.one")).toBe("处置这一条");
    expect(t("findings.decide.submit.batch", { count: 3 })).toBe("处置已选的 3 条");
  });
});

describe("#284 换详情的读取期间，旧详情不能提交、不能跳原文", () => {
  function show(id: string, requested?: string): FindingShow {
    return {
      finding: item(id) as FindingShow["finding"],
      impact: [],
      non_client_impact: [],
      evidence: [],
      evidence_counts: [],
      decisions: [],
      related: [],
      ...(requested ? { requested_id: requested } : {}),
    };
  }

  it("详情与 selected 对不上时不算当前的详情", () => {
    expect(detailMatches(show("f1"), "f1")).toBe(true);
    expect(detailMatches(show("f1"), "f2")).toBe(false);
    expect(detailMatches(show("f1"), null)).toBe(false);
    expect(detailMatches(null, "f1")).toBe(false);
  });

  it("合并的编号按 requested_id 算对上", () => {
    expect(detailMatches(show("f_new", "f_old"), "f_old")).toBe(true);
    expect(detailMatches(show("f_new", "f_old"), "f_new")).toBe(false);
  });

  it("doc.locate 回来时 selected 已变或又点了别的证据，不跳", () => {
    expect(jumpStillCurrent({ selected: "f1", step: 3 }, { selected: "f1", step: 3 })).toBe(true);
    expect(jumpStillCurrent({ selected: "f1", step: 3 }, { selected: "f2", step: 3 })).toBe(false);
    expect(jumpStillCurrent({ selected: "f1", step: 3 }, { selected: "f1", step: 4 })).toBe(false);
  });

  it("模板：处置表单与证据入口只在详情对得上时画；openEvidence 在 doc.locate 之后核对", async () => {
    const source = await readText("../pages/Findings.svelte");
    expect(source).toMatch(/\{@const current = detailMatches\(detail, selected\)\}/);
    expect(source).toMatch(/\{#if decideOn && current\}/);
    expect(source).toMatch(/\{#if current\}\s*\{#each detail\.evidence as item/);
    const open = source.slice(source.indexOf("async function openEvidence"), source.indexOf("function openSubject"));
    const afterLocate = open.slice(open.indexOf('await call<DocLocate>("doc.locate"'));
    expect(afterLocate).toMatch(/if \(!alive \|\| !jumpStillCurrent\(ticket, \{ selected, step: jumpStep \}\)\) \{\s*return;/);
  });
});

describe("#301 处置成功的提示按动作写，回执同时回填“其他发现”", () => {
  it("五个动作各取自己的提示", () => {
    expect(t(decideNoticeKey("confirmed"), { count: 2 })).toBe("已确认 2 条。");
    expect(t(decideNoticeKey("fixed"), { count: 2 })).toBe("已标为已处置 2 条。");
    expect(t(decideNoticeKey("false_positive"), { count: 2 })).toBe("已标为误报 2 条。");
    expect(t(decideNoticeKey("accepted"), { count: 2 })).toBe("已接受风险 2 条。");
    expect(t(decideNoticeKey("reopen"), { count: 2 })).toBe("已恢复 2 条。");
  });

  it("取的是点击时的动作：decide 在 await 之前存下动作，之后不再读草稿的动作", async () => {
    const source = await readText("../pages/Findings.svelte");
    const body = source.slice(source.indexOf("async function decide("), source.indexOf("// —— 导出"));
    const cut = body.indexOf('await call<FindingDecideResult>("finding.decide"');
    expect(cut).toBeGreaterThan(0);
    expect(body.slice(0, cut)).toMatch(/const action = drafts\[kind\]\.action;/);
    expect(body.slice(cut)).toMatch(/decideNoticeKey\(action\)/);
    expect(body.slice(cut)).not.toMatch(/drafts\[kind\]\.action/);
  });

  it("回执的状态回填列表行、详情与 detail.related", () => {
    const rows = [item("f1"), item("f2")];
    const detail: FindingShow = {
      finding: item("f1") as FindingShow["finding"],
      impact: [],
      non_client_impact: [],
      evidence: [],
      evidence_counts: [],
      decisions: [],
      related: [item("f2"), item("f3")],
    };
    applyDecided(rows, detail, new Map([["f1", "confirmed"], ["f2", "false_positive"]] as const));
    expect(rows.map((row) => row.state)).toEqual(["confirmed", "false_positive"]);
    expect(detail.finding.state).toBe("confirmed");
    expect(detail.related.map((row) => row.state)).toEqual(["false_positive", "new"]);
  });
});

describe("#303 别处改了状态，焦点回来、重新可见时重读", () => {
  function page(items: FindingItem[], next?: string): FindingList {
    return { items, coverage: { projection: "current", risk: "current", pending_documents: 0, stale_findings: 0 }, ...(next ? { next_cursor: next } : {}) } as FindingList;
  }

  it("焦点回来、重新可见都重读同一页列表、统计与详情，勾选与草稿不动", async () => {
    const source = await readText("../pages/Findings.svelte");
    expect(source).toMatch(/<svelte:window[^>]*onfocus=\{refreshOnReturn\}/);
    expect(source).toMatch(/<svelte:document onvisibilitychange=\{onVisibility\} \/>/);
    const visible = source.slice(source.indexOf("function onVisibility"));
    expect(visible.slice(0, visible.indexOf("\n  }\n"))).toMatch(/document\.visibilityState === "visible"[\s\S]*refreshOnReturn\(\)/);
    const body = source.slice(source.indexOf("function refreshOnReturn"));
    const fn = body.slice(0, body.indexOf("\n  }\n"));
    expect(fn).toMatch(/loadList\(pageCursor\)/);
    expect(fn).toMatch(/loadStats\(\)/);
    expect(fn).toMatch(/loadDetail\(selected\)/);
    expect(fn).not.toMatch(/picked|drafts|setPicked/);
  });

  it("重读失败时留旧列表、旧游标并给错误，不清空", () => {
    const prev = { list: page([item("f1")], "c3"), cursor: "c2" };
    const failed = listAfterLoad(prev, "c2", { ok: false, error: { code: "IO", message: "读不到" } });
    expect(failed.list?.items.map((entry) => entry.id)).toEqual(["f1"]);
    expect(failed.cursor).toBe("c2");
    expect(failed.error?.code).toBe("IO");
    // 翻页失败：页码不能已经翻过去、内容还是旧页
    const next = listAfterLoad(prev, "c3", { ok: false, error: { code: "IO", message: "读不到" } });
    expect(next.cursor).toBe("c2");
    // 换了筛选后的第一次读取没读到：页面按“没有旧页”传进来，不留旧筛选的结果
    expect(listAfterLoad({ list: null, cursor: undefined }, undefined, { ok: false, error: { code: "IO", message: "读不到" } }).list).toBeNull();
    const ok = listAfterLoad(prev, "c2", { ok: true, data: page([item("f1", { state: "confirmed" })]) });
    expect(ok.list?.items[0]?.state).toBe("confirmed");
    expect(ok.error).toBeNull();
  });

  it("重读之后跨页名单不丢、条数不变；已勾的条目状态或处置变了被标出", () => {
    let picked = togglePicked([], item("f1"));
    picked = togglePicked(picked, item("f2"));
    picked = togglePicked(picked, item("f9"));
    const fresh = [item("f1", { state: "confirmed", disposition: { disposition: "confirmed" } }), item("f2")];
    expect(pickedIds(picked)).toEqual(["f1", "f2", "f9"]);
    expect(offPageCount(picked, fresh)).toBe(1);
    const changed = (list: ReturnType<typeof togglePicked>): string[] => list.filter((entry) => entry.changed).map((entry) => entry.id);
    const noted = rememberChanges(picked, fresh);
    expect(changed(noted)).toEqual(["f1"]);
    // 翻到别的页（读到的行里没有它）仍记得
    expect(changed(rememberChanges(noted, [item("f3")]))).toEqual(["f1"]);
    const reason = [item("f2", { state: "accepted", disposition: { disposition: "accepted", reason: "business_need" } })];
    const accepted = togglePicked([], reason[0]!);
    expect(changed(rememberChanges(accepted, [item("f2", { state: "accepted", disposition: { disposition: "accepted", reason: "compensating_control" } })]))).toEqual(["f2"]);
    expect(t("findings.batch.changed")).toBe("勾选后状态有变化");
  });

  it("详情读到后回填同编号的列表行，列表行与详情一致", () => {
    const rows = [item("f1"), item("f2")];
    const shown: FindingShow = {
      finding: item("f1", { state: "confirmed", disposition: { disposition: "confirmed" }, new_evidence_since_decision: 2 }) as FindingShow["finding"],
      impact: [],
      non_client_impact: [],
      evidence: [],
      evidence_counts: [],
      decisions: [],
      related: [],
    };
    expect(syncRowFromDetail(rows, shown)).toBe(true);
    expect(rows[0]).toMatchObject({ state: "confirmed", disposition: { disposition: "confirmed" }, new_evidence_since_decision: 2 });
    expect(rows[1]?.state).toBe("new");
  });
});

describe("#305 审计里单条处置的对象可点", () => {
  const base = { action: "finding_decision", scope: "project:p1", target: "f1", project_id: "p1" };

  it("单条 finding_decision 事件生成跳发现详情的路由", () => {
    expect(auditFindingRoute(base, "p1")).toEqual({ page: "findings", filters: {}, selected: "f1" });
  });

  it("批量事件（对象是项目编号）、别的项目的事件、别的动作都不生成", () => {
    expect(auditFindingRoute({ ...base, target: "p1" }, "p1")).toBeNull();
    expect(auditFindingRoute({ ...base, scope: "project:p2", project_id: "p2" }, "p1")).toBeNull();
    expect(auditFindingRoute({ ...base, action: "risk_analyze" }, "p1")).toBeNull();
    expect(auditFindingRoute({ ...base, target: null }, "p1")).toBeNull();
    expect(auditFindingRoute(base, null)).toBeNull();
  });

  it("审计详情里的对象按它画成链接", async () => {
    const source = await readText("../pages/Audit.svelte");
    expect(source).toMatch(/auditFindingRoute\(selected, app\.currentId\)/);
    expect(source).toMatch(/onclick=\{\(\) => navigate\(findingRoute\)\}/);
  });
});

describe("#308 再登记会让新增证据从新决定算起：只提醒、不拦", () => {
  it("有新增证据的给提醒，没有的不给", () => {
    expect(newEvidenceHint(item("f1", { new_evidence_since_decision: 2 }))).toBe(true);
    expect(newEvidenceHint(item("f1", { new_evidence_since_decision: 0 }))).toBe(false);
    expect(newEvidenceHint(item("f1"))).toBe(false);
    expect(newEvidenceHint(null)).toBe(false);
    expect(t("findings.decide.new_evidence")).toBe("提交后，新增证据从这次处置算起。");
  });

  it("批量名单数出已知有这一项的条数（本页的按新读到的，不在本页的按勾选时的）", () => {
    let picked = togglePicked([], item("f1", { new_evidence_since_decision: 1 }));
    picked = togglePicked(picked, item("f2"));
    picked = togglePicked(picked, item("f9", { new_evidence_since_decision: 3 }));
    expect(newEvidenceCount(picked, [item("f1", { new_evidence_since_decision: 1 }), item("f2")])).toBe(2);
    expect(newEvidenceCount(picked, [item("f1"), item("f2", { new_evidence_since_decision: 1 })])).toBe(2);
    expect(newEvidenceCount(togglePicked([], item("f2")), [item("f2")])).toBe(0);
    expect(t("findings.batch.new_evidence", { count: 2 })).toBe("其中 2 条在上次处置之后有新增证据，提交后新增证据从这次处置算起。");
  });

  it("模板：提醒放在处置按钮旁，不弹确认、不拦（按钮的可用与否不看它）", async () => {
    const source = await readText("../pages/Findings.svelte");
    const form = source.slice(source.indexOf("{#snippet decideForm"), source.indexOf("{#snippet coverageBox"));
    expect(form).toMatch(/newEvidenceHint\(detail\?\.finding\)/);
    expect(form).toMatch(/newEvidenceCount\(picked, list\?\.items \?\? \[\]\)/);
    expect(form).toMatch(/disabled=\{deciding \|\| formParams\(ids, kind\) === null\}/);
  });
});

describe("#270 #317 文案", () => {
  it("#270 空的处置历史写“本发现编号暂无处置记录。”", () => {
    expect(t("findings.detail.history.none")).toBe("本发现编号暂无处置记录。");
  });

  it("#317 重算回执的“消失”写明已处置的仍按“已处置”列出；消失 0 条时不带这段说明", () => {
    const text = t("findings.run.done.gone", { documents: 3, new: 0, changed: 1, gone: 4, pending: 0 });
    expect(text).toContain("消失 4");
    expect(text).toContain("已处置的仍按“已处置”列出");
    expect(t("findings.run.done", { documents: 3, new: 0, changed: 1, gone: 0, pending: 0 })).toBe("风险分析：处理 3 份资料，新增 0，变化 1，消失 0；剩余 0。");
  });

  it("#317 按“已消失”筛出 0 条、项目里有已处置的发现时提示改看“已处置”", () => {
    const coverage = { projection: "current", risk: "current", pending_documents: 0, stale_findings: 0 } as const;
    const empty = { items: [], coverage } as FindingList;
    const stats = (fixed: number): FindingStats => ({
      by_type: [],
      by_severity: [],
      by_band: [],
      by_state: fixed ? [{ code: "fixed", count: fixed }] : [],
      excluded: [],
      coverage,
    });
    expect(goneEmptyHint({ state: "gone" }, empty, stats(4))).toBe(true);
    expect(goneEmptyHint({ state: "gone" }, empty, stats(0))).toBe(false);
    expect(goneEmptyHint({ state: "fixed" }, empty, stats(4))).toBe(false);
    expect(goneEmptyHint({ state: "gone" }, { ...empty, items: [item("f1", { state: "gone" })] }, stats(4))).toBe(false);
    expect(goneEmptyHint({ state: "gone" }, null, stats(4))).toBe(false);
    expect(t("findings.empty.gone_fixed")).toBe("如果发现已处置，证据没了也仍列在“已处置”里，可以去那里找。");
  });
});
