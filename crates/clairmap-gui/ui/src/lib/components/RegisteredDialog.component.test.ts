import { mount, tick, unmount } from "svelte";
import { beforeEach, expect, test, vi } from "vitest";
import RegisteredDialog from "./RegisteredDialog.svelte";

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  closeOverlay: vi.fn(),
  startParse: vi.fn(),
  app: { currentId: "project" as string, job: null },
  registeredView: { projectId: "project", loss: null as unknown, seen: false },
}));
vi.mock("../state.svelte", () => ({
  app: mocks.app,
  call: mocks.call,
  closeOverlay: mocks.closeOverlay,
  currentRules: () => ({ names: [], content: [] }),
  projectArchived: () => false,
  pushNotice: vi.fn(),
  refreshStats: vi.fn(),
  registerOnly: () => ({}),
  registeredView: mocks.registeredView,
  startParse: mocks.startParse,
  withProject: (params: Record<string, unknown>) => ({ ...params, project: "project" }),
}));

const held = (documents: string[]) => ({
  total: 0,
  entities: [],
  held: {
    reason: "registered_entities",
    documents: documents.length,
    entities: documents.length,
    possible: documents.length,
    confirmation: "0123456789abcdef",
    items: documents.map((id, at) => ({
      document_id: id,
      name: `${id}.txt`,
      confirmation: `code_${id}`,
      entities: [{ entity_id: `ent_${at}`, name: "林知遥", state: "confirmed", impact: "possible", documents: [id] }],
    })),
  },
});

function buttons(root: Node, text: string): HTMLElement[] {
  return Array.from(root.childNodes).flatMap((child) => [
    ...(child.nodeName === "BUTTON" && child.textContent?.includes(text) ? [child as HTMLElement] : []),
    ...buttons(child, text),
  ]);
}

beforeEach(() => {
  vi.resetAllMocks();
  mocks.app.currentId = "project";
  mocks.registeredView.projectId = "project";
  mocks.registeredView.seen = false;
});

// REQ: EXT-010, NTE-003
test("重新解析前列出人工处理过的实体；取消什么都不做，确认时带回名单代号", async () => {
  mocks.registeredView.loss = held(["doc_1"]);
  mocks.call.mockResolvedValue({ ok: true, notices: [], suggestions: [] });
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target, props: { fromReadingUpdates: true } });
  await tick();
  expect(target.textContent).toContain("林知遥");
  expect(target.textContent).toContain("有的会自动认回来，有的要重新登记");
  expect(target.textContent).toContain("做一份，就照提示补登一份，再做下一份。");
  buttons(target, "先不做")[0]!.click();
  expect(mocks.closeOverlay).toHaveBeenCalledOnce();
  expect(mocks.call).not.toHaveBeenCalled();
  buttons(target, "仍要重新解析这一份")[0]!.click();
  await tick();
  expect(mocks.call).toHaveBeenCalledWith("doc.reparse", { document: "doc_1", registered_confirmation: "code_doc_1", project: "project" });
  await unmount(component);
});

// REQ: PRS-008
test("改读法留下的资料写明要改成什么，确认时把读法带回去", async () => {
  for (const [readAs, text] of [["table", "改成按表格读"], ["auto", "改回原来的读法"]] as const) {
    const loss = held(["doc_1"]);
    mocks.registeredView.loss = { ...loss, held: { ...loss.held, items: [{ ...loss.held.items[0]!, read_as: readAs }] } };
    mocks.call.mockResolvedValue({ ok: true, notices: [], suggestions: [] });
    const target = document.createElement("div");
    const component = mount(RegisteredDialog, { target });
    await tick();
    expect(target.textContent).toContain(text);
    buttons(target, "仍要重新解析这一份")[0]!.click();
    await tick();
    expect(mocks.call).toHaveBeenLastCalledWith("doc.reparse", { document: "doc_1", read_as: readAs, registered_confirmation: "code_doc_1", project: "project" });
    await unmount(component);
  }
});

// REQ: PRS-009
test("整批照做写明管几份，带名单代号；逐份只对那一份", async () => {
  mocks.registeredView.loss = held(["doc_1", "doc_2"]);
  mocks.startParse.mockResolvedValue({ ok: true });
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target });
  await tick();
  const [all] = buttons(target, "全部重新解析");
  expect(all!.textContent).toContain("2 份全部重新解析");
  all!.click();
  expect(mocks.startParse).toHaveBeenCalledWith({ ocr_pending: true, invalidate_registered: true, registered_confirmation: "0123456789abcdef" });
  await unmount(component);
});

const flush = async (): Promise<void> => {
  for (let at = 0; at < 12; at += 1) {
    await tick();
  }
};

