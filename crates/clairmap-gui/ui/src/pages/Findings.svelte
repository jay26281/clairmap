<script lang="ts">
  // 风险发现（gui.md 第 6.9 节，ADR-0053 D186、D190）：左边按严重度与类型分（计数取自 finding.stats），中间是列表，右边是详情与处置。
  // 发现算出来就可见，处置只覆盖与沉淀（不设“待确认”）；处置不弹确认框（保留历史、可恢复，command-api.md 第 19.3 节）。
  // 主体值按原值显示（D156），资料里的文字一律经 SafeText；证据跳原文先经 doc locate 核对（旧锚点不可用时只说明，不猜位置）。
  import { onDestroy, untrack } from "svelte";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import FindingPlaces from "../lib/components/FindingPlaces.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import ReadingUpdateHintBox from "../lib/components/ReadingUpdateHintBox.svelte";
  import ReextractBox from "../lib/components/ReextractBox.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import NotReadList from "../lib/components/NotReadList.svelte";
  import OcrSkippedBox from "../lib/components/OcrSkippedBox.svelte";
  import PartlyReadBox from "../lib/components/PartlyReadBox.svelte";
  import UnpublishedBox from "../lib/components/UnpublishedBox.svelte";
  import type { DocDetail, DocLocate } from "../lib/commands";
  import { confidenceText } from "../lib/confidence";
  import {
    decideParams,
    decisionDisposition,
    evidenceDocument,
    exportParams,
    evidenceLocateParams,
    FINDING_BANDS,
    FINDING_STATES,
    FINDING_TYPES,
    REASONS_FOR,
    reasonRequired,
    SEVERITIES,
    scoreText,
    shortValue,
    subjectText,
    type DecideAction,
    type ExportFormat,
    type ExportRows,
    caveatsOf,
    emptyText,
    exportCaveat,
    type FindingCoverage,
    type FindingExportResult,
    type FindingDecideResult,
    type FindingEvidence,
    type FindingFilters,
    type FindingItem,
    type FindingList,
    type FindingShow,
    type FindingStats,
    type ImpactItem,
    listParams,
    findingStep,
    receiptHolds,
    unfinishedText,
    resumeOffered,
    rulesChangedMode,
  } from "../lib/findings";
  import { everFound } from "../lib/overview-findings";
  import {
    applyDecided,
    batchDraftAfterPicks,
    detailMatches,
    draftAfterDecide,
    draftForAction,
    draftsOnSelect,
    decideNoticeKey,
    goneEmptyHint,
    initialDraft,
    jumpStillCurrent,
    listAfterLoad,
    newEvidenceCount,
    newEvidenceHint,
    offPageCount,
    pickedIds,
    rememberChanges,
    removePicked,
    sameDraft,
    syncRowFromDetail,
    togglePicked,
    type DecideDrafts,
    type PickedEntry,
  } from "../lib/finding-drafts";
  import { timeText } from "../lib/format";
  import { pickPaths, type Outcome } from "../lib/ipc";
  import { canConfirmCurrent, confirmationDeadline, confirmationExpired, confirmationKey, currentConfirmation, splitConfirmationSummary, watchConfirmationDeadline, withoutConfirmationCredential } from "../lib/notices";
  import { windowParts } from "../lib/graph";
  import { label, t } from "../lib/i18n";
  import { backgroundDoesRisk, notReadText, sandboxBlocked, unfinishedLeft, unreadText, unsupportedText } from "../lib/pipeline";
  import { followRisk } from "../lib/follow-risk.svelte";
  import { anyPaused, currentStall, currentStatus, nudgeRunner, setAllPaused } from "../lib/pipeline-state.svelte";
  import { DOCUMENT_TYPE } from "../lib/registry";
  import { latestOnly, oneByOne } from "../lib/click-reads";
  import { app, available, call, callUrgent, entityType, findingRunning, hasArg, navigate, openFailures, openOverlay, projectArchived, pushNotice, readRound, replaceRoute, startFindingRun, withProject } from "../lib/state.svelte";

  type Failure = { code: string; message: string; hint?: string } | null;
  type FindingsRoute = Extract<typeof app.route, { page: "findings" }>;

  const PAGE = 50;
  const ACTIONS: DecideAction[] = ["confirmed", "fixed", "false_positive", "accepted", "reopen"];
  const SORTS = ["severity", "score", "recent"] as const;
  const EXAMPLES = ["include", "exclude", "only"] as const;

  const route = $derived<FindingsRoute>(app.route.page === "findings" ? app.route : { page: "findings", filters: {} });
  const filters = $derived<FindingFilters>(route.filters ?? {});
  /** 筛选的内容（不看对象是不是同一个）：列表属于哪组筛选、名单要不要清空都按它认。 */
  const filterKey = $derived(confirmationKey(filters));
  const selected = $derived(route.selected ?? null);

  let width = $state(1200);
  const stacked = $derived(selected !== null && width < 1180);

  const decideOn = $derived(available("finding.decide"));
  const examplesOn = $derived(hasArg("finding.list", "examples"));

  function setRoute(patch: Partial<FindingsRoute>, push = true): void {
    const next: FindingsRoute = { ...route, ...patch };
    if (next.selected === undefined) {
      delete next.selected;
    }
    if (push) {
      navigate(next);
    } else {
      replaceRoute(next);
    }
  }

  function setFilter(patch: Partial<FindingFilters>): void {
    const next: FindingFilters = { ...filters, ...patch };
    for (const key of Object.keys(next) as (keyof FindingFilters)[]) {
      if (next[key] === undefined || next[key] === false) {
        delete next[key];
      }
    }
    setRoute({ filters: next, selected: undefined }, false);
  }

  // —— 读取怎么排 ——
  // 只读调用在后端一条接一条地做。用户点出来的列表、详情、跳原文走高优先，不排在补文件名、补片段后面；连着点几次只读最后一次。
  // 切回窗口的重读、补细节的读取走普通道，各自成轮：用户又点了、换了一条、离开页面，就摘掉还没轮到的。

  // 重抽做完、后台追平了：这一页要跟着换到下一步，不等用户离开再回来。列表与计数每一趟读都在它这里登记。
  const follow = followRisk(() => reread(), () => coverageMark, () => listError !== null);

  // —— 计数（finding stats） ——
  const statsRound = readRound();
  let stats = $state<FindingStats | null>(null);
  let statsMark = $state<number | null>(null);
  let statsSeq = 0;
  async function loadStats(): Promise<void> {
    if (!available("finding.stats")) {
      return;
    }
    statsSeq += 1;
    const mine = statsSeq;
    const reading = follow.begin();
    const outcome = await statsRound.call<FindingStats>("finding.stats", withProject({})).finally(() => reading.end());
    // 没读到时留着上一次的计数（重读失败不清空）；先发后到的旧计数不盖掉新的
    if (outcome.ok && mine === statsSeq) {
      stats = outcome.data ?? null;
      statsMark = reading.mark;
    }
  }
  function statCount(list: { code: string; count: number }[] | undefined, code: string): number {
    return list?.find((entry) => entry.code === code)?.count ?? 0;
  }
  const statTotal = $derived(stats ? stats.by_severity.reduce((sum, entry) => sum + entry.count, 0) : null);

  // —— 列表 ——
  let list = $state<FindingList | null>(null);
  let listMark = $state<number | null>(null);
  let listPlaceRevision = $state(0);
  let detailPlaceRevision = $state(0);
  let pageCursor = $state<string | undefined>(undefined);
  let listError = $state<Failure>(null);
  let listLoading = $state(false);
  let listSeq = 0;
  const listClicks = latestOnly();
  let listRound = readRound();
  /** 用户点出来、还没回来的那次列表读取。 */
  let listClick: Promise<void> | null = null;
  /** 眼前的 `list` 与 `pageCursor` 属于哪组筛选。 */
  let listKey = $state<string | null>(null);
  /** 换了筛选、新的还没读到：眼前还是旧筛选的行，淡显、不能勾进名单。 */
  const listOutdated = $derived(list !== null && listKey !== filterKey);

  /**
   * 读一页列表。游标只对它自己那组筛选有效：眼前的列表是别的筛选的（换了筛选、新的还没读到）时，
   * 不论谁来调（换筛选、拿回焦点、处置回执），都不带旧游标、没读到时也不留旧页。
   */
  function loadList(cursor?: string): Promise<void> {
    const reading = readList(cursor, true);
    listClick = reading;
    void reading.finally(() => {
      if (listClick === reading) {
        listClick = null;
      }
    });
    return reading;
  }
  async function readList(cursor: string | undefined, clicked: boolean): Promise<void> {
    listSeq += 1;
    const mine = listSeq;
    listRound.drop();
    const round = readRound();
    listRound = round;
    const key = filterKey;
    const prev = listKey === key ? { list, cursor: pageCursor } : { list: null, cursor: undefined };
    const requested = listKey === key ? cursor : undefined;
    if (clicked) {
      // 切回窗口的重读不算：它排着时翻页按钮照样能点
      listLoading = true;
    }
    const params = withProject(listParams(filters, (arg) => hasArg("finding.list", arg), PAGE, requested));
    const reading = follow.begin();
    const outcome = await (clicked ? listClicks.run(() => callUrgent<FindingList>("finding.list", params)) : round.call<FindingList>("finding.list", params)).finally(() => reading.end());
    if (!outcome || mine !== listSeq) {
      return;
    }
    // 重读、翻页没读到时留着旧的一页与旧游标，只报错（#303）；换了筛选没读到时不留旧筛选的结果
    const next = listAfterLoad(prev, requested, outcome);
    listKey = key;
    list = next.list;
    if (outcome.ok) {
      listMark = reading.mark;
      listPlaceRevision++;
    }
    pageCursor = next.cursor;
    listError = next.error;
    listLoading = false;
    noteChanges(outcome.data?.items ?? []);
  }

  // 筛选变了就从第一页读起。不论从哪里变的（这一页的条件、左栏“发现”、后退），内容真的变了才清空批量名单（#285）；
  // 后退回来筛选没变时名单与草稿都留着。
  let pickedKey = untrack(() => filterKey);
  $effect(() => {
    void JSON.stringify(filters);
    untrack(() => {
      if (pickedKey !== filterKey) {
        pickedKey = filterKey;
        setPicked([]);
      }
      void loadList();
    });
  });
  void loadStats();

  const coverage = $derived(list?.coverage ?? stats?.coverage ?? null);
  /** 手里的覆盖是第几趟读到的；从没读到过为 null。 */
  const coverageMark = $derived(list?.coverage ? listMark : stats?.coverage ? statsMark : null);

  // —— 风险分析（finding run）：首次分析与重算都是用户点了才开始（D155） ——
  // 按前台长任务跑（BUG-11）：在跑的状态与结果放在应用状态里，离开这一页再回来仍在；进度与停止在后台任务面板。
  const running = $derived(findingRunning());
  /** 另有长操作在跑（同一时间只有一个）：按钮不可用。 */
  const busy = $derived(app.job !== null);
  const lastRun = $derived(app.findingRun && app.findingRun.projectId === app.currentId ? app.findingRun : null);
  let seenRun = untrack(() => lastRun?.stamp ?? 0);
  $effect(() => {
    const stamp = lastRun?.stamp ?? 0;
    if (stamp !== seenRun) {
      seenRun = stamp;
      untrack(() => void reloadAfterRun());
    }
  });
  async function reloadAfterRun(): Promise<void> {
    await Promise.all([loadList(), loadStats()]);
    // 等的时候可能已离开这一页：高优先的读取摘不掉、照常做完，之后不再接着读
    if (alive && selected) {
      await loadDetail(selected);
    }
  }
  // 后台流水线会不会自己接着做风险分析（BUG-11）：决定“还有 N 份在做”还是“没做”，以及结果说明里写不写“后台会接着做”。
  // 暂停了任意一段时风险段也跟着停了，算不会（R1-1）。
  const backgroundRisk = $derived(backgroundDoesRisk(currentStatus(), anyPaused()));
  function run(mode: "all" | "retry" | "resume"): void {
    const params = mode === "all" ? { all: true as const } : mode === "retry" ? { retry_failed: true as const } : {};
    void startFindingRun(params, () => backgroundDoesRisk(currentStatus(), anyPaused()));
  }
  const runAll = $derived(available("finding.run") && hasArg("finding.run", "all"));
  const runRetry = $derived(available("finding.run") && hasArg("finding.run", "retry_failed"));
  const runResume = $derived(available("finding.run"));

  // —— 多选与批量处置 ——
  // 名单记下勾选时的样子（等级、标题、编号、状态），不从当前这一页推出来：不在本页的条目照样留着、照样能发。
  let picked = $state<PickedEntry[]>([]);
  /** 名单一律经这里改：名单清空时批量草稿回初始，增减成员不动（#285）。 */
  function setPicked(next: PickedEntry[]): void {
    picked = next;
    drafts.batch = batchDraftAfterPicks(drafts.batch, next);
    if (next.length === 0) {
      decideErrors.batch = null;
    }
  }
  function togglePick(item: FindingItem): void {
    setPicked(togglePicked(picked, item));
  }
  function isPicked(id: string): boolean {
    return picked.some((entry) => entry.id === id);
  }
  const offPage = $derived(offPageCount(picked, list?.items));
  /** 把勾选后状态有变化的条目记在名单上：只提醒，不拦；翻页后仍记得（#303）。只拿刚读到的行来比，不拿可能已过时的详情。 */
  function noteChanges(rows: readonly FindingItem[]): void {
    picked = rememberChanges(picked, rows);
  }

  // —— 详情 ——
  let detail = $state<FindingShow | null>(null);
  function unplacedTitle(item: FindingEvidence): string {
    const doc = "document_id" in item.reference ? item.reference.document_id : undefined;
    const count = detail?.unplaced_evidence?.find((entry) => entry.document_id === doc)?.new_count ?? 1;
    return t("findings.detail.evidence.unplaced.title", { count });
  }
  let detailError = $state<Failure>(null);
  let detailSeq = 0;
  /** 有一次整份的详情读取没回来：用户点出来的，还是切回窗口的重读。 */
  let detailReading: "clicked" | "reread" | null = null;
  const detailClicks = latestOnly();
  let detailRound = readRound();
  /** 用户点出来、还没回来的那次详情读取（换一条、再加载一些）。 */
  let detailClick: Promise<void> | null = null;
  function clickedDetail(reading: Promise<void>): Promise<void> {
    detailClick = reading;
    void reading.finally(() => {
      if (detailClick === reading) {
        detailClick = null;
      }
    });
    return reading;
  }
  const showUrgent = (params: object): Promise<Outcome<FindingShow> | null> => detailClicks.run(() => callUrgent<FindingShow>("finding.show", params));
  /** 正在读的那条的第一页：点了别的又点回来，接着用它，不读两次。之后有过写操作的不能用。 */
  let flying: { id: string; reading: Promise<Outcome<FindingShow>> } | null = null;
  function firstPage(id: string, reuse: boolean): Promise<Outcome<FindingShow> | null> {
    if (reuse && flying?.id === id) {
      detailClicks.drop();
      return flying.reading;
    }
    if (!reuse) {
      // 要的是此刻之后的状态：正在读的那次不能再接着用
      flying = null;
    }
    // 点的是别的一条：先留着正在读的那次，轮到这条真正开始读时才替换
    return detailClicks.run(() => {
      const mine = { id, reading: callUrgent<FindingShow>("finding.show", withProject({ id })) };
      flying = mine;
      void mine.reading.finally(() => {
        if (flying === mine) {
          flying = null;
        }
      });
      return mine.reading;
    });
  }
  let moreLoading = $state(false);
  /** 详情里已展开几页证据，与想要展开几页：重读把想要的页数一起读回来，不收回第 1 页、不漏中间的页。 */
  let evidencePages = 1;
  let wantedPages = 1;

  function loadDetail(id: string, reuse = false): Promise<void> {
    return clickedDetail(readDetail(id, true, reuse));
  }
  async function readDetail(id: string, clicked: boolean, reuse = false): Promise<void> {
    detailSeq += 1;
    const mine = detailSeq;
    detailReading = clicked ? "clicked" : "reread";
    detailRound.drop();
    const round = readRound();
    detailRound = round;
    // 切回窗口的重读走普通道
    const read = (params: object): Promise<Outcome<FindingShow> | null> => (clicked ? showUrgent(params) : round.call<FindingShow>("finding.show", params));
    const outcome = await (clicked ? firstPage(id, reuse) : read(withProject({ id })));
    if (!outcome || mine !== detailSeq) {
      return;
    }
    let shown = outcome.data;
    let error = outcome.ok ? null : (outcome.error ?? null);
    let pages = 1;
    // 游标用这一次重读给的，不用重读之前的；读的途中点了“再加载一些”，wantedPages 会变大，接着读
    while (shown?.next_cursor && pages < wantedPages) {
      const more = await read(withProject({ id, cursor: shown.next_cursor }));
      if (!more || mine !== detailSeq) {
        return;
      }
      if (!more.data) {
        error = more.error ?? null;
        break;
      }
      shown = { ...shown, evidence: [...shown.evidence, ...more.data.evidence], next_cursor: more.data.next_cursor };
      pages += 1;
    }
    detailReading = null;
    moreLoading = false;
    if (shown) {
      evidencePages = pages;
      detailPlaceRevision++;
    }
    wantedPages = evidencePages;
    // 重读同一条失败时留着读到过的详情，只报错
    detail = shown ?? (detailMatches(detail, id) ? detail : null);
    detailError = error;
    if (shown) {
      // 列表行与详情一致：同编号的行改成详情里的状态与处置（#303）
      syncRowFromDetail(list?.items, shown);
      noteChanges([shown.finding]);
    }
    if (detail) {
      // 没读到而留着旧详情时也补：换走时没读到的名字让出了位置
      loadEvidence(detail.evidence, detail.evidence_counts);
    }
  }

  async function moreEvidence(): Promise<void> {
    if (!detail?.next_cursor || !selected || moreLoading) {
      return;
    }
    moreLoading = true;
    wantedPages = evidencePages + 1;
    if (detailReading === "clicked") {
      // 正在整份地读：手里的游标是之前的，多要的这一页由它一起读回来
      return;
    }
    if (detailReading === "reread") {
      // 切回窗口的重读排在普通道：摘掉它，改走高优先，连同多要的这一页一起读
      await loadDetail(selected);
      return;
    }
    await clickedDetail(readMore(selected, detail.next_cursor));
  }
  async function readMore(id: string, cursor: string): Promise<void> {
    const mine = detailSeq;
    const outcome = await showUrgent(withProject({ id, cursor }));
    if (!outcome || mine !== detailSeq) {
      // 等的时候开始了重读或换了详情：重读按 wantedPages 读，这一页不再接上去
      return;
    }
    moreLoading = false;
    if (!outcome.data || !detail) {
      wantedPages = evidencePages;
      detailError = outcome.error ?? null;
      return;
    }
    evidencePages = wantedPages;
    detail.evidence = [...detail.evidence, ...outcome.data.evidence];
    detail.next_cursor = outcome.data.next_cursor;
    loadEvidence(outcome.data.evidence, []);
  }

  $effect(() => {
    const id = selected;
    untrack(() => {
      drafts = draftsOnSelect(drafts);
      decideErrors.single = null;
      evidencePages = 1;
      wantedPages = 1;
      moreLoading = false;
      newEvidenceRound();
      jumpClicks.drop();
      if (id) {
        void loadDetail(id, true);
      } else {
        detailSeq += 1;
        detailClicks.drop();
        detailRound.drop();
        detailReading = null;
        detail = null;
        detailError = null;
      }
    });
  });

  function select(id: string): void {
    if (id === selected) {
      // 再点同一行：路由不变，照样重读一次详情
      void loadDetail(id);
      return;
    }
    setRoute({ selected: id });
  }

  // —— 别处改了状态（命令行、另一个窗口）：拿回焦点、重新可见时重读（#303） ——
  // 重读当前这一页（保留游标）、统计与详情；名单与两份草稿不动。不轮询。
  // 上一轮没回来就不另起一轮；期间又离开过再回来的，等它回来后补一轮，免得漏掉那段时间里别处的改动。
  let away = false;
  let rereading: Promise<void> | null = null;
  let rereadAgain = false;
  function refreshOnReturn(): void {
    const left = away;
    away = false;
    // 同一次切回的第二个事件（拿回焦点与重新可见）：已经在重读，不再补
    if (!rereading || left) {
      void reread();
    }
  }
  /** 重读一轮；正在重读时记下来，等它回来后再读一轮，此刻之前的改动不会漏。 */
  function reread(): Promise<void> {
    if (rereading) {
      rereadAgain = true;
      return rereading;
    }
    rereading = rereadAll();
    return rereading;
  }
  async function rereadAll(): Promise<void> {
    try {
      do {
        rereadAgain = false;
        await Promise.all([rereadList(), loadStats(), rereadDetail()]);
      } while (rereadAgain && alive);
    } finally {
      rereading = null;
    }
  }
  // 用户点的那次还没回来：等它读到再重读，不顶掉点击
  async function rereadList(): Promise<void> {
    while (listClick) {
      await listClick;
    }
    if (alive) {
      await readList(pageCursor, false);
    }
  }
  async function rereadDetail(): Promise<void> {
    while (detailClick) {
      await detailClick;
    }
    if (alive && selected) {
      await readDetail(selected, false);
    }
  }
  /** 有没有算出过发现。 */
  const known = $derived(everFound(stats) || (list?.items.length ?? 0) > 0);
  /** 一次只给一步，做完才出下一步；覆盖还在头一次读时为 null。回执与下面的说明都看它。 */
  const step = $derived(findingStep(coverage, known, follow.extracting, follow.left !== null, follow.halt?.why ?? null, follow.hand));
  function onAway(): void {
    away = true;
  }
  function onVisibility(): void {
    if (document.visibilityState === "visible") {
      refreshOnReturn();
    } else {
      onAway();
    }
  }

  // —— 证据：文件名与原文片段 ——
  let names = $state<Record<string, string>>({});
  type Snippet = { state: "loading" } | { state: "exact"; located: DocLocate } | { state: "superseded" } | { state: "none" };
  let snippets = $state<Record<string, Snippet>>({});

  function evidenceKey(item: FindingEvidence, index: number): string {
    const ref = item.reference;
    switch (ref.kind) {
      case "mention":
        return `m:${ref.mention_id}:${item.role}`;
      case "relation":
        return `r:${ref.relation_id}:${item.role}`;
      case "external_reference":
        return `x:${ref.document_id}:${ref.target_key}:${index}`;
      case "document":
        return `d:${ref.document_id}:${item.role}`;
    }
  }

  // 离开发现页后，没轮到的读取都不再做（从证据进了阅读器，这几路读取还在后台跑，拖慢别的页面）。
  let alive = true;
  onDestroy(() => {
    alive = false;
    listSeq += 1;
    detailSeq += 1;
    listClicks.drop();
    detailClicks.drop();
    jumpClicks.drop();
    newEvidenceRound();
    for (const round of [statsRound, listRound, detailRound, evidenceRound]) {
      round.drop();
    }
    invalidateExportConfirmation();
  });

  function nameFrom(outcome: Outcome<DocDetail>, doc: string): string {
    const found = outcome.data?.document;
    return found ? DOCUMENT_TYPE.name(found) || t("docs.note.untitled") : doc;
  }
  function snippetFrom(data: DocLocate | undefined): Snippet {
    return data?.state === "exact" ? { state: "exact", located: data } : data?.state === "superseded" ? { state: "superseded" } : { state: "none" };
  }

  // 补文件名、补片段：各自一条接一条，点击前面最多只排着这两条。换一条发现就换一轮，没轮到的摘掉；已读到的留着，回来不重读。
  let evidenceRound = readRound();
  /** 这一轮要补的：占着位（名字写空串、片段写 loading），整轮摘掉时没读到的要让出来，下次才会再取。 */
  let askedNames: string[] = [];
  let askedSnippets: string[] = [];
  const nameReads = oneByOne(async (doc: string) => {
    if (names[doc]) {
      return;
    }
    const outcome = await evidenceRound.call<DocDetail>("doc.show", withProject({ document: doc }));
    if (!outcome.dropped) {
      names[doc] = nameFrom(outcome, doc);
    }
  });
  const snippetReads = oneByOne(async ({ item, key }: { item: FindingEvidence; key: string }) => {
    const params = evidenceLocateParams(item, app.currentId);
    if (!params || snippets[key]?.state !== "loading") {
      return;
    }
    const outcome = await evidenceRound.call<DocLocate>("doc.locate", params);
    if (!outcome.dropped) {
      snippets[key] = snippetFrom(outcome.data ?? undefined);
    }
  });

  function newEvidenceRound(): void {
    nameReads.clear();
    snippetReads.clear();
    evidenceRound.drop();
    evidenceRound = readRound();
    for (const doc of askedNames) {
      if (names[doc] === "") {
        delete names[doc];
      }
    }
    for (const key of askedSnippets) {
      if (snippets[key]?.state === "loading") {
        delete snippets[key];
      }
    }
    askedNames = [];
    askedSnippets = [];
  }

  function loadEvidence(evidence: FindingEvidence[], counts: { document_id: string }[]): void {
    if (!alive) {
      return;
    }
    const docs = [...new Set([...evidence.flatMap((item) => evidenceDocument(item) ?? []), ...counts.map((entry) => entry.document_id)])];
    const wanted = docs.filter((doc) => names[doc] === undefined);
    const located = available("doc.locate") ? evidence.map((item, index) => ({ item, key: evidenceKey(item, index) })).filter((entry) => snippets[entry.key] === undefined) : [];
    for (const doc of wanted) {
      names[doc] = "";
    }
    for (const entry of located) {
      snippets[entry.key] = evidenceLocateParams(entry.item, app.currentId) ? { state: "loading" } : { state: "none" };
    }
    askedNames.push(...wanted);
    askedSnippets.push(...located.map((entry) => entry.key));
    nameReads.push(wanted);
    snippetReads.push(located);
  }

  let jumpStep = 0;
  /** 连着点几条证据：只有最后一条要跳，中间的位置不读。 */
  const jumpClicks = latestOnly();
  /**
   * 跳到原文：提及证据用 doc locate 核对过的锚点（解析代、块、区间）在阅读器里高亮；片段还没取到时先取一次。
   * 资料已换代或找不到时只打开资料，不猜位置。其余证据打开资料（有块时滚到那一块）。
   */
  async function openEvidence(item: FindingEvidence, key: string): Promise<void> {
    const ref = item.reference;
    jumpStep += 1;
    // 读原文位置要等一会儿：回来时已离开这一页、选中的发现变了、或又点了别的证据，就不跳（#284）
    const ticket = { selected, step: jumpStep };
    if (ref.kind === "mention") {
      let snippet = snippets[key];
      const params = evidenceLocateParams(item, app.currentId);
      if (snippet?.state !== "exact" && snippet?.state !== "superseded" && params && available("doc.locate")) {
        const outcome = await jumpClicks.run(() => callUrgent<DocLocate>("doc.locate", params));
        if (!outcome || !alive || !jumpStillCurrent(ticket, { selected, step: jumpStep })) {
          return;
        }
        snippet = snippetFrom(outcome.data ?? undefined);
        snippets[key] = snippet;
      }
      const location = snippet?.state === "exact" ? snippet.located.location : undefined;
      if (location?.type === "block") {
        navigate({
          page: "docs",
          filters: {},
          doc: ref.document_id,
          at: { query: "", evidence: { mention: ref.mention_id, generation: location.generation, pieces: [{ block_id: ref.block_id, span: ref.span }] }, step: jumpStep },
        });
        return;
      }
      navigate({ page: "docs", filters: {}, doc: ref.document_id });
      return;
    }
    if (ref.kind === "external_reference") {
      navigate({ page: "docs", filters: {}, doc: ref.document_id, ...(ref.block_id ? { at: { query: "", block: ref.block_id, step: jumpStep } } : {}) });
      return;
    }
    if (ref.kind === "document") {
      navigate({ page: "docs", filters: {}, doc: ref.document_id });
    }
  }

  function openSubject(item: FindingItem): void {
    const subject = item.subject;
    if (subject.kind === "entity") {
      navigate({ page: "entities", selected: subject.entity_id });
    } else if (subject.kind === "document") {
      navigate({ page: "docs", filters: {}, doc: subject.document_id });
    }
  }

  function openImpact(entry: ImpactItem): void {
    if (entry.reference.role === "document") {
      navigate({ page: "docs", filters: {}, doc: entry.reference.id });
    } else {
      navigate({ page: "entities", selected: entry.reference.id });
    }
  }

  const impactGroups = $derived.by(() => {
    const groups = new Map<string, ImpactItem[]>();
    for (const entry of detail?.impact ?? []) {
      groups.set(entry.reference.role, [...(groups.get(entry.reference.role) ?? []), entry]);
    }
    return [...groups];
  });

  // —— 处置（finding decide）：不弹确认框，保留历史，可恢复 ——
  // 单条（详情里）与批量（名单上）各用一份草稿（#282、#283、#285）：换详情只重置单条的，
  // 批量的只在名单清空或批量提交成功后重置。
  type DraftKind = keyof DecideDrafts;
  let drafts = $state<DecideDrafts>({ single: initialDraft(), batch: initialDraft() });
  let deciding = $state(false);
  /** 处置的报错也各归各的：单条的换详情就清，批量的名单清空就清。 */
  let decideErrors = $state<Record<DraftKind, Failure>>({ single: null, batch: null });
  let placeWarning = $state<{ project: typeof app.currentId; receipt: FindingDecideResult } | null>(null);
  function formParams(ids: string[], kind: DraftKind): Record<string, unknown> | null {
    return decideParams(ids, drafts[kind].action, drafts[kind]);
  }

  function pickAction(kind: DraftKind, action: DecideAction): void {
    drafts[kind] = draftForAction(drafts[kind], action);
  }

  async function decide(ids: string[], kind: DraftKind): Promise<void> {
    // 点击这一刻的动作：提示按它写，不在等回执之后再读草稿（#301）
    const action = drafts[kind].action;
    const sent = $state.snapshot(drafts[kind]);
    const target = selected;
    const project = app.currentId;
    const params = formParams(ids, kind);
    if (!params) {
      decideErrors[kind] = { code: "USAGE", message: t("findings.decide.invalid") };
      return;
    }
    deciding = true;
    const outcome = await call<FindingDecideResult>("finding.decide", withProject(params));
    deciding = false;
    if (!outcome.ok) {
      const error = outcome.error ?? null;
      const inPlace = alive && (kind === "single" ? selected === target : picked.some((entry) => ids.includes(entry.id)));
      if (inPlace) {
        decideErrors[kind] = error;
      }
      if (error && (!inPlace || (kind === "batch" && stacked))) {
        // 提交的那一条、那一批已经不在眼前（不写到别的发现下面），或窄窗口里批量栏被详情盖住：另给一条提示
        pushNotice(t("findings.decide.failed", { count: ids.length, message: error.message }));
      }
      return;
    }
    // 等回执时用户可能已换详情、改了草稿、另勾了几条：只收走这次提交的，后写的、后勾的不动
    const count = outcome.data?.items.length ?? ids.length;
    if (outcome.data && (outcome.data.remaining_places?.length || outcome.data.place_check_incomplete)) {
      placeWarning = { project, receipt: outcome.data };
    }
    // 处置之前发出的详情读取不能再接着用
    flying = null;
    // 核心给出了处置后的显示状态：先改在列表与详情上，再在后台重取（读取可能要几秒）
    const states = new Map((outcome.data?.items ?? []).map((entry) => [entry.id, entry.state]));
    applyDecided(list?.items, detail, states);
    pushNotice(t(decideNoticeKey(action), { count }), { sticky: false });
    if (kind === "single") {
      // 处置详情里的这一条不动名单
      if (selected === target) {
        decideErrors.single = null;
        if (sameDraft(sent, drafts.single)) {
          drafts.single = draftAfterDecide(drafts.single);
        }
      }
    } else {
      decideErrors.batch = null;
      // 名单收空时批量草稿一律回初始（#285），还有后勾的就留着
      setPicked(picked.filter((entry) => !ids.includes(entry.id)));
    }
    noteChanges([...(list?.items ?? []), ...(detail ? [detail.finding, ...detail.related] : [])].filter((row) => states.has(row.id)));
    if (alive) {
      void Promise.all([loadList(pageCursor), loadStats(), ...(selected ? [loadDetail(selected)] : [])]);
    }
  }

  // —— 导出（finding export）：沿用当前筛选；缺省含原值，可选不含（不导出值这一列） ——
  const exportOn = $derived(available("finding.export"));
  let exportOpen = $state(false);
  let exportForm = $state<{ format: ExportFormat; rows: ExportRows; withValues: boolean }>({ format: "csv", rows: "finding", withValues: true });
  let exporting = $state(false);
  let exportError = $state<Outcome<FindingExportResult>["error"] | null>(null);
  let exportRetry = $state<{ scope: string; out: string; credential: string; expiresAt: number } | null>(null);
  let exportRevision = 0;

  function exportScope(): string {
    return confirmationKey({ project: app.currentId, filters, form: exportForm });
  }

  function invalidateExportConfirmation(): void {
    exportRevision += 1;
    exportRetry = null;
    exportError = null;
  }

  let previousExportScope: string | undefined;
  $effect(() => {
    const scope = exportScope();
    if (previousExportScope !== undefined && previousExportScope !== scope) {
      invalidateExportConfirmation();
    }
    previousExportScope = scope;
  });

  function expireExportConfirmation(): boolean {
    if (!exportRetry || !confirmationExpired(exportRetry.expiresAt)) return false;
    exportRetry = null;
    if (exportError && canConfirmCurrent(exportError)) exportError = splitConfirmationSummary(exportError, true);
    return true;
  }

  $effect(() => {
    const pending = exportRetry;
    if (!pending) return;
    return watchConfirmationDeadline(pending.expiresAt, () => {
      if (exportRetry === pending) expireExportConfirmation();
    });
  });

  function changeExportForm(patch: Partial<typeof exportForm>): void {
    invalidateExportConfirmation();
    Object.assign(exportForm, patch);
  }

  function toggleExport(): void {
    exportOpen = !exportOpen;
    invalidateExportConfirmation();
  }

  async function runExport(): Promise<void> {
    invalidateExportConfirmation();
    const scope = exportScope();
    const revision = exportRevision;
    const [out] = await pickPaths(exportForm.format === "csv" ? "save-csv" : "save-json");
    if (!out || revision !== exportRevision || scope !== exportScope() || !exportOpen) {
      return;
    }
    await writeExport(out);
  }

  function canRetryExport(): boolean {
    return exportRetry !== null && !confirmationExpired(exportRetry.expiresAt) && exportRetry.scope === exportScope();
  }

  async function retryExport(): Promise<void> {
    if (expireExportConfirmation()) return;
    const pending = exportRetry;
    if (!pending || exporting) return;
    if (pending.scope !== exportScope()) {
      invalidateExportConfirmation();
      return;
    }
    await writeExport(pending.out, pending.credential);
  }

  async function writeExport(out: string, credential?: string): Promise<void> {
    const scope = exportScope();
    const revision = exportRevision;
    exportRetry = null;
    exportError = null;
    exporting = true;
    const params = withProject(exportParams(filters, (arg) => hasArg("finding.export", arg), out, exportForm));
    const sentAt = performance.now();
    const outcome = await call<FindingExportResult>("finding.export", {
      ...params, ...(credential ? { current: true, current_confirmation: credential } : {}),
    });
    exporting = false;
    if (params.project !== app.currentId || !exportOpen) {
      return;
    }
    const data = outcome.data;
    if (outcome.ok && data) {
      const unread = unreadText(data);
      pushNotice(`${t(data.with_values ? "findings.export.done" : "findings.export.done.novalues", { count: data.items })}${exportCaveat(data)}${unread}`, { sticky: unread !== "" || exportCaveat(data) !== "" });
      exportOpen = false;
    } else if (outcome.error && revision === exportRevision && scope === exportScope()) {
      const error = outcome.error;
      const credential = currentConfirmation(error);
      const expiresAt = confirmationDeadline(error, sentAt);
      const timely = expiresAt !== undefined && !confirmationExpired(expiresAt);
      if (credential && timely) {
        exportRetry = { scope, out, credential, expiresAt };
      }
      exportError = credential && !timely ? splitConfirmationSummary(error, true) : withoutConfirmationCredential(error);
    }
  }

  function filterChip(kind: "doc" | "entity" | "rule"): string | null {
    const value = filters[kind];
    if (!value) {
      return null;
    }
    if (kind === "doc") {
      return t("findings.filter.doc", { name: names[value] || value });
    }
    if (kind === "entity") {
      return t("findings.filter.entity", { name: entityNames[value] || value });
    }
    return t("findings.filter.rule", { name: value });
  }
  /** 实体筛选的条件上写实体的值（从实体页带进来时路由里只有 ID）。 */
  let entityNames = $state<Record<string, string>>({});
  $effect(() => {
    const id = filters.entity;
    if (id && entityNames[id] === undefined && available("entity.show")) {
      untrack(() => {
        entityNames[id] = "";
        void call<{ entity: { label: string } }>("entity.show", withProject({ id })).then((outcome) => {
          entityNames[id] = outcome.data?.entity.label ?? "";
        });
      });
    }
  });
  $effect(() => {
    const doc = filters.doc;
    if (doc && names[doc] === undefined) {
      untrack(() => {
        // 筛选条上的名字不跟着某一条发现，换一条不能把它摘掉
        names[doc] = "";
        void callUrgent<DocDetail>("doc.show", withProject({ document: doc })).then((outcome) => (names[doc] = nameFrom(outcome, doc)));
      });
    }
  });
