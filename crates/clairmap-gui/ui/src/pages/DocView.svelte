<script lang="ts">
  // 文档预览（PRV-001、PRV-002）：把解析出来的内容块排给人看。两种视图共用同一份内容：
  // - 阅读视图（缺省，用户 2026-12-06 选定）：按文档的样子排版——标题分级、段落成段、页与幻灯片成卡片、工作表用底部标签切换，
  //   旁边有目录，Ctrl+F 在本文档里查找；
  // - 结构视图：逐块列出类型与位置，和命令行 doc show 一致。
  // 所有文字都经 SafeText 以文本节点显示；原文件不在界面里打开，图片与外部资源一概不加载。
  // 内容分批读取：先读一小批尽快显示，其余在后台接着读，读到上限为止。
  // 提及叠加层（G2，第 6.5 节）：用 CSS 自定义高亮给提及所在的文字上样式，不改动页面的 DOM；点高亮的文字在检视器里看这一处。
  import { pump, type Direction, type Extended, type Geometry } from "../lib/doc-pump";
  import { PREVIEW, readOrder } from "../lib/read-order";
  import { around, appendPage, contains, FIRST, INITIAL, nextPage, PAGE_CHARS, pageSize, prependPage, previousPage, WINDOW_MAX } from "../lib/doc-window";
  import { onDestroy, tick, untrack } from "svelte";
  import type { ContentBlock, DocDetail } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import ReadingBlock from "../lib/components/ReadingBlock.svelte";
  import ReadingTable from "../lib/components/ReadingTable.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import StructureView from "../lib/components/StructureView.svelte";
  import { layout, type GroupKey } from "../lib/doc-layout";
  import { sourceTime } from "../lib/doc-notes";
  import { bytesText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import {
    FIND_MAX_HITS,
    findHits,
    hasVisibleItems,
    sheetHidden,
    kvKeyWidth,
    outline,
    present,
    sectionsOfSheet,
    sections,
    sheetNames,
    type FindHit,
    type OutlineEntry,
  } from "../lib/reading";
  import { displaySpan, displayValue, spanIndices } from "../lib/mention-marks";
  import { inFocus, mentions, setFocus } from "../lib/mentions.svelte";
  import { charSpanToBytes } from "../lib/llm";
  import { app, available, call, callUrgent, currentRules, navigate, setInspectorOpen, withProject, type DocTarget } from "../lib/state.svelte";
  import { askWith, qaReady } from "../lib/qa-state.svelte";
  import { SELECTION_MAX_BYTES, selectionAnchor, selectionPreview, utf8Length } from "../lib/selection";
  import { CHECK_INTERVAL_MS, docFingerprint } from "../lib/doc-change";
  import type { DocLocate } from "../lib/commands";
  import { pushNotice } from "../lib/state.svelte";

  // 资料页的详情区（gui.md 第 6.4、6.5 节）：`onClose` 给了时（窄窗口里详情盖住列表）显示“返回列表”。
  // `at` 给了时（从检索结果打开，G3）：读到那一块后打开查找条、填上检索词，跳到那一块里的匹配。
  let { id, onClose, at, onReload }: { id: string; onClose?: () => void; at?: DocTarget; onReload?: () => void } = $props();

  // 块窗口（PRV-004，lib/doc-window.ts）：内存里只留一段连续的块、只渲染这一段；滚到边上再读一页，跳转时直接读目标附近。

  let detail = $state<DocDetail | null>(null);
  let blocks = $state.raw<ContentBlock[]>([]);
  let total = $state(0);
  let generation = 0;
  /** 窗口第一块的块序（doc.show 的 offset）。 */
  let winStart = $state(0);
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);
  let loading = $state(false);
  let loadingMore = $state(false);
  let alive = true;

  let view = $state<"reading" | "structure">("reading");
  let showOutline = $state(true);
  let activeSheet = $state<string | null>(null);

  let findOpen = $state(false);
  let query = $state("");
  let applied = $state("");
  let current = $state(-1);
  let findInput = $state<HTMLInputElement | null>(null);
  let content = $state<HTMLElement | null>(null);
  let root = $state<HTMLElement | null>(null);
  let showInfo = $state(false);
  let showProps = $state(false);
  let findTimer: ReturnType<typeof setTimeout> | null = null;

  // 文档的解析状态（待解析、已解析、失败……）；parse.state 说的是这一代结果是不是最新的，是另一回事。
  // doc.show 的 document 不一定带 parse_status（那是 doc.list 算出来的）；没有时用最新一代的任务状态，两者的取值与文案各是一套。
  const status = $derived(detail?.document.parse_status ?? detail?.parse?.task_state ?? "none");
  const statusText = $derived(
    detail?.document.parse_status
      ? label("parse.state", detail.document.parse_status)
      : detail?.parse
        ? label("task", detail.parse.task_state)
        : label("parse.state", "none"),
  );

  const allSections = $derived(sections(blocks));
  // Markdown 文档的段落块按 Markdown 排（标题、列表、代码、表格），其余格式照块的类型排
  const markdown = $derived(detail?.parse?.detected === "md");
  const readingSections = $derived(present(allSections, { markdown }));
  const items = $derived(view === "structure" ? layout(blocks) : []);
  const sheets = $derived(sheetNames(allSections));
  const sheet = $derived(
    activeSheet !== null && sheets.includes(activeSheet) ? activeSheet : (sheets[0] ?? null),
  );
  // 文档开头的属性（作者、创建时间……）不占正文，收在标题下“文档属性”里：
  // - 开头连续的属性块（收成 props 的那一组）；
  // - 后面还有页、工作表、幻灯片时，它们之前全是属性与键值的那一段也算（文档级的信息，如 OFD 的入口）。
  //   没有分组的文档（配置文件等）里键值就是正文，不挪。
  const leadProps = $derived.by((): { blocks: ContentBlock[]; drop: number } | null => {
    // 窗口不从第 0 块开始时，开头那一段不是文档的开头，不当文档属性挪。
    if (winStart !== 0) {
      return null;
    }
    const first = readingSections[0];
    if (first === undefined || hasGroup(first.key)) {
      return null;
    }
    const infoOnly =
      readingSections.length > 1 &&
      first.items.every(
        (item) =>
          item.type === "props" ||
          (item.type === "block" && (item.block.kind.type === "metadata" || item.block.kind.type === "key_value")),
      );
    if (infoOnly) {
      return {
        blocks: first.items.flatMap((item) =>
          item.type === "props" ? item.blocks : item.type === "block" ? [item.block] : [],
        ),
        drop: first.items.length,
      };
    }
    const item = first.items[0];
    return item?.type === "props" ? { blocks: item.blocks, drop: 1 } : null;
  });
  const bodySections = $derived(
    leadProps === null
      ? readingSections
      : readingSections.map((section, position) =>
          position === 0 ? { ...section, items: section.items.slice(leadProps.drop) } : section,
        ),
  );
  const shown = $derived(sectionsOfSheet(bodySections, sheet).filter(hasVisibleItems));
  // 隐藏的工作表在标签上标出来（工作表标记或表格带 hidden）
  const hiddenSheets = $derived(sheetHidden(blocks));
  const toc = $derived(outline(readingSections));
  const outlineVisible = $derived(view === "reading" && showOutline && toc.length >= 2);
  const find = $derived(findOpen ? applied : "");
  // 查找按当前视图显示的文字数：结构视图逐块原样，阅读视图按排好的样子
  const hits = $derived<FindHit[]>(
    find === ""
      ? []
      : findHits(
          view === "structure" ? present(allSections, { raw: true }) : readingSections,
          find,
          currentRules().content,
        ),
  );
  /** 文档没有全部在窗口里（只在内存里留一段）。 */
  const partial = $derived(total > blocks.length);

  // —— 提及叠加层 ——
  const highlightSupported =
    typeof CSS !== "undefined" && "highlights" in CSS && typeof Highlight !== "undefined";
  const HL_ALL = "cm-mention";
  const HL_FOCUS = "cm-mention-focus";
  const HL_CURRENT = "cm-mention-current";
  /** 从证据或引用跳进来时钉住的原文：与选区、提及都不同的样式，几秒后变淡再消失，用户开始选文字时立即清掉。 */
  const HL_PIN = "cm-evidence";
  const HL_PIN_FADING = "cm-evidence-fading";
  const PIN_SHOW_MS = 3000;
  const PIN_FADE_MS = 1500;
  let pinFading = $state(false);
  let pinTimers: ReturnType<typeof setTimeout>[] = [];

  function clearPinTimers(): void {
    for (const timer of pinTimers) {
      clearTimeout(timer);
    }
    pinTimers = [];
  }

  /** 钉住之后：先正常显示，再变淡，最后清掉。 */
  function schedulePinFade(): void {
    clearPinTimers();
    pinFading = false;
    pinTimers = [
      setTimeout(() => (pinFading = true), PIN_SHOW_MS),
      setTimeout(() => {
        pinned = [];
        pinFading = false;
      }, PIN_SHOW_MS + PIN_FADE_MS),
    ];
  }

  /** 用户开始选文字：钉住的高亮立即清掉，免得和选区混在一起。 */
  function onSelectStart(): void {
    if (pinned.length > 0) {
      clearPinTimers();
      pinned = [];
      pinFading = false;
    }
  }
  /** 从实体、关系的证据打开时钉住的区间（G4），与提及叠加层的“当前一处”同样上色。 */
  let pinned = $state.raw<{ block_id: string; span: { start: number; end: number } }[]>([]);
  let pinnedRanges: Range[] = [];
  let painted: { id: string; range: Range }[] = [];
  const blockById = $derived(new Map(blocks.map((block, index) => [block.id, { block, index }])));
  const overlayOn = $derived(mentions.overlay && mentions.doc === id && mentions.rows.length > 0);

  /** 在元素的文字里找到 needle 的第 occurrence 处，返回对应的区间。 */
  /** 块原文里的区间 [start, end)（UTF-16 下标）在页面上的 Range；跨过行首不显示的标记时按行对上（displaySpan）。 */
  function rangeIn(host: Element, raw: string, rawStart: number, rawEnd: number): Range | null {
    const walker = document.createTreeWalker(host, NodeFilter.SHOW_TEXT);
    const nodes: Text[] = [];
    const starts: number[] = [];
    let flat = "";
    for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
      nodes.push(node as Text);
      starts.push(flat.length);
      flat += node.textContent ?? "";
    }
    const span = displaySpan(raw, rawStart, rawEnd, flat);
    if (!span) {
      return null;
    }
    const [at, stop] = span;
    const locate = (position: number, end: boolean): [Text, number] | null => {
      for (let index = 0; index < nodes.length; index += 1) {
        const node = nodes[index];
        const start = starts[index] ?? 0;
        const length = node?.textContent?.length ?? 0;
        if (node && (end ? position <= start + length : position < start + length)) {
          return [node, position - start];
        }
      }
      return null;
    };
    const from = locate(at, false);
    const to = locate(stop, true);
    if (!from || !to) {
      return null;
    }
    const range = document.createRange();
    range.setStart(from[0], from[1]);
    range.setEnd(to[0], to[1]);
    return range;
  }

  /** 焦点里的提及，按在文档里的先后排。 */
  const focused = $derived(
    mentions.rows
      .filter((row) => inFocus(row, mentions.focus, displayValue) && mentions.located[row.id])
      .map((row) => ({ row, loc: mentions.located[row.id]! }))
      .sort(
        (a, b) =>
          (blockById.get(a.loc.block_id)?.index ?? 0) - (blockById.get(b.loc.block_id)?.index ?? 0) ||
          a.loc.span.start - b.loc.span.start,
      ),
  );
  const focusTarget = $derived(focused.length > 0 ? focused[mentions.step % focused.length] : undefined);
  const focusKey = $derived(focusTarget ? `${focusTarget.row.id}:${mentions.step}` : "");

  function paint(): void {
    if (!highlightSupported) {
      return;
    }
    const all: Range[] = [];
    const inFocusRanges: Range[] = [];
    const currentRanges: Range[] = [];
    const placed: { id: string; range: Range }[] = [];
    if (overlayOn && root) {
      const rows = new Map(mentions.rows.map((row) => [row.id, row]));
      for (const [mid, loc] of Object.entries(mentions.located)) {
        const row = rows.get(mid);
        if (!row) {
          continue;
        }
        const hot = inFocus(row, mentions.focus, displayValue);
        for (const piece of [{ block_id: loc.block_id, span: loc.span }, ...(loc.parts ?? [])]) {
          const block = blockById.get(piece.block_id)?.block;
          const host = root.querySelector(`[data-block="${CSS.escape(piece.block_id)}"]`);
          const indices = block ? spanIndices(block.text, piece.span) : null;
          if (!block || !host || !indices) {
            continue;
          }
          const range = rangeIn(host, block.text, indices[0], indices[1]);
          if (!range) {
            continue;
          }
          all.push(range);
          placed.push({ id: mid, range });
          if (hot) {
            inFocusRanges.push(range);
          }
          if (focusTarget?.row.id === mid) {
            currentRanges.push(range);
          }
        }
      }
    }
    const pins: Range[] = [];
    if (root) {
      for (const piece of pinned) {
        const block = blockById.get(piece.block_id)?.block;
        const host = root.querySelector(`[data-block="${CSS.escape(piece.block_id)}"]`);
        const indices = block ? spanIndices(block.text, piece.span) : null;
        if (!block || !host || !indices) {
          continue;
        }
        const range = rangeIn(host, block.text, indices[0], indices[1]);
        if (range) {
          pins.push(range);
        }
      }
    }
    pinnedRanges = pins;
    CSS.highlights.set(HL_ALL, new Highlight(...all));
    CSS.highlights.set(HL_FOCUS, new Highlight(...inFocusRanges));
    CSS.highlights.set(HL_CURRENT, new Highlight(...currentRanges));
    CSS.highlights.set(HL_PIN, new Highlight(...(pinFading ? [] : pins)));
    CSS.highlights.set(HL_PIN_FADING, new Highlight(...(pinFading ? pins : [])));
    painted = placed;
  }

  // 内容、视图、工作表、查找与提及任何一样变了都重画（等页面更新完再画）。
  $effect(() => {
    void [shown, view, sheet, find, blocks, pinned, pinFading, mentions.located, mentions.rows, mentions.focus, mentions.step, overlayOn, focusTarget];
    void tick().then(paint);
  });

  // 焦点或“下一处”变了：需要时先切到所在的工作表，再滚过去。
  $effect(() => {
    // 只跟踪“跳到哪一处”（字符串，值相同不会重跑）；后台取位置时焦点集合会变，但不该反复滚动。
    const key = focusKey;
    const target = untrack(() => focusTarget);
    if (key === "" || !target) {
      return;
    }
    if (untrack(() => !blockById.has(target.loc.block_id) && partial)) {
      // 这一处提及不在窗口里：先读它附近的一段，读到后焦点照常滚过去（focusKey 不变，所以在这里接着做）。
      void untrack(() => seqOfBlock(target.loc.block_id, generation)).then(async (seq) => {
        if (seq !== null && (await loadWindow(seq))) {
          await tick();
          scrollToMention(target.row.id);
        }
      });
      return;
    }
    untrack(() => {
      const sheetOf = blockById.get(target.loc.block_id)?.block.locator.sheet ?? null;
      if (view === "reading" && sheetOf !== null && sheetOf !== sheet) {
        activeSheet = sheetOf;
      }
    });
    void tick().then(() => scrollToMention(target.row.id));
  });

  /** 滚到某一处提及（已画在页面上的）。 */
  function scrollToMention(mention: string): void {
    paint();
    const hit = painted.find((entry) => entry.id === mention);
    const element = hit?.range.startContainer.parentElement;
    element?.closest("td, th")?.classList.add("expanded");
    const folded = element?.closest("details");
    if (folded instanceof HTMLDetailsElement) {
      folded.open = true;
    }
    element?.scrollIntoView({ block: "center" });
  }

  /** 点在高亮的文字上：在检视器里看这一处提及。拖选文字时不算。 */
  function onContentClick(event: MouseEvent): void {
    if (painted.length === 0 || (window.getSelection()?.toString() ?? "") !== "") {
      return;
    }
    let node: Node | null = null;
    let offset = 0;
    const position = document.caretPositionFromPoint?.(event.clientX, event.clientY);
    if (position) {
      node = position.offsetNode;
      offset = position.offset;
    } else {
      const range = document.caretRangeFromPoint?.(event.clientX, event.clientY);
      node = range?.startContainer ?? null;
      offset = range?.startOffset ?? 0;
    }
    if (node === null) {
      return;
    }
    const hit = painted.find((entry) => {
      try {
        return entry.range.isPointInRange(node, offset);
      } catch {
        return false;
      }
    });
    if (hit) {
      setFocus({ kind: "mention", id: hit.id });
      setInspectorOpen(true);
    }
  }

  function hasGroup(key: GroupKey): boolean {
    return key.member !== null || key.sheet !== null || key.slide !== null || key.page !== null;
  }

  async function loadFirst(): Promise<void> {
    loading = true;
    // 首屏正文先读（BUG-14）：排在名单后面，检视器、子件、提及的读取排在它后面；等的期间阅读器关了就不再发。
    const outcome = await readOrder.run(PREVIEW, () => alive, () =>
      callUrgent<DocDetail>("doc.show", withProject({ document: id, content: true, limit: FIRST, offset: 0 })),
    );
    if (!alive || outcome === null) {
      return;
    }
    if (outcome.data) {
      detail = outcome.data;
      winStart = 0;
      blocks = outcome.data.content?.blocks ?? [];
      total = outcome.data.content?.page.total ?? 0;
      generation = outcome.data.content?.generation ?? 0;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    loading = false;
    void fillInitial();
    // 记下打开时的指纹，窗口重新获得焦点时拿来比（资料在别处被改过就提示重新载入）。
    if (outcome.data) {
      void fingerprintNow().then((fingerprint) => {
        if (alive && typeof fingerprint === "string" && fingerprint !== "deleted") {
          baseline = fingerprint;
        }
      });
    }
  }

  // —— 资料在别处被改过（gui.md 第 13.22 节） ——
  let baseline: string | null = null;
  let changed = $state<"updated" | "deleted" | null>(null);
  let lastCheck = 0;

  /** 现在的指纹；资料已不存在时为 "deleted"，取不到时为 null。 */
  async function fingerprintNow(): Promise<string | null> {
    const shown = await call<DocDetail>("doc.show", withProject({ document: id }));
    if (!shown.data) {
      return shown.error?.code === "NOT_FOUND" ? "deleted" : null;
    }
    if (!alive) {
      // 阅读器已经关了：不再为“资料在别处被改过”去定位（BUG-10）。
      return null;
    }
    let epoch: { hlc: { wall_ms: number; counter: number }; client_id: string } | null = null;
    const first = blocks[0];
    if (first && available("doc.locate")) {
      const located = await call<DocLocate>("doc.locate", withProject({ document: id, block: first.id, generation, field: "text" }));
      epoch =
        located.data?.state === "exact" && located.data.location?.type === "block"
          ? (located.data.location.doc_epoch ?? null)
          : { hlc: { wall_ms: -1, counter: -1 }, client_id: "gone" };
    }
    return docFingerprint(shown.data, epoch);
  }

  async function checkChanged(): Promise<void> {
    const now = Date.now();
    if (baseline === null || changed !== null || loading || now - lastCheck < CHECK_INTERVAL_MS) {
      return;
    }
    lastCheck = now;
    const fingerprint = await fingerprintNow();
    if (!alive || fingerprint === null) {
      return;
    }
    if (fingerprint === "deleted") {
      changed = "deleted";
    } else if (fingerprint !== baseline) {
      changed = "updated";
    }
  }

  function onVisibility(): void {
    if (document.visibilityState === "visible") {
      void checkChanged();
    }
  }

  function reload(): void {
    if (onReload) {
      onReload();
      return;
    }
    changed = null;
    baseline = null;
    blocks = [];
    detail = null;
    void loadFirst();
  }

  /** 后台接着读，直到读完或到上限。中途解析结果换了一代（重新解析过），就从头再读。 */
  /** 一块在窗口里占多少字（文本与键值等字段的长度之和，估算即可）。 */
  function blockChars(block: ContentBlock): number {
    return block.text.length;
  }

  /** 打开时读满初始窗口（不读完整份文档）。 */
  async function fillInitial(): Promise<void> {
    while (alive && blocks.length < INITIAL && blocks.reduce((sum, block) => sum + blockChars(block), 0) < PAGE_CHARS && winStart + blocks.length < total) {
      if ((await extend("forward")) === "none") {
        break;
      }
    }
  }

  /** 读一页块：换了解析代时从头读（返回 null）。 */
  async function fetchBlocks(offset: number, limit: number): Promise<ContentBlock[] | null> {
    const outcome = await call<DocDetail>("doc.show", withProject({ document: id, content: true, limit, offset }));
    if (!alive) {
      return null;
    }
    const page = outcome.data?.content;
    if (!outcome.ok || !page) {
      error = outcome.error ?? null;
      return null;
    }
    total = page.page.total;
    if (page.generation !== generation) {
      // 解析换了代：块序变了，窗口从头读起。
      detail = outcome.data ?? detail;
      generation = page.generation;
      winStart = 0;
      blocks = [];
      void untrack(() => loadWindow(0));
      return null;
    }
    return page.blocks;
  }

  /**
   * 向后或向前读一页，超出窗口上限的另一头丢掉；保持视口里的那一块不跳。
   * 返回没读到、窗口变长了、还是窗口已满而滑了一页（另一头丢掉了一段）。
   */
  async function extend(direction: Direction): Promise<Extended> {
    if (loadingMore || loading) {
      return "none";
    }
    const window = { start: winStart, blocks };
    const size = pageSize(blocks.map(blockChars));
    const page = direction === "forward" ? nextPage(window, total, size) : previousPage(window, size);
    if (!page) {
      return "none";
    }
    loadingMore = true;
    const box = anchorBox();
    const anchor = captureAnchor(box);
    const got = await fetchBlocks(page.offset, page.limit);
    loadingMore = false;
    if (!got || got.length === 0) {
      return "none";
    }
    const next = direction === "forward" ? appendPage(window, got, WINDOW_MAX, blockChars) : prependPage(window, got, WINDOW_MAX, blockChars);
    winStart = next.window.start;
    blocks = next.window.blocks;
    await tick();
    restoreAnchor(anchor, box);
    return next.dropped > 0 ? "slid" : "grown";
  }

  /** 把窗口换成块序 `seq` 附近的一段（跳转用；不读前面的块）。返回是否读到了。 */
  async function loadWindow(seq: number): Promise<boolean> {
    if (contains({ start: winStart, blocks }, seq)) {
      return true;
    }
    const page = around(seq, Math.max(total, seq + 1), pageSize(blocks.map(blockChars)));
    loadingMore = true;
    const got = await fetchBlocks(page.offset, page.limit);
    loadingMore = false;
    if (!got) {
      return false;
    }
    winStart = page.offset;
    blocks = got;
    return true;
  }

  /**
   * 只知道块 ID 时（证据、引用、候选、关系的记录）：经 doc locate 取到块序。取不到时为 null；
   * 核心报错（如大文档定位超出单次读取预算）时记下 seekFailed，界面说“无法直接跳到”，不误报“原文已变”。
   */
  async function seqOfBlock(block: string, at: number): Promise<number | null> {
    if (!available("doc.locate")) {
      return null;
    }
    const located = await call<DocLocate>("doc.locate", withProject({ document: id, block, generation: at, field: "text" }));
    const location = located.data?.location;
    if (location?.type === "block" && typeof location.block_seq === "number") {
      seekFailed = false;
      return location.block_seq;
    }
    seekFailed = !located.ok;
    return null;
  }

  /** 块在窗口外、又取不到它的块序（核心报错）：不能直接跳过去。 */
  let seekFailed = $state(false);

  // —— 窗口的两头：滚近了就再读一页（PRV-004） ——
  let topEdge = $state<HTMLElement | null>(null);
  let bottomEdge = $state<HTMLElement | null>(null);

  /** 页面里真正滚动的那一层。 */
  function scroller(): HTMLElement | null {
    for (let element = root?.parentElement ?? null; element; element = element.parentElement) {
      const overflow = getComputedStyle(element).overflowY;
      if (overflow === "auto" || overflow === "scroll") {
        return element;
      }
    }
    return null;
  }

  /** 视口里第一块的位置，读了新的一页之后据此把它放回原处（窗口两头增删块时不跳）。`pane` 是用户在滚的那一层。 */
  function captureAnchor(pane: HTMLElement | null): { id: string; top: number } | null {
    const box = pane?.getBoundingClientRect();
    if (!root || !box) {
      return null;
    }
    for (const element of root.querySelectorAll<HTMLElement>("[data-block]")) {
      const rect = element.getBoundingClientRect();
      if (rect.bottom > box.top) {
        return { id: element.dataset.block ?? "", top: rect.top };
      }
    }
    return null;
  }

  /** 放回原处是程序自己滚的：记下滚到了哪里，这一次滚动事件不当成用户在滚（不然读一页又引出下一页）。 */
  let selfScroll: { pane: HTMLElement; top: number } | null = null;

  function restoreAnchor(anchor: { id: string; top: number } | null, pane: HTMLElement | null): void {
    const element = anchor && root?.querySelector<HTMLElement>(`[data-block="${CSS.escape(anchor.id)}"]`);
    if (pane && element && anchor) {
      const before = pane.scrollTop;
      pane.scrollTop += element.getBoundingClientRect().top - anchor.top;
      if (pane.scrollTop !== before) {
        selfScroll = { pane, top: pane.scrollTop };
      }
    }
  }

  // —— 续读（BUG-10）：只在用户滚动时检查两头，不自己循环 ——
  // 工作表放在限了高的内层滚动框里（`.r-sheet .r-table-wrap`），外层几乎不滚、两头的哨兵总在视口附近；
  // 旧写法只看外层，两头总是“近”，窗口就前后来回读个不停，“还在加载”永远不消失（试用反馈 23 号）。
  // 现在内层框也听，量“近不近”时看内层框离它自己的两头多远（lib/doc-pump.ts）。

  /** 用户最近在滚的那一层（内层表格框或外层页面）；读一页之后在这一层里保持视口不跳。 */
  let activePane: HTMLElement | null = null;

  function anchorBox(): HTMLElement | null {
    return activePane?.isConnected && root?.contains(activePane) ? activePane : scroller();
  }

  /** 阅读视图里真在滚的内层表格框：向后读看最后一个，向前读看第一个。 */
  function innerPane(direction: Direction): HTMLElement | null {
    if (!content || view !== "reading") {
      return null;
    }
    const panes = [...content.querySelectorAll<HTMLElement>(".r-sheet .r-table-wrap")].filter(
      (pane) => pane.scrollHeight > pane.clientHeight + 1,
    );
    return (direction === "forward" ? panes[panes.length - 1] : panes[0]) ?? null;
  }

  function rectOf(element: HTMLElement | null): { top: number; bottom: number } | null {
    if (!element) {
      return null;
    }
    const rect = element.getBoundingClientRect();
    return { top: rect.top, bottom: rect.bottom };
  }

  function measure(direction?: Direction): Geometry | null {
    const box = rectOf(scroller());
    if (!box) {
      return null;
    }
    const inner = direction ? innerPane(direction) : null;
    return {
      box,
      topEdge: rectOf(topEdge),
      bottomEdge: rectOf(bottomEdge),
      inner: inner ? { scrollTop: inner.scrollTop, scrollHeight: inner.scrollHeight, clientHeight: inner.clientHeight } : null,
    };
  }

  let pumping = false;
  async function check(prefer: Direction): Promise<void> {
    if (pumping) {
      return;
    }
    pumping = true;
    try {
      await pump({ measure, extend, alive: () => alive }, prefer);
    } finally {
      pumping = false;
    }
  }

  // 滚动时检查两头（节流到每帧一次）。外层页面与内层表格框都听：滚动事件不冒泡，在 root 上按捕获阶段听内层的。
  $effect(() => {
    const pane = root ? scroller() : null;
    const host = root;
    if (!pane || !host) {
      return;
    }
    let frame = 0;
    let prefer: Direction = "forward";
    const lastTop = new WeakMap<EventTarget, number>();
    const onScroll = (event: Event): void => {
      const target = event.target === document ? pane : event.target;
      if (!(target instanceof HTMLElement) || (target !== pane && !target.classList.contains("r-table-wrap"))) {
        return;
      }
      const top = target.scrollTop;
      const before = lastTop.get(target) ?? top;
      lastTop.set(target, top);
      if (selfScroll && selfScroll.pane === target && selfScroll.top === top) {
        selfScroll = null;
        return;
      }
      activePane = target;
      if (top !== before) {
        prefer = top > before ? "forward" : "backward";
      }
      if (frame === 0) {
        frame = requestAnimationFrame(() => {
          frame = 0;
          void check(prefer);
        });
      }
    };
    pane.addEventListener("scroll", onScroll, { passive: true });
    host.addEventListener("scroll", onScroll, { passive: true, capture: true });
    return () => {
      pane.removeEventListener("scroll", onScroll);
      host.removeEventListener("scroll", onScroll, { capture: true });
      cancelAnimationFrame(frame);
    };
  });

  function setView(next: "reading" | "structure"): void {
    view = next;
    if (find !== "") {
      void tick().then(() => goTo(Math.max(current, 0)));
    }
  }

  async function openFind(): Promise<void> {
    findOpen = true;
    await tick();
    findInput?.focus();
    findInput?.select();
  }

  function closeFind(): void {
    findOpen = false;
    current = -1;
  }

  /** 输入停顿一下再找，免得每敲一个字就把整篇重排一遍。 */
  function onQueryInput(): void {
    if (findTimer !== null) {
      clearTimeout(findTimer);
    }
    findTimer = setTimeout(() => {
      findTimer = null;
      void applyQuery();
    }, 200);
  }

  async function applyQuery(): Promise<void> {
    if (findTimer !== null) {
      clearTimeout(findTimer);
      findTimer = null;
    }
    if (applied === query) {
      return;
    }
    applied = query;
    current = -1;
    await tick();
    if (hits.length > 0) {
      await goTo(0);
    }
  }

  /** 跳到第 index 处匹配：需要时先切到它所在的工作表，再滚过去并标成“当前”。 */
  async function goTo(index: number): Promise<void> {
    if (hits.length === 0) {
      current = -1;
      return;
    }
    current = ((index % hits.length) + hits.length) % hits.length;
    const hit = hits[current];
    if (hit === undefined) {
      return;
    }
    const section = allSections[hit.section];
    if (view === "reading" && section && section.key.sheet !== null && section.key.sheet !== sheet) {
      activeSheet = section.key.sheet;
    }
    await tick();
    for (const mark of root?.querySelectorAll("mark.find.current") ?? []) {
      mark.classList.remove("current");
    }
    // 标题下的“文档属性”也在查找范围里（排在正文之前），所以在整页里找
    const host = root?.querySelector(`[data-block="${CSS.escape(hit.block)}"]`);
    const mark = host?.querySelectorAll("mark.find")[hit.occurrence];
    if (mark) {
      mark.classList.add("current");
      mark.closest("td, th")?.classList.add("expanded");
      // 收起的属性里的匹配：先展开
      const folded = mark.closest("details");
      if (folded instanceof HTMLDetailsElement) {
        folded.open = true;
      }
      if (mark.closest("[data-panel='props']") !== null && !showProps) {
        showProps = true;
        await tick();
      }
      mark.scrollIntoView({ block: "center" });
    }
  }

  async function step(delta: number): Promise<void> {
    if (applied !== query) {
      await applyQuery();
      return;
    }
    await goTo(current < 0 ? (delta > 0 ? 0 : -1) : current + delta);
  }

  function onFindKey(event: KeyboardEvent): void {
    if (event.key === "Enter") {
      event.preventDefault();
      void step(event.shiftKey ? -1 : 1);
    } else if (event.key === "Escape") {
      event.preventDefault();
      closeFind();
    }
  }

  function onWindowKey(event: KeyboardEvent): void {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
      event.preventDefault();
      void openFind();
    } else if (event.key === "F3") {
      event.preventDefault();
      if (!findOpen) {
        void openFind();
      } else {
        void step(event.shiftKey ? -1 : 1);
      }
    } else if (event.key === "Escape" && findOpen) {
      closeFind();
    }
  }

  async function jump(entry: OutlineEntry): Promise<void> {
    const section = allSections[entry.section];
    if (section && section.key.sheet !== null && section.key.sheet !== sheet) {
      activeSheet = section.key.sheet;
      await tick();
    }
    const host =
      entry.block !== null
        ? content?.querySelector(`[data-block="${CSS.escape(entry.block)}"]`)
        : content?.querySelector(`[data-section="${entry.section}"]`);
    const target = entry.part !== null ? (host?.querySelector(`[data-md-heading="${entry.part}"]`) ?? host) : host;
    target?.scrollIntoView({ block: "start" });
  }

  function findText(): string {
    if (hits.length === 0) {
      return t("doc.find.none");
    }
    const key = hits.length >= FIND_MAX_HITS ? "doc.find.many" : "doc.find.count";
    return t(key, { current: current + 1, total: hits.length });
  }

  onDestroy(() => {
    alive = false;
    if (highlightSupported) {
      CSS.highlights.delete(HL_ALL);
      CSS.highlights.delete(HL_FOCUS);
      CSS.highlights.delete(HL_CURRENT);
      CSS.highlights.delete(HL_PIN);
      CSS.highlights.delete(HL_PIN_FADING);
      clearPinTimers();
    }
    if (findTimer !== null) {
      clearTimeout(findTimer);
    }
  });

  // —— 从检索结果定位（G3） ——
  // 块序就是这一代块的次序（doc.show 的 offset 与 search 的 block_seq 同源）；解析换了代就只按检索词找第一处。
  let landed = "";
  /** 正在为哪个目标读窗口（不重复发起）；取不到块序的目标（照常落地，提示原文已变）。 */
  let seeking = "";
  let unresolved = $state("");
  $effect(() => {
    const target = at;
    const count = blocks.length;
    const busy = loading || loadingMore;
    if (!target) {
      return;
    }
    const key = JSON.stringify(target);
    if (key === landed) {
      return;
    }
    const wantedBlock = target.evidence?.pieces[0]?.block_id ?? target.candidate?.block_id ?? target.block;
    if (wantedBlock !== undefined && !blockById.has(wantedBlock) && count > 0 && partial) {
      // 只给块 ID、块不在窗口里：经 doc locate 取到块序，直接读它附近的一段（不先读完前面的块）。取不到就照常落地（说明原文已变）。
      if (!busy && seeking !== key) {
        seeking = key;
        const at = target.evidence?.generation ?? generation;
        untrack(() => {
          void seqOfBlock(wantedBlock, at).then(async (seq) => {
            if (seq === null || !(await loadWindow(seq))) {
              unresolved = key;
            }
          });
        });
      }
      if (unresolved !== key) {
        return;
      }
    }
    const seq = target.seq;
    if (seq !== undefined && target.generation === generation && count > 0 && !contains({ start: winStart, blocks }, seq) && seq < total) {
      // 检索命中给块序：块在窗口外就直接读它附近的一段。
      if (!busy && seeking !== key) {
        seeking = key;
        untrack(() => void loadWindow(seq));
      }
      return;
    }
    if (count === 0 && busy) {
      return;
    }
    landed = key;
    untrack(() => void land(target));
  });

  async function land(target: DocTarget): Promise<void> {
    if (target.evidence) {
      await landEvidence(target.evidence);
      return;
    }
    if (target.candidate) {
      // 模型候选给的是块内的字符偏移：换成字节区间后按证据同样钉住、滚过去。块不在了就说明原文已变。
      const { id: candidateId, block_id, offset, length } = target.candidate;
      const entry = blockById.get(block_id);
      const span = entry ? charSpanToBytes(entry.block.text, offset, length) : null;
      await landEvidence({ mention: candidateId, generation: entry && span ? generation : -1, pieces: span ? [{ block_id, span }] : [] });
      return;
    }
    if (target.block) {
      // 关系的记录与两端：只有块 ID。块不在当前这一代里就说明原文已变，不拿别的块冒充。
      const entry = blockById.get(target.block);
      evidenceGone = !entry && !(seekFailed && partial);
      if (entry) {
        const sheetOf = entry.block.locator.sheet ?? null;
        if (view === "reading" && sheetOf !== null && sheetOf !== sheet) {
          activeSheet = sheetOf;
        }
        await tick();
        const element = root?.querySelector(`[data-block="${CSS.escape(entry.block.id)}"]`);
        element?.scrollIntoView({ block: "center" });
        element?.classList.add("block-flash");
        setTimeout(() => element?.classList.remove("block-flash"), 2000);
      }
      return;
    }
    const block = target.seq !== undefined && target.generation === generation ? blocks[target.seq - winStart] : undefined;
    if (target.query !== "") {
      findOpen = true;
      query = target.query;
      applied = target.query;
      current = -1;
    }
    await tick();
    const index = block ? hits.findIndex((hit) => hit.block === block.id) : hits.length > 0 ? 0 : -1;
    if (index >= 0) {
      await goTo(index);
      return;
    }
    // 命中在这一块里却没有查到（如工作表的键、结构视图才显示的文字）：至少滚到这一块。
    if (block) {
      root?.querySelector(`[data-block="${CSS.escape(block.id)}"]`)?.scrollIntoView({ block: "center" });
    }
  }

  async function landEvidence(evidence: NonNullable<DocTarget["evidence"]>): Promise<void> {
    const first = evidence.pieces[0];
    const entry = first ? blockById.get(first.block_id) : undefined;
    // 换了解析代或块不在了：不拿当前块冒充旧证据（ontology.md 第 5 节）。
    if (evidence.generation !== generation || !entry) {
      pinned = [];
      // 块在窗口外、又没能取到块序：说“无法直接跳到”，不说原文已变。
      evidenceGone = !(seekFailed && partial && evidence.generation === generation);
      return;
    }
    evidenceGone = false;
    const sheetOf = entry.block.locator.sheet ?? null;
    if (view === "reading" && sheetOf !== null && sheetOf !== sheet) {
      activeSheet = sheetOf;
    }
    pinned = evidence.pieces.filter((piece) => blockById.has(piece.block_id));
    schedulePinFade();
    await tick();
    paint();
    const element = pinnedRanges[0]?.startContainer.parentElement;
    element?.closest("td, th")?.classList.add("expanded");
    const folded = element?.closest("details");
    if (folded instanceof HTMLDetailsElement) {
      folded.open = true;
    }
    (element ?? root?.querySelector(`[data-block="${CSS.escape(entry.block.id)}"]`))?.scrollIntoView({ block: "center" });
  }

  let evidenceGone = $state(false);

  // —— 选中文字问模型（gui.md 第 6.18 节，command-api.md 第 17 节） ——
  // 在一个块里选中文字，选区旁出现“问模型”。点了把选区换成原字段的字节区间，经 doc locate 取到同一生效块的锚点
  // （含资料修订），作为“关于”交给问答面板；只交锚点，不交选中的原文。超过 1024 字节先提醒，不提交。
  // 选区跨了几块（如表格的一整行）：把这几块整块作为几个位置交上去（about 的 source_locations，核心 #120），
  // 至多 MULTI_MAX 块、合计 SELECTION_MAX_BYTES 字节；`blocks` 是按文档顺序的块 ID。
  let pick = $state<{ x: number; y: number; block: string; before: string; selected: string; blocks?: string[] } | null>(null);
  const MULTI_MAX = 24;
  let pickBusy = $state(false);

  function onSelectionEnd(): void {
    if (!qaReady() || !detail?.content) {
      pick = null;
      return;
    }
    const selection = window.getSelection();
    const text = selection?.toString() ?? "";
    if (!selection || selection.rangeCount === 0 || text.trim() === "") {
      pick = null;
      return;
    }
    const range = selection.getRangeAt(0);
    const hostOf = (node: Node): Element | null => (node instanceof Element ? node : node.parentElement)?.closest("[data-block]") ?? null;
    const host = hostOf(range.startContainer);
    const rect = range.getBoundingClientRect();
    if (!host || !root?.contains(host)) {
      pick = null;
      return;
    }
    if (hostOf(range.endContainer) !== host) {
      // 选区跨了几块：记下碰到的每一块（按文档顺序，同一块只记一次）。
      const blocks: string[] = [];
      for (const element of root.querySelectorAll("[data-block]")) {
        const blockId = element.getAttribute("data-block");
        if (blockId && range.intersectsNode(element) && !blocks.includes(blockId) && (element.textContent ?? "").trim() !== "") {
          blocks.push(blockId);
        }
      }
      pick = { x: rect.right, y: rect.bottom, block: "", before: "", selected: text, blocks };
      return;
    }
    const prefix = document.createRange();
    prefix.setStart(host, 0);
    prefix.setEnd(range.startContainer, range.startOffset);
    pick = { x: rect.right, y: rect.bottom, block: host.getAttribute("data-block") ?? "", before: prefix.toString(), selected: text };
  }

  // 滚动时收起“问模型”（它按选区当时的位置固定显示，滚走了就对不上）。
  $effect(() => {
    if (!pick) {
      return;
    }
    const close = (): void => {
      pick = null;
    };
    document.addEventListener("scroll", close, { capture: true, once: true });
    return () => document.removeEventListener("scroll", close, { capture: true });
  });

  async function askSelection(): Promise<void> {
    const current = pick;
    if (!current || pickBusy) {
      return;
    }
    if (current.block === "") {
      await askBlocks(current.blocks ?? [], current.selected);
      return;
    }
    const entry = blockById.get(current.block);
    if (!entry) {
      pushNotice(t("qa.selection.lost"), { sticky: false });
      return;
    }
    const anchor = selectionAnchor(entry.block.text, current.before, current.selected);
    if (!anchor.ok) {
      pushNotice(
        anchor.reason === "too_long"
          ? t("qa.selection.too.long", { bytes: anchor.bytes ?? 0, max: SELECTION_MAX_BYTES })
          : t("qa.selection.not.found"),
        { sticky: false },
      );
      return;
    }
    pickBusy = true;
    const located = await call<DocLocate>(
      "doc.locate",
      withProject({ document: id, block: current.block, generation, field: "text", start: anchor.start, end: anchor.end }),
    );
    pickBusy = false;
    const location = located.data?.state === "exact" ? located.data.location : undefined;
    if (!location || location.type !== "block") {
      pushNotice(t("qa.selection.lost"), { sticky: false });
      return;
    }
    // 显示用的块序与定位可以省；区间用这次选的。
    const { block_seq: _seq, locator: _locator, ...anchored } = location as typeof location & { locator?: unknown };
    void _seq;
    void _locator;
    pick = null;
    window.getSelection()?.removeAllRanges();
    askWith({
      about: {
        value: { type: "source_location", location: { ...anchored, range: { start: anchor.start, end: anchor.end } } },
        text: t("qa.about.selection", { text: selectionPreview(current.selected) }),
      },
    });
  }

  /** 选区跨了几块：每块整块作为一个位置交上去（核心按传入顺序读，任一块失效整组拒绝）。块太多或太长时提示。 */
  async function askBlocks(ids: string[], selected: string): Promise<void> {
    if (ids.length < 2) {
      pushNotice(t("qa.selection.cross"), { sticky: false });
      return;
    }
    if (ids.length > MULTI_MAX) {
      pushNotice(t("qa.selection.too.many", { count: ids.length, max: MULTI_MAX }), { sticky: false });
      return;
    }
    const entries = ids.map((blockId) => blockById.get(blockId));
    if (entries.some((entry) => !entry)) {
      pushNotice(t("qa.selection.lost"), { sticky: false });
      return;
    }
    const lengths = entries.map((entry) => utf8Length(entry?.block.text ?? ""));
    const bytes = lengths.reduce((sum, length) => sum + length, 0);
    if (bytes > SELECTION_MAX_BYTES) {
      pushNotice(t("qa.selection.too.long", { bytes, max: SELECTION_MAX_BYTES }), { sticky: false });
      return;
    }
    pickBusy = true;
    const located = await Promise.all(
      ids.map((blockId, index) =>
        call<DocLocate>("doc.locate", withProject({ document: id, block: blockId, generation, field: "text", start: 0, end: lengths[index] })),
      ),
    );
    pickBusy = false;
    const locations = [];
    for (const [index, outcome] of located.entries()) {
      const location = outcome.data?.state === "exact" ? outcome.data.location : undefined;
      if (!location || location.type !== "block") {
        pushNotice(t("qa.selection.lost"), { sticky: false });
        return;
      }
      const { block_seq: _seq, locator: _locator, ...anchored } = location as typeof location & { locator?: unknown };
      void _seq;
      void _locator;
      locations.push({ ...anchored, range: { start: 0, end: lengths[index] ?? 0 } });
    }
    pick = null;
    window.getSelection()?.removeAllRanges();
    askWith({
      about: {
        value: { type: "source_locations", locations },
        text: t("qa.about.selection.blocks", { count: locations.length, text: selectionPreview(selected) }),
      },
    });
  }

  /** 标题：文件名；随手记没有文件名，取正文开头 20 个字，还没读到正文时写“随手记”。 */
  function titleOf(doc: DocDetail): string {
    if (doc.document.first_file_name) {
      return doc.document.first_file_name;
    }
    if (doc.document.first_method !== "note") {
      return doc.document.document_id;
    }
    const first = (blocks[0]?.text ?? "").replace(/\s+/g, " ").trim();
    const chars = [...first];
    if (chars.length === 0) {
      return t("docs.note.untitled");
    }
    return `${t("docs.note.untitled")}：${chars.slice(0, 20).join("")}${chars.length > 20 ? "…" : ""}`;
  }

  void loadFirst();
