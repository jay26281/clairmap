import { build } from "vite";
import { expect, test } from "vitest";

// 构建夹具只在 Node 测试里使用文件系统，桌面前端的类型环境无须引入 Node。
const fsModule = "node:fs/promises";
const osModule = "node:os";
const pathModule = "node:path";
const urlModule = "node:url";
const { mkdtemp, rm, writeFile } = await import(/* @vite-ignore */ fsModule) as {
  mkdtemp(prefix: string): Promise<string>;
  rm(path: string, options: { recursive: boolean; force: boolean }): Promise<void>;
  writeFile(path: string, data: string): Promise<void>;
};
const { tmpdir } = await import(/* @vite-ignore */ osModule) as { tmpdir(): string };
const { join } = await import(/* @vite-ignore */ pathModule) as { join(...paths: string[]): string };
const { fileURLToPath } = await import(/* @vite-ignore */ urlModule) as { fileURLToPath(url: URL): string };
const configFile = fileURLToPath(new URL("../../vite.config.ts", import.meta.url));

// REQ: ARC-007
test.each([
  'import { label } from "./fixture.test.ts"; document.title = label;',
  'import("./fixture.test.ts?raw").then((module) => { document.title = module.default; });',
])("发布入口导入测试文件时构建失败 %s", async (entry) => {
  const root = await mkdtemp(join(tmpdir(), "clairmap-release-test-"));
  try {
    await Promise.all([
      writeFile(join(root, "index.html"), '<!doctype html><script type="module" src="/main.ts"></script>'),
      writeFile(join(root, "main.ts"), entry),
      writeFile(join(root, "fixture.test.ts"), 'export const label = "测试夹具";'),
    ]);
    await expect(build({ root, configFile, logLevel: "silent", build: { write: false } }))
      .rejects.toThrow("发布界面不能依赖测试文件");
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
