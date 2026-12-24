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