</script>

<svelte:window onkeydown={onWindowKey} onfocus={() => void checkChanged()} />
<svelte:document onvisibilitychange={onVisibility} />

<!-- 详情头（原型的 .dhead，44 px）：文件名与一排图标按钮；滚动时停在顶上 -->
<div class="dhead">
  {#if onClose}
    <button type="button" class="icon-button" title={t("doc.back")} onclick={onClose}><Icon name="back" /></button>
  {/if}
  {#if detail}
    <Icon name={detail.document.first_method === "note" ? "note" : "file"} />
    <span class="dhead-title ell"><SafeText value={titleOf(detail)} /></span>
    {#if status !== "parsed" && status !== "done"}<span class={`tag state-${status}`}>{statusText}</span>{/if}
  {/if}
  <span class="spacer"></span>
  {#if loadingMore}
    <span class="muted small">{t("doc.loading.more", { loaded: blocks.length, total })}</span>
  {/if}
  {#if detail?.content}
    <button type="button" class="icon-button" class:on={findOpen} title={t("doc.find.title")} onclick={() => (findOpen ? closeFind() : openFind())}>
      <Icon name="find" />
    </button>
    {#if view === "reading" && toc.length >= 2}
      <button type="button" class="icon-button" class:on={showOutline} title={t("doc.outline.title")} onclick={() => (showOutline = !showOutline)}>
        <Icon name="toc" />
      </button>
    {/if}
    <button
      type="button"
      class="icon-button"
      class:on={view === "structure"}
      title={view === "structure" ? t("doc.view.reading") : t("doc.view.structure")}
      onclick={() => setView(view === "structure" ? "reading" : "structure")}
    >
      <Icon name="structure" />
    </button>
  {/if}
  {#if qaReady()}
    <button
      type="button"
      class="icon-button"
      title={t("qa.ask.document")}
      onclick={() => askWith({ about: { value: { type: "document", id }, text: t("qa.about.document") } })}
    >
      <Icon name="spark" />
    </button>
  {/if}
  <button type="button" class="icon-button" class:on={app.inspectorOpen} title={t("action.inspector")} onclick={() => setInspectorOpen(!app.inspectorOpen)}>
    <Icon name="inspector" />
  </button>
</div>
{#if detail?.content && mentions.doc === id && mentions.rows.length > 0}
  <div class="layers">
    <span>{t("doc.layers")}</span>
    <button
      type="button"
      class="chip"
      class:on={mentions.overlay}
      disabled={!highlightSupported}
      title={highlightSupported ? t("doc.overlay.title") : t("doc.overlay.unsupported")}
      onclick={() => (mentions.overlay = !mentions.overlay)}
    >
      {t("doc.layers.mentions")}
    </button>
    <span class="spacer"></span>
    <span class="muted">{mentions.loading ? t("doc.layers.count.loading") : t("doc.layers.count", { count: mentions.rows.length })}</span>
  </div>
{/if}
<ErrorBox {error} />
{#if changed === "updated"}
  <div class="box notice doc-changed">
    <span>{t("doc.changed")}</span>
    <button type="button" class="sm" onclick={reload}>{t("doc.changed.reload")}</button>
  </div>
{:else if changed === "deleted"}
  <div class="box warn">{t("doc.changed.deleted")}</div>
{/if}
{#if evidenceGone}
  <div class="box warn">{t("doc.evidence.gone")}</div>
{:else if seekFailed}
  <div class="box warn">{t("doc.window.seek.failed")}</div>
{/if}

{#if pick}
  <button
    type="button"
    class="sm qa-pick"
    style:left="{Math.min(pick.x, window.innerWidth - 120)}px"
    style:top="{Math.min(pick.y + 6, window.innerHeight - 40)}px"
    disabled={pickBusy}
    title={t("qa.selection.title")}
    onmousedown={(event) => event.preventDefault()}
    onclick={askSelection}><Icon name="spark" size={14} /> {t("qa.ask.model")}</button
  >
{/if}

{#if detail}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="doc-page" bind:this={root} onclick={onContentClick} onselectstart={onSelectStart} onmouseup={() => setTimeout(onSelectionEnd, 0)} onkeyup={() => setTimeout(onSelectionEnd, 0)}>
  <div class="doc-meta">
    <span>{bytesText(detail.document.size)}</span>
    <span class="muted">·</span>
    <span><SafeText value={sourceTime(detail.document)} /></span>
    {#if detail.document.first_source}
      <span class="muted">·</span>
      <span class="doc-source"><SafeText value={detail.document.first_source} /></span>
    {/if}
    <span class={`tag state-${status}`}>{statusText}</span>
    {#if detail.parse?.state === "superseded"}<span class="tag">{t("doc.superseded")}</span>{/if}
    {#if detail.parse?.failure_reason}<span>{label("reason", detail.parse.failure_reason)}</span>{/if}
    {#each detail.parse?.quality ?? [] as flag}<span class="tag warn-tag">{label("quality", flag)}</span>{/each}
  </div>
  {#if detail.location}
    <div class="doc-meta">
      <span class="muted">{t("doc.location")}</span>
      {#each detail.location.containers as container}
        <button
          type="button"
          class="link"
          onclick={() => navigate({ page: "docs", filters: {}, doc: container.document_id })}
        >
          <SafeText value={container.name} />
        </button>
        <span class="muted">›</span>
      {/each}
      <SafeText value={detail.location.member_name} />
    </div>
  {/if}
  {#if detail.parse?.members}
    <div class="doc-meta">
      <span class="muted">{t("doc.members")}</span>
      {t("doc.members.counts", {
        listed: detail.parse.members.listed,
        published: detail.parse.members.published,
      })}
      <button type="button" class="link" onclick={() => navigate({ page: "docs", filters: { parent: id } })}>
        {t("doc.members.open")}
      </button>
    </div>
  {/if}
  <!-- 文件信息与文档属性默认收起；面板一直在页面里（只是不显示），查找才能数到属性里的匹配 -->
  <div class="doc-toggles">
    <button
      type="button"
      class="disclosure"
      class:open={showInfo}
      aria-expanded={showInfo}
      onclick={() => (showInfo = !showInfo)}
    >
      {t("doc.info")}
    </button>
    {#if leadProps !== null && view === "reading"}
      <button
        type="button"
        class="disclosure"
        class:open={showProps}
        aria-expanded={showProps}
        onclick={() => (showProps = !showProps)}
      >
        {t("doc.props", { count: leadProps.blocks.length })}
      </button>
    {/if}
  </div>
  <div class="doc-panel" class:open={showInfo}>
    <dl class="facts">
      <dt>{t("doc.id")}</dt>
      <dd><code>{detail.document.document_id}</code></dd>
      <dt>{t("doc.sha256")}</dt>
      <dd><code>{detail.document.sha256}</code></dd>
      {#if detail.parse && (detail.parse.detected || detail.parse.parser_id)}
        <dt>{t("doc.format")}</dt>
        <dd>
          <SafeText value={detail.parse.detected ?? ""} />
          {#if detail.parse.encoding}<span class="muted"><SafeText value={detail.parse.encoding} /></span>{/if}
          {#if detail.parse.parser_id}
            <span class="muted"><SafeText value={detail.parse.parser_id} /></span>
          {/if}
          {#if detail.parse.parser_version}
            <span class="muted"><SafeText value={detail.parse.parser_version} /></span>
          {/if}
        </dd>
      {/if}
    </dl>
  </div>
  {#if leadProps !== null && view === "reading"}
    <div class="doc-panel props-panel" class:open={showProps} data-panel="props">
      {#each leadProps.blocks as block}<ReadingBlock {block} {find} />{/each}
    </div>
  {/if}

  {#if detail.content}
    {#if findOpen}
      <div class="find-bar" role="search">
        <!-- 第一行是查找控件，不换行，中栏窄时输入框先让出宽度（BUG-10 验收第 3 条） -->
        <div class="find-row">
          <input
            type="search"
            placeholder={t("doc.find.placeholder")}
            bind:value={query}
            bind:this={findInput}
            oninput={onQueryInput}
            onkeydown={onFindKey}
          />
          <span class="find-count">{find === "" ? "" : findText()}</span>
          <button type="button" disabled={hits.length === 0} onclick={() => step(-1)}>{t("doc.find.prev")}</button>
          <button type="button" disabled={hits.length === 0} onclick={() => step(1)}>{t("doc.find.next")}</button>
          <button type="button" class="icon-button" title={t("doc.find.close")} onclick={closeFind}><Icon name="close" /></button>
        </div>
        {#if partial}
          <!-- 说明与“用检索”是第二行：中栏窄（缺省 1200×800 开着检视器只有约 385 px）时说明折成一行省略，
               按钮不换行、不被挤出可视区（BUG-10 验收第 3 条，lib/find-bar.test.ts 锁住） -->
          <div class="find-note">
            {#if loadingMore}
              <span class="muted small find-note-text" title={t("doc.find.partial")}>{t("doc.find.partial")}</span>
            {:else}
              <span class="muted small find-note-text" title={t("doc.find.window")}>{t("doc.find.window")}</span>
            {/if}
            {#if find !== "" && hits.length === 0}
              <!-- 窗口里找不到：大文档只在已读入的一段里找，整份资料要用检索（gui.md 第 13.26 节，BUG-10） -->
              <button type="button" class="link find-search" onclick={() => navigate({ page: "search", query: find, doc: id })}>{t("doc.find.search")}</button>
            {/if}
          </div>
        {/if}
      </div>
    {/if}

    {#if view === "reading" && sheets.length > 0}
      <div class="sheet-tabs" role="tablist" aria-label={t("doc.sheets")}>
        {#each sheets as name}
          <button
            type="button"
            role="tab"
            aria-selected={name === sheet}
            class:active={name === sheet}
            onclick={() => (activeSheet = name)}
          >
            <SafeText value={name} />
            {#if hiddenSheets.has(name)}<span class="tab-hidden">{label("hidden", hiddenSheets.get(name))}</span>{/if}
          </button>
        {/each}
      </div>
    {/if}
    <div class="doc-body" class:with-outline={outlineVisible} class:with-find={findOpen}>
      {#if outlineVisible}
        <nav class="r-outline" aria-label={t("doc.outline")}>
          {#each toc as entry}
            <button type="button" class={`toc-item depth-${Math.min(entry.depth, 6)}`} onclick={() => jump(entry)}>
              {#if entry.kind === "page"}
                {t("doc.outline.page", { number: entry.number ?? 0 })}
              {:else if entry.kind === "slide"}
                {t("doc.outline.slide", { number: entry.number ?? 0 })}
              {:else}
                <SafeText value={entry.text} />
              {/if}
            </button>
          {/each}
        </nav>
      {/if}
      <div class="doc-content" bind:this={content}>
        {#if partial}
          <div class="doc-window muted small">{t("doc.window.range", { from: (winStart + 1).toLocaleString(), to: (winStart + blocks.length).toLocaleString(), total: total.toLocaleString() })}</div>
        {/if}
        {#if partial && winStart > 0}
          <div class="doc-edge" bind:this={topEdge}>{loadingMore ? t("doc.window.loading") : t("doc.window.before", { count: winStart.toLocaleString() })}</div>
        {/if}
        {#if blocks.length === 0}
          <div class="box muted">{loading ? t("app.loading") : t("doc.empty.all")}</div>
        {:else if view === "structure"}
          <StructureView {items} {find} />
        {:else}
          <div class="reading">
            {#each shown as section (section.index)}
              {@const key = section.key}
              {#if key.member !== null}
                <div class="r-member-head" data-section={key.page === null && key.slide === null ? section.index : undefined}>
                  <SafeText value={key.member} />
                </div>
              {/if}
              {@const keyWidth = kvKeyWidth(section.items)}
              <article
                class="r-paper"
                class:kv-aligned={keyWidth !== null}
                style:--kv-key={keyWidth === null ? undefined : `${keyWidth}em`}
                data-label={t("doc.paper")}
                class:r-page={key.page !== null}
                class:r-slide={key.slide !== null}
                class:r-sheet={key.sheet !== null}
                data-section={section.index}
              >
                {#if key.page !== null}
                  <div class="r-paper-label">{t("doc.group.page", { number: key.page })}</div>
                {:else if key.slide !== null}
                  <div class="r-paper-label">{t("doc.group.slide", { number: key.slide })}</div>
                {/if}
                {#each section.items as item}
                  {#if item.type === "table"}
                    <ReadingTable {item} sheet={key.sheet !== null} {find} />
                  {:else if item.type === "props"}
                    <details class="r-props">
                      <summary>{t("doc.props", { count: item.blocks.length })}</summary>
                      {#each item.blocks as block}<ReadingBlock {block} {find} />{/each}
                    </details>
                  {:else if item.type === "sheet-mark"}
                    <!-- 工作表标记不显示：名称在标签上，隐藏与否也标在标签上 -->
                  {:else}
                    <ReadingBlock block={item.block} md={item.md} {find} />
                  {/if}
                {/each}
              </article>
            {/each}
          </div>
        {/if}
        {#if partial && winStart + blocks.length < total}
          <div class="doc-edge" bind:this={bottomEdge}>
            {loadingMore ? t("doc.window.loading") : t("doc.window.after", { count: (total - winStart - blocks.length).toLocaleString() })}
          </div>
        {/if}
        {#if detail.parse && detail.parse.omitted_blocks > 0}
          <div class="warn">{t("doc.omitted", { count: detail.parse.omitted_blocks })}</div>
        {/if}
      </div>
    </div>

  {:else}
    <div class="box muted">{t("doc.no.content")}</div>
  {/if}
  </div>
{:else if loading}
  <div class="muted">{t("app.loading")}</div>
{/if}
