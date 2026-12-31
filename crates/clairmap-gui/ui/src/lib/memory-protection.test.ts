// 数据库内存保护的设置值、本进程状态与重启判断（D202）。
// REQ: SEC-007
import { describe, expect, it } from "vitest";
import appSource from "../App.svelte?raw";
import type { ConfigListEntry } from "./commands";
import { activeText, latestOnly, needsRestart, outOfStep, protectionSetting, type ProtectionState } from "./memory-protection";

const entry = (value: boolean): ConfigListEntry =>
  ({ key: "performance.database_memory_protection", value, source: "global", is_set: true, value_type: "boolean", description: "" }) as ConfigListEntry;
const state = (part: Partial<ProtectionState> = {}): ProtectionState => ({
  configured: false, source: "default", active: false, restart_required: false, ...part,
});

describe("设置值", () => {
  it("按正向的键读，开就是开", () => {
    expect(protectionSetting({ loaded: true, entries: [entry(true)] }, null)).toBe("on");
    expect(protectionSetting({ loaded: true, entries: [entry(false)] }, null)).toBe("off");
  });

  it("不知道时分清缘故，不当成关", () => {
    expect(protectionSetting({ loaded: false }, null)).toBe("loading");
    expect(protectionSetting({ loaded: true, entries: [] }, state())).toBe("unsupported");
    // 老键不算新核心
    expect(protectionSetting({ loaded: true, entries: [{ ...entry(true), key: "performance.high_throughput" }] }, state())).toBe("unsupported");
    expect(protectionSetting({ loaded: true }, state({ configured: null, source: null }))).toBe("unreadable");
    // 环境变量写错也让 config.list 失败，文件其实读得出
    expect(protectionSetting({ loaded: true }, state())).toBe("failed");
    expect(protectionSetting({ loaded: true }, null)).toBe("failed");
    // 自检还没回来，说不准是不是文件坏了
    expect(protectionSetting({ loaded: true }, state(), true)).toBe("loading");
  });
});

describe("重启提示", () => {
  it("自检说的是同一个设置时听自检的", () => {
    expect(needsRestart("on", state({ configured: true, active: false, restart_required: true }))).toBe(true);
    expect(needsRestart("off", state({ configured: false, active: false, restart_required: false }))).toBe(false);
    // 请求关而实际开着：重启也不会变，不反复提示
    expect(needsRestart("off", state({ configured: false, active: true, restart_required: false }))).toBe(false);
  });

  it("两份回复对不上时不推断，要再查一次", () => {
    expect(needsRestart("on", state())).toBe(false);
    expect(needsRestart("off", state({ configured: true, active: false, restart_required: true }))).toBe(false);
    expect(outOfStep("on", state())).toBe(true);
    expect(outOfStep("off", state({ configured: true }))).toBe(true);
    expect(outOfStep("off", state())).toBe(false);
    expect(outOfStep("on", null)).toBe(false);
    expect(outOfStep("on", state({ configured: null }))).toBe(false);
    expect(outOfStep("unreadable", state())).toBe(false);
  });

  it("不知道时不下结论", () => {
    expect(needsRestart("on", null)).toBe(false);
    expect(needsRestart("on", state({ configured: true, active: null, restart_required: null }))).toBe(false);
    expect(needsRestart("on", state({ configured: null, active: false, restart_required: null }))).toBe(false);
    for (const unknown of ["loading", "unsupported", "unreadable", "failed"] as const) {
      expect(needsRestart(unknown, state({ active: true }))).toBe(false);
    }
  });
});

it("实际状态没有就写没查到，不拿设置值代填", () => {
  expect(activeText(state({ active: true }), true)).toBe("mp.on");
  expect(activeText(state(), false)).toBe("mp.off");
  expect(activeText(null, true)).toBe("mp.checking");
  expect(activeText(null, false)).toBe("mp.unknown");
  expect(activeText(state({ configured: true, active: null, restart_required: null }), false)).toBe("mp.unknown");
});

it("路上那一次的回复不盖掉后来的结果，连着要几次也只补查一次", async () => {
  const release: ((value: string) => void)[] = [];
  const seen: string[] = [];
  const refresh = latestOnly(() => new Promise<string>((resolve) => release.push(resolve)), (value) => void seen.push(value), () => {});
  const first = refresh();
  void refresh();
  void refresh();
  expect(release).toHaveLength(1);
  release[0]!("保存之前");
  await Promise.resolve();
  await Promise.resolve();
  expect(seen).toEqual([]);
  expect(release).toHaveLength(2);
  release[1]!("保存之后");
  await first;
  expect(seen).toEqual(["保存之后"]);
});

it("顶栏不挂这个开关的标识", () => {
  expect(appSource).toContain("top-actions");
  expect(appSource).not.toMatch(/throughput|ht-badge|memory-protection|"mp\./);
});
