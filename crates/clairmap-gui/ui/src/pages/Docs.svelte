<script lang="ts">
  // 资料（gui.md 第 6.4 节）：项目里所有文档的家——导入的文件、展开出来的子文件、随手记。列表—详情页型：
  // 左边列表（筛选条、排序、分页），中间阅读器，右边检视器（出处、文件信息、动作）。筛选与选中写进路由，前进后退可恢复。
  // 筛选与排序是 doc.list 的参数（D136）；视图“导入记录”列出批次（batch.list）。
  import { batchCountsText } from "../lib/batch-counts";
  import { onDestroy, tick, untrack } from "svelte";

  import type { BatchList, DeleteResult, DocDetail, DocList, DocumentSummary, LlmCandidate, ProvenanceList, ReadAs } from "../lib/commands";
  import DocAnalysis from "../lib/components/DocAnalysis.svelte";
  import ChildEntities from "../lib/components/ChildEntities.svelte";
  import DocEntities from "../lib/components/DocEntities.svelte";
  import DocNav from "../lib/components/DocNav.svelte";
  import { activeNavFilters, listFiltered, navParams, removeNavFilter, type ActiveNavFilter, type ClassList, type NavFilters } from "../lib/navigation";
  import { navigationSource } from "../lib/navigation-state.svelte";
  import DocClassification from "../lib/components/DocClassification.svelte";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import KeptCategories from "../lib/components/KeptCategories.svelte";
  import NotePanel from "../lib/components/NotePanel.svelte";
  import Pager from "../lib/components/Pager.svelte";
  import ReadAsActions from "../lib/components/ReadAsActions.svelte";
  import ReadAsBatch from "../lib/components/ReadAsBatch.svelte";
  import RelatedFindings from "../lib/components/RelatedFindings.svelte";
  import RiskMark from "../lib/components/RiskMark.svelte";
  import { FindingMarks } from "../lib/finding-marks.svelte";
  import { lossOf } from "../lib/registered";
  import SafeText from "../lib/components/SafeText.svelte";
  import { fitsFilters, needsId, nextNote, noteChoices, originSource, othersCount, shortId, sourceTime, type ChosenNote, type NoteChoice } from "../lib/doc-notes";
  import { bytesText, timeText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import { deleteSummary, writeEnding } from "../lib/lifecycle";
  import { cancelMentions, loadMentions } from "../lib/mentions.svelte";
  import { LIST, readOrder, REST } from "../lib/read-order";
  import { BATCH_TYPE, DOCUMENT_TYPE } from "../lib/registry";
  import {
    app,
    available,
    call,
    callUrgent,
    categoryName,
    classifyTarget,
    docsMemory,
    entityType,
    hasArg,
    navigate,
    openClassify,
    openNote,
    projectArchived,
    pushNotice,
    refreshStats,
    registerOnly,
    replaceRoute,
    setInspectorOpen,
    startExtract,
    withProject,
    type DocFilters,
  } from "../lib/state.svelte";
  import DocView from "./DocView.svelte";

  const LIMIT = 100;
  const STATES = ["pending", "parsed", "failed", "unsupported", "blocked", "held", "none"] as const;
  /** 状态只在不正常时出现在行上（第 6.4 节）。 */
  const ABNORMAL = new Set(["failed", "unsupported", "blocked", "held"]);

  const route = $derived(app.route.page === "docs" ? app.route : null);
  const filters = $derived<DocFilters>(route?.filters ?? {});
  const selected = $derived(route?.doc ?? null);
  const view = $derived(route?.view ?? "docs");

  // —— 资料导航与分类（gui.md 第 6.4、6.17 节） ——
  const navSource = navigationSource();
  /** 导航栏开着（本窗口的会话状态；没有数据来源时不出现）。 */
  let navOpen = $state(navSource !== null);
  /** 多选（“设置分类…”可批量做）。 */
  let picking = $state(false);
  /** 行尾的发现标识（finding marks，异步补上）。 */
  const marks = new FindingMarks("doc");
  let picked = $state<string[]>([]);
  const navSupported = (field: string): boolean => hasArg("doc.list", field);
  /** 导航里选了、但核心的 doc.list 还不接受的筛选：列表没按它们过滤，提示一句。 */
  const navSkipped = $derived(navParams(filters, navSupported).skipped);
  const navFilters = $derived<NavFilters>({
    format_group: filters.format_group,
    dir: filters.dir,
    dir_direct: filters.dir_direct,
    entity_category: filters.entity_category,
    entity_type: filters.entity_type,
    tag: filters.tag,
    category: filters.category,
    sensitivity: filters.sensitivity,
    source: filters.source,
    batch: filters.batch,
    status: filters.status,
  });
  /** doc.facets 要的其余条件（种类、类型、名称）；分类改动后递增 done 让计数重取。 */
  const navBase = $derived<Record<string, unknown>>({
    ...(filters.kind ? { kind: filters.kind } : {}),
    ...(filters.type?.length ? { type: filters.type } : {}),
    ...(filters.name ? { name: filters.name } : {}),
    _done: classifyTarget.done,
  });

  function setNav(next: NavFilters): void {
    setFilters({ ...filters, ...Object.fromEntries(Object.keys(navFilters).map((key) => [key, undefined])), ...next });
  }

  function togglePick(document: string): void {
    picked = picked.includes(document) ? picked.filter((id) => id !== document) : [...picked, document];
  }

  function stopPicking(): void {
    picking = false;
    picked = [];
  }

  // 分类改了：重取当前页。
  $effect(() => {
    if (classifyTarget.done > 0) {
      void untrack(() => load(offset));
    }
  });

  let offset = $state(0);
  let list = $state<DocList | null>(null);
  /** 检视器里那份资料在当前页的摘要（含分类）；不在本页时为空。 */
  const selectedSummary = $derived(selected ? (list?.documents.find((doc) => doc.document_id === selected) ?? null) : null);
  let batches = $state<BatchList | null>(null);
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);
  let loading = $state(false);
  let width = $state(1200);
  // 输入框的初值取自路由（前进后退回来时恢复）；之后由用户输入，提交时写回路由。
  let nameInput = $state(untrack(() => filters.name ?? ""));
  let sourceInput = $state(untrack(() => filters.source ?? ""));
  let typeInput = $state(untrack(() => (filters.type ?? []).join(", ")));
  let nameTimer: ReturnType<typeof setTimeout> | null = null;

  let provenance = $state<ProvenanceList | null>(null);
  let inspectorError = $state<{ code: string; message: string; hint?: string } | null>(null);
  let reparseBusy = $state(false);
  let deleteBusy = $state(false);
  /** 资料在别处被改过、用户点了“重新载入”：重建阅读器并重取提及、出处与列表。 */
  let reloadTick = $state(0);
  function reloadDoc(): void {
    reloadTick += 1;
    if (selected) {
      void loadMentions(selected);
    }
    void load(offset);
  }
  /** 检视器的标签页（原型的 .ihead）：本文的实体、出处。 */
  let inspTab = $state<"entities" | "provenance" | "llm" | "note">("entities");
  /** 选中的资料下的几条随手记（`doc show` 的 notes）：正文一字不差的几条是同一份资料。 */
  let notesOfDoc = $state<{ doc: string; choices: NoteChoice[]; chosen: ChosenNote } | null>(null);
  /** 递增就重读有哪几条（面板说别处改过时）。 */
  let notesTick = $state(0);
  const choices = $derived(notesOfDoc && notesOfDoc.doc === selected ? notesOfDoc.choices : []);
  /**
   * 编辑、删除、版本历史跟着哪一条：路由带着就用它（只有刚记下的、刚编辑过的与用户点选的才写进路由；它已经没了就请用户重新选）；
   * 否则只有一条就是它，
   * 有几条时按进来的批次与来源恰好对上一条才选，对不上就是 null，让用户点（#356、#365）。重读不换选着的那条。
   */
  const routeNoteGone = $derived(route?.note !== undefined && choices.length > 0 && !choices.some((entry) => entry.note === route?.note));
  /** 面板里还没存上的改动属于哪份资料的哪条。 */
  let draftNote = $state<{ doc: string | null; note: string } | null>(null);
  const settledNote = $derived<ChosenNote>(
    route?.note !== undefined
      ? { note: routeNoteGone ? null : route.note, lost: routeNoteGone }
      : notesOfDoc && notesOfDoc.doc === selected
        ? notesOfDoc.chosen
        : { note: null, lost: false },
  );
  // 那条在别处没了、这里却有没存上的改动：先不撤面板，等用户自己放弃或选另一条
  const chosenNote = $derived<ChosenNote>(
    settledNote.lost && draftNote !== null && draftNote.doc === selected ? { note: draftNote.note, lost: false } : settledNote,
  );
  const noteId = $derived(chosenNote.note);
  const noteChoice = $derived(choices.find((entry) => entry.note === noteId));
  /** 只有这一条，却不是从现在筛选的批次或来源记下的（要的那条可能刚被删）：写明它是哪里来的。刚编辑过的、用户点选的不算。 */
  const noteMismatch = $derived(route?.note === undefined && choices.length === 1 && noteChoice !== undefined && !fitsFilters(noteChoice, filters));
  /** 面板正在读写的那条：这时不让换到另一条。 */
  let busyNote = $state<string | null>(null);
  /** 点模型候选的次数：同一条再点一次也重新定位。 */
  let locateStep = 0;

  function locateCandidate(candidate: LlmCandidate): void {
    if (!route || candidate.block_id === undefined || candidate.offset === undefined || candidate.length === undefined) {
      return;
    }
    locateStep += 1;
    replaceRoute({
      ...route,
      at: {
        query: "",
        candidate: { id: candidate.candidate_id, block_id: candidate.block_id, offset: candidate.offset, length: candidate.length, step: locateStep },
      },
    });
  }
  /** 细的筛选（排序、解析状态、类型、来源）收在“筛选”图标打开的面板里；有生效的细筛选时面板一直开着。 */
  let moreOpen = $state(false);

  // 窗口宽度的断点（第 4.3 节）：检视器打开时总是占自己的一栏、挤窄阅读区（走查发现盖在详情上会截掉正文）；
  // ≥ 1440 三栏用宽一些的尺寸。< 960 不会出现（最小窗口 960）。
  const inspectorSide = $derived(width >= 1440);
  // < 1180 打开文档后列表收起、阅读区占满（阅读器上有“返回”）：走查时 960 上下三栏并排把正文挤到一行三四个字。
  const stacked = $derived(selected !== null && width < 1180);
  /**
   * 打开了资料、检视器也开着、窗口又不够宽（< 1440）时先收起导航栏：导航、列表、检视器各占一栏后阅读器只剩两百来像素（银行试用复测）。
   * 关掉资料或窗口够宽时导航栏回来。
   */
  const navRoom = $derived(!(selected !== null && app.inspectorOpen && width < 1440));
  const navShown = $derived(navOpen && navSource !== null && view === "docs" && !filters.parent && !stacked && navRoom);
  const ISSUES = [...ABNORMAL];
  const KINDS = [
    ["all", "docs.kind.all"],
    ["file", "docs.kind.file"],
    ["note", "docs.kind.note"],
    ["issues", "docs.kind.issues"],
  ] as const;
  /** 种类胶囊（原型：全部 / 文件 / 随手记 / 有问题的）；“有问题的”就是状态筛选取全部不正常的状态。 */
  const issuesOnly = $derived(
    (filters.status?.length ?? 0) === ISSUES.length && ISSUES.every((state) => filters.status?.includes(state)),
  );
  const kindChip = $derived(issuesOnly ? "issues" : (filters.kind ?? "all"));
  const fineFiltered = $derived(
    Boolean((filters.status?.length && !issuesOnly) || filters.type?.length || filters.source || filters.sort || filters.desc),
  );
  const morePanel = $derived(moreOpen || fineFiltered);

  function setKind(kind: "all" | "file" | "note" | "issues"): void {
    if (kind === "issues") {
      setFilters({ ...filters, kind: undefined, status: ISSUES });
    } else {
      setFilters({ ...filters, kind: kind === "all" ? undefined : kind, status: issuesOnly ? undefined : filters.status });
    }
  }

  // 导航条件与批次也算（#272）：只按格式等筛空时写“没有符合筛选条件的资料”并给清除，不再写“还没有文档”
  const filtered = $derived(listFiltered(filters));

  /** 导航收起时（#272）列表上方列出生效的导航条件，可逐条去掉；导航开着时条件就在导航里，不重复。 */
  const navChips = $derived(navShown ? [] : activeNavFilters(filters));
  /** 类别与敏感级别的显示名（class.list）：要列这两类胶囊时才取一次，取不到就显示核心的标识。 */
  let classNames = $state<ClassList | null>(null);
  let classNamesAsked = false;
  $effect(() => {
    if (!classNamesAsked && navSource && navChips.some((item) => item.field === "category" || item.field === "sensitivity")) {
      classNamesAsked = true;
      void untrack(() => navSource.classes()).then((outcome) => {
        classNames = outcome.data ?? null;
      });
    }
  });

  /** 一条导航条件胶囊的写法：条件名与取值；取值来自资料（标签、目录以外的自定义名）的经 SafeText。 */
  function navChipText(item: ActiveNavFilter): { name: string; value: string; trusted: boolean } {
    switch (item.field) {
      case "format_group":
        return { name: t("nav.facet.format"), value: label("nav.format", item.value), trusted: true };
      case "dir":
        return { name: t("nav.dir"), value: t("nav.dir.current"), trusted: true };
      case "dir_direct":
        return { name: t("nav.dir"), value: t("nav.dir.direct"), trusted: true };
      case "entity_category":
        return { name: t("nav.facet.entity"), value: categoryName(item.value), trusted: true };
      case "entity_type":
        return { name: t("nav.facet.entity"), value: entityType(item.value).name, trusted: true };
      case "tag":
        return { name: t("nav.facet.tag"), value: item.value, trusted: false };
      case "category":
        return { name: t("nav.facet.category"), value: classNames?.categories.find((entry) => entry.id === item.value)?.name ?? item.value, trusted: false };
      case "sensitivity":
        return { name: t("nav.facet.sensitivity"), value: classNames?.sensitivities.find((entry) => entry.id === item.value)?.name ?? item.value, trusted: false };
    }
  }

  function setFilters(next: DocFilters, record = true): void {
    const clean: DocFilters = {};
    for (const [key, value] of Object.entries(next) as [keyof DocFilters, unknown][]) {
      if (value === undefined || value === "" || value === false || (Array.isArray(value) && value.length === 0)) {
        continue;
      }
      (clean as Record<string, unknown>)[key] = value;
    }
    const target = { page: "docs" as const, filters: clean, view };
    if (record) {
      navigate(target);
    } else {
      replaceRoute(target);
    }
  }

  function params(next: number): object {
    const f = filters;
    // 列子文档（parent）时不能同时筛选与排序（核心按 USAGE 拒绝）。
    if (f.parent) {
      return withProject({ limit: LIMIT, offset: next, parent: f.parent });
    }
    return withProject({
      limit: LIMIT,
      offset: next,
      ...(f.batch ? { batch: f.batch } : {}),
      ...(f.kind ? { kind: f.kind } : {}),
      ...(f.status?.length ? { status: f.status } : {}),
      ...(f.type?.length ? { type: f.type } : {}),
      ...(f.source ? { source: f.source } : {}),
      ...(f.name ? { name: f.name } : {}),
      ...(f.sort ? { sort: f.sort } : {}),
      ...(f.desc ? { desc: true } : {}),
      ...navParams(f, navSupported).params,
    });
  }

  /** 每次取列表递增：筛选连着变时，先发出、后回来的旧结果（读取可能要几秒）不覆盖新的。 */
  let loadSeq = 0;
  async function load(next: number): Promise<void> {
    loadSeq += 1;
    const mine = loadSeq;
    loading = true;
    // 名单最先读（BUG-14）：回资料页时上次打开的文档、检视器的读取都排在它后面。
    const outcome = await readOrder.run(LIST, () => true, () => callUrgent<DocList>("doc.list", params(next)));
    if (mine !== loadSeq || outcome === null) {
      return;
    }
    if (outcome.data) {
      list = outcome.data;
      offset = next;
      // 发现标识不挡列表：先显示行，标识排在预览后面取到再补上
      const ids = outcome.data.documents.map((doc) => doc.document_id);
      void readOrder.run(REST, () => alive && mine === loadSeq, () => marks.load(ids));
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    loading = false;
  }

  async function loadBatches(): Promise<void> {
    loading = true;
    const outcome = await call<BatchList>("batch.list", withProject({ limit: 200 }));
    batches = outcome.data ?? null;
    error = outcome.ok ? null : (outcome.error ?? null);
    loading = false;
  }

  // 筛选或视图变了就重新取第一页；回到资料页时筛选与视图对得上，就回到上次的页码与滚动位置（试用评测第 4 节第 6 条）。
  let listPane = $state<HTMLElement | null>(null);
  let restored = false;
  $effect(() => {
    const key = JSON.stringify([filters, view]);
    if (view === "batches") {
      void loadBatches();
      return;
    }
    if (!restored && key === docsMemory.key && docsMemory.project === app.currentId) {
      restored = true;
      const scroll = docsMemory.scroll;
      void load(docsMemory.offset).then(async () => {
        await tick();
        if (listPane) {
          listPane.scrollTop = scroll;
        }
      });
      return;
    }
    restored = true;
    void load(0);
  });

  // 记下路由（左栏“资料”回到这里）；离开时记下页码与滚动位置。
  $effect(() => {
    if (route) {
      docsMemory.project = app.currentId;
      docsMemory.route = { page: "docs", filters: { ...route.filters }, ...(route.view ? { view: route.view } : {}), ...(route.doc ? { doc: route.doc } : {}) };
    }
  });
  /** 页面还在（BUG-14）：排在后面的读取等完时页面已经离开就不再发。 */
  let alive = true;
  /** 本页挂上时的项目：切换项目卸下本页时（#271、#274）不再记页码与滚动，免得写回刚清空的记忆。 */
  const mountedProject = app.currentId;
  onDestroy(() => {
    alive = false;
    // 名称框还没生效的输入（#274）：切换项目时不能落到新项目的列表上
    if (nameTimer) {
      clearTimeout(nameTimer);
      nameTimer = null;
    }
    // 离开资料页：停掉提及的逐条定位（BUG-10），回来时按选中的文档重新取。
    cancelMentions();
    if (app.currentId !== mountedProject) {
      return;
    }
    docsMemory.key = JSON.stringify([filters, view]);
    docsMemory.offset = offset;
    docsMemory.scroll = listPane?.scrollTop ?? 0;
  });

  // 选中的文档变了就取它的提及（检视器“本文的实体”与阅读器的叠加层共用）。
  $effect(() => {
    const id = selected;
    void untrack(() => loadMentions(id));
  });

  async function reextract(id: string): Promise<void> {
    const outcome = await startExtract({ doc: id });
    if (outcome && !outcome.ok) {
      inspectorError = outcome.error ?? null;
    }
    if (selected === id) {
      await loadMentions(id);
    }
  }

  // 选中的文档变了就看它是不是笔记（检视器的“笔记”分页）。
  $effect(() => {
    const id = selected;
    void [reloadTick, notesTick];
    if (untrack(() => notesOfDoc?.doc) !== id) {
      notesOfDoc = null;
    }
    if (id && available("note.history")) {
      // 排在阅读器的首屏正文后面（BUG-14）。
      void readOrder.run(REST, () => alive && selected === id, () => call<DocDetail>("doc.show", withProject({ document: id }))).then((outcome) => {
        if (outcome === null) {
          return;
        }
        if (selected === id && outcome.data) {
          const found = noteChoices(outcome.data.notes);
          const before = notesOfDoc?.doc === id ? notesOfDoc.chosen : undefined;
          notesOfDoc = { doc: id, choices: found, chosen: nextNote(before, found, filters) };
        }
      });
    }
  });
  $effect(() => {
    if (inspTab === "note" && !noteId && choices.length === 0) {
      inspTab = "entities";
    }
  });

  /** 点选一条随手记：记在路由里，编辑、删除与版本历史都跟着它。 */
  function chooseNote(note: string): void {
    if (route) {
      replaceRoute({ ...route, note });
    }
  }

  /**
   * 笔记编辑后当前版本是一份新资料：切过去，带着刚编辑的那条的编号（面板给的，不看现在选着哪条）。
   * 只切了检视器的分页或关了检视器也照切；等的时候已经换了资料、换了一条或离开这一页的，不拉回来。
   */
  function noteEdited(document: string, note: string, from: string): void {
    if (!alive) {
      return;
    }
    if (selected !== from || noteId !== note) {
      notesTick += 1;
      void load(offset);
      return;
    }
    navigate({ page: "docs", filters, view, doc: document, note });
    void load(offset);
  }

  async function noteDeleted(note: string, from: string): Promise<void> {
    if (!alive) {
      return;
    }
    if (selected === from && noteId === note) {
      closeDoc();
    } else {
      notesTick += 1;
    }
    await load(offset);
  }

  // 选中的文档变了就取它的出处（检视器）。
  $effect(() => {
    const id = selected;
    provenance = null;
    inspectorError = null;
    if (id && available("doc.provenance")) {
      void readOrder.run(REST, () => alive && selected === id, () =>
        call<ProvenanceList>("doc.provenance", withProject({ document: id, limit: 20 })),
      ).then((outcome) => {
        if (outcome !== null && selected === id) {
          provenance = outcome.data ?? null;
          inspectorError = outcome.ok ? null : (outcome.error ?? null);
        }
      });
    }
  });

  function open(doc: DocumentSummary): void {
    navigate({ page: "docs", filters, view, doc: doc.document_id });
  }

  function closeDoc(): void {
    navigate({ page: "docs", filters, view });
  }

  function onName(): void {
    if (nameTimer) {
      clearTimeout(nameTimer);
    }
    nameTimer = setTimeout(() => setFilters({ ...filters, name: nameInput.trim() }, false), 300);
  }

  function applyText(): void {
    const type = typeInput
      .split(/[\s,，]+/)
      .map((part) => part.trim())
      .filter((part) => part !== "");
    setFilters({ ...filters, source: sourceInput.trim(), type });
  }

  function toggleStatus(state: string): void {
    const current = new Set(filters.status ?? []);
    if (current.has(state)) {
      current.delete(state);
    } else {
      current.add(state);
    }
    setFilters({ ...filters, status: STATES.filter((entry) => current.has(entry)) });
  }

  function clearFilters(): void {
    nameInput = "";
    sourceInput = "";
    typeInput = "";
    setFilters({});
  }

  async function reparse(id: string, readAs?: ReadAs): Promise<void> {
    reparseBusy = true;
    const outcome = await call("doc.reparse", withProject({ document: id, ...(readAs ? { read_as: readAs } : {}), ...registerOnly("doc.reparse") }));
    reparseBusy = false;
    if (outcome.ok) {
      pushNotice(t("docs.reparse.queued"), { sticky: false });
      await refreshStats();
    } else if (!lossOf(outcome.data)?.held) {
      // 上面有人工处理过的实体时，名单已经打开，等用户在那里确认
      inspectorError = outcome.error ?? null;
    }
  }

  /**
   * 删除资料：确认框在 Rust 一侧（确认文字是核心给的，含涉及几份、几份保留、不能恢复），点了取消只说一声。
   * 删完说清处置计数（提示留着，等用户自己关），关掉阅读器、刷新列表与计数；图谱投影的结果由核心的提示代码显示。
   */
  async function removeDoc(id: string): Promise<void> {
    deleteBusy = true;
    const outcome = await call<DeleteResult>("doc.delete", withProject({ document: id }));
    deleteBusy = false;
    const ending = writeEnding(outcome);
    if (ending === "cancelled") {
      pushNotice(outcome.error?.message ?? "", { sticky: false });
      return;
    }
    if (ending !== "done" || !outcome.data) {
      inspectorError = outcome.error ?? null;
      return;
    }
    const result = outcome.data;
    pushNotice(t("docs.delete.done", { summary: deleteSummary(result) }), { sticky: true });
    if (selected === id) {
      closeDoc();
    }
    await Promise.all([load(view === "batches" ? 0 : offset), refreshStats()]);
  }

  function rowSummary(doc: DocumentSummary): string {
    return doc.reparse_waiting ? t("docs.reparse.waiting", { count: doc.reparse_waiting }) : bytesText(doc.size);
  }
</script>

<svelte:window bind:innerWidth={width} />

<div class="list-detail" class:with-inspector={selected !== null && app.inspectorOpen} class:inspector-side={inspectorSide} class:stacked class:with-nav={navShown}>
  {#if navShown && navSource}
    <section class="nav-pane">
      <DocNav source={navSource} filters={navFilters} base={navBase} supported={navSupported} onChange={setNav} />
    </section>
  {/if}
  <section class="list-pane" hidden={stacked} bind:this={listPane}>
    <div class="list-head">
      <h2>{t("docs.title")}{#if view === "docs" && list}<span class="count">{list.page.total}</span>{/if}</h2>
      {#if available("note.add")}
        <button type="button" class="sm" disabled={projectArchived()} onclick={() => openNote()}><Icon name="note" size={14} /> {t("action.note")}</button>
      {/if}
    </div>
    <div class="chip-row">
      <button type="button" class="chip" class:on={view === "docs"} onclick={() => navigate({ page: "docs", filters, view: "docs" })}>{t("docs.view.docs")}</button>
      {#if available("batch.list")}
        <button type="button" class="chip" class:on={view === "batches"} onclick={() => navigate({ page: "docs", filters: {}, view: "batches" })}>{t("docs.view.batches")}</button>
      {/if}
      <span class="spacer"></span>
      {#if view === "docs" && !filters.parent && navSource}
        <button type="button" class="icon-button" class:on={navOpen} aria-pressed={navOpen} title={t("nav.toggle")} onclick={() => (navOpen = !navOpen)}><Icon name="folder" /></button>
        <button type="button" class="icon-button" class:on={picking} aria-pressed={picking} title={t("docs.pick")} onclick={() => (picking ? stopPicking() : (picking = true))}><Icon name="check" /></button>
      {/if}
      {#if view === "docs" && !filters.parent}
        <button type="button" class="icon-button" class:on={morePanel} title={t("docs.filter.more")} onclick={() => (moreOpen = !moreOpen)}><Icon name="filter" /></button>
      {/if}
    </div>

    {#if view === "docs"}
      {#if filters.batch || filters.parent || navChips.length > 0}
        <div class="chips">
          {#each navChips as item (`${item.field}:${item.value}`)}
            {@const chip = navChipText(item)}
            <span class="chip">{chip.name}：{#if chip.trusted}{chip.value}{:else}<SafeText value={chip.value} />{/if}
              <button type="button" class="icon-button" title={t("docs.filter.remove")} onclick={() => setFilters(removeNavFilter(filters, item))}><Icon name="close" size={12} /></button>
            </span>
          {/each}
          {#if filters.batch}
            <span class="chip">{t("docs.filter.batch")} <code>{filters.batch}</code>
              <button type="button" class="icon-button" title={t("docs.filter.remove")} onclick={() => setFilters({ ...filters, batch: undefined })}><Icon name="close" size={12} /></button>
            </span>
          {/if}
          {#if filters.parent}
            <span class="chip">{t("docs.filter.parent")}
              <button type="button" class="icon-button" title={t("docs.filter.remove")} onclick={() => setFilters({ ...filters, parent: undefined })}><Icon name="close" size={12} /></button>
            </span>
          {/if}
        </div>
      {/if}
      {#if filters.batch}
        <ReadAsBatch batch={filters.batch} />
        <KeptCategories batch={filters.batch} />
      {/if}
      {#if !filters.parent}
        <div class="filters">
          <div class="chip-row wrap">
            {#each KINDS as [kind, key]}
              <button type="button" class="chip" class:on={kindChip === kind} onclick={() => setKind(kind)}>{t(key)}</button>
            {/each}
          </div>
          <input type="search" bind:value={nameInput} oninput={onName} placeholder={t("docs.filter.name")} />
          {#if morePanel}
            <div class="more-filters">
              <div class="row">
                <select value={filters.sort ?? "imported"} onchange={(event) => setFilters({ ...filters, sort: event.currentTarget.value as DocFilters["sort"] })}>
                  <option value="imported">{t("docs.sort.imported")}</option>
                  <option value="name">{t("docs.sort.name")}</option>
                  <option value="size">{t("docs.sort.size")}</option>
                  <option value="type">{t("docs.sort.type")}</option>
                </select>
                <button type="button" class="sm" title={t("docs.sort.direction")} onclick={() => setFilters({ ...filters, desc: !filters.desc })}>
                  {filters.desc ? t("docs.sort.desc") : t("docs.sort.asc")}
                </button>
              </div>
              <div class="chip-row wrap" role="group" aria-label={t("docs.filter.status")}>
                {#each STATES as state}
                  <button type="button" class="chip" class:on={!issuesOnly && filters.status?.includes(state)} onclick={() => toggleStatus(state)}>
                    {label("parse.state", state === "none" ? "unqueued" : state)}
                  </button>
                {/each}
              </div>
              <div class="row">
                <input type="text" bind:value={typeInput} placeholder={t("docs.filter.type")} onchange={applyText} />
                <input type="text" bind:value={sourceInput} placeholder={t("docs.filter.source")} onchange={applyText} />
              </div>
            </div>
          {/if}
          {#if filtered}<button type="button" class="link small" onclick={clearFilters}>{t("docs.filter.clear")}</button>{/if}
        </div>
      {/if}
      {#if navSkipped.length > 0}
        <div class="muted small nav-skipped">{t("nav.skipped")}</div>
      {/if}
      {#if picking}
        <div class="pick-bar">
          <span>{t("docs.picked", { count: picked.length })}</span>
          <span class="spacer"></span>
          <button type="button" class="sm" disabled={picked.length === 0 || projectArchived()} onclick={() => openClassify(picked)}>{t("classify.open")}</button>
          <button type="button" class="link" onclick={stopPicking}>{t("docs.pick.cancel")}</button>
        </div>
      {/if}
      <ErrorBox {error} />
      <div class="rows">
        {#each list?.documents ?? [] as doc (doc.document_id)}
          {#if picking}
            <label class="pick-row">
              <input type="checkbox" checked={picked.includes(doc.document_id)} onchange={() => togglePick(doc.document_id)} />
              <span class="ell"><SafeText value={DOCUMENT_TYPE.name(doc) || t("docs.note.untitled")} /></span>
            </label>
          {:else}
          <button type="button" class="item" class:on={doc.document_id === selected} onclick={() => open(doc)}>
            <span class="item-icon"><Icon name={doc.first_method === "note" ? "note" : "file"} /></span>
            <span class="item-main">
              <span class="item-head"><span class="item-name ell"><SafeText value={DOCUMENT_TYPE.name(doc) || t("docs.note.untitled")} /></span><RiskMark mark={marks.of(doc.document_id)} /></span>
              <span class="item-sub"><span class="ell">{rowSummary(doc)}</span><span class="spacer"></span><span class="nowrap"><SafeText value={sourceTime(doc)} /></span></span>
              {#if doc.parse_status && ABNORMAL.has(doc.parse_status)}
                <span class="item-tags"><span class={`tag state-${doc.parse_status}`}>{label("parse.state", doc.parse_status)}</span></span>
              {/if}
            </span>
          </button>
          {/if}
        {:else}
          {#if loading}
            <div class="muted">{t("app.loading")}</div>
          {:else if filtered}
            <div class="empty">{t("docs.empty.filtered")} <button type="button" class="link" onclick={clearFilters}>{t("docs.filter.clear")}</button></div>
          {:else if list}
            <div class="empty">{t("docs.empty")}</div>
          {/if}
        {/each}
      </div>
      {#if list && list.page.total > LIMIT}
        <Pager {offset} limit={LIMIT} total={list.page.total} onchange={load} />
      {/if}
    {:else}
      <ErrorBox {error} />
      <div class="rows">
        {#each batches?.batches ?? [] as summary (summary.batch.batch_id)}
          <button type="button" class="item" onclick={() => BATCH_TYPE.open(summary.batch)}>
            <span class="item-icon"><Icon name="batch" /></span>
            <span class="item-main">
              <span class="item-name ell">{#if summary.batch.source}<SafeText value={summary.batch.source} />{:else}<SafeText value={timeText(summary.batch.created_at)} />{/if}</span>
              <span class="item-sub"><span class="ell">{#if summary.batch.source}<SafeText value={timeText(summary.batch.created_at)} /> · {/if}{batchCountsText(summary.counts)}</span><span class="spacer"></span><span class="tag">{label("batch.state", summary.batch.state)}</span></span>
            </span>
          </button>
        {:else}
          <div class="empty">{loading ? t("app.loading") : t("docs.batches.empty")}</div>
        {/each}
      </div>
    {/if}
  </section>

  <section class="detail-pane">
    {#if selected}
      {#key `${selected}|${reloadTick}`}
        <DocView id={selected} onClose={stacked ? closeDoc : undefined} at={route?.at} onReload={reloadDoc} />
      {/key}
    {:else}
      <div class="empty center">{t("docs.select")}</div>
    {/if}
  </section>

  {#if selected && app.inspectorOpen}
    <aside class="inspector" aria-label={t("inspector.title")}>
      <div class="ihead">
        <button type="button" class="itab" class:on={inspTab === "entities"} onclick={() => (inspTab = "entities")}>{t("inspector.tab.entities")}</button>
        <button type="button" class="itab" class:on={inspTab === "provenance"} onclick={() => (inspTab = "provenance")}>{t("inspector.tab.provenance")}</button>
        {#if (noteId || choices.length > 0) && available("note.history")}
          <button type="button" class="itab" class:on={inspTab === "note"} onclick={() => (inspTab = "note")}>{t("inspector.tab.note")}</button>
        {/if}
        {#if available("llm.candidates")}
          <button type="button" class="itab" class:on={inspTab === "llm"} onclick={() => (inspTab = "llm")}>{t("inspector.tab.llm")}</button>
        {/if}
        <span class="spacer"></span>
        {#if navSource}
          <button type="button" class="link small" disabled={projectArchived()} onclick={() => selected && openClassify([selected])}>{t("classify.open")}</button>
        {/if}
        <button type="button" class="icon-button" title={t("action.inspector")} onclick={() => setInspectorOpen(false)}><Icon name="close" size={14} /></button>
      </div>
      <div class="ibody">
        <ErrorBox error={inspectorError} />
        {#if inspTab === "note" && (noteId || choices.length > 0)}
          <!-- 只有一条而选着的不是它：还没选，或选着的那条没了、面板因没存上的改动还留着。都要列出来，不然换不过去 -->
          {#if choices.length > 1 || (choices.length === 1 && !noteChoice)}
            <div class="section-title">{t("note.choose", { count: choices.length })}</div>
            {#each choices as entry (entry.note)}
              <button type="button" class="prov note-version note-choice" class:on={entry.note === noteId} aria-pressed={entry.note === noteId} disabled={busyNote !== null && busyNote === noteId} onclick={() => chooseNote(entry.note)}>
                {#if entry.origin}
                  <SafeText value={originSource(entry.origin)} /> · {timeText(entry.origin.recorded_at)} · {t("note.origin.versions", { count: entry.origin.versions })}
                  {#if needsId(entry, choices)}<span class="mono">{shortId(entry.note)}</span>{/if}
                {:else}
                  <span class="mono">{entry.note}</span>
                {/if}
                {#if !entry.current}<span class="muted small">{t("note.choose.old")}</span>{/if}
              </button>
            {/each}
          {/if}
          {#if noteId}
            {#if noteMismatch && noteChoice?.origin}
              <div class="box notice" role="status">
                {t("note.origin.mismatch")}<SafeText value={originSource(noteChoice.origin)} /> · {timeText(noteChoice.origin.recorded_at)}
              </div>
            {/if}
            {#key noteId}
              <NotePanel
                note={noteId}
                doc={selected}
                origin={choices.length > 1 || noteMismatch ? noteChoice?.origin : undefined}
                others={othersCount(choices, noteId)}
                onEdited={noteEdited}
                onDeleted={noteDeleted}
                onBusy={(note, busy) => (busyNote = busy ? note : null)}
                onDraft={(note, unsaved) => (draftNote = unsaved ? { doc: selected, note } : null)}
                onStale={() => (notesTick += 1)}
              />
            {/key}
          {:else}
            <div class="box notice" role="status">{chosenNote.lost ? t("note.choose.lost") : t("note.choose.first", { count: choices.length })}</div>
          {/if}
        {:else if inspTab === "llm"}
          {#key selected}<DocAnalysis doc={selected} onLocate={locateCandidate} />{/key}
        {:else if inspTab === "entities"}
          {#if selected}<RelatedFindings kind="doc" id={selected} {marks} />{/if}
          <DocEntities onExtract={() => reextract(selected)} extractBusy={app.job !== null || projectArchived()} />
          {#key selected}<ChildEntities doc={selected} />{/key}
        {:else}
          {#if navSource && selectedSummary}
            <DocClassification doc={selectedSummary} />
          {/if}
          {#if provenance}
            <div class="section-title">{t("inspector.provenance", { count: provenance.page.total })}</div>
            {#each provenance.provenance as entry (entry.provenance_id)}
              <div class="prov">
                <div><span class="tag">{label("method", entry.method)}</span> <SafeText value={timeText(entry.imported_at)} /></div>
                {#if entry.path}<div class="path mono"><SafeText value={entry.path} /></div>{/if}
                {#if entry.source}<div class="muted"><SafeText value={entry.source} /></div>{/if}
              </div>
            {/each}
          {/if}
          <div class="section-title">{t("inspector.actions")}</div>
          <div class="chip-row wrap">
            {#if available("doc.reparse")}
              <button type="button" class="sm" disabled={reparseBusy || projectArchived()} onclick={() => reparse(selected)}><Icon name="parse" size={14} /> {t("docs.reparse")}</button>
              <ReadAsActions doc={selected} disabled={reparseBusy || projectArchived()} onReparse={(readAs) => reparse(selected, readAs)} />
            {/if}
            <!-- 只有笔记出处的资料不能按资料删（核心要求改用 note delete，在“笔记”分页） -->
            {#if available("doc.delete") && provenance?.provenance.some((entry) => entry.method !== "note")}
              <button type="button" class="sm danger" disabled={deleteBusy || projectArchived()} onclick={() => removeDoc(selected)}><Icon name="trash" size={14} /> {t("docs.delete")}</button>
            {/if}
            {#if provenance?.provenance[0]}
              {@const first = provenance.provenance[0]}
              <button type="button" class="sm" onclick={() => navigate({ page: "docs", filters: { batch: first.batch_id } })}><Icon name="batch" size={14} /> {t("docs.same.batch")}</button>
            {/if}
          </div>
        {/if}
      </div>
    </aside>
  {/if}
</div>
