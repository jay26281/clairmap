// 检索页的请求控制（试用反馈 27、46、61 号）：一次回车只发一次；后发的先回时只认后发那次；索引追平那一刻自动重查一次；
// 带文档范围；计数写“段”、同一文档里按原文先后。页面挂不了组件，这里测请求控制，另读页面源码锁住它确实这样接。
// REQ: SCH-001
import { describe, expect, it } from "vitest";

import type { SearchHit, SearchProject, SearchText } from "./commands";
import { zhCN } from "./messages/zh-CN";
import { inReadingOrder, type SearchKey, type SearchOutcome, type SearchRequest, SearchSession } from "./search-session";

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

  it("sch_001_索引追平那一刻自动重查一次，后台轮询再来不再重查，用户在改词时不重查", async () => {
    const { session, sent } = harness();
    const run = session.run(key("迎新"), 50, true);
    sent[0]!.resolve({ ok: true, data: result([block("a", 1)], "lagging") });
    await run;
    // 正在改词：不重查
    expect(session.caughtUp(true)).toBeNull();
    expect(sent).toHaveLength(1);
    const again = session.caughtUp(false);
    expect(again).not.toBeNull();
    expect(sent).toHaveLength(2);
    expect(sent[1]!.request).toMatchObject({ key: key("迎新"), refresh: true, behind: false });
    sent[1]!.resolve({ ok: true, data: result([block("a", 1), block("a", 2)]) });
    await again;
    // 后台轮询又报一次“追平”：结果已是追平后查的，不再重查
    expect(session.caughtUp(false)).toBeNull();
    expect(sent).toHaveLength(2);
  });

  it("sch_001_追平时当前结果本来就是追平后查的，不重查", async () => {
    const { session, sent } = harness();
    const run = session.run(key("迎新"), 50, false);
    sent[0]!.resolve({ ok: true, data: result([block("a", 1)]) });
    await run;
    expect(session.caughtUp(false)).toBeNull();
    expect(sent).toHaveLength(1);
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
