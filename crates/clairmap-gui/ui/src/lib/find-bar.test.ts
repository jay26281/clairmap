// 阅读器查找栏在窄中栏里的排法（PRV-004，BUG-10 验收第 3 条）：缺省 1200×800 窗口开着检视器时中栏只有约 385 px，
// 说明文字曾被挤成 29 px 宽的竖条、查找栏高到 278 px 盖住表格，“用检索查整份资料”落到可视区外。
// 测试在 Node 里跑、挂不了组件，这里锁住排法的几条规则：控件一行不换行、输入框先让宽度，说明与按钮在第二行，说明单行省略，按钮不换行。
import { describe, expect, it } from "vitest";

async function readText(relative: string): Promise<string> {
  const name = "node:fs";
  const fs = (await import(/* @vite-ignore */ name)) as { readFileSync(path: URL, encoding: "utf8"): string };
  return fs.readFileSync(new URL(relative, import.meta.url), "utf8");
}

/** 取样式表里某个选择器（整条选择器文字相同）的全部声明，后出现的覆盖先出现的；不进 @media。 */
function declarations(css: string, selector: string): Map<string, string> {
  const out = new Map<string, string>();
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const rule = /([^{}]+)\{([^{}]*)\}/g;
  let depth = 0;
  let last = 0;
  for (let m = rule.exec(plain); m !== null; m = rule.exec(plain)) {
    const between = plain.slice(last, m.index);
    depth += (between.match(/\{/g) ?? []).length - (between.match(/\}/g) ?? []).length;
    last = m.index + m[0].length;
    const [, head = "", body = ""] = m;
    if (depth !== 0 || head.trim() !== selector) {
      continue;
    }
    for (const part of body.split(";")) {
      const at = part.indexOf(":");
      if (at > 0) {
        out.set(part.slice(0, at).trim(), part.slice(at + 1).trim());
      }
    }
  }
  return out;
}

describe("doc find bar layout", () => {
  it("prv_004_find_bar_controls_one_row_note_second_row", async () => {
    const css = await readText("../app.css");
    expect(declarations(css, ".find-bar").get("flex-direction")).toBe("column");

    // 控件一行不换行，输入框可缩（有下限），其余控件不缩、不折字
    const row = declarations(css, ".find-row");
    expect(row.get("flex-wrap")).toBe("nowrap");
    expect(row.get("min-width")).toBe("0");
    const input = declarations(css, ".find-row input");
    expect(input.get("flex")).toBe("0 1 280px");
    expect(input.get("min-width")).toBe("72px");
    const fixed = declarations(css, ".find-row > button,\n.find-row > .find-count");
    expect(fixed.get("flex")).toBe("none");
    expect(fixed.get("white-space")).toBe("nowrap");

    // 说明只占一行、放不下就省略；“用检索”不换行
    expect(declarations(css, ".find-note").get("min-width")).toBe("0");
    const text = declarations(css, ".find-note-text");
    expect(text.get("white-space")).toBe("nowrap");
    expect(text.get("overflow")).toBe("hidden");
    expect(text.get("text-overflow")).toBe("ellipsis");
    expect(text.get("min-width")).toBe("0");
    const button = declarations(css, ".find-note .find-search");
    expect(button.get("flex")).toBe("none");
    expect(button.get("white-space")).toBe("nowrap");
  });

  it("prv_004_find_bar_note_and_search_button_share_the_note_row", async () => {
    const view = await readText("../pages/DocView.svelte");
    const start = view.indexOf('<div class="find-bar"');
    expect(start).toBeGreaterThan(0);
    const bar = view.slice(start, view.indexOf("</div>\n    {/if}", start));
    const note = bar.slice(bar.indexOf('<div class="find-note">'));
    expect(bar).toContain('<div class="find-row">');
    expect(bar).toContain('<div class="find-note">');
    // 控件在第一行，说明不在控件行里
    const row = bar.slice(bar.indexOf('<div class="find-row">'), bar.indexOf('<div class="find-note">'));
    expect(row).toContain("closeFind");
    expect(row).not.toContain("doc.find.window");
    // 两句说明与“用检索”按钮都在说明行里，且说明带 title，省略后仍能看到全文
    expect(note).toContain('class="muted small find-note-text" title={t("doc.find.window")}');
    expect(note).toContain('class="muted small find-note-text" title={t("doc.find.partial")}');
    expect(note).toContain('class="link find-search"');
  });
});
