import { describe, expect, it } from "vitest";

import type { ContentBlock } from "./commands";
import {
  FIND_MAX_HITS,
  OUTLINE_MAX_ENTRIES,
  columnName,
  countMatches,
  escapedText,
  findHits,
  hasVisibleItems,
  kvKeyWidth,
  KV_KEY_MAX_EM,
  sheetHidden,
  locatorPieces,
  outline,
  plainMatches,
  present,
  sectionsOfSheet,
  sections,
  sheetNames,
} from "./reading";
import type { Range } from "./safe-text";
import type { ReadingItem } from "./reading";

function block(id: string, kind: ContentBlock["kind"], locator: ContentBlock["locator"] = {}, text = id): ContentBlock {
  return { id, kind, locator, origin: "native", text };
}

function para(id: string, locator: ContentBlock["locator"] = {}, text = id): ContentBlock {
  return block(id, { type: "paragraph" }, locator, text);
}

function heading(id: string, level: number, locator: ContentBlock["locator"] = {}, text = id): ContentBlock {
  return block(id, { type: "heading", level }, locator, text);
}

function cell(id: string, row: number, column: number, sheet: string, text = id): ContentBlock {
  return block(id, { type: "table_cell", row, column }, { sheet }, text);
}

// 测试用的内容转义区间（真实的表由 Rust 一侧给出）：控制字符、零宽与双向控制。
const CONTENT: Range[] = [
  [0x00, 0x08],
  [0x0b, 0x1f],
  [0x200b, 0x200f],
  [0x202a, 0x202e],
];