// REQ: EXT-010, NTE-003
test("逐份确认带那一份自己的代号；做完一份，其余几份重新列，影响与代号都换成新的", async () => {
  mocks.registeredView.loss = held(["doc_1", "doc_2"]);
  const relisted = held(["doc_2"]);
  relisted.held.items[0]!.confirmation = "code_new";
  mocks.call.mockImplementation((_name: string, params: { list_registered?: boolean }) =>
    Promise.resolve({ ok: true, notices: [], suggestions: [], ...(params.list_registered ? { data: { registered_loss: relisted } } : {}) }));
  let target = document.createElement("div");
  let component = mount(RegisteredDialog, { target });
  await tick();
  buttons(target, "仍要重新解析这一份")[0]!.click();
  await flush();
  expect(mocks.call.mock.calls).toEqual([
    ["doc.reparse", { document: "doc_1", registered_confirmation: "code_doc_1", project: "project" }],
    ["doc.reparse", { document: "doc_2", list_registered: true, project: "project" }],
  ]);
  const left = (mocks.registeredView.loss as unknown as typeof relisted).held;
  expect(left.items.map((item) => [item.document_id, item.confirmation, item.entities[0]!.impact])).toEqual([["doc_2", "code_new", "possible"]]);
  expect(left.confirmation).toBeUndefined();
  expect(mocks.closeOverlay).not.toHaveBeenCalled();
  await unmount(component);
  // 名单换成新的之后，再确认用的是新代号。
  target = document.createElement("div");
  component = mount(RegisteredDialog, { target });
  await tick();
  expect(target.textContent).toContain("有的会自动认回来，有的要重新登记");
  buttons(target, "仍要重新解析这一份")[0]!.click();
  await tick();
  expect(mocks.call).toHaveBeenLastCalledWith("doc.reparse", { document: "doc_2", registered_confirmation: "code_new", project: "project" });
  await unmount(component);
});

// REQ: PRS-009
test("混有自动重排留下的：整批按钮只写代号管的份数，做完换成新名单", async () => {
  const loss = held(["doc_1", "doc_2"]);
  mocks.registeredView.loss = { ...loss, held: { ...loss.held, confirmation_documents: 1 } };
  const left = held(["doc_2"]);
  mocks.startParse.mockResolvedValue({ ok: true, data: { registered_loss: left } });
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target });
  await tick();
  const [all] = buttons(target, "全部重新解析");
  expect(all!.textContent).toContain("1 份全部重新解析");
  all!.click();
  await flush();
  expect((mocks.registeredView.loss as unknown as typeof left).held.items.map((item) => item.document_id)).toEqual(["doc_2"]);
  await unmount(component);
});

// REQ: EXT-010
test("等命令回来时换了项目或关了名单：不关别人的浮层，也不动别的项目的名单", async () => {
  for (const leave of ["project", "close"] as const) {
    vi.clearAllMocks();
    mocks.app.currentId = "project";
    mocks.registeredView.projectId = "project";
    mocks.registeredView.loss = held(["doc_1"]);
    let answer: (value: unknown) => void = () => {};
    mocks.call.mockReturnValue(new Promise((resolve) => (answer = resolve)));
    const target = document.createElement("div");
    const component = mount(RegisteredDialog, { target });
    await tick();
    buttons(target, "仍要重新解析这一份")[0]!.click();
    await tick();
    const other = held(["doc_9"]);
    if (leave === "project") {
      mocks.app.currentId = "other";
      mocks.registeredView.projectId = "other";
      mocks.registeredView.loss = other;
    } else {
      await unmount(component);
    }
    answer({ ok: true, notices: [], suggestions: [] });
    await flush();
    expect(mocks.closeOverlay).not.toHaveBeenCalled();
    if (leave === "project") {
      expect(mocks.registeredView.loss).toEqual(other);
      expect(mocks.call).toHaveBeenCalledOnce();
      await unmount(component);
    }
  }
});

// REQ: PRS-009
test("没有识别模型时写明先装模型，不给确认的按钮", async () => {
  const loss = held(["doc_1", "doc_2"]);
  mocks.registeredView.loss = { ...loss, held: { ...loss.held, reason: "ocr_unavailable", confirmation: undefined, items: loss.held.items.map((item) => ({ ...item, confirmation: undefined })) } };
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target });
  await tick();
  expect(target.textContent).toContain("先装好模型");
  expect(buttons(target, "重新解析")).toEqual([]);
  await unmount(component);
});

// REQ: EXT-010
test("失效的太多没有全列时，写明一共几个、列了几个、没列的怎么看", async () => {
  mocks.registeredView.loss = {
    total: 52,
    omitted: 51,
    project: "project",
    entities: [{ entity_id: "ent_1", name: "林知遥", state: "confirmed", impact: "retired", documents: ["doc_1"], next: [{ action: "register", document_id: "doc_1", mention_id: "men_1" }] }],
  };
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target });
  await tick();
  expect(target.textContent).toContain("一共 52 个");
  expect(target.textContent).toContain("上面列了 1 个，另有 51 个没有列出");
  expect(target.textContent).toContain("clairmap entity list --include-retired --project project");
  expect(target.textContent).toContain("clairmap entity create men_1 --project project");
  await unmount(component);
});

