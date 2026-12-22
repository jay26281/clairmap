// 遮挡模式的几处说明文字（试用反馈 52、53 号之后的文字修正）：遮挡已定为不再扩展的功能，这里只锁住“说明与实际一致”。
// 1. 设置里列出的命令要和规范 command-api.md 第 15.5 节表格前两行（可遮挡可 --reveal、只遮挡）逐个对上，免得再漏；
// 2. 阅读器正文不是“按原文显示”：遮挡开着时，doc show 按值遮挡正文里认出的秘密值（command-api.md 第 12 节）；
// 3. 检索页的提示不只叫人去“设置 → 显示”：项目层开着时那里关不掉。
// REQ: SEC-012
import { describe, expect, it } from "vitest";

import { zhCN } from "./messages/zh-CN";

async function readText(relative: string): Promise<string> {
  const name = "node:fs";
  const fs = (await import(/* @vite-ignore */ name)) as { readFileSync(path: URL, encoding: "utf8"): string };
  return fs.readFileSync(new URL(relative, import.meta.url), "utf8");
}

const SPECS = "../../../../../docs/specs/";

/** 取 command-api.md 第 15.5 节表格里某一行（按“输出行为”一栏的开头认）列出的命令。 */
function maskTableRow(spec: string, behavior: string): string[] {
  const start = spec.indexOf("### 15.5 ");
  expect(start).toBeGreaterThan(0);
  const section = spec.slice(start, spec.indexOf("\n### ", start + 1));
  const row = section.split("\n").find((line) => line.startsWith(`| ${behavior}`));
  expect(row, `第 15.5 节里没有“${behavior}”这一行`).toBeDefined();
  const commands = row!.split("|")[2] ?? "";
  return [...commands.matchAll(/`([^`]+)`/g)].map((match) => match[1]!);
}

describe("遮挡模式的说明文字", () => {
  it("sec_012_设置里列出的命令和规范第 15.5 节一致", async () => {
    const spec = await readText(`${SPECS}command-api.md`);
    const reveal = maskTableRow(spec, "可遮挡");
    const only = maskTableRow(spec, "只遮挡");
    expect(only).toContain("batch list");
    expect(only).toContain("batch show");
    for (const command of reveal) {
      expect(zhCN["settings.mask.scope.reveal"], `“可 --reveal”一条漏了 ${command}`).toContain(command);
    }
    for (const command of only) {
      expect(zhCN["settings.mask.scope.only"], `“只遮挡”一条漏了 ${command}`).toContain(command);
    }
  });

  it("sec_012_阅读器正文的说法和实际一致（不是按原文显示）", async () => {
    const gui = zhCN["settings.mask.scope.gui"];
    expect(gui).not.toContain("按原文");
    expect(gui).toContain("阅读器");
    expect(gui).toContain("4 个字符");
    // 规范 gui.md 里同一句同步改过
    const spec = await readText(`${SPECS}gui.md`);
    expect(spec).not.toContain("阅读器正文按原文");
  });

  it("sec_012_检索页的遮挡提示指出项目层要用命令行关", () => {
    const text = zhCN["search.masked"];
    expect(text).toContain("项目");
    expect(text).toContain("project config-set display.mask_secrets false");
  });
});
