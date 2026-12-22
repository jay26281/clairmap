// 检索页的请求控制（试用反馈 27、46、61 号）：一次回车只发一次；后发的先回时只认后发那次；索引每次追平都提示重新检索；遮挡变了重取；
// 带文档范围；计数写“段”、同一文档里按原文先后。页面挂不了组件，这里测请求控制，另读页面源码锁住它确实这样接。
// REQ: SCH-001
import { describe, expect, it } from "vitest";

import type { SearchHit, SearchProject, SearchText } from "./commands";
import { zhCN } from "./messages/zh-CN";
import { inReadingOrder, maskState, resultMasked, type SearchKey, type SearchOutcome, type SearchRequest, SearchSession } from "./search-session";

async function readText(relative: string): Promise<string> {
  const name = "node:fs";
  const fs = (await import(/* @vite-ignore */ name)) as { readFileSync(path: URL, encoding: "utf8"): string };
  return fs.readFileSync(new URL(relative, import.meta.url), "utf8");
}

function block(document: string, seq: number, generation = 1): SearchHit {
  return { project_id: "p", document_id: document, kind: "body", field: "text", masked: false, location: { type: "block", generation, block_seq: seq } };
}

function result(hits: SearchHit[], state = "searched"): SearchText {
  const project = { project_id: "p", state, masked: false, budget: false } as SearchProject;
  return { scope: "project", hits, projects: [project], not_visited_projects: 0, truncated: false };
}

/** 可以控制先后的假后端：每次请求挂起，测试决定哪个先回。 */
function harness() {
  const sent: { request: SearchRequest; resolve(outcome: SearchOutcome): void }[] = [];
  const shown: SearchText[] = [];
  const loading: boolean[] = [];
  const session = new SearchSession({
    send: (request) => new Promise((resolve) => sent.push({ request, resolve })),
    onLoading: (value) => loading.push(value),
    onResult: (_request, outcome) => {
      if (outcome.data) {
        shown.push(outcome.data);
      }
    },
  });
  return { session, sent, shown, loading };
}

const key = (query: string, doc: string | null = null): SearchKey => ({ query, allProjects: false, doc });

