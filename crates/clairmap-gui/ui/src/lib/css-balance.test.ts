// 样式表的花括号要配平：合并解冲突时丢了一个右花括号，后面的规则会被悄悄套进上一条选择器里，
// vite 与 svelte-check 都不报（#52 走查）。这里去掉注释与字符串后逐个数，并查冲突标记。
import { describe, expect, it } from "vitest";

/** 界面只有这一份样式表（组件里不写 <style>）；再加样式表时在这里登记。 */
const STYLESHEETS = ["../app.css"];

/** 测试在 Node 里跑；工程不带 Node 的类型声明，按需取 readFileSync。 */
async function readText(relative: string): Promise<string> {
  const name = "node:fs";
  const fs = (await import(/* @vite-ignore */ name)) as { readFileSync(path: URL, encoding: "utf8"): string };
  return fs.readFileSync(new URL(relative, import.meta.url), "utf8");
}

/** 去掉注释与引号里的内容后，返回第一处不配平的位置（行号），配平时返回 null。 */
function unbalancedAt(css: string): { line: number; reason: string } | null {
  let depth = 0;
  let line = 1;
  let open: number[] = [];
  for (let i = 0; i < css.length; i += 1) {
    const char = css[i];
    if (char === "\n") {
      line += 1;
    } else if (char === "/" && css[i + 1] === "*") {
      const end = css.indexOf("*/", i + 2);
      const skipped = css.slice(i, end === -1 ? css.length : end + 2);
      line += skipped.split("\n").length - 1;
      i = end === -1 ? css.length : end + 1;
    } else if (char === '"' || char === "'") {
      let j = i + 1;
      while (j < css.length && css[j] !== char && css[j] !== "\n") {
        j += css[j] === "\\" ? 2 : 1;
      }
      i = j;
    } else if (char === "{") {
      depth += 1;
      open.push(line);
    } else if (char === "}") {
      depth -= 1;
      open = open.slice(0, -1);
      if (depth < 0) {
        return { line, reason: "多余的右花括号" };
      }
    }
  }
  return depth === 0 ? null : { line: open[0] ?? line, reason: "没有闭合的左花括号" };
}

describe("stylesheets", () => {
  it("have balanced braces and no merge conflict markers", async () => {
    for (const file of STYLESHEETS) {
      const css = await readText(file);
      expect(css.length, file).toBeGreaterThan(1000);
      expect(unbalancedAt(css), file).toBeNull();
      expect(css, file).not.toMatch(/^(<<<<<<<|=======|>>>>>>>)/m);
    }
  });

  it("reports a missing close brace at the rule that swallowed the next ones", () => {
    expect(unbalancedAt(".a {\n  color: red;\n\n/* } 注释里的不算 */\n.b { content: \"}\"; }\n")).toEqual({
      line: 1,
      reason: "没有闭合的左花括号",
    });
    expect(unbalancedAt(".a { }\n}\n")).toEqual({ line: 2, reason: "多余的右花括号" });
    expect(unbalancedAt(".a { content: '{'; }")).toBeNull();
  });
});
