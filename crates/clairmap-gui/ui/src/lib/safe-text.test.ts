import { describe, expect, it } from "vitest";

import { escapeOf, inRanges, plainText, segments, type Range } from "./safe-text";

// 测试用的区间表：真实的表由 Rust 一侧给出（crates/clairmap-gui/src/display.rs 有它自己的测试）。
const NAMES: Range[] = [
  [0x00, 0x1f],
  [0x7f, 0x9f],
  [0x200b, 0x200f],
  [0x202a, 0x202e],
  [0x2066, 0x206f],
  [0xfeff, 0xfeff],
];
const CONTENT: Range[] = [
  [0x00, 0x08],
  [0x0b, 0x1f],
  [0x7f, 0x9f],
  [0x200b, 0x200f],
  [0x202a, 0x202e],
  [0xe0020, 0xe007f],
];

describe("显示安全的文本切分", () => {
  // REQ: PRV-002
  it("prv_002_bidi_override_in_a_file_name_is_shown_as_an_escape", () => {
    expect(segments("evil\u202Etxt.exe", NAMES)).toEqual([
      { text: "evil", escaped: false },
      { text: "\\u{202E}", escaped: true },
      { text: "txt.exe", escaped: false },
    ]);
  });

  // REQ: PRV-002
  it("prv_002_zero_width_and_control_bytes_are_visible", () => {
    const parts = segments("a\u200Bb\u001B[31mc", NAMES);
    expect(parts.filter((part) => part.escaped).map((part) => part.text)).toEqual([
      "\\u{200B}",
      "\\x1B",
    ]);
    expect(parts.filter((part) => !part.escaped).map((part) => part.text).join("")).toBe(
      "ab[31mc",
    );
  });

  // REQ: PRV-002
  it("prv_002_markup_and_script_stay_plain_text", () => {
    const text = '<img src=x onerror=alert(1)><script>alert(1)</script>';
    expect(segments(text, CONTENT)).toEqual([{ text, escaped: false }]);
  });

  // REQ: PRV-002
  it("prv_002_content_keeps_line_breaks_and_tabs", () => {
    expect(segments("第一行\n\t第二行\r", CONTENT)).toEqual([
      { text: "第一行\n\t第二行", escaped: false },
      { text: "\\x0D", escaped: true },
    ]);
  });

  // REQ: PRV-002
  it("prv_002_tag_characters_and_lone_surrogates_are_escaped", () => {
    expect(segments("x\u{E0041}y", CONTENT).map((part) => part.text)).toEqual([
      "x",
      "\\u{E0041}",
      "y",
    ]);
    expect(segments("a\uD800b", CONTENT).map((part) => part.text)).toEqual(["a", "\\u{D800}", "b"]);
  });

  it("普通文字原样成一段，空文本没有片段", () => {
    expect(segments("临澜科技 2026 年报 😀", NAMES)).toEqual([
      { text: "临澜科技 2026 年报 😀", escaped: false },
    ]);
    expect(segments("", NAMES)).toEqual([]);
  });

  it("区间查找与转义写法", () => {
    expect(inRanges(0x202e, NAMES)).toBe(true);
    expect(inRanges(0x2029, NAMES)).toBe(false);
    expect(inRanges(0x41, [])).toBe(false);
    expect(escapeOf(0x1b)).toBe("\\x1B");
    expect(escapeOf(0x00)).toBe("\\x00");
    expect(escapeOf(0x202e)).toBe("\\u{202E}");
  });
});

describe("画布上的纯文本标签", () => {
  it("keeps markup literal and turns bidi and zero-width characters into visible escapes", () => {
    expect(plainText("<b>粗体</b>", NAMES)).toBe("<b>粗体</b>");
    expect(plainText("invoice\u202Etxt.exe", NAMES)).toBe("invoice\\u{202E}txt.exe");
    expect(plainText("a\u200Bb", NAMES)).toBe("a\\u{200B}b");
  });
});

describe("内容块里的 Windows 换行", () => {
  it("CRLF 的 CR 不显示，单独的 CR 仍是转义", async () => {
    const { contentText, segments } = await import("./safe-text");
    expect(contentText("第一行\r\n第二行\r\n")).toBe("第一行\n第二行\n");
    expect(contentText("无换行")).toBe("无换行");
    const parts = segments(contentText("a\rb\r\nc"), [[0x0d, 0x0d]]);
    expect(parts.filter((part) => part.escaped).map((part) => part.text)).toEqual(["\\x0D"]);
    expect(parts.map((part) => part.text).join("")).toBe("a\\x0Db\nc");
  });
});
