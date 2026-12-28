// 实体页：名单先出来，再数总数；后台还在做时先写“至少”，做完自己数全；离开页面就不再往下数。
// 渲染整个实体页，命令的回执由测试给，翻页走真的 `entityTotals`。
// REQ: NFR-002、GRF-001
import { mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import Entities from "./Entities.svelte";
import type { ManifestEntry } from "../lib/ipc";
import { pipeline, setPaused } from "../lib/pipeline-state.svelte";
import type { PipelineStatus } from "../lib/pipeline";
import { app, start } from "../lib/state.svelte";

interface Asked {
  name: string;
  cursor?: string;
  answer: (data: unknown) => void;
}
const { asked } = vi.hoisted(() => ({ asked: [] as Asked[] }));
vi.mock("../lib/ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/ipc")>()),
  commandManifest: () => Promise.resolve(["project.list", "entity.list", "entity.show", "entity.stats"].map((name): ManifestEntry => ({ name, effect: "read_only", scope: "project", password_input: false }))),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
}));
vi.mock("../lib/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/commands")>()),
  run: (name: string, params: { cursor?: string }) =>
    name.startsWith("entity.")
      ? new Promise((resolve) => asked.push({ name, ...params, answer: (data) => resolve({ ok: data !== null, data, notices: [], suggestions: [] }) }))
      : Promise.resolve({ ok: true, data: name === "project.list" ? { projects: [], current_id: null } : null, notices: [], suggestions: [] }),
}));

const current = { state: "current" } as const;
const stats = (count: number, next?: string) => ({ page_count: count, by_type: [], by_category: [], projection: current, ...(next ? { next_cursor: next } : {}) });
const list = { items: [{ id: "ent_1", type: "host", identity_kind: "value", label: "db-01", state: "candidate", sources: [], confidence: 0.9, evidence_count: 1, retired: false }], projection: current };
const status = (pending: number): PipelineStatus => ({
  caught_up: pending === 0,
  segments: [{ segment: "graph", unit: "document", state: pending > 0 ? "running" : "idle", total: 9, done: 9 - pending, running: 0, pending, failed: 0 }],
});
const pages = (): Asked[] => asked.filter((each) => each.name === "entity.stats");
const atLeast = `${(1000).toLocaleString()}+`;

async function pass(ms = 0): Promise<void> {
  await vi.advanceTimersByTimeAsync(ms);
  await tick();
}

let root: HTMLElement;
let view: ReturnType<typeof mount> | null = null;
async function open(): Promise<void> {
  view = mount(Entities, { target: root });
  await pass();
}
async function leave(): Promise<void> {
  if (view) {
    await unmount(view);
    view = null;
  }
}

beforeEach(async () => {
  asked.length = 0;
  await start();
  vi.useFakeTimers();
  app.currentId = "a";
  app.route = { page: "entities" };
  pipeline.projectId = "a";
  pipeline.status = status(0);
  root = document.createElement("div");
  document.body.appendChild(root);
});
afterEach(async () => {
  await leave();
  for (const each of asked) {
    each.answer(null);
  }
  await pass(1000);
  root.remove();
  app.currentId = null;
  vi.useRealTimers();
});

test("nfr_002 名单先出来，再数总数", async () => {
  await open();
  await pass(5000);
  expect(pages(), "名单还没回来，不数总数").toHaveLength(0);
  asked.find((each) => each.name === "entity.list")!.answer(list);
  await pass();
  expect(root.textContent).toContain("db-01");
  expect(pages()).toHaveLength(1);
});

test("grf_001 后台还在做：先写至少，不问第二页；做完自己从头数全", async () => {
  pipeline.status = status(3);
  await open();
  asked[0]!.answer(list);
  await pass();
  pages()[0]!.answer(stats(1000, "2"));
  await pass(5000);
  expect(root.textContent).toContain(atLeast);
  expect(pages()).toHaveLength(1);
  pipeline.status = status(0);
  await pass();
  expect(pages()).toHaveLength(2);
  expect(pages()[1]!.cursor, "从第一页重新数").toBeUndefined();
  pages()[1]!.answer(stats(1000, "2"));
  await pass(500);
  pages()[2]!.answer(stats(234));
  await pass();
  expect(root.textContent).toContain((1234).toLocaleString());
  expect(root.textContent).not.toContain(atLeast);
});

test("grf_001 还有资料在解析也算没做完；索引在做、等口令、解析失败、解析暂停了的不算", async () => {
  const parse = (more: object, segment = "parse"): PipelineStatus => ({ caught_up: false, segments: [{ segment, unit: "document", state: "queued", total: 9, done: 6, running: 0, pending: 0, failed: 0, ...more }] }) as PipelineStatus;
  pipeline.status = parse({ pending: 3 });
  await open();
  asked[0]!.answer(list);
  await pass();
  pages()[0]!.answer(stats(1000, "2"));
  await pass(5000);
  expect(pages(), "还在解析，只数第一页").toHaveLength(1);
  const { entitiesMoving } = await import("../lib/follow-risk.svelte");
  expect(entitiesMoving()).toBe(true);
  setPaused("parse", true);
  expect(entitiesMoving(), "暂停").toBe(false);
  setPaused("parse", false);
  for (const still of [parse({ pending: 3 }, "index"), parse({ state: "waiting", waiting: [{ condition: "awaiting_password", count: 3 }] }), parse({ state: "idle", failed: 3 })]) {
    pipeline.status = still;
    expect(entitiesMoving(), JSON.stringify(still.segments)).toBe(false);
  }
  await pass();
  expect(pages(), "解析完了，自己数全").toHaveLength(2);
});

test("grf_001 还在往下数：先写数到的，不空着", async () => {
  await open();
  asked[0]!.answer(list);
  await pass();
  for (let page = 0; page < 4; page += 1) {
    expect(root.textContent, "不写 250+").not.toContain("+");
    pages()[page]!.answer(stats(250, String(page + 1)));
    await pass(300);
  }
  expect(root.textContent).toContain(atLeast);
});

test("nfr_002 离开实体页：不再往下数", async () => {
  await open();
  asked[0]!.answer(list);
  await pass();
  pages()[0]!.answer(stats(1000, "2"));
  await pass(500);
  expect(pages()).toHaveLength(2);
  await leave();
  pages()[1]!.answer(stats(1000, "3"));
  await pass(10_000);
  expect(pages()).toHaveLength(2);
});
