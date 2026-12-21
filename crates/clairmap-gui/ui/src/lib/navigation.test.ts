import { describe, expect, it } from "vitest";

import { batchLabelTime, coreSource, facetsRefetchIsBackground, facetText, isPicked, mockSource, navParams, toggleEntityType, toggleFacet } from "./navigation";
import { activeFromFindings, needsRestart, throughputSetting } from "./throughput";

describe("资料导航的筛选", () => {
  it("多选的分面加入或去掉取值，去空后不留空数组", () => {
    let filters = toggleFacet({}, "format", "document");
    filters = toggleFacet(filters, "format", "config");
    expect(filters.format_group).toEqual(["document", "config"]);
    expect(isPicked(filters, "format", "config")).toBe(true);
    filters = toggleFacet(filters, "format", "document");
    filters = toggleFacet(filters, "format", "config");
    expect(filters.format_group).toBeUndefined();
  });

  it("单选的分面（来源、批次、目录）再点一次取消；换目录时清掉“只看本层”", () => {
    let filters = toggleFacet({}, "source", "客户提供 U 盘");
    expect(filters.source).toBe("客户提供 U 盘");
    expect(toggleFacet(filters, "source", "客户提供 U 盘").source).toBeUndefined();
    filters = toggleFacet({ dir: "a", dir_direct: true }, "dir", "b");
    expect(filters).toEqual({ dir: "b", dir_direct: undefined });
  });

  it("所含实体按大类与类型分别筛选", () => {
    let filters = toggleFacet({}, "entity", "credential");
    filters = toggleEntityType(filters, "password");
    expect(filters).toEqual({ entity_category: ["credential"], entity_type: ["password"] });
    expect(toggleEntityType(filters, "password").entity_type).toBeUndefined();
  });

  it("只传核心开放了的新字段，没开放的记下来提示", () => {
    const filters = { format_group: ["log"], tag: ["含口令"], dir: "d1", dir_direct: true, category: [] };
    const { params, skipped } = navParams(filters, (field) => field === "format_group");
    expect(params).toEqual({ format_group: ["log"] });
    // dir_direct 随 dir，不单独提示；空数组不算选了
    expect(skipped).toEqual(["dir", "tag"]);
    expect(navParams(filters, () => true).params).toEqual({ format_group: ["log"], tag: ["含口令"], dir: "d1", dir_direct: true });
  });

  it("取值的显示：有显示名用显示名", () => {
    expect(facetText({ value: "dir_1", label: "01-网络", count: 3 })).toBe("01-网络");
    expect(facetText({ value: "含口令", count: 3 })).toBe("含口令");
  });

  it("批次显示名里的 UTC 时间取出来换本地时间；别的写法照原样", () => {
    expect(batchLabelTime("导入于 2026-12-13T15:27:43.826Z")).toBe("2026-12-13T15:27:43.826Z");
    expect(batchLabelTime("导入于 不是时间")).toBeNull();
    expect(batchLabelTime("第 3 批")).toBeNull();
    expect(batchLabelTime(undefined)).toBeNull();
  });
});

describe("导航与分类的数据来源", () => {
  it("核心来源按契约调用 doc.facets、class.list、doc.classify，并带上项目", async () => {
    const calls: [string, object][] = [];
    const call = async <T,>(name: string, params: object) => {
      calls.push([name, params]);
      return { ok: true, notices: [], suggestions: [] } as { ok: boolean; data?: T; notices: string[]; suggestions: string[] };
    };
    const source = coreSource(call, (params) => ({ ...params, project: "p1" }));
    await source.facets({ format_group: ["log"] });
    await source.classes();
    await source.classify({ documents: ["doc_1", "doc_2"], category: "logs", tag: ["含口令"] });
    expect(calls).toEqual([
      ["doc.facets", { format_group: ["log"], project: "p1" }],
      ["class.list", { project: "p1" }],
      ["doc.classify", { documents: ["doc_1", "doc_2"], category: "logs", tag: ["含口令"], project: "p1" }],
    ]);
  });

  it("模拟来源：目录逐级展开，选的条件越多计数越少，不可信的名字原样给出（界面经 SafeText）", async () => {
    const source = mockSource();
    const roots = (await source.facets({})).data!;
    const dirs = roots.facets.find((facet) => facet.facet === "dir")!.values;
    expect(dirs.map((value) => value.label)).toEqual(["客户资料-2026", "网管导出"]);
    expect(roots.summary_incomplete).toBe(true);
    const inside = (await source.facets({ dir: "dir_root1" })).data!;
    expect(inside.facets.find((facet) => facet.facet === "dir")!.values.some((value) => value.label?.includes("<b>"))).toBe(true);
    const narrowed = (await source.facets({ format_group: ["log"], tag: ["含口令"] })).data!;
    expect(narrowed.total).toBeLessThan(roots.total);
    const result = (await source.classify({ documents: ["a", "b"], sensitivity: "important" })).data!;
    expect(result).toEqual({ documents: 2, category_changed: 0, sensitivity_changed: 2, tags_added: 0, tags_removed: 0 });
    expect((await source.classes()).data!.categories).toHaveLength(12);
  });
});

describe("高吞吐模式", () => {
  const entry = (value: unknown) => ({ key: "performance.high_throughput", value, source: "global", is_set: true, value_type: "boolean" as const, description: "" });

  it("核心没有这个键时不出现开关", () => {
    expect(throughputSetting([])).toBeNull();
    expect(throughputSetting(undefined)).toBeNull();
    expect(throughputSetting([entry(true)])).toEqual({ configured: true, source: "global" });
    expect(throughputSetting([entry(false)])?.configured).toBe(false);
  });

  it("本进程的实际状态看自检的 HIGH_THROUGHPUT_ON；没跑自检时未知", () => {
    expect(activeFromFindings(undefined)).toBeNull();
    expect(activeFromFindings([{ code: "HIGH_THROUGHPUT_ON" }])).toBe(true);
    expect(activeFromFindings([{ code: "SANDBOX_DEGRADED" }])).toBe(false);
  });

  it("设置值与本进程不一致时提示重启；状态未知不下结论", () => {
    expect(needsRestart({ configured: true }, false)).toBe(true);
    expect(needsRestart({ configured: false }, true)).toBe(true);
    expect(needsRestart({ configured: true }, true)).toBe(false);
    expect(needsRestart({ configured: true }, null)).toBe(false);
    expect(needsRestart(null, true)).toBe(false);
  });
});

describe("资料导航的后台重取（BUG-14，引擎池的闲置计时）", () => {
  it("sec_006_facets_refetch_after_summary_flip_is_background：只有摘要状态翻转时的重取走后台调用，用户改筛选走用户调用", async () => {
    expect(facetsRefetchIsBackground(null, "v1")).toBe(false);
    expect(facetsRefetchIsBackground("v1", "v1")).toBe(true);
    expect(facetsRefetchIsBackground("v1", "v2")).toBe(false);
    const kinds: string[] = [];
    const reply = { ok: true, notices: [], suggestions: [] } as never;
    const source = coreSource(
      async () => {
        kinds.push("user");
        return reply;
      },
      (params) => params,
      async () => {
        kinds.push("poll");
        return reply;
      },
    );
    await source.facets({});
    await source.facets({}, true);
    expect(kinds).toEqual(["user", "poll"]);
  });
});