// REQ: EXT-010, NTE-003
test("名单写明可能要重新登记；暂时没显示的、靠模型的各写一句；太多的给个数和看全部的命令", async () => {
  const loss = held(["doc_1"]);
  const row = loss.held.items[0]!.entities[0]!;
  const entities = Array.from({ length: 51 }, (_, at) => ({ ...row, entity_id: `ent_${at}`, dormant: at === 0, needs_model: at === 1 }));
  mocks.registeredView.loss = { ...loss, project: "project", held: { ...loss.held, items: [{ ...loss.held.items[0]!, entities }] } };
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target });
  await tick();
  const text = target.textContent ?? "";
  for (const part of ["重新解析后，有的会自动认回来，有的要重新登记", "重新解析后就找不回来了", "要等模型重跑完", "另有 1 个实体没有列出", "clairmap doc reparse doc_1 --list-registered --json --project project"]) {
    expect(text).toContain(part);
  }
  expect(text.split("林知遥").length - 1).toBe(50);
  await unmount(component);
});

// REQ: EXT-010
test("只确认驳回过的 IP、账号另给个数、能展开；做完人还在、决定没了的写明是哪几样", async () => {
  const loss = held(["doc_1"]);
  const row = loss.held.items[0]!.entities[0]!;
  const entities = [row, { ...row, entity_id: "ent_ip", name: "192.0.2.7", returns: true }];
  mocks.registeredView.loss = { ...loss, total: 1, entities: [{ ...row, impact: "partial", lost: ["merge", "selection"] }], held: { ...loss.held, items: [{ ...loss.held.items[0]!, entities }] } } as unknown as typeof loss;
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target });
  await tick();
  const text = target.textContent ?? "";
  for (const part of ["另有 1 个多半不受影响", "192.0.2.7", "没了的决定：合并、选定的候选"]) {
    expect(text).toContain(part);
  }
  await unmount(component);
});

// REQ: EXT-010
test("做完一份之后，不用再问的那几份从名单里拿掉；没查成的留着", async () => {
  for (const ok of [true, false]) {
    vi.clearAllMocks();
    mocks.registeredView.loss = held(["doc_1", "doc_2"]);
    mocks.call.mockImplementation((_name: string, params: { list_registered?: boolean }) =>
      Promise.resolve({ ok: params.list_registered ? ok : true, notices: [], suggestions: [] }));
    const target = document.createElement("div");
    const component = mount(RegisteredDialog, { target });
    await tick();
    buttons(target, "仍要重新解析这一份")[0]!.click();
    await flush();
    const left = mocks.registeredView.loss as ReturnType<typeof held> | null;
    expect(left?.held?.items.map((item) => item.document_id)).toEqual(ok ? undefined : ["doc_2"]);
    expect(mocks.closeOverlay).toHaveBeenCalledTimes(ok ? 1 : 0);
    await unmount(component);
  }
});

// REQ: EXT-010
test("名单上的做完都还在时写一句，不列成失效", async () => {
  mocks.registeredView.loss = { total: 0, entities: [], kept: 3 };
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target });
  await tick();
  expect(target.textContent).toContain("名单上的 3 个都还在");
  expect(target.textContent).not.toContain("失效了或少了证据");
  await unmount(component);
});

// REQ: EXT-010, NTE-003
test("回执写明失效的原来是什么状态、以前的决定不跟过去；还在的不写这句", async () => {
  const row = (entity_id: string, state: string, impact: string) => ({ entity_id, name: entity_id, state, impact, documents: ["doc_1"], next: [{ action: "register", document_id: "doc_1", mention_id: "men_1" }] });
  const show = async (entities: unknown[]): Promise<string> => {
    mocks.registeredView.loss = { total: entities.length, entities };
    const target = document.createElement("div");
    const component = mount(RegisteredDialog, { target });
    await tick();
    const text = target.textContent ?? "";
    await unmount(component);
    return text;
  };
  const gone = await show([row("ent_1", "confirmed", "retired"), row("ent_2", "rejected", "retired")]);
  expect(gone).toContain("已确认");
  expect(gone).toContain("已驳回");
  expect(gone).toContain("以前的确认、合并、别名不会跟到重新登记的实体上");
  expect(await show([row("ent_3", "confirmed", "partial")])).not.toContain("不会跟到重新登记的实体上");
});

// REQ: EXT-010
test.each(["open", "closed"])("只有候选选定失效时保留回执（%s）", async (window) => {
  mocks.registeredView.loss = held(["doc_1"]);
  let answer: (value: unknown) => void = () => {};
  mocks.call.mockReturnValue(new Promise((resolve) => { answer = resolve; }));
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target });
  await tick();
  buttons(target, "仍要重新解析这一份")[0]!.click();
  const selections = [{ mention_id: "men_1", document_id: "doc_1", text: "候选甲" }];
  mocks.registeredView.loss = { ...held(["doc_1"]), selections };
  if (window === "closed") {
    await unmount(component);
    expect(mocks.registeredView.seen).toBe(false);
  }
  answer({ ok: true, notices: [], suggestions: [] });
  await flush();
  expect(mocks.closeOverlay).not.toHaveBeenCalled();
  expect(mocks.registeredView.loss).toMatchObject({ total: 0, selections, held: undefined });
  if (window === "open") {
    await unmount(component);
  }
});