describe("阅读视图的分段与目录（PRV-001）", () => {
  // REQ: PRV-001
  it("prv_001_sections_split_at_pages_and_keep_leading_blocks", () => {
    const list = sections([
      para("intro"),
      para("a", { page: 1 }),
      para("b", { page: 1 }),
      para("c", { page: 2 }),
    ]);
    expect(list.map((section) => [section.index, section.key.page, section.items.length])).toEqual([
      [0, null, 1],
      [1, 1, 2],
      [2, 2, 1],
    ]);
  });

  // REQ: PRV-001
  it("prv_001_sheets_are_listed_once_and_filter_their_sections", () => {
    const list = sections([
      para("props"),
      block("t1", { type: "table", rows: 1, columns: 1 }, { sheet: "收入" }),
      cell("x", 0, 0, "收入"),
      block("t2", { type: "table", rows: 1, columns: 1 }, { sheet: "支出" }),
      cell("y", 0, 0, "支出"),
      para("note", { sheet: "收入" }),
    ]);
    expect(sheetNames(list)).toEqual(["收入", "支出"]);
    const income = sectionsOfSheet(list, "收入");
    // 不属于任何工作表的段（工作簿属性）在每个标签下都显示
    expect(income.map((section) => section.key.sheet)).toEqual([null, "收入", "收入"]);
    expect(sectionsOfSheet(list, null)).toHaveLength(list.length);
  });

  // REQ: PRV-001
  it("prv_001_outline_lists_pages_slides_members_and_nested_headings", () => {
    const entries = outline(
      present(sections([
        heading("h1", 1, {}, "概述"),
        heading("h2", 2, {}, "范围"),
        para("p"),
        para("a", { page: 1 }),
        heading("h3", 1, { page: 1 }, "第一章"),
        para("s", { slide: 2 }),
        para("m", { member: "附件.txt" }),
      ])),
    );
    expect(entries.map((entry) => [entry.kind, entry.depth, entry.text ?? entry.number])).toEqual([
      ["heading", 0, "概述"],
      ["heading", 1, "范围"],
      ["page", 0, 1],
      ["heading", 1, "第一章"],
      ["slide", 0, 2],
      ["member", 0, "附件.txt"],
    ]);
    expect(entries[0]?.block).toBe("h1");
    expect(entries[2]?.block).toBeNull();
  });

  // REQ: PRV-001
  it("prv_001_outline_is_capped", () => {
    const many = Array.from({ length: OUTLINE_MAX_ENTRIES + 50 }, (_, index) => heading(`h${index}`, 1));
    expect(outline(present(sections(many)))).toHaveLength(OUTLINE_MAX_ENTRIES);
  });

  // REQ: PRV-001
  it("prv_001_document_properties_fold_and_sheet_marks_hide", () => {
    const metadata = (id: string, name: string, locator: ContentBlock["locator"] = {}, text = id): ContentBlock =>
      block(id, { type: "metadata", name }, locator, text);
    const list = present(
      sections([
        metadata("author", "author"),
        metadata("created", "created"),
        para("intro"),
        metadata("only", "title"),
        metadata("mark", "sheet", { sheet: "账号" }, "账号"),
        block("t", { type: "table", rows: 1, columns: 1 }, { sheet: "账号" }),
        cell("c", 0, 0, "账号", "账号"),
      ]),
    );
    expect(list[0]?.items.map((item) => item.type)).toEqual(["props", "block", "block"]);
    expect(list[1]?.items.map((item) => item.type)).toEqual(["sheet-mark", "table"]);
    // 工作表标记不显示名称，查找不算它；单元格里的照算
    expect(findHits(list, "账号", CONTENT).map((hit) => hit.block)).toEqual(["c"]);
  });

  // REQ: PRV-001
  it("prv_001_sheet_marks_do_not_draw_empty_cards_and_hidden_sheets_are_flagged", () => {
    // 工作簿先列各表的标记，再列各表的内容：只有标记的段不画；隐藏的工作表标在标签上
    const mark = (id: string, sheet: string, hidden?: ContentBlock["hidden"]): ContentBlock => ({
      ...block(id, { type: "metadata", name: "sheet" }, { sheet }, sheet),
      hidden,
    });
    const blocks = [
      mark("m1", "甲"),
      mark("m2", "乙", "hidden_sheet"),
      block("t1", { type: "table", rows: 1, columns: 1 }, { sheet: "甲" }),
      { ...block("t3", { type: "table", rows: 1, columns: 1 }, { sheet: "丙" }), hidden: "very_hidden_sheet" },
    ];
    const list = present(sections(blocks));
    expect(list.filter(hasVisibleItems).map((section) => section.key.sheet)).toEqual(["甲", "丙"]);
    expect([...sheetHidden(blocks)]).toEqual([
      ["乙", "hidden_sheet"],
      ["丙", "very_hidden_sheet"],
    ]);
  });

  // REQ: PRV-001
  it("prv_001_outline_includes_markdown_headings_with_their_order_in_the_block", () => {
    const entries = outline(
      present(sections([para("a", {}, "# 概述\n正文\n## 范围"), para("b", {}, "正文 # 不是标题")]), {
        markdown: true,
      }),
    );
    expect(entries.map((entry) => [entry.block, entry.part, entry.depth, entry.text])).toEqual([
      ["a", 0, 0, "概述"],
      ["a", 1, 1, "范围"],
    ]);
  });

  it("工作表的列名", () => {
    expect([0, 1, 25, 26, 27, 51, 52, 701, 702].map(columnName)).toEqual([
      "A", "B", "Z", "AA", "AB", "AZ", "BA", "ZZ", "AAA",
    ]);
  });

  it("位置说明的组成部分", () => {
    expect(locatorPieces({ page: 3, line_start: 4, line_end: 6, cell: "B2" })).toEqual([
      { kind: "page", number: 3 },
      { kind: "lines", start: 4, end: 6 },
      { kind: "cell", text: "B2" },
    ]);
    expect(locatorPieces({ slide: 2, line_start: 5, line_end: 5, record: 9 })).toEqual([
      { kind: "slide", number: 2 },
      { kind: "line", number: 5 },
      { kind: "record", number: 9 },
    ]);
    expect(locatorPieces({})).toEqual([]);
  });
});

