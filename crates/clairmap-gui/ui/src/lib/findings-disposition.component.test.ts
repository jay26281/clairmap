// 发现页处置的先后次序与接线：渲染整页，命令的回执由测试逐个放行，排出“后发先到”“等回执时又动了手”的次序。
// 纯函数在 finding-drafts.test.ts 里测。
// REQ: GRF-007
import { mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import Findings from "../pages/Findings.svelte";
import type { FindingDecideResult, FindingEvidence, FindingItem, FindingList, FindingShow, FindingStats } from "./findings";
import { label, t, type MessageKey } from "./i18n";
import type { Route } from "./state.svelte";

interface Reply {
  ok: boolean;
  notices: never[];
  suggestions: never[];
  data?: unknown;
  error?: { code: string; message: string };
}
interface Request {
  name: string;
  params: Record<string, unknown>;
  reply: (reply: Reply) => void;
  /** 排哪条道：点击走高优先，其余普通；`round` 是带轮次、能整轮摘掉的普通读取。 */
  lane: "urgent" | "normal";
  /** 后端已经开始做：摘不掉了，照常做完。 */
  begun?: boolean;
}

const { call, callUrgent, navigated, pushNotice, readRound } = vi.hoisted(() => ({
  call: vi.fn(), callUrgent: vi.fn(), navigated: vi.fn(), pushNotice: vi.fn(), readRound: vi.fn(),
}));

vi.mock("./state.svelte", async () => {
  const { fromStore, writable } = await import("svelte/store");
  const route = fromStore(writable<Route>({ page: "findings", filters: {} }));
  const findingRun = fromStore(writable<unknown>(null));
  return {
    app: {
      currentId: "project", job: null,
      get findingRun() { return findingRun.current; },
      set findingRun(next: unknown) { findingRun.current = next; },
      get route() { return route.current; },
    },
    available: () => true,
    availableAll: () => true,
    call,
    callBackground: call,
    callUrgent,
    readRound,
    cancelCall: vi.fn(),
    currentRules: () => ({ names: [], content: [] }),
    entityType: () => ({ name: "" }),
    findingRunning: () => false,
    goBack: vi.fn(),
    goForward: vi.fn(),
    hasArg: () => true,
    hasProjectOutput: () => true,
    navigate: (next: Route) => { navigated(next); route.current = next; },
    openOverlay: vi.fn(),
    projectArchived: () => false,
    pushNotice,
    replaceRoute: (next: Route) => { route.current = next; },
    setInspectorOpen: vi.fn(),
    startFindingRun: vi.fn(),
    withProject: (params: object) => ({ ...params, project: "project" }),
    withStreamNotices: (request: Promise<unknown>) => request,
  };
});
vi.mock("./pipeline-state.svelte", () => ({ pipeline: { riskRuns: 0, running: false }, currentStall: () => null, freshPipeline: () => Promise.resolve(), isPaused: () => false, anyPaused: () => false, currentStatus: () => null }));
vi.mock("./ipc", () => ({ pickPaths: vi.fn() }));

const coverage = { projection: "current", risk: "current", pending_documents: 0, stale_findings: 0 } as const;
const time = { time: "2026-12-20T00:00:00Z", operation_id: "op" };
const revision = { hlc: { wall_ms: 1, counter: 0 }, client_id: "client" };

function item(id: string, patch: Partial<FindingItem> = {}): FindingItem {
  return {
    id, type: "password_reuse", subkind: "same_password", rule: "r", title: `标题 ${id}`,
    severity: "high", score: 1, confidence: 0.9, band: "high", state: "new", subject: { kind: "project" },
    evidence_count: 1, document_count: 1, impact_count: 0, first_seen: time, last_seen: time,
    model_only: false, stale: false, ...patch,
  } as FindingItem;
}

function page(ids: (string | FindingItem)[], next?: string): FindingList {
  return { items: ids.map((entry) => (typeof entry === "string" ? item(entry) : entry)), coverage, ...(next ? { next_cursor: next } : {}) } as FindingList;
}

/** 一条提及证据；`doc` 也用作资料名，页面上看得见是哪一条。 */
function evidence(doc: string): FindingEvidence {
  return { role: "support", reference: { kind: "mention", mention_id: `m-${doc}`, document_id: doc, block_id: "b", span: { start: 0, end: 1 }, revision } } as unknown as FindingEvidence;
}

function show(id: string, patch: Omit<Partial<FindingShow>, "finding"> & { finding?: Partial<FindingItem> } = {}): FindingShow {
  const { finding, ...rest } = patch;
  return {
    finding: {
      ...item(id, finding), anchor: { kind: "project", key: "k" }, calculation_state: "active",
      severity_details: { base: "high", level: "high", factors: [] },
      confidence_details: { version: "1", prior: 0.5, score: 0.9, band: "high", signals: [] },
      score_details: { version: "1", score: 1, severity_weight: 1, confidence: 0.9, importance: 1, importance_factor: 1, importance_source: "default" },
      remediation: "建议", ruleset_fingerprint: "f", truncated: false,
    },
    impact: [], non_client_impact: [], evidence: [], evidence_counts: [], decisions: [], related: [], ...rest,
  } as FindingShow;
}

function stats(total: number): FindingStats {
  return { by_type: [], by_severity: [{ code: "high", count: total }], by_band: [], by_state: [], excluded: [], coverage } as unknown as FindingStats;
}

const ok = (data: unknown): Reply => ({ ok: true, notices: [], suggestions: [], data });
const named = (doc: string): Reply => ok({ document: { document_id: doc, first_file_name: `${doc}.txt`, first_method: "import" } });
/** 整轮摘掉的读取：没执行，也不是错误。 */
const gone = { ok: false, dropped: true, notices: [], suggestions: [] } as unknown as Reply;
const failed = (message: string): Reply => ({ ok: false, notices: [], suggestions: [], error: { code: "IO", message } });

let waiting: Request[];
/** 发出过的全部读取，按先后。 */
let sent: Request[];
/** 为真时 `doc.show`（补文件名）也由测试放行。 */
let holdNames: boolean;
let root: HTMLElement;
let component: ReturnType<typeof mount> | null;

/** 让已放行的回执走完、界面更新完。 */
async function settle(): Promise<void> {
  for (let i = 0; i < 12; i += 1) {
    await Promise.resolve();
    await tick();
  }
}

function pending(name: string): Request[] {
  return waiting.filter((request) => request.name === name);
}

/** 放行最早（或指定）的一个请求。 */
async function answer(name: string, reply: Reply, which: Request | undefined = pending(name)[0]): Promise<void> {
  if (!which) throw new Error(`没有等着的 ${name}`);
  waiting.splice(waiting.indexOf(which), 1);
  which.reply(reply);
  await settle();
}

function descendants(node: Node): HTMLElement[] {
  return Array.from(node.childNodes).flatMap((child) => [...(child instanceof Element ? [child as HTMLElement] : []), ...descendants(child)]);
}
const all = (match: (element: HTMLElement) => boolean, within: Node = root): HTMLElement[] => descendants(within).filter(match);
const hasClass = (element: HTMLElement, name: string): boolean => (element.getAttribute("class") ?? "").split(/\s+/).includes(name);

function only(found: HTMLElement[], what: string): HTMLElement {
  if (found.length !== 1) throw new Error(`${what}：找到 ${found.length} 个`);
  return found[0]!;
}
const listPane = (): HTMLElement => only(all((element) => hasClass(element, "list-pane")), "列表栏");
const detailPane = (): HTMLElement => only(all((element) => hasClass(element, "detail-pane")), "详情栏");
const batchBar = (): HTMLElement | undefined => all((element) => hasClass(element, "batch-bar"))[0];
const batchEntries = (): string[] => (batchBar() ? all((element) => element.tagName === "LI", batchBar()).map((element) => element.textContent ?? "") : []);
const rowsIn = (within: Node): HTMLElement[] => all((element) => hasClass(element, "finding-row"), within);
const listed = (): string[] => all((element) => hasClass(element, "item-name"), listPane()).map((element) => (element.textContent ?? "").replace("标题 ", ""));
const rowOf = (id: string): HTMLElement => only(rowsIn(listPane()).filter((row) => all((element) => hasClass(element, "item-name") && element.textContent === `标题 ${id}`, row).length > 0), `行 ${id}`);

async function press(within: Node, text: string): Promise<void> {
  only(all((element) => element.tagName === "BUTTON" && element.textContent?.trim() === text, within), `按钮“${text}”`).click();
  await settle();
}
const pressKey = (within: Node, key: MessageKey, params?: Record<string, string | number>): Promise<void> => press(within, t(key, params));

async function pick(id: string): Promise<void> {
  const box = only(all((element) => hasClass(element, "row-pick"), rowOf(id)), "复选框") as HTMLInputElement;
  box.checked = !box.checked;
  box.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
}
async function open(id: string): Promise<void> {
  only(all((element) => element.tagName === "BUTTON", rowOf(id)), "行").click();
  await settle();
}
const noteIn = (within: Node): HTMLTextAreaElement => only(all((element) => element.tagName === "TEXTAREA", within), "备注") as HTMLTextAreaElement;
async function write(within: Node, text: string): Promise<void> {
  const note = noteIn(within);
  note.value = text;
  note.dispatchEvent(new Event("input", { bubbles: true }));
  await settle();
}
/** 表单里选中的动作。 */
const actionIn = (within: Node): string => only(all((element) => hasClass(element, "chip") && hasClass(element, "on"), only(all((element) => hasClass(element, "decide-form"), within), "处置表单")), "选中的动作").textContent?.trim() ?? "";
/** 离开窗口再回来。 */
async function leaveAndReturn(): Promise<void> {
  window.dispatchEvent(new Event("blur"));
  await refocus();
}
async function refocus(): Promise<void> {
  window.dispatchEvent(new Event("focus"));
  await settle();
}
async function filterState(state: string): Promise<void> {
  const group = only(all((element) => element.getAttribute("aria-label") === t("findings.filter.state")), "状态筛选");
  await press(group, label("finding.state", state));
}
async function goTo(route: Route): Promise<void> {
  const { replaceRoute } = await import("./state.svelte");
  replaceRoute(route);
  await settle();
}
/** 前台的风险分析跑完一次（null 为没有跑过）。 */
async function finishRun(stamp: number | null): Promise<void> {
  const { app } = await import("./state.svelte");
  app.findingRun = (stamp === null ? null : { projectId: "project", stamp, text: "", ok: true }) as unknown as typeof app.findingRun;
  await settle();
}
/** 挂上页面并放行第一次的列表与计数。 */
async function start(first: FindingList): Promise<void> {
  component = mount(Findings, { target: root });
  await settle();
  await answer("finding.list", ok(first));
  await answer("finding.stats", ok(stats(3)));
}

beforeEach(async () => {
  waiting = [];
  sent = [];
  holdNames = false;
  navigated.mockReset();
  pushNotice.mockReset();
  const issue = (lane: Request["lane"], own?: Request[]) => (name: string, params: Record<string, unknown>): Promise<Reply> => {
    if (name === "doc.show" && !holdNames) return Promise.resolve(named(String(params.document)));
    return new Promise<Reply>((reply) => {
      const request: Request = { name, params, reply, lane };
      waiting.push(request);
      sent.push(request);
      own?.push(request);
    });
  };
  call.mockReset().mockImplementation(issue("normal"));
  callUrgent.mockReset().mockImplementation(issue("urgent"));
  // 照后端的规矩：摘掉一轮时，排着的不执行、回“已摘掉”；已经开始的照常做完。
  readRound.mockReset().mockImplementation(() => {
    const own: Request[] = [];
    const send = issue("normal", own);
    let dropped = false;
    return {
      call: (name: string, params: Record<string, unknown>) => (dropped ? Promise.resolve(gone) : send(name, params)),
      drop: () => {
        dropped = true;
        for (const request of own.filter((entry) => !entry.begun && waiting.includes(entry))) {
          waiting.splice(waiting.indexOf(request), 1);
          request.reply(gone);
        }
      },
    };
  });
  await goTo({ page: "findings", filters: {} });
  await finishRun(null);
  root = document.body.appendChild(document.createElement("div"));
  component = null;
});
afterEach(async () => {
  if (component) await unmount(component);
  root.remove();
});

const batchSubmit = (count: number): Promise<void> => pressKey(batchBar()!, "findings.decide.submit.batch", { count });
const decided = (...ids: string[]): Reply => ok({ items: ids.map((id) => ({ operation_id: `op-${id}`, id, state: "confirmed" })) } satisfies FindingDecideResult);

// REQ: GRF-002
// REQ: ING-009
test("清单与详情能展开导入时的全部位置", async () => {
  const doc = { document_id: "d1", project_id: "project", filename: "handoff.ini", place_count: 3 };
  const paths = ["/dept/a.ini", "/dept/b.ini", "/dept/archive.zip › old/handoff.ini"];
  await start(page([item("f1", { document_places: [doc] }), "f2"]));
  expect(listPane().textContent).toContain("共 3 处");
  expect(all((el) => el.tagName === "DETAILS", listPane())).toHaveLength(1);
  await open("f1");
  await answer("finding.show", ok(show("f1", { finding: { document_places: [doc] } })));
  holdNames = true;
  for (const panel of [listPane(), detailPane()]) {
    const toggle = only(all((el) => el.tagName === "DETAILS", panel), "导入位置") as HTMLDetailsElement;
    toggle.open = true;
    toggle.dispatchEvent(new Event("toggle"));
    await settle();
    expect(pending("doc.show")[0]?.params).toEqual({ document: "d1", project: "project", places: true, place_offset: 0 });
    await answer("doc.show", ok({ import_places: { place_count: 3, places: paths } }));
    expect(toggle.textContent).toContain(t("findings.places.imported"));
    for (const path of paths) expect(toggle.textContent).toContain(path);
  }
});

// REQ: GRF-007
test("记录已从资料里删掉的处置后，列出其余需要核对的导入位置", async () => {
  await start(page(["f1"]));
  await pick("f1");
  await press(batchBar()!, label("finding.action", "fixed"));
  const selector = only(all((el) => el.tagName === "SELECT", batchBar()!), "处置原因") as HTMLSelectElement;
  selector.value = "removed";
  selector.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
  await batchSubmit(1);
  expect(pending("finding.decide")[0]?.params.reason).toBe("removed");
  const document = { document_id: "d1", project_id: "project", filename: "handoff.ini", place_count: 2 };
  const places = ["/dept/a.ini", "/dept/archive.zip › old/handoff.ini"];
  await answer("finding.decide", ok({
    items: [{ operation_id: "op", id: "f1", state: "fixed" }],
    remaining_places: [{ document, places }],
  } satisfies FindingDecideResult));
  expect(listPane().textContent).toContain(t("findings.places.removed"));
  for (const path of places) expect(listPane().textContent).toContain(path);
});

// REQ: GRF-007
test("批量处置按各自的核全状态写至少或共几处", async () => {
  await start(page(["f1", "f2"]));
  await pick("f1");
  await pick("f2");
  await press(batchBar()!, label("finding.action", "fixed"));
  const selector = only(all((el) => el.tagName === "SELECT", batchBar()!), "处置原因") as HTMLSelectElement;
  selector.value = "removed";
  selector.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
  await batchSubmit(2);
  await answer("finding.decide", ok({
    items: ["f1", "f2"].map((id) => ({ operation_id: id, id, state: "fixed" })),
    place_check_incomplete: true,
    remaining_places: [
      { document: { document_id: "d1", project_id: "project", filename: "partial.ini", place_count: 1 }, places: ["/a.ini"], places_incomplete: true },
      { document: { document_id: "d2", project_id: "project", filename: "exact.ini", place_count: 3 }, places: ["/b.ini", "/c.ini", "/d.ini"] },
    ],
  } satisfies FindingDecideResult));
  expect(listPane().textContent).toContain("位置没有核全");
  expect(listPane().textContent).toContain("至少 1 处");
  expect(listPane().textContent).toContain("共 3 处");
});

// REQ: GRF-002
// REQ: ING-009
test("位置没有核全时，清单和详情按至少几处显示", async () => {
  const doc = { document_id: "d1", project_id: "project", filename: "handoff.ini", place_count: 1 };
  const finding = { document_places: [doc], places_incomplete: true };
  await start(page([item("f1", finding)]));
  await open("f1");
  await answer("finding.show", ok(show("f1", { finding })));
  for (const panel of [listPane(), detailPane()]) {
    expect(panel.textContent).toContain("位置没有核全");
    expect(panel.textContent).toContain("至少 1 处");
  }
});

// REQ: GRF-002
// REQ: ING-009
test("重读后展开的位置重新从第一页取，丢掉已注销位置和迟到的旧续页", async () => {
  const doc = { document_id: "d1", project_id: "project", filename: "handoff.ini", place_count: 3 };
  const listWith = (place_count: number) => page([item("f1", { document_places: [{ ...doc, place_count }] })]);
  const detailWith = (place_count: number) => show("f1", { finding: { document_places: [{ ...doc, place_count }] } });
  const detailsIn = (panel: HTMLElement) => only(all((el) => el.tagName === "DETAILS", panel), "导入位置") as HTMLDetailsElement;
  holdNames = true;
  await start(listWith(3));
  await open("f1");
  await answer("finding.show", ok(detailWith(3)));
  const panels = [listPane(), detailPane()];
  for (const panel of panels) {
    const details = detailsIn(panel);
    details.open = true;
    details.dispatchEvent(new Event("toggle"));
    await settle();
    await answer("doc.show", ok({ import_places: { place_count: 3, places: ["/old/archived.ini"] } }));
  }
  await pressKey(detailsIn(panels[0]!), "findings.places.next");
  const late = pending("doc.show")[0]!;
  expect(late.params.place_offset).toBe(1);
  await leaveAndReturn();
  await answer("finding.list", ok(listWith(2)));
  await answer("finding.stats", ok(stats(1)));
  await answer("finding.show", ok(detailWith(2)));
  const fresh = pending("doc.show").filter((request) => request !== late);
  expect(fresh.map((request) => request.params.place_offset)).toEqual([0, 0]);
  for (const request of fresh) {
    await answer("doc.show", ok({ import_places: { place_count: 2, places: ["/now/a.ini", "/now/b.ini"] } }), request);
  }
  await answer("doc.show", ok({ import_places: { place_count: 3, places: ["/old/late.ini"] } }), late);
  for (const panel of panels) {
    const details = detailsIn(panel);
    expect(details.open).toBe(true);
    expect(details.textContent).toContain("共 2 处");
    expect(details.textContent).toContain("/now/b.ini");
    expect(details.textContent).not.toContain("/old/");
  }
});

describe("换筛选后的读取与重读的先后（#303）", () => {
  async function onSecondPage(): Promise<void> {
    await start(page(["a1"], "A2"));
    await pressKey(listPane(), "findings.page.next");
    await answer("finding.list", ok(page(["a2"], "A3")));
    expect(listed()).toEqual(["a2"]);
  }

  test("新筛选还没读回来就拿回焦点：不带旧筛选的游标，读到的是新筛选的结果", async () => {
    await onSecondPage();
    await filterState("confirmed");
    await refocus();
    // 点击的那次先读完，再重读一次；两次都是新筛选的第一页
    for (let i = 0; i < 2; i += 1) {
      expect(pending("finding.list").map((request) => [request.params.state, request.params.cursor])).toEqual([[["confirmed"], undefined]]);
      await answer("finding.list", ok(page(["b1"])));
      expect(listed()).toEqual(["b1"]);
    }
    expect(pending("finding.list")).toHaveLength(0);
  });

  test("新筛选还没读回来时处置回执先到：同样不带旧游标", async () => {
    await onSecondPage();
    await pick("a2");
    await batchSubmit(1);
    await filterState("confirmed");
    await answer("finding.decide", decided("a2"));
    for (let i = 0; i < 2; i += 1) {
      expect(pending("finding.list").map((request) => [request.params.state, request.params.cursor])).toEqual([[["confirmed"], undefined]]);
      await answer("finding.list", ok(page(["b1"])));
    }
    expect(listed()).toEqual(["b1"]);
  });

  test("新筛选没读到、接着的重读也失败：旧筛选的行与旧游标都不留，只报错，不写“没有符合条件的发现”", async () => {
    await onSecondPage();
    await filterState("confirmed");
    await refocus();
    for (let i = 0; i < 2; i += 1) {
      expect(pending("finding.list").map((request) => request.params.cursor)).toEqual([undefined]);
      await answer("finding.list", failed("读不到"));
      expect(listed()).toEqual([]);
      expect(listPane().textContent).toContain("读不到");
      expect(listPane().textContent).not.toContain(t("findings.empty"));
    }
  });

  test("换筛选后的第一次读取失败：不留旧筛选的行", async () => {
    await start(page(["a1"]));
    await filterState("confirmed");
    await answer("finding.list", failed("读不到"));
    expect(listed()).toEqual([]);
    expect(listPane().textContent).toContain("读不到");
    expect(listPane().textContent).not.toContain(t("findings.empty"));
  });

  test("换筛选、新的还没读到：旧行淡显、写“正在读取”、不能勾；读到后恢复", async () => {
    await start(page(["a1"]));
    const boxes = (): boolean[] => all((element) => hasClass(element, "row-pick")).map((element) => (element as HTMLInputElement).disabled);
    const faded = (): boolean => all((element) => hasClass(element, "outdated"), listPane()).length > 0;
    expect([boxes(), faded()]).toEqual([[false], false]);
    await filterState("confirmed");
    expect(listed()).toEqual(["a1"]);
    expect([boxes(), faded()]).toEqual([[true], true]);
    expect(listPane().textContent).toContain(t("app.loading"));
    await answer("finding.list", ok(page(["b1"])));
    expect([boxes(), faded()]).toEqual([[false], false]);
    expect(listPane().textContent).not.toContain(t("app.loading"));
  });

  test("筛选 A→B→A，B 的回执后到：不显示 B 的结果，读到的是 A 的第一页，之后的重读也是", async () => {
    await onSecondPage();
    await filterState("confirmed");
    await press(only(all((element) => element.getAttribute("aria-label") === t("findings.filter.state")), "状态筛选"), t("findings.filter.state.default"));
    // B 的那次还没回来：A 的先等着，不并排发
    expect(pending("finding.list").map((request) => request.params.state)).toEqual([["confirmed"]]);
    await answer("finding.list", ok(page(["b1"], "B2")));
    expect(listed()).toEqual(["a2"]);
    expect(pending("finding.list").map((request) => [request.params.state, request.params.cursor])).toEqual([[undefined, undefined]]);
    await answer("finding.list", ok(page(["a1"], "A2")));
    expect(listed()).toEqual(["a1"]);
    await refocus();
    expect(pending("finding.list")[0]?.params.state).toBeUndefined();
    expect(pending("finding.list")[0]?.params.cursor).toBeUndefined();
  });

  test("读到了、确实没有时照旧写“没有符合条件的发现”", async () => {
    await start(page([]));
    expect(listPane().textContent).toContain(t("findings.empty"));
  });

  test("后退回来筛选没变：读失败时留着原来的列表，名单也在", async () => {
    await start(page(["a1"]));
    await pick("a1");
    await goTo({ page: "findings", filters: {} });
    await answer("finding.list", failed("读不到"));
    expect(listed()).toEqual(["a1"]);
    expect(batchEntries()).toHaveLength(1);
  });

  test("同一筛选下拿回焦点：带着当前页的游标，失败时留旧页", async () => {
    await onSecondPage();
    await refocus();
    expect(pending("finding.list")[0]?.params.cursor).toBe("A2");
    await answer("finding.list", failed("读不到"));
    expect(listed()).toEqual(["a2"]);
  });

  test("计数先发后到：不盖掉新的", async () => {
    await start(page(["a1"]));
    await pick("a1");
    await batchSubmit(1);
    await refocus();
    await answer("finding.decide", decided("a1"));
    const [older, newer] = pending("finding.stats");
    await answer("finding.stats", ok(stats(8)), newer);
    await answer("finding.stats", ok(stats(5)), older);
    const total = only(all((element) => element.tagName === "BUTTON" && (element.textContent ?? "").includes(t("findings.filter.all")), only(all((element) => element.tagName === "NAV"), "左栏")), "全部");
    expect(total.textContent).toContain("8");
  });
});

describe("等处置回执时用户又动了手（#282、#283、#285）", () => {
  async function onDetail(id: string): Promise<void> {
    await open(id);
    await answer("finding.show", ok(show(id)));
  }

  test("单条：提交 f1 后改看 f2 并写了备注，f1 的回执不清 f2 的草稿", async () => {
    await start(page(["f1", "f2"]));
    await onDetail("f1");
    await pressKey(detailPane(), "findings.decide.submit.one");
    await onDetail("f2");
    await write(detailPane(), "f2 的备注");
    await answer("finding.decide", decided("f1"));
    expect(noteIn(detailPane()).value).toBe("f2 的备注");
  });

  test("单条：还在同一条、等回执时改了备注，不清；没改过的照旧清", async () => {
    await start(page(["f1"]));
    await onDetail("f1");
    await write(detailPane(), "提交的");
    await pressKey(detailPane(), "findings.decide.submit.one");
    await write(detailPane(), "后写的");
    await answer("finding.decide", decided("f1"));
    expect(noteIn(detailPane()).value).toBe("后写的");
    await pressKey(detailPane(), "findings.decide.submit.one");
    await answer("finding.decide", decided("f1"));
    expect(noteIn(detailPane()).value).toBe("");
  });

  test("批量：只移除提交了的，后勾的和草稿都留着", async () => {
    await start(page(["f1", "f2", "f3"]));
    await pick("f1");
    await pick("f2");
    await write(batchBar()!, "批注");
    await batchSubmit(2);
    expect(pending("finding.decide")[0]?.params.id).toEqual(["f1", "f2"]);
    await pick("f3");
    await answer("finding.decide", decided("f1", "f2"));
    expect(batchEntries()).toHaveLength(1);
    expect(batchEntries()[0]).toContain("f3");
    expect(noteIn(batchBar()!).value).toBe("批注");
  });

  test("批量：等回执时换了筛选、另勾一批并写了备注，都不动", async () => {
    await start(page(["f1"]));
    await pick("f1");
    await batchSubmit(1);
    await filterState("confirmed");
    await answer("finding.list", ok(page(["g1"])));
    await pick("g1");
    await write(batchBar()!, "新的一批");
    await answer("finding.decide", decided("f1"));
    expect(batchEntries()).toHaveLength(1);
    expect(batchEntries()[0]).toContain("g1");
    expect(noteIn(batchBar()!).value).toBe("新的一批");
  });

  test("批量：名单收空，草稿就回初始，等回执时改过的也不留给下一批", async () => {
    await start(page(["f1", "f2"]));
    await pick("f1");
    await write(batchBar()!, "第一批");
    await batchSubmit(1);
    await answer("finding.decide", decided("f1"));
    expect(batchBar()).toBeUndefined();
    await pick("f2");
    expect(noteIn(batchBar()!).value).toBe("");
    await batchSubmit(1);
    await write(batchBar()!, "后写的");
    await answer("finding.decide", decided("f2"));
    expect(batchBar()).toBeUndefined();
    await pick("f2");
    expect(noteIn(batchBar()!).value).toBe("");
  });

  test("窄窗口里批量栏被详情盖住：批量失败另给提示，回到列表时报错还在批量栏", async () => {
    Object.assign(window, { innerWidth: 1000 });
    try {
      await start(page(["f1", "f2"]));
      await pick("f2");
      await batchSubmit(1);
      await onDetail("f1");
      expect(listPane().hidden || listPane().hasAttribute("hidden")).toBe(true);
      await answer("finding.decide", failed("批量没成"));
      expect(pushNotice).toHaveBeenCalledWith(t("findings.decide.failed", { count: 1, message: "批量没成" }));
      expect(batchBar()!.textContent).toContain("批量没成");
    } finally {
      Object.assign(window, { innerWidth: 1200 });
    }
  });

  test("回执一到就改列表行的状态，不等重读", async () => {
    await start(page(["f1", "f2"]));
    await pick("f1");
    await batchSubmit(1);
    await answer("finding.decide", decided("f1"));
    expect(pending("finding.list")).toHaveLength(1);
    expect(rowOf("f1").textContent).toContain(label("finding.state", "confirmed"));
    expect(rowOf("f2").textContent).toContain(label("finding.state", "new"));
  });

  test("报错各归各的：批量的不写到单条下面，f1 的不写到 f2 下面", async () => {
    await start(page(["f1", "f2"]));
    await onDetail("f1");
    await pick("f2");
    await batchSubmit(1);
    await answer("finding.decide", failed("批量没成"));
    expect(batchBar()!.textContent).toContain("批量没成");
    expect(detailPane().textContent).not.toContain("批量没成");
    await pressKey(detailPane(), "findings.decide.submit.one");
    await answer("finding.decide", failed("单条没成"));
    expect(detailPane().textContent).toContain("单条没成");
    expect(batchBar()!.textContent).not.toContain("单条没成");
    await onDetail("f2");
    expect(detailPane().textContent).not.toContain("单条没成");
  });

  test("失败的回执到时那一条已不在眼前：不写到别的发现下面，另给提示", async () => {
    await start(page(["f1", "f2"]));
    await onDetail("f1");
    await pressKey(detailPane(), "findings.decide.submit.one");
    await onDetail("f2");
    await answer("finding.decide", failed("单条没成"));
    expect(detailPane().textContent).not.toContain("单条没成");
    expect(pushNotice).toHaveBeenCalledWith(t("findings.decide.failed", { count: 1, message: "单条没成" }));
  });
});

describe("草稿与名单的接线", () => {
  // REQ: GRF-007
  test("项目正忙时保留处置备注，再点仍提交原备注", async () => {
    await start(page(["f1"]));
    await open("f1");
    await answer("finding.show", ok(show("f1")));
    await write(detailPane(), "合成处置备注");
    await pressKey(detailPane(), "findings.decide.submit.one");
    await answer("finding.decide", {
      ok: false, notices: [], suggestions: [],
      error: { code: "CONFLICT", message: "项目管理或后台写入仍在进行，等待超时。这次操作没有完成，请稍后重试。" },
    });
    expect(noteIn(detailPane()).value).toBe("合成处置备注");
    await pressKey(detailPane(), "findings.decide.submit.one");
    expect(pending("finding.decide").at(-1)?.params).toMatchObject({ note: "合成处置备注" });
    await answer("finding.decide", decided("f1"));
  });

  test("换详情：单条的草稿回初始，批量的不动", async () => {
    await start(page(["f1", "f2"]));
    await pick("f1");
    await press(batchBar()!, label("finding.action", "accepted"));
    await write(batchBar()!, "批注");
    await open("f1");
    await answer("finding.show", ok(show("f1")));
    await press(detailPane(), label("finding.action", "fixed"));
    await write(detailPane(), "f1 的备注");
    await open("f2");
    await answer("finding.show", ok(show("f2")));
    expect(actionIn(detailPane())).toBe(label("finding.action", "confirmed"));
    expect(noteIn(detailPane()).value).toBe("");
    expect(actionIn(batchBar()!)).toBe(label("finding.action", "accepted"));
    expect(noteIn(batchBar()!).value).toBe("批注");
  });

  test.each([
    { from: "这一页的条件", change: () => filterState("confirmed") },
    { from: "左栏或后退", change: () => goTo({ page: "findings", filters: { state: "confirmed" } }) },
  ])("从 $from 换筛选：名单与批量草稿清空", async ({ change }) => {
    await start(page(["f1"]));
    await pick("f1");
    await press(batchBar()!, label("finding.action", "accepted"));
    await write(batchBar()!, "批注");
    await change();
    expect(batchBar()).toBeUndefined();
    await answer("finding.list", ok(page(["f1"])));
    await pick("f1");
    expect(actionIn(batchBar()!)).toBe(label("finding.action", "confirmed"));
    expect(noteIn(batchBar()!).value).toBe("");
  });

  test("取消选择：批量草稿回初始；增减成员不动", async () => {
    await start(page(["f1", "f2"]));
    await pick("f1");
    await write(batchBar()!, "批注");
    await pick("f2");
    await pick("f1");
    expect(noteIn(batchBar()!).value).toBe("批注");
    await pressKey(batchBar()!, "findings.batch.clear");
    await pick("f1");
    expect(noteIn(batchBar()!).value).toBe("");
  });

  test("批量栏列出等级、标题、编号、状态，写出几条不在本页；状态有变化的标出来，翻页后还记得", async () => {
    await start(page(["f1", "f2"], "P2"));
    await pick("f1");
    await pick("f2");
    expect(batchEntries()).toHaveLength(2);
    for (const text of [label("finding.severity", "high"), "标题 f1", label("finding.state", "new")]) {
      expect(batchEntries()[0]).toContain(text);
    }
    expect(all((element) => hasClass(element, "mono"), batchBar()).map((element) => element.textContent)).toEqual(["f1", "f2"]);
    expect(batchBar()!.textContent).not.toContain(t("findings.batch.offpage", { count: 0 }));
    expect(batchBar()!.textContent).not.toContain(t("findings.batch.changed"));

    await refocus();
    await answer("finding.list", ok(page([item("f1", { state: "confirmed" }), "f2"], "P2")));
    expect(batchEntries().map((text) => text.includes(t("findings.batch.changed")))).toEqual([true, false]);

    await pressKey(listPane(), "findings.page.next");
    await answer("finding.list", ok(page(["f3"])));
    expect(batchBar()!.textContent).toContain(t("findings.batch.offpage", { count: 2 }));
    expect(batchEntries().map((text) => text.includes(t("findings.batch.changed")))).toEqual([true, false]);
  });

  test("详情读到后，同编号的列表行跟着改，名单上也标出来", async () => {
    await start(page(["f1", "f2"]));
    await pick("f1");
    await open("f1");
    await answer("finding.show", ok(show("f1", { finding: { state: "confirmed" } })));
    expect(rowOf("f1").textContent).toContain(label("finding.state", "confirmed"));
    expect(batchEntries()[0]).toContain(t("findings.batch.changed"));
  });
});

describe("证据的分页与重读（#303）", () => {
  const docs = (): string[] => all((element) => hasClass(element, "evid"), detailPane()).map((element) => /d\d/.exec(element.textContent ?? "")?.[0] ?? "");
  const cursors = (): unknown[] => pending("finding.show").map((request) => request.params.cursor);

  async function twoPages(): Promise<void> {
    await start(page(["f1"]));
    await open("f1");
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d1")], next_cursor: "E2" })));
    await pressKey(detailPane(), "findings.detail.evidence.more");
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d2")], next_cursor: "E3" })));
    expect(docs()).toEqual(["d1", "d2"]);
  }

  test("拿回焦点后马上点“再加载一些”：三页都在，中间不漏", async () => {
    await twoPages();
    await refocus();
    await pressKey(detailPane(), "findings.detail.evidence.more");
    expect(cursors()).toEqual([undefined]);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d1")], next_cursor: "N2" })));
    expect(cursors()).toEqual(["N2"]);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d2")], next_cursor: "N3" })));
    expect(cursors()).toEqual(["N3"]);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d3")] })));
    expect(docs()).toEqual(["d1", "d2", "d3"]);
  });

  test("“再加载一些”还没回来就拿回焦点：先接上这一页，再把三页重读一遍", async () => {
    await twoPages();
    await pressKey(detailPane(), "findings.detail.evidence.more");
    await refocus();
    expect(cursors()).toEqual(["E3"]);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d3")] })));
    expect(docs()).toEqual(["d1", "d2", "d3"]);
    expect(cursors()).toEqual([undefined]);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d1")], next_cursor: "N2" })));
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d2")], next_cursor: "N3" })));
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d3")] })));
    expect(docs()).toEqual(["d1", "d2", "d3"]);
  });

  test("“再加载一些”在途时处置回执先到：这一页不接在旧的后面，三页由处置后的重读读回来", async () => {
    await twoPages();
    await pressKey(detailPane(), "findings.detail.evidence.more");
    await pressKey(detailPane(), "findings.decide.submit.one");
    await answer("finding.decide", decided("f1"));
    expect(cursors()).toEqual(["E3"]);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d9")] })));
    expect(docs()).toEqual(["d1", "d2"]);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d1")], next_cursor: "N2" })));
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d2")], next_cursor: "N3" })));
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d3")] })));
    expect(docs()).toEqual(["d1", "d2", "d3"]);
  });

  test("只是拿回焦点：已展开的两页不收回", async () => {
    await twoPages();
    await refocus();
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d1")], next_cursor: "N2" })));
    expect(docs()).toEqual(["d1", "d2"]);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d2")], next_cursor: "N3" })));
    expect(docs()).toEqual(["d1", "d2"]);
    expect(pending("finding.show")).toHaveLength(0);
  });

  test("多页重读到一半换了详情：旧的后到也不接上，不再往下读", async () => {
    await twoPages();
    await refocus();
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d1")], next_cursor: "N2" })));
    const [half] = pending("finding.show");
    expect(half?.params.cursor).toBe("N2");
    half!.begun = true;
    await goTo({ page: "findings", filters: {}, selected: "f2" });
    await answer("finding.show", ok(show("f2", { evidence: [evidence("d5")], next_cursor: "X2" })), pending("finding.show")[1]);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d2")], next_cursor: "N3" })), half);
    expect(docs()).toEqual(["d5"]);
    expect(pending("finding.show")).toHaveLength(0);
    expect(only(all((element) => hasClass(element, "dhead-title")), "详情标题").textContent).toBe("标题 f2");
  });

  test("换到别的发现：从第 1 页读起，不带上一条展开的页数", async () => {
    await twoPages();
    await goTo({ page: "findings", filters: {}, selected: "f2" });
    await answer("finding.show", ok(show("f2", { evidence: [evidence("d5")], next_cursor: "X2" })));
    expect(docs()).toEqual(["d5"]);
    expect(pending("finding.show")).toHaveLength(0);
  });
});

describe("跳原文在读位置期间（#284）", () => {
  async function clickEvidence(): Promise<Request> {
    await start(page(["f1"]));
    await open("f1");
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d1")] })));
    navigated.mockReset();
    only(all((element) => hasClass(element, "evid"), detailPane()), "证据").click();
    await settle();
    // 第一个是取片段的，第二个是点证据时取的
    expect(pending("doc.locate")).toHaveLength(2);
    return pending("doc.locate")[1]!;
  }

  test("还在这一页：读到后照跳", async () => {
    const locate = await clickEvidence();
    await answer("doc.locate", ok({ state: "superseded" }), locate);
    expect(navigated).toHaveBeenCalledWith({ page: "docs", filters: {}, doc: "d1" });
  });

  test("已离开发现页：读到后不跳", async () => {
    const locate = await clickEvidence();
    await unmount(component!);
    component = null;
    await goTo({ page: "entities" } as Route);
    await answer("doc.locate", ok({ state: "superseded" }), locate);
    expect(navigated).not.toHaveBeenCalled();
  });
});

describe("点击不排在补名字、补片段后面，没轮到的旧读取不再做", () => {
  const names = (): string[] => all((element) => hasClass(element, "evid"), detailPane()).map((element) => /d\d+(\.txt)?/.exec(element.textContent ?? "")?.[0] ?? "…");
  const title = (): string | null => only(all((element) => hasClass(element, "dhead-title")), "详情标题").textContent;
  const docsRead = (): unknown[] => sent.filter((request) => request.name === "doc.show").map((request) => request.params.document);
  const many = (id: string, docs: string[]): Reply => ok(show(id, { evidence: docs.map(evidence) }));
  /** 一条接一条放行补名字与补片段，直到没有等着的。 */
  async function drainNames(): Promise<void> {
    for (let i = 0; i < 100 && pending("doc.show").length + pending("doc.locate").length > 0; i += 1) {
      const next = [...pending("doc.show"), ...pending("doc.locate")][0]!;
      await answer(next.name, next.name === "doc.show" ? named(String(next.params.document)) : ok({ state: "superseded" }), next);
    }
  }
  beforeEach(() => {
    holdNames = true;
  });

  test("补名字还压着时点筛选、翻页、点另一条、再加载一些：都走高优先", async () => {
    await start(page(["f1", "f2"], "P2"));
    await open("f1");
    await answer("finding.show", ok(show("f1", { evidence: ["d1", "d2", "d3"].map(evidence), next_cursor: "E2" })));
    expect(pending("doc.show").every((request) => request.lane === "normal")).toBe(true);
    sent = [];
    await pressKey(detailPane(), "findings.detail.evidence.more");
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d4")] })));
    await open("f2");
    await pressKey(listPane(), "findings.page.next");
    await answer("finding.list", ok(page(["f3"])));
    await filterState("confirmed");
    const clicks = sent.filter((request) => ["finding.show", "finding.list"].includes(request.name));
    expect(clicks.map((request) => request.lane)).toEqual(["urgent", "urgent", "urgent", "urgent"]);
  });

  test("点证据跳原文也走高优先", async () => {
    await start(page(["f1"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1"]));
    only(all((element) => hasClass(element, "evid"), detailPane()), "证据").click();
    await settle();
    expect(pending("doc.locate").at(-1)?.lane).toBe("urgent");
  });

  test("补名字、补片段各只有一条在排", async () => {
    await start(page(["f1"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2", "d3", "d4", "d5", "d6"]));
    expect([pending("doc.show").length, pending("doc.locate").length]).toEqual([1, 1]);
    await drainNames();
    expect(names()).toEqual(["d1.txt", "d2.txt", "d3.txt", "d4.txt", "d5.txt", "d6.txt"]);
  });

  test("连着点几条：只读第一条和最后一条，中间的不发", async () => {
    await start(page(["f1", "f2", "f3", "f4"]));
    for (const id of ["f1", "f2", "f3", "f4"]) await open(id);
    expect(pending("finding.show")).toHaveLength(1);
    await answer("finding.show", ok(show("f1")));
    await answer("finding.show", ok(show("f4")));
    expect(sent.filter((request) => request.name === "finding.show").map((request) => request.params.id)).toEqual(["f1", "f4"]);
    expect(title()).toBe("标题 f4");
  });

  test("换到另一条：没轮到的摘掉、不报错；回来时补全，已读到的不重读", async () => {
    await start(page(["f1", "f2"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2", "d3"]));
    await answer("doc.show", named("d1"));
    await open("f2");
    expect([...pending("doc.show"), ...pending("doc.locate")]).toEqual([]);
    await answer("finding.show", many("f2", ["d9"]));
    await drainNames();
    expect(names()).toEqual(["d9.txt"]);
    expect(pushNotice).not.toHaveBeenCalled();
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2", "d3"]));
    await drainNames();
    expect(names()).toEqual(["d1.txt", "d2.txt", "d3.txt"]);
    expect(docsRead().filter((doc) => doc === "d1")).toHaveLength(1);
  });

  test("两条发现用到同一份资料：前一条的被摘掉，后一条的名字照样补上", async () => {
    await start(page(["f1", "f2"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2"]));
    await open("f2");
    await answer("finding.show", many("f2", ["d2", "d1"]));
    await drainNames();
    expect(names()).toEqual(["d2.txt", "d1.txt"]);
  });

  test("已经开始读的那条晚回来：不写到新打开的那条下面，也不挡住后面的", async () => {
    await start(page(["f1", "f2"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2"]));
    const [late] = pending("doc.show");
    late!.begun = true;
    await open("f2");
    await answer("finding.show", many("f2", ["d9"]));
    await answer("doc.show", named("d1"), late);
    await drainNames();
    expect(names()).toEqual(["d9.txt"]);
    expect(detailPane().textContent).not.toContain("d1.txt");
  });

  test("离开发现页：没轮到的不再读", async () => {
    await start(page(["f1", "f2"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2", "d3"]));
    await open("f2");
    await open("f1");
    const before = sent.length;
    await unmount(component!);
    component = null;
    await settle();
    expect([...pending("doc.show"), ...pending("doc.locate")]).toEqual([]);
    await answer("finding.show", ok(show("f2")));
    expect(sent).toHaveLength(before);
  });

  test("一直点来点去，停下以后名字补全", async () => {
    await start(page(["f1", "f2"]));
    const docs = Array.from({ length: 12 }, (_, i) => `d${i + 1}`);
    for (let round = 0; round < 10; round += 1) {
      const id = round % 2 === 0 ? "f1" : "f2";
      await open(id);
      await answer("finding.show", many(id, docs));
      // 每次停留只够读到一条名字
      await answer("doc.show", named(String(pending("doc.show")[0]!.params.document)));
    }
    await drainNames();
    expect(names()).toEqual(docs.map((doc) => `${doc}.txt`));
    expect(new Set(docsRead()).size).toBe(docs.length);
  });

  test("切回窗口 10 次：重读没回来就不再另起，最多两轮；证据不重复读", async () => {
    await start(page(["f1"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2", "d3"]));
    sent = [];
    for (let i = 0; i < 10; i += 1) await leaveAndReturn();
    for (let round = 0; round < 10 && pending("finding.list").length > 0; round += 1) {
      while (pending("finding.list").length > 0) await answer("finding.list", ok(page(["f1"])));
      while (pending("finding.stats").length > 0) await answer("finding.stats", ok(stats(3)));
      while (pending("finding.show").length > 0) await answer("finding.show", many("f1", ["d1", "d2", "d3"]));
    }
    const count = (name: string): number => sent.filter((request) => request.name === name).length;
    expect([count("finding.list"), count("finding.stats"), count("finding.show")]).toEqual([2, 2, 2]);
    expect(sent.filter((request) => request.name.startsWith("finding.")).every((request) => request.lane === "normal")).toBe(true);
    await drainNames();
    expect(names()).toEqual(["d1.txt", "d2.txt", "d3.txt"]);
    expect([...docsRead()].sort()).toEqual(["d2", "d3"]);
  });

  test("同一次切回，“拿回焦点”与“重新可见”只算一次", async () => {
    await start(page(["f1"]));
    sent = [];
    Object.assign(document, { visibilityState: "visible" });
    window.dispatchEvent(new Event("blur"));
    window.dispatchEvent(new Event("focus"));
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    await answer("finding.list", ok(page(["f1"])));
    await answer("finding.stats", ok(stats(3)));
    expect(sent.map((request) => request.name).sort()).toEqual(["finding.list", "finding.stats"]);
  });

  test("切回的重读还排着就点筛选：旧的摘掉，点击立刻发", async () => {
    await start(page(["f1"]));
    await leaveAndReturn();
    await filterState("confirmed");
    const lists = pending("finding.list");
    expect(lists.map((request) => [request.lane, request.params.state])).toEqual([["urgent", ["confirmed"]]]);
    await answer("finding.list", ok(page(["g1"])));
    expect(listed()).toEqual(["g1"]);
  });

  test("点了翻页还没回来就切回窗口：翻页不白点，读到后再重读这一页", async () => {
    await start(page(["f1"], "P2"));
    await pressKey(listPane(), "findings.page.next");
    await leaveAndReturn();
    expect(pending("finding.list").map((request) => request.params.cursor)).toEqual(["P2"]);
    await answer("finding.list", ok(page(["f2"])));
    expect(listed()).toEqual(["f2"]);
    expect(pending("finding.list").map((request) => [request.lane, request.params.cursor])).toEqual([["normal", "P2"]]);
  });

  test("风险分析刚跑完、列表还没回来就离开：列表回来后不再读详情、名字与片段", async () => {
    await start(page(["f1"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2", "d3"]));
    await finishRun(1);
    const [list] = pending("finding.list");
    await unmount(component!);
    component = null;
    await settle();
    const before = sent.length;
    await answer("finding.list", ok(page(["f1"])), list);
    expect(sent).toHaveLength(before);
    expect(waiting).toEqual([]);
  });

  test("点回来那次没读到、留着旧详情：没补完的名字照样补上", async () => {
    await start(page(["f1", "f2"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2"]));
    await open("f2");
    await open("f1");
    await answer("finding.show", failed("读不到"));
    await answer("finding.show", failed("读不到"));
    expect(title()).toBe("标题 f1");
    await drainNames();
    expect(names()).toEqual(["d1.txt", "d2.txt"]);
  });

  test("连着点几条证据：只读第一条和最后一条的位置，只跳最后一条", async () => {
    await start(page(["f1"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2", "d3"]));
    navigated.mockReset();
    for (const entry of all((element) => hasClass(element, "evid"), detailPane())) entry.click();
    await settle();
    const urgent = (): Request[] => pending("doc.locate").filter((request) => request.lane === "urgent");
    expect(urgent()).toHaveLength(1);
    await answer("doc.locate", ok({ state: "superseded" }), urgent()[0]);
    expect(navigated).not.toHaveBeenCalled();
    await answer("doc.locate", ok({ state: "superseded" }), urgent()[0]);
    expect(navigated).toHaveBeenCalledTimes(1);
    expect(navigated).toHaveBeenCalledWith({ page: "docs", filters: {}, doc: "d3" });
  });

  test("切回窗口后马上点“再加载一些”：摘掉还排着的重读，改走高优先", async () => {
    await start(page(["f1"]));
    await open("f1");
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d1")], next_cursor: "E2" })));
    await leaveAndReturn();
    expect(pending("finding.show").map((request) => request.lane)).toEqual(["normal"]);
    await pressKey(detailPane(), "findings.detail.evidence.more");
    expect(pending("finding.show").map((request) => [request.lane, request.params.cursor])).toEqual([["urgent", undefined]]);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d1")], next_cursor: "N2" })));
    expect(pending("finding.show").map((request) => [request.lane, request.params.cursor])).toEqual([["urgent", "N2"]]);
  });

  test("点 f1、点 f2、又点回 f1：正在读的那次接着用，不读两次", async () => {
    await start(page(["f1", "f2"]));
    for (const id of ["f1", "f2", "f1"]) await open(id);
    await answer("finding.show", ok(show("f1", { evidence: [evidence("d1")] })));
    expect(title()).toBe("标题 f1");
    expect(pending("finding.show")).toEqual([]);
    expect(sent.filter((request) => request.name === "finding.show").map((request) => request.params.id)).toEqual(["f1"]);
  });

  test("点回来之前处置过：处置前发出的那次不能用，重新读", async () => {
    await start(page(["f1", "f2"]));
    await pick("f1");
    await batchSubmit(1);
    await open("f1");
    await answer("finding.decide", decided("f1"));
    await open("f2");
    await open("f1");
    await answer("finding.show", ok(show("f1")));
    expect(pending("finding.show").map((request) => request.params.id)).toEqual(["f1"]);
  });

  test("正在读时关掉详情，处置回执到了再点回来：处置前发出的那次不能用，重新读", async () => {
    await start(page(["f1"]));
    await pick("f1");
    await batchSubmit(1);
    await open("f1");
    await goTo({ page: "findings", filters: {} });
    await answer("finding.decide", decided("f1"));
    await open("f1");
    await answer("finding.show", ok(show("f1")));
    expect(pending("finding.show").map((request) => request.params.id)).toEqual(["f1"]);
    await answer("finding.show", ok(show("f1", { finding: { state: "confirmed" } })));
    expect(rowOf("f1").textContent).toContain(label("finding.state", "confirmed"));
  });

  test("切回的列表重读已经开始、摘不掉时换筛选：旧结果晚到也不显示", async () => {
    await start(page(["f1"]));
    await leaveAndReturn();
    const [late] = pending("finding.list");
    late!.begun = true;
    await filterState("confirmed");
    await answer("finding.list", ok(page(["g1"])), pending("finding.list").find((request) => request.lane === "urgent"));
    await answer("finding.list", ok(page(["f1"])), late);
    expect(listed()).toEqual(["g1"]);
  });

  test("名字没补完时换筛选：没轮到的摘掉", async () => {
    await start(page(["f1"]));
    await open("f1");
    await answer("finding.show", many("f1", ["d1", "d2", "d3"]));
    const read = docsRead().length;
    await filterState("confirmed");
    await answer("finding.list", ok(page(["f1"])));
    expect([...pending("doc.show"), ...pending("doc.locate")]).toEqual([]);
    expect(docsRead()).toHaveLength(read);
  });
});