describe("检索页的请求", () => {
  it("sch_001_一次回车只发一次检索（回车之后路由变化那次核对不再发）", async () => {
    const { session, sent } = harness();
    // 页面的 submit：先发，再把检索写进路由；路由的 $effect 随后用同一个检索核对。
    void session.run(key("迎新"), 50, false);
    expect(session.ensure(key("迎新"), 50, false)).toBeNull();
    expect(sent).toHaveLength(1);
    // 换了词、或从阅读器带着文档范围进来，才是新的检索
    void session.ensure(key("迎新", "d1"), 50, false);
    expect(sent).toHaveLength(2);
    expect(sent[1]!.request.key.doc).toBe("d1");
  });

  it("sch_001_后发的先回时页面显示后发那次的结果", async () => {
    const { session, sent, shown, loading } = harness();
    const first = session.run(key("迎新"), 50, false);
    const second = session.run(key("迎新"), 50, false);
    sent[1]!.resolve({ ok: true, data: result([block("a", 1), block("a", 2)]) });
    await second;
    sent[0]!.resolve({ ok: true, data: result([block("a", 1)]) });
    await first;
    expect(shown).toHaveLength(1);
    expect(shown[0]!.hits).toHaveLength(2);
    expect(loading.at(-1)).toBe(false);
  });

  it("sch_001_索引每一次从没追平变成追平都给出“重新检索”的提示，不自动重查（造两次落后→追平）", async () => {
    // UI-BATCH-2：以前只在第一次追平时自动重查，之后索引又落后再追平就停在旧结果上。
    // 现在每一次追平都只提示、不自己换结果（用户正在看的那一条不会跳走）；点“重新检索”才查，查了提示收掉。
    const { session, sent } = harness();
    expect(session.caughtUp()).toBe(false); // 页面上还没有结果：不提示
    const run = session.run(key("口令"), 50, true);
    sent[0]!.resolve({ ok: true, data: result([block("a", 1)], "lagging") });
    await run;
    // 第一次落后→追平
    expect(session.caughtUp()).toBe(true);
    expect(session.prompt).toBe(true);
    expect(sent).toHaveLength(1);
    // 用户点了“重新检索”：用原来的条件查一次，提示收掉
    const again = session.rerun();
    expect(again).not.toBeNull();
    expect(session.prompt).toBe(false);
    expect(sent).toHaveLength(2);
    expect(sent[1]!.request).toMatchObject({ key: key("口令"), refresh: true });
    sent[1]!.resolve({ ok: true, data: result([block("a", 1), block("b", 2)]) });
    await again;
    // 第二次落后→追平（结果是追平时查的，但之后又进了新资料）：照样提示，照样不自动查
    expect(session.caughtUp()).toBe(true);
    expect(session.prompt).toBe(true);
    expect(sent).toHaveLength(2);
    // 用户自己发起新的检索：提示收掉
    void session.run(key("口令2"), 50, false);
    expect(session.prompt).toBe(false);
  });

  it("sch_001_“重新检索”用上次提交的那组条件（不含框里没回车的改动）；多次追平提示只有一条", async () => {
    const { session, sent } = harness();
    const run = session.run({ query: "口令", allProjects: false, doc: "d1" }, 50, true);
    sent[0]!.resolve({ ok: true, data: result([block("d1", 1)], "lagging") });
    await run;
    // 用户在框里改成了“口令表”还没回车：会话不知道这件事，重新检索仍用上次提交的条件
    session.caughtUp();
    session.caughtUp();
    session.caughtUp();
    expect(session.prompt).toBe(true); // 只是一个“要提示”的状态，追平几次都不叠加
    void session.rerun();
    expect(sent).toHaveLength(2);
    expect(sent[1]!.request.key).toEqual({ query: "口令", allProjects: false, doc: "d1" });
  });

  it("sch_001_遮挡状态：本机或项目层一变就要重取，没变不重取；结果的遮挡状态变了清掉文件名缓存", () => {
    const { session } = harness();
    // 第一次看到遮挡状态只是记下
    expect(session.maskChanged(maskState(true, []))).toBe(false);
    expect(session.maskChanged(maskState(true, []))).toBe(false);
    // 本机开 → 关
    expect(session.maskChanged(maskState(false, []))).toBe(true);
    // 项目层开 → 关（本机关着）
    expect(session.maskChanged(maskState(false, [{ key: "display.mask_secrets", value: true }]))).toBe(true);
    expect(session.maskChanged(maskState(false, [{ key: "display.mask_secrets", value: false }]))).toBe(true);
    expect(session.maskChanged(maskState(false, [{ key: "display.mask_secrets", value: false }]))).toBe(false);
    // 项目层开着时本机怎么变，生效值都是开：不重取
    expect(maskState(true, [{ key: "display.mask_secrets", value: true }])).toBe(maskState(false, [{ key: "display.mask_secrets", value: true }]));
    // 文件名缓存：结果的遮挡状态和取名时不同就清
    const masked = { ...result([block("a", 1)]), projects: [{ project_id: "p", state: "searched", masked: true, budget: false } as SearchProject] };
    expect(resultMasked(masked)).toBe(true);
    expect(resultMasked(result([block("a", 1)]))).toBe(false);
  });

  it("sch_001_页面接上了提示与遮挡重取：提示行与按钮、设置里切遮挡当场重取、焦点时探项目层", async () => {
    const page = await readText("../pages/Search.svelte");
    expect(page).toContain('t("search.index.updated")');
    expect(page).toContain('t("search.index.updated.rerun")');
    expect(page).toMatch(/session\.caughtUp\(\)/);
    expect(page).not.toMatch(/session\.caughtUp\(input/);
    // 遮挡：看本机开关（app.mask）与项目层（project.show 的 config），变了就重取并清文件名缓存
    expect(page).toContain("session.maskChanged(");
    expect(page).toContain("app.mask");
    expect(page).toMatch(/call<ProjectDetail>\("project\.show"/);
    expect(page).toContain("resultMasked(");
    expect(zhCN["search.index.updated"]).toContain("索引已更新");
    // 提示行只有一处，追平几次都只显示一条
    expect(page.split('t("search.index.updated")').length - 1).toBe(1);
    // 点“重新检索”走 session.rerun（上次提交的条件），不读输入框
    const rerun = page.slice(page.indexOf("function rerun("), page.indexOf("}", page.indexOf("function rerun(")));
    expect(rerun).toContain("session.rerun()");
    expect(rerun).not.toContain("input");
    // 本机开关（设置里切换后 app.mask 当场变）：遮挡状态的 $effect 读 app.mask，变了就清缓存、重取
    const effect = page.slice(page.indexOf("maskState(app.mask"), page.indexOf("maskState(app.mask") + 400);
    expect(effect).toMatch(/session\.maskChanged\(state\)\) \{\s*names = \{\};\s*rerun\(\);/);
  });

  it("sch_001_同一份文档里的结果按原文先后排，文档之间的先后不变", () => {
    const note: SearchHit = { project_id: "p", document_id: "a", kind: "file_name", field: "file_name", masked: false, location: { type: "provenance", provenance_id: "x" } };
    const hits = [block("a", 9), block("b", 3), block("a", 2), note, block("b", 1)];
    const ordered = inReadingOrder(hits).map((hit) => `${hit.document_id}:${hit.location.type === "block" ? hit.location.block_seq : "名"}`);
    expect(ordered).toEqual(["a:名", "a:2", "a:9", "b:1", "b:3"]);
  });

  it("sch_001_检索的计数写“段”，不和文内查找的“处”混用", () => {
    expect(zhCN["search.count"]).toContain("段");
    expect(zhCN["search.count"]).not.toContain("处");
    expect(zhCN["search.group.hits"]).toContain("段");
    expect(zhCN["search.group.hits"]).not.toContain("处");
  });

  it("sch_001_页面接上了请求控制：回车用 run，路由核对用 ensure，结果按原文先后", async () => {
    const page = await readText("../pages/Search.svelte");
    expect(page).toContain("new SearchSession(");
    expect(page).toMatch(/session\.ensure\(/);
    expect(page).toMatch(/session\.caughtUp\(/);
    expect(page).toContain("inReadingOrder(");
    // 不再直接拿 searched 判断路由里的检索要不要重发（它要等结果回来才更新，回车时会多发一次）
    expect(page).not.toMatch(/wanted !== searched/);
  });

  it("sch_001_从阅读器进来第一次回车就发出检索：回车直接提交，提交时先同步发出、再写路由", async () => {
    // 试用员在大表阅读器之后遇到过“第一次回车像没送达”。本机两条路径（左栏、Ctrl+Shift+F）没复现；
    // 这里锁住页面上回车到发出请求之间没有别的条件：非组字的回车就提交，提交先发请求（同步记下这次检索）再改路由。
    const page = await readText("../pages/Search.svelte");
    const onKey = page.slice(page.indexOf("function onInputKey"), page.indexOf("function toggleCross"));
    expect(onKey).toMatch(/event\.key === "Enter" && !event\.isComposing\) \{\s*event\.preventDefault\(\);\s*submit\(\);/);
    const submit = page.slice(page.indexOf("function submit("), page.indexOf("function clearScope"));
    expect(submit.indexOf("void runSearch();")).toBeGreaterThan(0);
    expect(submit.indexOf("void runSearch();")).toBeLessThan(submit.indexOf("replaceRoute("));
    const { session, sent } = harness();
    void session.run(key("迎新"), 50, false);
    expect(sent).toHaveLength(1);
  });

  it("sch_001_阅读器的“用检索查整份资料”带上这份文档的范围，检索页能一键改查全项目", async () => {
    const view = await readText("../pages/DocView.svelte");
    expect(view).toMatch(/navigate\(\{ page: "search", query: find, doc: [^}]+\}\)/);
    const page = await readText("../pages/Search.svelte");
    expect(page).toContain('t("search.scope.doc"');
    expect(page).toContain('t("search.scope.clear")');
    expect(zhCN["search.scope.doc"]).toContain("只查");
  });
});