describe("文档内查找（PRV-001、PRV-002）", () => {
  it("不分大小写，下标落在原文上", () => {
    expect(plainMatches("Password=pass; PASS", "pass")).toEqual([
      [0, 4],
      [9, 13],
      [15, 19],
    ]);
    expect(plainMatches("aaaa", "aa")).toEqual([
      [0, 2],
      [2, 4],
    ]);
    expect(plainMatches("abc", "")).toEqual([]);
    // 转小写会变长的字符（İ → i̇）：退回逐字比较，下标仍对得上原文
    const text = "İstanbul istanbul";
    const hits = plainMatches(text, "stanbul");
    expect(hits.map(([start, end]) => text.slice(start, end))).toEqual(["stanbul", "stanbul"]);
  });

  // REQ: PRV-002
  it("prv_002_find_does_not_match_across_escaped_control_characters", () => {
    // 零宽字符把 pass 和 word 隔开：显示成 pass\u{200B}word，查 password 找不到，查 word 找得到
    expect(countMatches("pass​word", "password", CONTENT)).toBe(0);
    expect(countMatches("pass​word", "word", CONTENT)).toBe(1);
    // 换行与制表符照常显示，不算转义
    expect(countMatches("a\tb\na\tb", "a\tb", CONTENT)).toBe(2);
  });

  // REQ: PRV-001
  it("prv_001_find_hits_follow_display_order_including_table_cells", () => {
    const list = sections([
      para("p1", {}, "密码 一处"),
      block("t", { type: "table", rows: 1, columns: 2 }, { sheet: "账号" }),
      cell("c1", 0, 0, "账号", "admin"),
      cell("c2", 0, 1, "账号", "密码：密码"),
    ]);
    expect(findHits(present(list), "密码", CONTENT)).toEqual([
      { section: 0, block: "p1", occurrence: 0 },
      { section: 1, block: "c2", occurrence: 0 },
      { section: 1, block: "c2", occurrence: 1 },
    ]);
    expect(findHits(present(list), "   ", CONTENT)).toEqual([]);
  });

  it("命中数有上限", () => {
    const list = sections([para("p", {}, "a".repeat(FIND_MAX_HITS + 10))]);
    expect(findHits(present(list), "a", CONTENT)).toHaveLength(FIND_MAX_HITS);
  });

  // REQ: PRV-001
  it("prv_001_find_counts_only_displayed_markdown_text", () => {
    // 标题的 # 号与链接的方括号不显示，也不算；链接地址显示，算
    const list = present(sections([para("p", {}, "# 口令 #\n见 [口令表](ftp://例子/口令)")]), { markdown: true });
    expect(findHits(list, "#", CONTENT)).toEqual([]);
    expect(findHits(list, "口令", CONTENT).map((hit) => hit.occurrence)).toEqual([0, 1, 2]);
    // 结构视图逐块原样：# 号照常算
    expect(findHits(present(sections([para("p", {}, "# 口令")]), { raw: true }), "#", CONTENT)).toHaveLength(1);
  });

  // REQ: PRV-002
  it("prv_002_tooltip_text_escapes_control_characters", () => {
    expect(escapedText("B‮2", CONTENT)).toBe("B\\u{202E}2");
  });
});

describe("kvKeyWidth", () => {
  const kv = (id: string, key: string): ReadingItem => ({ type: "block", block: block(id, { type: "key_value", key }), md: null });

  it("gives one key column per section, sized by the widest key (CJK counts double)", () => {
    expect(kvKeyWidth([kv("a", "host"), kv("b", "数据库地址"), { type: "block", block: para("p"), md: null }])).toBe(5.5);
    expect(kvKeyWidth([kv("a", "ab")])).toBe(1.7);
  });

  it("has no width without key-value blocks and caps very long keys", () => {
    expect(kvKeyWidth([{ type: "block", block: para("p"), md: null }])).toBeNull();
    expect(kvKeyWidth([kv("a", "x".repeat(200))])).toBe(KV_KEY_MAX_EM);
  });
});
