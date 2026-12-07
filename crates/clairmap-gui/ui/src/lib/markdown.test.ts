import { describe, expect, it } from "vitest";

import { inlinePieces, markdownPieces, newMdState, pieceTexts, tableCells, type MdPiece } from "./markdown";

function parse(...blocks: string[]): MdPiece[][] {
  const state = newMdState();
  return blocks.map((text) => markdownPieces(text, state));
}

describe("Markdown 文档的阅读排法（PRV-001）", () => {
  // REQ: PRV-001
  it("prv_001_markdown_headings_lists_quotes_and_rules", () => {
    const [pieces] = parse("# 标题 #\n第一行\n第二行\n- 甲\n  续行\n  - 乙\n1. 丙\n> 引用\n---");
    expect(pieces?.map((piece) => piece.type)).toEqual(["heading", "para", "list", "quote", "rule"]);
    const list = pieces?.[2];
    expect(list?.type === "list" ? list.items.map((item) => [item.level, item.marker]) : null).toEqual([
      [1, null],
      [2, null],
      [1, "1."],
    ]);
    expect(pieces?.flatMap(pieceTexts)).toEqual(["标题", "第一行\n第二行", "甲", "\n", "续行", "乙", "丙", "引用"]);
  });

  it("下划线式标题", () => {
    const [pieces] = parse("总述\n===\n细节\n---");
    expect(pieces?.map((piece) => (piece.type === "heading" ? piece.level : piece.type))).toEqual([1, 2]);
  });

  // REQ: PRV-001
  it("prv_001_markdown_code_fence_spanning_blocks", () => {
    // 解析器按空行分块：代码里的空行把围栏切到几个块里
    const [first, middle, last] = parse("说明\n```text\n第一段", "第二段", "第三段\n```\n后文");
    expect(first).toEqual([
      { type: "para", inline: [{ type: "text", text: "说明" }] },
      { type: "code", lang: "text", text: "第一段", open: true, close: false },
    ]);
    expect(middle).toEqual([{ type: "code", lang: "text", text: "第二段", open: false, close: false }]);
    expect(last).toEqual([
      { type: "code", lang: "text", text: "第三段", open: false, close: true },
      { type: "para", inline: [{ type: "text", text: "后文" }] },
    ]);
    // 代码里的 # 不是标题
    const [inside] = parse("```\n# 注释\n```");
    expect(inside?.map((piece) => piece.type)).toEqual(["code"]);
  });

  // REQ: PRV-001
  it("prv_001_markdown_pipe_table_and_its_continuation", () => {
    const [table, rest] = parse("| 主机 | 口令 |\n| --- | :-: |\n| a | x\\|y |", "| b | z |\n后文");
    expect(table).toEqual([
      {
        type: "table",
        head: [[{ type: "text", text: "主机" }], [{ type: "text", text: "口令" }]],
        rows: [[[{ type: "text", text: "a" }], [{ type: "text", text: "x|y" }]]],
      },
    ]);
    // 块长上限把表格切开时，下一块开头的竖线行接着当表格行
    expect(rest?.map((piece) => piece.type)).toEqual(["table", "para"]);
    expect(rest?.[0]?.type === "table" ? rest[0].head : "x").toBeNull();
    // 没有分隔行的竖线不是表格
    const [plain] = parse("a | b");
    expect(plain?.map((piece) => piece.type)).toEqual(["para"]);
  });

  // REQ: PRV-002
  it("prv_002_markdown_links_are_text_only", () => {
    // 链接只拆成文字与地址两段文字，显示时都经 SafeText，不生成可点的链接
    expect(inlinePieces("见 [手册](javascript:alert(1)) 与 `cmd` 和 **重点**")).toEqual([
      { type: "text", text: "见 " },
      { type: "link", text: "手册", url: "javascript:alert(1" },
      { type: "text", text: ") 与 " },
      { type: "code", text: "cmd" },
      { type: "text", text: " 和 " },
      { type: "strong", text: "重点" },
    ]);
  });

  it("表格行切成单元格", () => {
    expect(tableCells("| a | b |")).toEqual(["a", "b"]);
    expect(tableCells("a | b")).toEqual(["a", "b"]);
    expect(tableCells("| a \\| b |")).toEqual(["a | b"]);
  });
});
