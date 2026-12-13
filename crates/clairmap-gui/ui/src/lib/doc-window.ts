// 阅读器的块窗口（PRV-004，gui.md 第 6.5 节“大文档”）：大文档不一次读完，只在内存里留一段连续的块、只渲染这一段。
//
// - 打开时从第 0 块读起，读满初始窗口即停；滚到窗口底部（或顶部）时向后（向前）读一页，超出上限的另一头丢掉，
//   所以内存与渲染的块数都有上界，与文档多大无关。
// - 跳到某一块（检索命中、证据、引用、选区锚点）时，块在窗口外就直接读它附近的一段，不先读完前面的块；
//   只知道块 ID 时先经 `doc locate` 取到块序。
// 这里只算窗口，不取数、不碰页面。

/** 窗口里至多留多少块，以及至多多少字（内存与渲染的上界：块的大小差得很多，日志的一块可能有几十行，所以两样都限）。 */
export const WINDOW_MAX = 3000;
export const WINDOW_CHARS = 1_500_000;
/** 一页大约读多少字：按窗口里已有块的平均大小换成块数。 */
export const PAGE_CHARS = 500_000;
/** 向前或向后一次读多少块。核心每读一次的固定开销大（整份资料的元数据），所以一页取得大一些。 */
export const PAGE = 1000;
/** 打开时先读多少块（尽快显示），再补到多少块为止。 */
export const FIRST = 200;
export const INITIAL = 1000;

export interface BlockWindow<B> {
  /** 窗口第一块的块序（doc.show 的 offset）。 */
  start: number;
  blocks: B[];
}

/** 在窗口末尾接上一页，超出上限时从头上丢；返回新窗口与丢掉的块数。 */
export function appendPage<B>(
  window: BlockWindow<B>,
  page: B[],
  max = WINDOW_MAX,
  size: (block: B) => number = () => 0,
  maxChars = WINDOW_CHARS,
): { window: BlockWindow<B>; dropped: number } {
  const joined = [...window.blocks, ...page];
  let dropped = Math.max(0, joined.length - max);
  // 字数超了也从头上丢，但至少留下新读的这一页
  let chars = joined.slice(dropped).reduce((sum, block) => sum + size(block), 0);
  while (chars > maxChars && dropped < joined.length - page.length) {
    chars -= size(joined[dropped] as B);
    dropped += 1;
  }
  return { window: { start: window.start + dropped, blocks: joined.slice(dropped) }, dropped };
}

/** 在窗口开头接上一页（这一页紧挨在窗口之前），超出上限时从尾上丢；返回新窗口与丢掉的块数。 */
export function prependPage<B>(
  window: BlockWindow<B>,
  page: B[],
  max = WINDOW_MAX,
  size: (block: B) => number = () => 0,
  maxChars = WINDOW_CHARS,
): { window: BlockWindow<B>; dropped: number } {
  const joined = [...page, ...window.blocks];
  let dropped = Math.max(0, joined.length - max);
  let chars = joined.slice(0, joined.length - dropped).reduce((sum, block) => sum + size(block), 0);
  while (chars > maxChars && dropped < joined.length - page.length) {
    chars -= size(joined[joined.length - 1 - dropped] as B);
    dropped += 1;
  }
  return { window: { start: window.start - page.length, blocks: joined.slice(0, joined.length - dropped) }, dropped };
}

/** 一页读多少块：按已有块的平均字数把一页控制在约 PAGE_CHARS 字，介于 20 与 PAGE 之间；还没有块时用 PAGE。 */
export function pageSize(sizes: readonly number[], chars = PAGE_CHARS, most = PAGE): number {
  if (sizes.length === 0) {
    return most;
  }
  const average = sizes.reduce((sum, value) => sum + value, 0) / sizes.length;
  return Math.max(20, Math.min(most, Math.floor(chars / Math.max(1, average))));
}

/** 窗口之后还有多少块、下一页从哪里读。没有了时为 null。 */
export function nextPage(window: BlockWindow<unknown>, total: number, size = PAGE): { offset: number; limit: number } | null {
  const offset = window.start + window.blocks.length;
  return offset < total ? { offset, limit: Math.min(size, total - offset) } : null;
}

/** 窗口之前的上一页从哪里读、读多少（紧挨着窗口）。已经在开头时为 null。 */
export function previousPage(window: BlockWindow<unknown>, size = PAGE): { offset: number; limit: number } | null {
  if (window.start <= 0) {
    return null;
  }
  const offset = Math.max(0, window.start - size);
  return { offset, limit: window.start - offset };
}

/** 块序在不在窗口里。 */
export function contains(window: BlockWindow<unknown>, seq: number): boolean {
  return seq >= window.start && seq < window.start + window.blocks.length;
}

/** 跳到块序 `seq`：读它前后各约一页（开头与末尾处收在文档范围内）。 */
export function around(seq: number, total: number, size = PAGE): { offset: number; limit: number } {
  const span = Math.min(total, size * 2);
  const offset = Math.max(0, Math.min(seq - Math.floor(size / 2), total - span));
  return { offset, limit: span };
}