</script>

<svelte:window bind:innerWidth={width} onfocus={refreshOnReturn} onblur={onAway} />
<svelte:document onvisibilitychange={onVisibility} />

{#snippet severityTag(severity: string)}
  <span class={`tag risk-${severity}`}>{label("finding.severity", severity)}</span>
{/snippet}

{#snippet markers(item: FindingItem)}
  {#if item.model_only}<span class="tag" title={t("findings.tag.model.title")}>{t("findings.tag.model")}</span>{/if}
  {#if item.example_only}<span class="tag example-tag" title={t("findings.tag.example.title")}>{t("findings.tag.example")}</span>{/if}
  {#if item.stale}<span class="tag" title={t("findings.tag.stale.title")}>{t("findings.tag.stale")}</span>{/if}
  {#if item.new_evidence_since_decision}
    <span class="tag warn-tag" title={t("findings.tag.new_evidence.title", { count: item.new_evidence_since_decision })}>{t("findings.tag.new_evidence", { count: item.new_evidence_since_decision })}</span>
  {/if}
  {#if item.acceptance_expired}<span class="tag warn-tag">{t("findings.tag.expired")}</span>{/if}
  {#if item.places_incomplete}<span class="tag warn-tag">{t("findings.places.incomplete")}</span>{/if}
{/snippet}

{#snippet decisionPlaceWarning()}
  {#if placeWarning && placeWarning.project === app.currentId}
    <div class="box warn" role="status">
      <div class="row">
        <span>{t(placeWarning.receipt.place_check_incomplete ? "findings.places.check_failed" : "findings.places.removed")}</span>
        <button type="button" class="icon-button" aria-label={t("overlay.close")} onclick={() => (placeWarning = null)}><Icon name="close" size={12} /></button>
      </div>
      {#each placeWarning.receipt.remaining_places ?? [] as warning (warning.document.document_id)}
        <FindingPlaces document={warning.document} initial={warning.places} incomplete={placeWarning.receipt.place_check_incomplete} />
      {/each}
    </div>
  {/if}
{/snippet}

<!-- pickable：主列表的行可勾进批量名单；详情里“其他发现”的行不画复选框（#281）。 -->
{#snippet findingRow(item: FindingItem, pickable: boolean)}
  {@const value = subjectText(item.subject)}
  <div class="finding-row">
    {#if decideOn && pickable}
      <input type="checkbox" class="row-pick" aria-label={t("findings.select.row")} checked={isPicked(item.id)} disabled={listOutdated} onchange={() => togglePick(item)} />
    {/if}
    <button type="button" class="item" class:on={item.id === selected} onclick={() => select(item.id)}>
      <span class="item-main">
        <span class="item-head">
          {@render severityTag(item.severity)}
          <span class="item-name ell">{item.title}</span>
          <span class={`tag finding-${item.state}`}>{label("finding.state", item.state)}</span>
        </span>
        {#if value}
          <span class="item-sub"><span class="ell mono"><SafeText value={shortValue(value)} mode="content" /></span></span>
        {/if}
        <span class="item-sub">
          <span class="ell">{label("finding.type", item.type)} · {t("findings.counts", { evidence: item.evidence_count, documents: item.document_count, impact: item.impact_count })}</span>
          <span class="spacer"></span>
          {@render markers(item)}
          <span class={`tag band-${item.band}`} title={confidenceText(item.confidence)}>{label("confidence.band", item.band)}</span>
          <span class="muted small" title={t("findings.detail.score")}>{scoreText(item.score)}</span>
        </span>
      </span>
    </button>
  </div>
  {#each item.document_places ?? [] as document (document.document_id)}
    <FindingPlaces {document} revision={pickable ? listPlaceRevision : detailPlaceRevision} incomplete={item.places_incomplete} />
  {/each}
{/snippet}

{#snippet decideForm(ids: string[], kind: DraftKind)}
  <!-- 再登记会让新增证据从这次处置算起（findings.md 第 6.1 节）：按钮旁写一句，不弹确认、不拦（#308） -->
  {@const newEvidence = kind === "single" ? (newEvidenceHint(detail?.finding) ? 1 : 0) : newEvidenceCount(picked, list?.items ?? [])}
  {#if projectArchived()}
    <div class="muted">{t("findings.decide.archived")}</div>
  {:else}
    <div class="form decide-form">
      <div class="chip-row wrap" role="group" aria-label={t("findings.decide.action")}>
        {#each ACTIONS as action (action)}
          <button type="button" class="chip" class:on={drafts[kind].action === action} onclick={() => pickAction(kind, action)}>{label("finding.action", action)}</button>
        {/each}
      </div>
      {#if drafts[kind].action !== "reopen"}
        <label>
          <span>{t("findings.decide.reason")}</span>
          <select bind:value={drafts[kind].reason}>
            <option value="">{reasonRequired(drafts[kind].action) ? t("findings.decide.reason.pick") : t("findings.decide.reason.none")}</option>
            {#each REASONS_FOR[drafts[kind].action] as reason (reason)}<option value={reason}>{label("finding.reason", reason)}</option>{/each}
          </select>
        </label>
        {#if drafts[kind].action === "accepted"}
          <label><span>{t("findings.decide.until")}</span><input type="date" bind:value={drafts[kind].until} /></label>
        {/if}
        <label><span>{t("findings.decide.note")}</span><textarea rows="2" bind:value={drafts[kind].note}></textarea></label>
      {/if}
      <div class="row">
        <button type="button" class="primary" disabled={deciding || formParams(ids, kind) === null} onclick={() => decide(ids, kind)}>
          {drafts[kind].action === "reopen" ? t("findings.decide.reopen") : kind === "batch" ? t("findings.decide.submit.batch", { count: ids.length }) : t("findings.decide.submit.one")}
        </button>
        {#if newEvidence > 0 && drafts[kind].action !== "reopen"}
          <span class="muted small">{kind === "single" ? t("findings.decide.new_evidence") : t("findings.batch.new_evidence", { count: newEvidence })}</span>
        {/if}
      </div>
      <ErrorBox error={decideErrors[kind]} />
    </div>
  {/if}
{/snippet}

{#snippet workingBox()}
  <div class="box notice" role="status">
    <div>
      {follow.left ? t("findings.coverage.working", { count: follow.left.toLocaleString() }) : t("findings.coverage.working.now")}
      <button type="button" class="link" onclick={() => openOverlay("activity")}>{t("findings.coverage.open")}</button>
    </div>
  </div>
{/snippet}

{#snippet reextractingBox()}
  <!-- 份数随后台变，状态里的比这一页读到的新 -->
  {@const status = currentStatus()}
  {@const left = (status ? status.reextract?.reextracting : coverage?.reextracting) ?? 0}
  <div class="box notice" role="status">
    <div>
      {#if left === 0}
        {t("findings.coverage.reextracting.now")}
      {:else}
        {t(anyPaused() && !follow.extracting ? "findings.coverage.reextracting.paused" : "findings.coverage.reextracting", { count: left.toLocaleString() })}
      {/if}
      <button type="button" class="link" onclick={() => openOverlay("activity")}>{t("findings.coverage.open")}</button>
    </div>
  </div>
{/snippet}

<!-- 还有几份没处理完、删掉的还在清理：不管下面是哪一步都写。没有别的步骤时，后台停着的原因与接着做的按钮也在这里。 -->
{#snippet unfinishedBox(coverage: FindingCoverage)}
  {@const status = currentStatus()}
  {@const sandbox = status ? sandboxBlocked(status) : (coverage.unfinished_sandbox ?? 0)}
  {@const only = step === "unfinished"}
  {@const stall = anyPaused() ? null : currentStall()}
  <!-- 份数随后台变，状态里的比这一页读到的新 -->
  <div class="box notice" role="status">
    <div>
      {#if coverage.unfinished}{unfinishedText(unfinishedLeft(status) ?? coverage.unfinished, sandbox)}{/if}
      {#if coverage.cleaning}{t("findings.cleaning")}{/if}
      {#if anyPaused()}
        {t("findings.halt.paused")}
      {:else if only && stall}
        {t(`findings.halt.${stall.why}`)}{#if stall.message}<SafeText value={stall.message} mode="content" />{/if}
      {:else if only && !sandbox}
        {t("findings.unfinished.itself")}
      {/if}
      <button type="button" class="link" onclick={() => openOverlay("activity")}>{t("findings.coverage.open")}</button>
    </div>
    {#if anyPaused()}
      <div class="row"><button type="button" onclick={() => setAllPaused(false)}>{t("findings.halt.resume")}</button></div>
    {:else if only && stall}
      <div class="row">
        {#if follow.halt?.riskOnly && runResume}
          <button type="button" disabled={busy} onclick={() => run("resume")}>{running ? t("findings.run.busy") : t("findings.run.resume")}</button>
        {:else}
          <button type="button" onclick={nudgeRunner}>{t("findings.halt.continue")}</button>
        {/if}
      </div>
    {/if}
  </div>
{/snippet}

{#snippet coverageBox()}
  {#if running}
    <div class="box notice" role="status">
      {t("findings.run.running")}
      <button type="button" class="link" onclick={() => openOverlay("activity")}>{t("findings.coverage.open")}</button>
    </div>
  {:else if lastRun && receiptHolds(lastRun.reextract ?? false, step, follow.extracting)}
    <div class={lastRun.ok ? "muted small" : "box warn"} role={lastRun.ok ? "status" : "alert"}>
      {lastRun.ok ? "" : t("findings.run.failed")}<SafeText value={lastRun.text} mode="content" />
    </div>
  {/if}
  {#if follow.extracting}
    {@render reextractingBox()}
  {:else if step === "reading"}
    <!-- 手里的是旧的：它说的一样都不写 -->
    <div class="box notice" role="status">{t("findings.halt.reading")}</div>
  {:else if step === "unread"}
    <div class="box notice" role="status">
      <div>{t(coverage ? "findings.halt.unread" : "findings.halt.unread.none")}</div>
      <div class="row"><button type="button" onclick={() => follow.retry()}>{t("findings.halt.reread")}</button></div>
    </div>
  {:else if step === "working" && follow.hand !== "new"}
    {@render workingBox()}
  {:else if coverage}
    {@const rulesMode = rulesChangedMode(coverage)}
    {#if coverage.count_only?.length}
      <div class="box notice" role="status">
        {t("findings.run.count_only", { count: coverage.count_only.length, ids: coverage.count_only.join("、") })}
      </div>
    {/if}
    {#if (coverage.unfinished || coverage.cleaning) && !projectArchived()}{@render unfinishedBox(coverage)}{/if}
    {#if projectArchived()}
      <!-- 归档项目什么都不能做：只说不全，不给点不了的按钮 -->
      {#if step !== null}<div class="box notice">{t("findings.coverage.archived")}</div>{/if}
    {:else if step === "working"}
      {@render workingBox()}
    {:else if step === "halted" && follow.halt}
      {@const halt = follow.halt}
      <!-- 活没做完而后台停着：写真实的原因，给能接着做的按钮 -->
      <div class="box notice" role="status">
        <div>
          {halt.left > 0 ? t("findings.coverage.halted.left", { count: halt.left.toLocaleString() }) : t(halt.riskOnly ? "findings.coverage.shared" : "findings.coverage.halted.graph")}
          {t(`findings.halt.${halt.why}`)}{#if halt.message}<SafeText value={halt.message} mode="content" />{/if}
        </div>
        <div class="row">
          {#if halt.riskOnly && runResume}
            <button type="button" disabled={busy} onclick={() => run("resume")}>{running ? t("findings.run.busy") : t("findings.run.resume")}</button>
          {:else if halt.why === "paused"}
            <button type="button" onclick={() => setAllPaused(false)}>{t("findings.halt.resume")}</button>
          {:else}
            <button type="button" onclick={nudgeRunner}>{t("findings.halt.continue")}</button>
          {/if}
        </div>
      </div>
    {:else if step === "reextracting"}
      {@render reextractingBox()}
    {:else if step === "blocked"}
      <div class="box warn">
        {#each ["extract", "graph"] as const as segment (segment)}
          {@const failed = coverage.upstream_failed?.[segment] ?? 0}
          {#if failed > 0}
            <div class="row">
              <span>{t(`findings.coverage.blocked.${segment}`, { count: failed.toLocaleString() })}</span>
              <button type="button" class="link" onclick={() => openFailures(segment)}>{t("findings.coverage.blocked.open")}</button>
            </div>
          {/if}
        {/each}
      </div>
    {:else if step === "reextract"}
      <ReextractBox
        lead={t(known ? "findings.coverage.reextract" : "findings.coverage.reextract.none", { count: (coverage.reextract_first ?? 0).toLocaleString() })}
        next={t(anyPaused() ? "findings.coverage.reextract.paused" : "findings.coverage.reextract.next")}
      />
    {:else if step === "outdated"}
      <div class="box notice">
        <div>{t("findings.coverage.outdated")}</div>
        {#if runAll}<div class="row"><button type="button" disabled={busy || projectArchived()} onclick={() => run("all")}>{running ? t("findings.run.busy") : t("findings.run.recalculate")}</button></div>{/if}
      </div>
    {:else if step === "first"}
      <div class="box warn">
        <div>{t("findings.coverage.backfill")}</div>
        {#if runAll}<div class="row"><button type="button" disabled={busy || projectArchived()} onclick={() => run("all")}>{running ? t("findings.run.busy") : t("findings.run.all")}</button></div>{/if}
      </div>
    {:else if step === "all"}
      <div class="box notice">
        <div>{t("findings.coverage.rules_changed", { count: (coverage.rules_changed?.documents ?? 0).toLocaleString() })}</div>
        {#if runAll}<div class="row"><button type="button" disabled={busy || projectArchived()} onclick={() => run("all")}>{running ? t("findings.run.busy") : t("findings.run.recalculate")}</button></div>{/if}
      </div>
    {:else if step === "resume"}
      <!-- 停下、让开或没做完之后核心记成 pending；后台不做风险分析时没人会接着做，所以不在跑时总给“继续”（BUG-11）。 -->
      <div class="box notice">
        <div>
          {#if rulesMode === "resume"}{t(coverage.pending_documents > 0 ? "findings.coverage.rules_resuming" : "findings.coverage.rules_project")}{/if}
          {#if coverage.pending_documents > 0}
            {t(backgroundRisk ? "findings.coverage.pending" : "findings.coverage.pending_idle", { count: coverage.pending_documents.toLocaleString() })}
          {:else if rulesMode !== "resume"}
            {t(coverage.shared_pending ? "findings.coverage.shared" : "findings.coverage.unfinished")}
          {/if}
          {#if backgroundRisk}<button type="button" class="link" onclick={() => openOverlay("activity")}>{t("findings.coverage.open")}</button>{/if}
        </div>
        {#if runResume && resumeOffered(coverage, running)}<div class="row"><button type="button" disabled={busy || projectArchived()} onclick={() => run("resume")}>{t("findings.run.resume")}</button></div>{/if}
      </div>
    {/if}
    {#if follow.halt && !projectArchived() && (step === "first" || step === "outdated" || step === "all")}
      <div class="muted small">{t(`findings.halt.${follow.halt.why}`)}</div>
    {/if}
    {#if step === "wait" && !coverage.unpublished}
      <div class="box notice">{t("findings.coverage.waiting", { count: (coverage.waiting_upstream ?? 0).toLocaleString() })}</div>
    {/if}
    {#if coverage.failed}
      <div class="box warn">
        <div>{t("findings.coverage.failed", { count: coverage.failed })}</div>
        {#if runRetry && (step === "retry" || step === "wait" || step === "blocked")}<div class="row"><button type="button" disabled={busy || projectArchived()} onclick={() => run("retry")}>{running ? t("findings.run.busy") : t("findings.run.retry")}</button></div>{/if}
      </div>
    {/if}
    {#if caveatsOf(coverage).includes("partly_read") && (list?.items.length ?? 0) > 0}<div class="muted small">{t("findings.partly_read")}</div>{/if}
    {#if coverage.not_read?.nothing_read}<div class="box warn" role="status">{t("findings.empty.nothing_read")}</div>{/if}
    {#if notReadText(coverage.not_read) !== ""}<div class="box warn" role="status">{notReadText(coverage.not_read)}<NotReadList hint={coverage.not_read} /></div>{/if}
    <ReadingUpdateHintBox />
    <UnpublishedBox hint={coverage.unpublished} />
    <!-- 只是没用上模型词表的重抽可做可不做：前面没有别的步骤时才给。 -->
    {#if step === null || (step === "wait" && !coverage.failed)}<ReextractBox />{/if}
    <OcrSkippedBox hint={coverage.ocr_skipped} />
    <PartlyReadBox hint={coverage.partly_read} />
    {#if coverage.projection !== "current"}
      <div class="muted small">{t("findings.coverage.graph")}</div>
    {/if}
  {/if}
{/snippet}

{#snippet evidenceItem(item: FindingEvidence, index: number)}
  {@const key = evidenceKey(item, index)}
  {@const doc = evidenceDocument(item)}
  {@const snippet = snippets[key]}
  {@const ref = item.reference}
  <button type="button" class="evid" disabled={ref.kind === "relation" || item.unavailable} title={t("findings.detail.evidence.open")} onclick={() => openEvidence(item, key)}>
    <span class="evid-loc">
      <Icon name="file" size={14} />
      {#if doc}
        {#if names[doc]}<span class="ell"><SafeText value={names[doc] ?? ""} /></span>{:else}<span class="ell muted">…</span>{/if}
      {:else}
        <span class="ell muted">{t("findings.detail.evidence.relation")}</span>
      {/if}
      {#if item.hidden}<span class="tag warn-tag">{label("hidden", item.hidden)}</span>{/if}
      {#if item.block_kind && item.block_kind !== "body"}<span class="tag">{label("finding.block", item.block_kind)}</span>{/if}
      {#if item.unavailable}<span class="tag warn-tag">{t("findings.detail.evidence.unavailable")}</span>{/if}
      {#if item.retired}<span class="tag">{t("graph.retired")}</span>{/if}
    </span>
    {#if snippet?.state === "exact"}
      {@const window = snippet.located.windows[0]}
      {@const parts = window ? windowParts(window) : null}
      {#if window && parts}
        <span class="evid-excerpt reading">
          {#if window.excerpt.cut_before}…{/if}<SafeText value={parts.before} mode="content" />{#if parts.match !== ""}<mark class="find"><SafeText value={parts.match} mode="content" /></mark>{/if}<SafeText value={parts.after} mode="content" />{#if window.excerpt.cut_after}…{/if}
        </span>
      {/if}
    {:else if snippet?.state === "superseded"}
      <span class="evid-excerpt muted">{t("findings.detail.evidence.superseded")}</span>
    {:else if ref.kind === "external_reference"}
      <span class="evid-excerpt">{label("finding.ref", ref.ref_kind)}</span>
    {:else if ref.kind === "document"}
      <span class="evid-excerpt muted">{t("findings.detail.evidence.document")}</span>
    {/if}
    <span class="evid-meta">
      {label("finding.role", item.role)}{#if item.source} · {label("graph.source", item.source)}{/if}{#if item.origin && item.origin !== "native"} · {label("origin", item.origin)}{/if}{#if item.band} · {label("confidence.band", item.band)}{/if}{#if item.first_seen} · {timeText(item.first_seen.time)}{/if}{#if item.unplaced} · <span title={unplacedTitle(item)}>{t("findings.detail.evidence.unplaced")}</span>{/if}
    </span>
  </button>
{/snippet}

<div class="list-detail findings-page" class:stacked>
  <nav class="subnav" hidden={stacked} aria-label={t("findings.filter.severity")}>
    <button type="button" class:on={!filters.severity && !filters.type} onclick={() => setFilter({ severity: undefined, type: undefined })}>
      <Icon name="risk" /><span class="grow ell">{t("findings.filter.all")}</span>
      {#if statTotal !== null}<span class="count">{statTotal}</span>{/if}
    </button>
    {#each SEVERITIES as severity (severity)}
      <button type="button" class="sub" class:on={filters.severity === severity} onclick={() => setFilter({ severity: filters.severity === severity ? undefined : severity })}>
        <span class={`risk-dot risk-${severity}`}></span><span class="grow ell">{label("finding.severity", severity)}</span>
        {#if stats}<span class="count">{statCount(stats.by_severity, severity)}</span>{/if}
      </button>
    {/each}
    <div class="subnav-sep"></div>
    {#each FINDING_TYPES as type (type)}
      {#if !stats || statCount(stats.by_type, type) > 0 || filters.type === type}
        <button type="button" class="sub" class:on={filters.type === type} onclick={() => setFilter({ type: filters.type === type ? undefined : type })}>
          <span class="grow ell">{label("finding.type", type)}</span>
          {#if stats}<span class="count">{statCount(stats.by_type, type)}</span>{/if}
        </button>
      {/if}
    {/each}
  </nav>

  <section class="list-pane" hidden={stacked}>
    <div class="list-head">
      <h2 class="ell">{filters.type ? label("finding.type", filters.type) : t("findings.title")}</h2>
      <div class="row">
        <select aria-label={t("findings.sort")} value={filters.sort ?? "severity"} onchange={(event) => setFilter({ sort: event.currentTarget.value === "severity" ? undefined : (event.currentTarget.value as FindingFilters["sort"]) })}>
          {#each SORTS as sort (sort)}<option value={sort}>{label("findings.sort", sort)}</option>{/each}
        </select>
        {#if exportOn}
          <button type="button" class="sm" aria-expanded={exportOpen} onclick={toggleExport}>{t("findings.export")}</button>
        {/if}
        {#if examplesOn}
          <select aria-label={t("findings.filter.examples")} value={filters.examples ?? "include"} onchange={(event) => setFilter({ examples: event.currentTarget.value === "include" ? undefined : (event.currentTarget.value as FindingFilters["examples"]) })}>
            {#each EXAMPLES as mode (mode)}<option value={mode}>{label("findings.examples", mode)}</option>{/each}
          </select>
        {/if}
      </div>
    </div>
    <div class="chip-row wrap list-chips" role="group" aria-label={t("findings.filter.state")}>
      <button type="button" class="chip" class:on={!filters.state} onclick={() => setFilter({ state: undefined })}>{t("findings.filter.state.default")}</button>
      {#each FINDING_STATES as state (state)}
        <button type="button" class="chip" class:on={filters.state === state} onclick={() => setFilter({ state })}>{label("finding.state", state)}</button>
      {/each}
    </div>
    <div class="chip-row wrap list-chips" role="group" aria-label={t("findings.filter.band")}>
      <button type="button" class="chip" class:on={!filters.band} onclick={() => setFilter({ band: undefined })}>{t("confidence.all")}</button>
      {#each FINDING_BANDS as band (band)}
        <button type="button" class="chip" class:on={filters.band === band} onclick={() => setFilter({ band })}>{label("confidence.band", band)}</button>
      {/each}
      <label class="switch-row"><input type="checkbox" checked={filters.modelOnly === true} onchange={(event) => setFilter({ modelOnly: event.currentTarget.checked || undefined })} /> {t("findings.filter.model_only")}</label>
    </div>
    {#if filters.doc || filters.entity || filters.rule}
      <div class="chip-row wrap list-chips">
        {#each ["doc", "entity", "rule"] as const as kind (kind)}
          {@const text = filterChip(kind)}
          {#if text}
            <button type="button" class="chip on" title={t("findings.filter.remove")} onclick={() => setFilter({ [kind]: undefined })}><SafeText value={text} /> <Icon name="close" size={12} /></button>
          {/if}
        {/each}
      </div>
    {/if}

    {#if exportOpen}
      <div class="box export-box">
        <div class="form">
          <div><strong>{t("findings.export.title")}</strong> <span class="muted small">{t("findings.export.scope")}</span></div>
          <div class="chip-row wrap" role="group" aria-label={t("findings.export.format")}>
            <span class="muted">{t("findings.export.format")}</span>
            <button type="button" class="chip" class:on={exportForm.format === "csv"} onclick={() => changeExportForm({ format: "csv" })}>CSV</button>
            <button type="button" class="chip" class:on={exportForm.format === "json"} onclick={() => changeExportForm({ format: "json" })}>JSON</button>
          </div>
          <div class="chip-row wrap" role="group" aria-label={t("findings.export.rows")}>
            <span class="muted">{t("findings.export.rows")}</span>
            <button type="button" class="chip" class:on={exportForm.rows === "finding"} onclick={() => changeExportForm({ rows: "finding" })}>{t("findings.export.rows.finding")}</button>
            <button type="button" class="chip" class:on={exportForm.rows === "evidence"} onclick={() => changeExportForm({ rows: "evidence" })}>{t("findings.export.rows.evidence")}</button>
          </div>
          <label class="inline"><input type="checkbox" checked={exportForm.withValues} onchange={(event) => changeExportForm({ withValues: event.currentTarget.checked })} /> {t("findings.export.values")}</label>
          {#if !exportForm.withValues}<div class="muted small">{t("findings.export.values.off")}</div>{/if}
          <div class="muted small">{t("findings.export.places")}</div>
          <div class="row">
            <button type="button" class="primary" disabled={exporting} onclick={runExport}>{exporting ? t("findings.export.busy") : t("findings.export.run")}</button>
            <button type="button" class="link" onclick={toggleExport}>{t("findings.export.cancel")}</button>
          </div>
          <ErrorBox error={exportError} />
          {#if canRetryExport()}
            <button type="button" disabled={exporting} onclick={retryExport}>{t("entity.split.use_current")}</button>
          {/if}
        </div>
      </div>
    {/if}
    {@render coverageBox()}
    <ErrorBox error={listError} />
    {#if !stacked}{@render decisionPlaceWarning()}{/if}

    {#if picked.length > 0}
      <div class="box batch-bar">
        <div class="row">
          <strong>{t("findings.batch.count", { count: picked.length })}</strong>
          <button type="button" class="link" onclick={() => setPicked([])}>{t("findings.batch.clear")}</button>
        </div>
        {#if offPage > 0}<div class="muted small">{t("findings.batch.offpage", { count: offPage })}</div>{/if}
        <!-- 名单沿用 ul.paths 的样式（可滚动、每行一条），不另加样式 -->
        <ul class="paths batch-list">
          {#each picked as entry (entry.id)}
            <li>
              {@render severityTag(entry.severity)}
              <span class="ell grow">{entry.title}</span>
              <span class="mono muted small">{entry.id}</span>
              <span class={`tag finding-${entry.state}`}>{label("finding.state", entry.state)}</span>
              {#if entry.changed}<span class="tag warn-tag">{t("findings.batch.changed")}</span>{/if}
              <button type="button" class="icon-button" title={t("findings.batch.remove")} aria-label={t("findings.batch.remove")} onclick={() => setPicked(removePicked(picked, entry.id))}><Icon name="close" size={12} /></button>
            </li>
          {/each}
        </ul>
        {#if picked.length > 1000}<div class="muted">{t("findings.batch.limit")}</div>{/if}
        {@render decideForm(pickedIds(picked), "batch")}
      </div>
    {/if}

    {#if listOutdated}<div class="muted small" role="status">{t("app.loading")}</div>{/if}
    <div class="rows" class:outdated={listOutdated}>
      {#each list?.items ?? [] as item (item.id)}
        {@render findingRow(item, true)}
      {:else}
        <!-- 没读到（报错在上面）不等于没有 -->
        {#if !listLoading && (list || !listError)}
          <div class="empty">{list?.document_processing ? t("findings.empty.processing") : list?.document_not_read ? t("findings.empty.not_read") : emptyText(coverage, unfinishedLeft(currentStatus()), follow.hand)}</div>
          <!-- 已处置的发现证据都没了仍按“已处置”列出，按“已消失”筛不出来（#317） -->
          {#if goneEmptyHint(filters, list, stats)}
            <div class="box notice">
              {t("findings.empty.gone_fixed")}
              <button type="button" class="link" onclick={() => setFilter({ state: "fixed" })}>{t("findings.empty.gone_fixed.open")}</button>
            </div>
          {/if}
        {/if}
      {/each}
    </div>
    {#if unsupportedText(coverage?.not_read) !== ""}<div class="muted small">{unsupportedText(coverage?.not_read)}<NotReadList hint={coverage?.not_read} unsupported /></div>{/if}
    {#if list?.next_cursor || pageCursor}
      <div class="pager">
        <button type="button" class="sm" disabled={!pageCursor || listLoading} onclick={() => loadList()}>{t("findings.page.first")}</button>
        <button type="button" class="sm" disabled={!list?.next_cursor || listLoading} onclick={() => loadList(list?.next_cursor)}>{t("findings.page.next")}</button>
      </div>
    {/if}
  </section>

  <section class="detail-pane">
    {#if selected === null}
      <div class="empty center">{t("findings.select")}</div>
    {:else}
      {@const summary = detail?.finding}
      <div class="dhead">
        {#if stacked}
          <button type="button" class="icon-button" title={t("doc.back")} onclick={() => setRoute({ selected: undefined }, false)}><Icon name="back" /></button>
        {/if}
        <Icon name="risk" />
        {#if summary}
          {@render severityTag(summary.severity)}
          <span class="dhead-title ell">{summary.title}</span>
        {/if}
      </div>
      <div class="dbody graph-detail finding-detail">
        <ErrorBox error={detailError} />
        {#if stacked}{@render decisionPlaceWarning()}{/if}
        {#if detail && summary}
          {@const fd = detail.finding}
          <!-- 换详情的读取期间 detail 还是上一条：只读内容照常显示，处置表单与证据入口不画（#284） -->
          {@const current = detailMatches(detail, selected)}
          {#if !current}<div class="muted small" role="status">{t("findings.detail.loading")}</div>{/if}
          {#if detail.requested_id}<div class="box notice">{t("findings.detail.requested")}</div>{/if}
          {#if fd.calculation_state === "gone"}<div class="box notice">{t("findings.detail.gone")}</div>{/if}
          <dl class="facts">
            <dt>{t("findings.detail.type")}</dt>
            <dd>{label("finding.type", summary.type)} · {label("finding.subkind", summary.subkind)}</dd>
            <dt>{t("findings.detail.severity")}</dt>
            <dd>
              {label("finding.severity", fd.severity_details.level)}
              {#if fd.severity_details.base !== fd.severity_details.level || fd.severity_details.factors.length > 0}
                <span class="muted small">{t("findings.detail.severity.base", { base: label("finding.severity", fd.severity_details.base) })}</span>
                {#each fd.severity_details.factors as factor (factor.factor)}
                  <span class="tag">{label("finding.factor", factor.factor)} {factor.delta > 0 ? `+${factor.delta}` : factor.delta}</span>
                {/each}
              {/if}
            </dd>
            <dt>{t("findings.detail.score")}</dt>
            <dd>
              {scoreText(fd.score_details.score)}
              <span class="muted small">{t("findings.detail.score.factors", {
                weight: fd.score_details.severity_weight.toFixed(1),
                confidence: confidenceText(fd.score_details.confidence),
                factor: fd.score_details.importance_factor.toFixed(2),
                importance: fd.score_details.importance,
                source: label("finding.importance", fd.score_details.importance_source),
              })}</span>
            </dd>
            <dt>{t("findings.detail.confidence")}</dt>
            <dd>
              <span class={`tag band-${fd.confidence_details.band}`}>{label("confidence.band", fd.confidence_details.band)}</span>
              {confidenceText(fd.confidence_details.score)}
              <span class="muted small">{t("findings.detail.confidence.prior", { prior: confidenceText(fd.confidence_details.prior) })}</span>
              {#each fd.confidence_details.signals as signal (signal.signal)}
                <span class="tag" class:up={signal.delta > 0} class:down={signal.delta < 0}>{label("finding.signal", signal.signal)} {signal.delta > 0 ? "↑" : "↓"}</span>
              {/each}
            </dd>
            <dt>{t("findings.detail.state")}</dt>
            <dd>
              <span class={`tag finding-${summary.state}`}>{label("finding.state", summary.state)}</span>
              {#if summary.disposition?.reason}<span class="muted">{label("finding.reason", summary.disposition.reason)}</span>{/if}
              {@render markers(summary)}
            </dd>
          </dl>

          <div class="section-title">{t("findings.detail.subject")}</div>
          {#if summary.subject.kind === "project"}
            <div class="muted">{t("findings.detail.subject.project")}</div>
          {:else}
            {@const value = subjectText(summary.subject)}
            <div class="subject-line">
              {#if summary.subject.kind === "entity"}<span class="muted">{entityType(summary.subject.entity_type).name}</span>{/if}
              {#if value}<span class="mono subject-value"><SafeText value={value} mode="content" /></span>{/if}
              {#if summary.subject.kind === "entity" || summary.subject.kind === "document"}
                <button type="button" class="link" onclick={() => openSubject(summary)}>{t("findings.detail.subject.open")}</button>
              {/if}
            </div>
          {/if}

          {#each summary.document_places ?? [] as document (document.document_id)}
            <FindingPlaces {document} revision={detailPlaceRevision} incomplete={summary.places_incomplete} />
          {/each}

          <div class="section-title">{t("findings.detail.impact")}</div>
          {#each impactGroups as [role, entries] (role)}
            <div class="impact-group">
              <span class="muted">{label("finding.impact", role)}</span>
              {#each entries as entry (entry.reference.id)}
                <button type="button" class="graph-ref" onclick={() => openImpact(entry)}><span class="graph-label"><SafeText value={entry.label} mode="content" /></span></button>
              {/each}
            </div>
          {:else}
            <div class="muted">{t("findings.detail.impact.none")}</div>
          {/each}
          {#if detail.non_client_impact.length > 0}
            <div class="impact-group non-client">
              <span class="muted">{t("findings.detail.impact.non_client")}</span>
              {#each detail.non_client_impact as entry (entry.reference.id)}
                <button type="button" class="graph-ref" onclick={() => openImpact(entry)}><span class="graph-label"><SafeText value={entry.label} mode="content" /></span></button>
              {/each}
            </div>
          {/if}

          <div class="section-title">{t("findings.detail.evidence")}</div>
          {#if fd.truncated}<div class="muted small">{t("findings.detail.evidence.truncated")}</div>{/if}
          {#if current}
            {#each detail.evidence as item, index (evidenceKey(item, index))}
              {@render evidenceItem(item, index)}
            {/each}
            {#if detail.next_cursor}
              <button type="button" class="link" disabled={moreLoading} onclick={moreEvidence}>{t("findings.detail.evidence.more")}</button>
            {/if}
            {#if detail.evidence_counts.length > 0}
              <div class="section-title">{t("findings.detail.counts")}</div>
              {#each detail.evidence_counts as entry (`${entry.document_id}:${entry.category}`)}
                <button type="button" class="evid" onclick={() => navigate({ page: "docs", filters: {}, doc: entry.document_id })}>
                  <span class="evid-loc">
                    <Icon name="file" size={14} />
                    <span class="ell"><SafeText value={names[entry.document_id] || "…"} /></span>
                    <span class="spacer"></span>
                    <span>{label("finding.category", entry.category)} × {entry.count}</span>
                    {#if entry.low_confidence_count}<span class="muted small">{t("findings.detail.counts.low", { count: entry.low_confidence_count })}</span>{/if}
                  </span>
                </button>
              {/each}
            {/if}

          {/if}

          <div class="section-title">{t("findings.detail.remediation")}</div>
          <div class="remediation">{fd.remediation}</div>

          {#if decideOn && current}
            <div class="section-title">{t("findings.detail.decide")}</div>
            {@render decideForm([summary.id], "single")}
          {/if}

          <div class="section-title">{t("findings.detail.history")}</div>
          {#each detail.decisions as entry (entry.operation_id)}
            {@const payload = entry.payload}
            <div class="history-item">
              <span>{label("finding.action", decisionDisposition(entry))}</span>
              {#if payload.kind === "set_disposition"}
                {#if payload.reason}<span class="muted">{label("finding.reason", payload.reason)}</span>{/if}
                {#if payload.until}<span class="muted">{t("findings.detail.history.until", { date: payload.until })}</span>{/if}
              {/if}
              <span class="muted small">{timeText(entry.time.time)}</span>
              {#if payload.kind === "set_disposition" && payload.note}<div class="history-note"><SafeText value={payload.note} mode="content" /></div>{/if}
            </div>
          {:else}
            <div class="muted">{t("findings.detail.history.none")}</div>
          {/each}

          {#if detail.related.length > 0}
            <div class="section-title">{t("findings.detail.related")}</div>
            <div class="rows">
              {#each detail.related as item (item.id)}
                {@render findingRow(item, false)}
              {/each}
            </div>
          {/if}
        {/if}
      </div>
    {/if}
  </section>
</div>
