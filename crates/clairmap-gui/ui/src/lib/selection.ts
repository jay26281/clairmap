// 阅读器里“选中文字问模型”（gui.md 第 6.18 节，command-api.md 第 17 节）：把选区换成原字段里的 UTF-8 字节区间。
//
// 阅读视图显示的文字与块的原文可能不完全一样（Markdown 的标记、表格的排版），所以不按显示位置推算偏移：
// 先数选中的这段文字在本块显示文字里是第几次出现（只数选区之前的），再在原文里找同一次出现，换成字节区间。
// 找不到（选区跨过了格式标记或换行规整）就不提交，让用户换一段。
// 只把锚点交给核心（块、代次、字节区间），选中的原文不经参数传出；界面只拿它在“关于”标签里给用户看一眼。

/** 选区的上限（command-api.md 第 17 节）：原字段里至多 1024 字节。 */
export const SELECTION_MAX_BYTES = 1024;

const encoder = new TextEncoder();

export function utf8Length(text: string): number {
  return encoder.encode(text).length;
}

/** `needle` 在 `haystack` 里不重叠地出现了几次。 */
export function countOccurrences(haystack: string, needle: string): number {
  if (needle === "") {
    return 0;
  }
  let count = 0;
  for (let at = haystack.indexOf(needle); at !== -1; at = haystack.indexOf(needle, at + needle.length)) {
    count += 1;
  }
  return count;
}

export type SelectionAnchor =
  | { ok: true; start: number; end: number; bytes: number }
  | { ok: false; reason: "empty" | "not_found" | "too_long"; bytes?: number };

/**
 * 选区 → 原字段的字节区间。`displayedBefore` 是本块显示文字里选区之前的部分，`selected` 是选中的文字，`raw` 是块的原文。
 * 选中的文字去掉首尾空白后再找（拖选常带上换行）。超过 `SELECTION_MAX_BYTES` 时给 too_long。
 */
export function selectionAnchor(raw: string, displayedBefore: string, selected: string): SelectionAnchor {
  const trimmed = selected.trim();
  if (trimmed === "") {
    return { ok: false, reason: "empty" };
  }
  const occurrence = countOccurrences(displayedBefore + selected.slice(0, selected.indexOf(trimmed)), trimmed);
  let at = -1;
  for (let index = 0, from = 0; index <= occurrence; index += 1) {
    at = raw.indexOf(trimmed, from);
    if (at === -1) {
      break;
    }
    from = at + trimmed.length;
  }
  let endAt = at === -1 ? -1 : at + trimmed.length;
  if (at === -1) {
    // 多行选区跨过了原文里不显示的标记（列表的“- [ ] ”、引用的“> ”等）：按行依次找，
    // 区间从第一行的起点到最后一行的终点（中间的标记是原文的一部分，一并算在区间里）。
    const lines = trimmed.split(/\r?\n/).map((line) => line.trim()).filter((line) => line !== "");
    const first = lines[0];
    if (lines.length < 2 || first === undefined) {
      return { ok: false, reason: "not_found" };
    }
    const occurrenceOfFirst = countOccurrences(displayedBefore, first);
    let from = 0;
    for (let index = 0; index <= occurrenceOfFirst; index += 1) {
      at = raw.indexOf(first, from);
      if (at === -1) {
        return { ok: false, reason: "not_found" };
      }
      from = at + first.length;
    }
    endAt = from;
    for (const line of lines.slice(1)) {
      const next = raw.indexOf(line, endAt);
      if (next === -1) {
        return { ok: false, reason: "not_found" };
      }
      endAt = next + line.length;
    }
  }
  const start = utf8Length(raw.slice(0, at));
  const bytes = utf8Length(raw.slice(at, endAt));
  if (bytes > SELECTION_MAX_BYTES) {
    return { ok: false, reason: "too_long", bytes };
  }
  return { ok: true, start, end: start + bytes, bytes };
}

/** “关于”标签里给用户看的选区开头（只在界面上显示，经 SafeText）。 */
export function selectionPreview(selected: string, max = 16): string {
  const chars = [...selected.replace(/\s+/g, " ").trim()];
  return chars.length > max ? `${chars.slice(0, max).join("")}…` : chars.join("");
}
