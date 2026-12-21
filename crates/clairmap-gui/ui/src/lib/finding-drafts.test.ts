// 发现页处置小批（试用反馈 #281、#282、#283、#285、#284、#301、#303、#305、#308、#270）。
// 前端测试不渲染组件：逻辑在 lib/finding-drafts.ts 的纯函数里测，模板与事件挂载照 overview-findings.test.ts 读源码来测。
// REQ: GRF-007
import { describe, expect, it } from "vitest";

import { decideParams, type FindingItem } from "./findings";
import { offPageCount, pickedIds, removePicked, togglePicked } from "./finding-drafts";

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
