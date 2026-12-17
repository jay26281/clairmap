// 资料右栏“本文的实体”的计数（试用反馈 38 号）：读取期间不先写 0，写“统计中”；取到 0 个才写 0。
// 组件挂不了，这里读源码锁住标题按 mentions.loading 取文字，并核对两条文案。
// REQ: ERS-002
import { describe, expect, it } from "vitest";

import { t } from "./i18n";

async function readText(relative: string): Promise<string> {
  const name = "node:fs";
  const fs = (await import(/* @vite-ignore */ name)) as { readFileSync(path: URL, encoding: "utf8"): string };
  return fs.readFileSync(new URL(relative, import.meta.url), "utf8");
}

describe("本文的实体的计数", () => {
  it("ers_002_读取期间写“统计中”，不先写 0", async () => {
    expect(t("entities.title.loading" as Parameters<typeof t>[0])).toBe("本文的实体（统计中）");
    expect(t("entities.title", { count: 0 })).toBe("本文的实体（0）");
    const view = await readText("./components/DocEntities.svelte");
    const heading = view.split("\n").find((line) => line.includes('"entities.title'));
    expect(heading).toBeDefined();
    expect(heading).toMatch(/mentions\.loading \? t\("entities\.title\.loading"\)/);
  });
});

describe("别处同类的计数", () => {
  it("ers_002_阅读器图层栏的提及计数在读取期间写“统计中”", async () => {
    expect(t("doc.layers.count.loading" as Parameters<typeof t>[0])).toBe("提及统计中");
    const view = await readText("../pages/DocView.svelte");
    const line = view.split("\n").find((entry) => entry.includes('"doc.layers.count'));
    expect(line).toMatch(/mentions\.loading \? t\("doc\.layers\.count\.loading"\)/);
  });

  it("ers_002_规则页的规则包计数在读取期间写“统计中”", async () => {
    expect(t("rules.packs.loading" as Parameters<typeof t>[0])).toBe("规则包（统计中）");
    const page = await readText("../pages/Rules.svelte");
    expect(page).toMatch(/packsLoading \? t\("rules\.packs\.loading"\)/);
  });
});
