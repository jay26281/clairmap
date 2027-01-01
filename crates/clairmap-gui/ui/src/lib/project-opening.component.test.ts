// 升级占位页：升级时只说正在升级，失败时写清原因，能重试、能换项目。
// REQ: PRJ-004
import { mount, tick, unmount } from "svelte";
import { beforeEach, expect, test, vi } from "vitest";
import ProjectOpening from "./components/ProjectOpening.svelte";

const { app, openOverlay, retryOpening } = vi.hoisted(() => ({
  app: { opening: null as unknown },
  openOverlay: vi.fn(),
  retryOpening: vi.fn(),
}));
vi.mock("./state.svelte", () => ({ app, openOverlay, retryOpening, currentRules: () => ({ names: [], content: [] }) }));

function buttons(root: Node): HTMLButtonElement[] {
  return Array.from(root.childNodes).flatMap((child) => [
    ...(child instanceof Element && child.tagName === "BUTTON" ? [child as HTMLButtonElement] : []),
    ...buttons(child),
  ]);
}

async function show(opening: unknown, check: (root: HTMLElement) => void): Promise<void> {
  app.opening = opening;
  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(ProjectOpening, { target: root });
  await tick();
  try {
    check(root);
  } finally {
    await unmount(view);
    root.remove();
  }
}

beforeEach(() => vi.clearAllMocks());

test("prj_004 升级时写正在升级项目库，不叫用户跑命令", async () => {
  await show({ projectId: "乙", phase: "upgrading", error: null }, (root) => {
    expect(root.textContent).toContain("正在升级项目库");
    expect(root.textContent).not.toContain("clairmap");
    expect(buttons(root)).toHaveLength(0);
  });
});

test("prj_004 升级失败写清原因，给重试与切换项目", async () => {
  await show({ projectId: "乙", phase: "failed", error: { code: "INTERNAL", message: "磁盘空间不足" } }, (root) => {
    expect(root.textContent).toContain("项目库没有升级成功");
    const [retry, change] = buttons(root);
    retry?.click();
    expect(retryOpening).toHaveBeenCalledTimes(1);
    change?.click();
    expect(openOverlay).toHaveBeenCalledWith("switcher");
  });
});

test("prj_004 核版本慢时写正在打开，不留空白页", async () => {
  await show({ projectId: "乙", phase: "checking", error: null }, (root) => {
    expect(root.textContent).toContain("正在打开项目");
    expect(root.textContent).not.toContain("升级");
  });
});

test("prj_004 别的程序在用：说明会自动接着打开，能马上重试，也能换项目", async () => {
  await show({ projectId: "乙", phase: "waiting", error: null }, (root) => {
    expect(root.textContent).toContain("别的程序正在用");
    expect(root.textContent).toContain("自动");
    expect(root.textContent).not.toContain("没有升级成功");
    const [retry, change] = buttons(root);
    retry?.click();
    expect(retryOpening).toHaveBeenCalledTimes(1);
    change?.click();
    expect(openOverlay).toHaveBeenCalledWith("switcher");
  });
});

test("prj_004 项目已经被删：照实说，只给切换项目", async () => {
  await show({ projectId: "乙", phase: "failed", reason: "gone", error: null }, (root) => {
    expect(root.textContent).toContain("已经被删除");
    expect(root.textContent).not.toContain("别的程序");
    expect(root.textContent).not.toContain("没有升级成功");
    expect(buttons(root)).toHaveLength(1);
  });
});

test("prj_004 项目库更新：请用户升级程序，不给没用的重试", async () => {
  await show({ projectId: "乙", phase: "failed", reason: "newer", error: { code: "INTEGRITY", message: "版本过新" } }, (root) => {
    expect(root.textContent).toContain("请升级程序");
    expect(root.textContent).not.toContain("没有升级成功");
    const all = buttons(root);
    expect(all).toHaveLength(1);
    all[0]?.click();
    expect(openOverlay).toHaveBeenCalledWith("switcher");
  });
});

test("prj_004 备份没留成与库坏了：说法不混，备份没留成能重试", async () => {
  await show({ projectId: "乙", phase: "failed", reason: "backup", error: { code: "INTERNAL", message: "盘满", hint: "备份放在 D:/虚构/backups", advice: { code: "database.backup_failed", params: { resuming: false } } } }, (root) => {
    expect(root.textContent).toContain("备份没有留成");
    expect(root.textContent).toContain("旧版程序照常能用");
    expect(root.textContent).toContain("D:/虚构/backups");
    expect(root.textContent).not.toContain("坏了");
    expect(buttons(root)).toHaveLength(2);
  });
  await show({ projectId: "乙", phase: "failed", reason: "backup", error: { code: "INTERNAL", message: "盘满", advice: { code: "database.backup_failed", params: { resuming: true } } } }, (root) => {
    expect(root.textContent).toContain("项目升级还没完成");
    expect(root.textContent).toContain("再用新版程序继续升级");
    expect(root.textContent).not.toContain("旧版程序照常能用");
    expect(buttons(root)).toHaveLength(2);
  });
  await show({ projectId: "乙", phase: "failed", reason: "damaged", error: { code: "INTEGRITY", message: "完整性检查失败" } }, (root) => {
    expect(root.textContent).toContain("库文件坏了");
    expect(root.textContent).not.toContain("升级程序");
    expect(root.textContent).not.toContain("备份没有留成");
    expect(buttons(root)).toHaveLength(1);
  });
});
