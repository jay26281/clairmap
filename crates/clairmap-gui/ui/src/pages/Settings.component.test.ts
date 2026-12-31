// 设置页“性能 → 数据库内存保护”（D202，gui.md 第 6.14 节）。
// REQ: SEC-007
import { mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { t } from "../lib/i18n";
import Settings from "./Settings.svelte";

type Reply = { ok: boolean; data?: unknown; error?: { code: string; message: string; hint?: string } };
const { app, core, asked } = vi.hoisted(() => ({
  app: { route: { page: "settings", section: "performance" }, mask: false },
  asked: [] as { name: string; params: Record<string, unknown>; lane: string }[],
  core: { config: null as unknown, doctor: null as unknown, set: null as unknown },
}));
vi.mock("../lib/state.svelte", () => {
  const answer = (lane: string) => (name: string, params: Record<string, unknown>) => {
    asked.push({ name, params, lane });
    const reply = name === "config.list" ? core.config : name === "doctor" ? core.doctor : name === "config.set" ? core.set : { ok: true };
    return Promise.resolve(typeof reply === "function" ? reply(params) : reply);
  };
  return { app, available: () => true, currentRules: () => ({ names: [], content: [] }), call: answer("user"), callBackground: answer("background"), callUrgent: answer("urgent"), navigate: vi.fn(), pushNotice: vi.fn(), setMask: vi.fn() };
});
vi.mock("./Models.svelte", () => ({ default: () => {} }));
vi.mock("./Rules.svelte", () => ({ default: () => {} }));

const KEY = "performance.database_memory_protection";
const config = (value: boolean): Reply => ({
  ok: true,
  data: { path: "config.toml", exists: true, entries: [{ key: KEY, value, source: "global", is_set: true, value_type: "boolean", description: "" }] },
});
const doctor = (protection: object | undefined, findings: object[] = []): Reply => ({
  ok: true,
  data: { product: "clairmap", version: "0", platform: "test", findings, summary: { errors: 0, warnings: 0, infos: 0 }, database_memory_protection: protection },
});
const state = (configured: boolean | null, active: boolean | null, restart: boolean | null) => ({
  configured, source: configured === null ? null : "global", active, restart_required: restart,
});

let root: HTMLElement;
let view: ReturnType<typeof mount> | undefined;
beforeEach(() => {
  asked.length = 0;
  app.route = { page: "settings", section: "performance" };
  root = document.createElement("div");
  document.body.appendChild(root);
});
afterEach(async () => {
  if (view) await unmount(view);
  view = undefined;
  root.remove();
});

function all(node: Node): HTMLElement[] {
  return Array.from(node.childNodes).flatMap((child) => [...(child instanceof Element ? [child as HTMLElement] : []), ...all(child)]);
}
const toggle = () => all(root).find((element) => element.tagName === "INPUT") as HTMLInputElement | undefined;
const shown = () => all(root).find((element) => element.getAttribute?.("class")?.split(" ").includes("mp-state"))?.textContent?.replace(/\s+/g, "") ?? "";
/** 提示框里的字。说明文字里本来就有“重启界面后生效”，不能拿整页的字来找。 */
const notices = () => all(root).filter((element) => element.getAttribute?.("class") === "box notice").map((element) => element.textContent);
async function settle(): Promise<void> {
  for (let i = 0; i < 12; i += 1) await tick();
}
async function open(): Promise<void> {
  view = mount(Settings, { target: root });
  await settle();
}
async function flip(on: boolean): Promise<void> {
  const box = toggle()!;
  box.checked = on;
  box.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
}

test("没设过：两行都写关，没有重启提示", async () => {
  core.config = config(false);
  core.doctor = doctor(state(false, false, false));
  await open();
  expect(root.textContent).toContain(t("mp.explain"));
  expect(shown()).toBe("设置关眼下关");
  expect(toggle()?.checked).toBe(false);
  expect(root.textContent).not.toContain("高吞吐");
  expect(notices()).toEqual([]);
});

test("打开：不带 yes，存好后重取设置和自检，写明眼下还是关、重启后生效", async () => {
  core.config = config(false);
  core.doctor = doctor(state(false, false, false));
  await open();
  asked.length = 0;
  core.set = () => {
    core.config = config(true);
    core.doctor = doctor(state(true, false, true));
    return { ok: true };
  };
  await flip(true);
  expect(asked[0]).toEqual({ name: "config.set", params: { key: KEY, value: "true" }, lane: "user" });
  expect(asked.slice(1).map((entry) => entry.name).sort()).toEqual(["config.list", "doctor"]);
  expect(shown()).toBe("设置开眼下关");
  expect(toggle()?.checked).toBe(true);
  expect(notices()).toEqual([t("mp.restart")]);
});

test("改完以后不等自检：自检还在跑，开关就已经是新的值、可以再点", async () => {
  core.config = config(false);
  core.doctor = () => new Promise(() => {});
  await open();
  expect(shown()).toBe(`设置关眼下${t("mp.checking")}`);
  core.set = () => {
    core.config = config(true);
    return { ok: true };
  };
  await flip(true);
  expect(toggle()?.checked).toBe(true);
  expect(toggle()?.disabled).toBeFalsy();
});

test("关回去点了取消：开关和两行状态都没变，说明写出来", async () => {
  core.config = config(true);
  core.doctor = doctor(state(true, true, false));
  await open();
  core.set = { ok: false, error: { code: "DENIED", message: "已取消，没有做任何改动" } };
  await flip(false);
  expect(toggle()?.checked).toBe(true);
  expect(shown()).toBe("设置开眼下开");
  expect(root.textContent).toContain("已取消，没有做任何改动");
});

test("桌面开着、在命令行改了：窗口重新得到焦点就重取，自检走后台那条道", async () => {
  core.config = config(false);
  core.doctor = doctor(state(false, false, false));
  await open();
  asked.length = 0;
  core.config = config(true);
  core.doctor = doctor(state(true, false, true));
  window.dispatchEvent(new Event("focus"));
  await settle();
  expect(asked.map((entry) => [entry.name, entry.lane]).sort()).toEqual([["config.list", "urgent"], ["doctor", "background"]]);
  expect(shown()).toBe("设置开眼下关");
  expect(notices()).toEqual([t("mp.restart")]);
});

test("正在保存时窗口得到焦点：存完补查一次，不留旧的值", async () => {
  core.config = config(false);
  core.doctor = doctor(state(false, false, false));
  await open();
  let saved = (_: Reply): void => {};
  core.set = () => new Promise<Reply>((resolve) => (saved = resolve));
  await flip(true);
  // 存好以后重取设置，这份回复还在路上时，命令行又关了回去，用户切回窗口。
  let listed = (_: Reply): void => {};
  core.config = () => new Promise<Reply>((resolve) => (listed = resolve));
  core.doctor = doctor(state(true, false, true));
  saved({ ok: true });
  await settle();
  window.dispatchEvent(new Event("focus"));
  core.config = config(false);
  core.doctor = doctor(state(false, false, false));
  listed(config(true));
  await settle();
  expect(shown()).toBe("设置关眼下关");
  expect(notices()).toEqual([]);
  expect(toggle()?.disabled).toBeFalsy();
});

/** 之后的每次查询都先挂着，由测试决定何时、回什么。 */
function hold(): { config: ((reply: Reply) => void)[]; doctor: ((reply: Reply) => void)[] } {
  const waiting = { config: [] as ((reply: Reply) => void)[], doctor: [] as ((reply: Reply) => void)[] };
  core.config = () => new Promise<Reply>((resolve) => waiting.config.push(resolve));
  core.doctor = () => new Promise<Reply>((resolve) => waiting.doctor.push(resolve));
  return waiting;
}

test("存完以后别处又改了、窗口没有得到焦点：两份回复对不上，自己再查一次", async () => {
  core.config = config(false);
  core.doctor = doctor(state(false, false, false));
  await open();
  const waiting = hold();
  core.set = { ok: true };
  await flip(true);
  waiting.config[0]!(config(true));
  await settle();
  expect(toggle()?.checked).toBe(true);
  expect(toggle()?.disabled).toBeFalsy();
  waiting.doctor[0]!(doctor(state(false, false, false)));
  await settle();
  expect([waiting.config.length, waiting.doctor.length]).toEqual([2, 2]);
  waiting.config[1]!(config(false));
  waiting.doctor[1]!(doctor(state(false, false, false)));
  await settle();
  expect(shown()).toBe("设置关眼下关");
  expect([waiting.config.length, waiting.doctor.length]).toEqual([2, 2]);
});

test("两次刷新撞在一起、回复又对不上：只补查一次", async () => {
  core.config = config(false);
  core.doctor = doctor(state(false, false, false));
  await open();
  const waiting = hold();
  window.dispatchEvent(new Event("focus"));
  window.dispatchEvent(new Event("focus"));
  await settle();
  // 第一份作废，合成第二份；第二份对不上，补第三份，再对不上也不补了。
  for (let i = 0; i < 6; i += 1) {
    waiting.config[i]?.(config(true));
    waiting.doctor[i]?.(doctor(state(false, false, false)));
    await settle();
  }
  expect([waiting.config.length, waiting.doctor.length]).toEqual([3, 3]);
});

test("设置和自检对不上：不推断要重启，再查一次，只补一次", async () => {
  core.config = config(true);
  core.doctor = doctor(state(false, false, false));
  await open();
  expect(asked.map((entry) => entry.name).filter((name) => name === "doctor")).toHaveLength(2);
  expect(shown()).toBe("设置开眼下关");
  expect(notices()).toEqual([]);
});

test("重新进入页面时重取，不用上一次的", async () => {
  core.config = config(false);
  core.doctor = doctor(state(false, false, false));
  await open();
  await unmount(view!);
  asked.length = 0;
  core.config = config(true);
  core.doctor = doctor(state(true, false, true));
  await open();
  expect(asked.map((entry) => entry.name)).toEqual(expect.arrayContaining(["config.list", "doctor"]));
  expect(shown()).toBe("设置开眼下关");
});

test("三种不知道：核心没有这一项、配置读不出来、没查到实际状态", async () => {
  core.config = { ok: true, data: { path: "", exists: false, entries: [] } };
  core.doctor = doctor(undefined);
  await open();
  expect(toggle()).toBeUndefined();
  expect(shown()).toBe(`设置${t("mp.pending.core")}眼下没查到`);
  await unmount(view!);

  const repair = "配置文件读不出来，不知道你有没有打开数据库内存保护，这次先按打开运行，会慢一些。请改好配置文件，再重启。";
  core.config = { ok: false, error: { code: "USAGE", message: "配置文件第 1 行写错" } };
  core.doctor = doctor(state(null, true, null), [{ code: "DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE", level: "warning", message: repair }]);
  await open();
  expect(toggle()).toBeUndefined();
  expect(shown()).toBe("设置配置文件读不出来眼下开");
  expect(root.textContent).toContain(repair);
  // 自检成功，不清掉设置那一边的错误
  expect(root.textContent).toContain("配置文件第 1 行写错");
  await unmount(view!);

  core.config = config(true);
  core.doctor = doctor({ configured: true, source: "global", active: null, restart_required: null });
  await open();
  expect(shown()).toBe("设置开眼下没查到");
  expect(notices()).toEqual([]);
});

test("别的环境变量写错：照原来的错误写，不说成配置文件读不出来", async () => {
  core.config = { ok: false, error: { code: "USAGE", message: "环境变量 CLAIRMAP_LOG_LEVEL 的值不对" } };
  core.doctor = doctor(state(false, false, false));
  await open();
  expect(shown()).toBe("设置没查到眼下关");
  expect(root.textContent).toContain("环境变量 CLAIRMAP_LOG_LEVEL 的值不对");
});
