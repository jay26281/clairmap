<script lang="ts">
  import { ENTITY_SORTS, coreSortKey, relatedOf, type EntitySort } from "../lib/entity-find";
  import { graphBehind, rulesChanged } from "../lib/pipeline";
  import { currentStatus, failuresViewable, pipelineSource } from "../lib/pipeline-state.svelte";
  import { askWith, qaReady } from "../lib/qa-state.svelte";
  import { BANDS, bandOfScore, confidenceText, onlyStoredScore, relationBand, strongestEvidence, topSignals, type ConfidenceEvidence } from "../lib/confidence";
  // 实体与关系（gui.md 第 6.7 节，G4 第一部分；GRF-001，切片 9b 的 entity / relation 命令）：只读的列表、详情与证据。
  // 核心按原值输出（ADR-0046），标签、规范值、别名、属性都来自资料，一律经 SafeText 显示。
  // 列表按游标分页（核心不给总数）；图谱投影没完成时空页不代表没有：projection 的状态照实说明，旧项目给出“补建图谱”。
  // 证据点开在阅读器里定位到原块与区间；原证据不可核对时不给入口（不拿当前块冒充旧证据）。
  // 写操作（确认、驳回、合并、拆分、别名）等切片 9b 第二段；风险发现等 M2，入口都先不出现。
  import { onDestroy, untrack } from "svelte";
  import { drain } from "../lib/findings";

  import type {
    DocDetail,
    DocLocate,
    EntityList,
    EntityShow,
    EntitySummary,
    GraphEvidence,
    GraphState,
    MentionDetail,
    ProjectionStatus,
    RelationList,
    RelationShow,
    RelationSummary,
  } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import RelatedFindings from "../lib/components/RelatedFindings.svelte";
  import RiskMark from "../lib/components/RiskMark.svelte";
  import { FindingMarks } from "../lib/finding-marks.svelte";
  import RulesChangedBox from "../lib/components/RulesChangedBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import type { IconName } from "../lib/icons";
  import SafeText from "../lib/components/SafeText.svelte";
  import { countText, evidenceByBase, evidenceTarget, locateParams, shortId, windowParts, type EntityTotals } from "../lib/graph";
  import { label, t, type MessageKey } from "../lib/i18n";
  import type { Outcome } from "../lib/ipc";
  import { DOCUMENT_TYPE } from "../lib/registry";
  import {
    app,
    available,
    call,
    callUrgent,
    currentRules,
    entityTotals,
    entityType,
    hasArg,
    navigate,
    openGraphFailures,
    projectArchived,
    replaceRoute,
    startExtract,
    withProject,
  } from "../lib/state.svelte";

  type Failure = { code: string; message: string; hint?: string } | null;
  type EntitiesRoute = Extract<typeof app.route, { page: "entities" }>;

  const PAGE = 50;
  const RELATIONS_IN_DETAIL = 100;
  const STATES: GraphState[] = ["candidate", "confirmed", "rejected"];

  const route = $derived<EntitiesRoute>(app.route.page === "entities" ? app.route : { page: "entities" });
  const view = $derived(route.view === "relations" && available("relation.list") ? "relations" : "entities");
  const selected = $derived(route.selected ?? null);

  let width = $state(1200);
  const stacked = $derived(selected !== null && width < 1180);

  // —— 列表 ——
  let entities = $state<EntityList | null>(null);
  let relations = $state<RelationList | null>(null);
  /** 已翻过的页的游标（首页是 undefined），用来“回到首页”与判断是不是首页。 */
  let pageCursor = $state<string | undefined>(undefined);
  let listError = $state<Failure>(null);
  let listLoading = $state(false);
  let listSeq = 0;
  /** 实体行尾的发现标识（finding marks，异步补上）。 */
  const marks = new FindingMarks("entity");

  const projection = $derived<ProjectionStatus | null>(
    (view === "relations" ? relations?.projection : entities?.projection) ?? null,
  );
  const skippedCount = $derived((view === "relations" ? relations : entities)?.skipped_entity_ids?.length ?? 0);
  const nextCursor = $derived(view === "relations" ? relations?.next_cursor : entities?.next_cursor);
  const filtered = $derived(route.type !== undefined || route.state !== undefined || route.band !== undefined);
  /** 实体的档位筛选交给核心（`entity list --band`，游标与档位绑定）；核心没有这个参数时不出现。 */
  const bandFilter = $derived(view !== "relations" && hasArg("entity.list", "band"));

  // —— 按值找、排序、口令落在哪（试用评测第 4 节第 5 条，lib/entity-find.ts） ——
  // 都由核心在整个项目里做（entity.list 的 query、sort、include_related，核心 #120）；核心不提供时不显示查找框与排序。
  const coreQuery = hasArg("entity.list", "query");
  const coreSort = hasArg("entity.list", "sort");
  const coreRelated = hasArg("entity.list", "include_related");
  // 从命令框带着查找词进来：输入框跟上路由。
  $effect(() => {
    const wanted = route.q ?? "";
    untrack(() => {
      if (wanted !== queryInput.trim()) {
        queryInput = wanted;
      }
    });
  });
  let queryInput = $state(untrack(() => (app.route.page === "entities" ? (app.route.q ?? "") : "")));
  let queryTimer: ReturnType<typeof setTimeout> | null = null;
  function onQueryInput(): void {
    if (queryTimer) {
      clearTimeout(queryTimer);
    }
    queryTimer = setTimeout(() => setRoute({ q: queryInput.trim() === "" ? undefined : queryInput.trim(), selected: undefined }, false), 300);
  }
  const backfillRunnable = $derived(available("extract.run") && hasArg("extract.run", "all"));

  async function loadList(cursor?: string): Promise<void> {
    listSeq += 1;
    const mine = listSeq;
    listLoading = true;
    listError = null;
    const params = {
      ...(route.type ? { type: route.type } : {}),
      ...(route.state ? { state: route.state } : {}),
      ...(route.band && view !== "relations" && hasArg("entity.list", "band") ? { band: route.band } : {}),
      ...(view !== "relations" && route.q && coreQuery ? { query: route.q } : {}),
      ...(view !== "relations" && coreSort ? { sort: coreSortKey(route.sort ?? "evidence") } : {}),
      ...(view !== "relations" && coreRelated ? { include_related: true } : {}),
      limit: PAGE,
      ...(cursor ? { cursor } : {}),
    };
    if (view === "relations") {
      const outcome = await call<RelationList>("relation.list", withProject(params));
      if (mine !== listSeq) {
        return;
      }
      relations = outcome.data ?? null;
      listError = outcome.ok ? null : (outcome.error ?? null);
    } else {
      // 新页面的第一批读取（BUG-14）：排到只读队列的队首。
      const outcome = await callUrgent<EntityList>("entity.list", withProject(params));
      if (mine !== listSeq) {
        return;
      }
      entities = outcome.data ?? null;
      void marks.load((outcome.data?.items ?? []).map((item) => item.id));
      listError = outcome.ok ? null : (outcome.error ?? null);
    }
    pageCursor = cursor;
    listLoading = false;
  }

  // —— 计数（entity stats 沿游标链求和；图谱没投影完时只当“至少”） ——
  let totals = $state<EntityTotals | null>(null);
  async function loadTotals(): Promise<void> {
    totals = await entityTotals();
  }
  void loadTotals();
  const categoryTotals = $derived.by(() => {
    const sums = new Map<string, number>();
    for (const [type, count] of totals?.byType ?? []) {
      const category = entityType(type).category;
      sums.set(category, (sums.get(category) ?? 0) + count);
    }
    return sums;
  });
  function countBadge(count: number | undefined): string {
    return totals ? countText(count ?? 0, totals.complete) : "";
  }

  // 视图或筛选变了：从首页重新列。
  $effect(() => {
    // 换档位时游标作废：从第一页重取（loadList 不带游标）。
    // 按值找在核心里做时查找词与排序也要重取；在界面里做时查找词变了要重新逐页取。
    void [view, route.type, route.state, route.band, route.q, route.sort];
    untrack(() => void loadList());
  });

  function setRoute(patch: Partial<EntitiesRoute>, push = true): void {
    const next: EntitiesRoute = { ...route, ...patch };
    for (const key of Object.keys(next) as (keyof EntitiesRoute)[]) {
      if (next[key] === undefined) {
        delete next[key];
      }
    }
    if (push) {
      navigate(next);
    } else {
      replaceRoute(next);
    }
  }

  function setView(next: "entities" | "relations"): void {
    if (next !== view) {
      setRoute({ view: next, type: undefined, selected: undefined }, false);
    }
  }

  function select(id: string): void {
    setRoute({ selected: id });
  }

  async function backfill(): Promise<void> {
    await startExtract({ all: true });
    await loadList();
    await loadTotals();
  }

  /**
   * 任何一次抽取收尾都会接着处理已登记的图谱待办（核心 `maintain_graph`），所以“重试”就是一次抽取：
   * 抽取任务失败的先重新入队（`retry_failed`），输入已变化的为过期文档排新代次（`stale`），其余只消费队列。
   */
  const retryRunnable = $derived(available("extract.run"));
  /** 后台流水线可用时，图谱由后台推进，未追平只显示进度（gui.md 第 6.16 节）。 */
  const graphPipelineOn = pipelineSource() !== null;
  function retryParams(status: ProjectionStatus): { retry_failed?: boolean; stale?: boolean } {
    if ((status.state === "failed" || status.reason === "failed") && hasArg("extract.run", "retry_failed")) {
      return { retry_failed: true };
    }
    if (status.reason === "stale_input" && hasArg("extract.run", "stale")) {
      return { stale: true };
    }
    return {};
  }
  async function retryGraph(status: ProjectionStatus): Promise<void> {
    await startExtract(retryParams(status));
    await loadList();
    await loadTotals();
  }

  /**
   * 图谱待办的下一步，按原因分：
   * - 排队、被中断、项目库正忙：重试即可；
   * - 发布失败、输入已变化、抽取被截断、超出预算：先重试，仍不行再补建（全部重新抽取）；
   * - 解析不完整：重试与补建都补不上，要在资料页重新解析那些文档。
   */
  type NextStep = { hint: MessageKey; retry: boolean; backfill: boolean };
  function nextStep(status: ProjectionStatus): NextStep {
    switch (status.state === "failed" ? "failed" : status.reason) {
      case "partial_parse":
        return { hint: "graph.next.reparse", retry: false, backfill: false };
      case "failed":
      case "stale_input":
      case "truncated_extraction":
      case "budget_exceeded":
        return { hint: "graph.next.retry.backfill", retry: true, backfill: true };
      default:
        return { hint: "graph.next.retry", retry: true, backfill: false };
    }
  }

  // —— 详情 ——
  let entity = $state<EntityShow | null>(null);
  let relation = $state<RelationShow | null>(null);
  let incident = $state<RelationList | null>(null);
  let detailError = $state<Failure>(null);
  /** 实体的主要信号：支撑它的最强那条提及的置信度明细；旧结果没有时为 null（只显示档位）。 */
  let entitySignals = $state<ConfidenceEvidence | null>(null);
  /** 条目尚待确认（删除或编辑之后投影还没跟上）：核心不给数据，只给覆盖状态；按“投影进行中”显示，不报错。 */
  let detailPending = $state<ProjectionStatus | null>(null);
  let detailLoading = $state(false);
  let moreLoading = $state(false);
  let detailSeq = 0;

  async function loadDetail(id: string | null): Promise<void> {
    detailSeq += 1;
    const mine = detailSeq;
    entity = null;
    relation = null;
    incident = null;
    detailError = null;
    detailPending = null;
    locateBusy = false;
    if (id === null) {
      return;
    }
    detailLoading = true;
    if (id.startsWith("rel_")) {
      const outcome = await call<RelationShow>("relation.show", withProject({ id }));
      if (mine !== detailSeq) {
        return;
      }
      relation = outcome.data ?? null;
      detailError = outcome.ok ? null : (outcome.error ?? null);
      detailPending = outcome.projection ?? null;
      void loadEvidence(relation?.evidence ?? []);
      void loadNames(relation?.relation.records ?? []);
    } else {
      const outcome = await call<EntityShow>("entity.show", withProject({ id }));
      if (mine !== detailSeq) {
        return;
      }
      entity = outcome.data ?? null;
      entitySignals = null;
      if (entity && available("mention.show")) {
        const shown = entity;
        void strongestEvidence(
          shown.entity.confidence,
          shown.evidence.filter((item) => !item.retired && !item.unavailable).map((item) => item.mention_id),
          async (id) => {
            const detail = await call<MentionDetail>("mention.show", withProject({ id }));
            return detail.data ? { confidence: detail.data.mention.confidence, evidence: detail.data.confidence_evidence } : null;
          },
          () => alive,
        ).then((found) => {
          if (mine === detailSeq) {
            entitySignals = found;
          }
        });
      }
      detailError = outcome.ok ? null : (outcome.error ?? null);
      detailPending = outcome.projection ?? null;
      void loadEvidence(entity?.evidence ?? []);
      if (entity && available("relation.list")) {
        const related = await call<RelationList>(
          "relation.list",
          withProject({ entity: entity.entity.id, limit: RELATIONS_IN_DETAIL }),
        );
        if (mine === detailSeq) {
          incident = related.data ?? null;
        }
      }
    }
    detailLoading = false;
  }

  $effect(() => {
    const id = selected;
    untrack(() => void loadDetail(id));
  });

  /** 一次“加载更多”最多接着翻这么多个空页（游标还在、这一页什么都没带）。 */
  const MORE_EMPTY_PAGES = 10;

  /**
   * 详情按同一个游标依次分页证据、别名、基础成员：接着取，追加到已有的后面。
   * 某一页什么都没带而游标还在时接着翻，不让一次点击看起来没反应。
   */
  async function loadMore(): Promise<void> {
    const mine = detailSeq;
    moreLoading = true;
    if (entity?.next_cursor) {
      for (let tries = 0; tries < MORE_EMPTY_PAGES && entity?.next_cursor; tries += 1) {
        const outcome: Outcome<EntityShow> = await call<EntityShow>("entity.show", withProject({ id: entity.entity.id, cursor: entity.next_cursor }));
        if (mine !== detailSeq) {
          break;
        }
        if (!outcome.ok || !outcome.data || !entity) {
          detailError = outcome.error ?? null;
          break;
        }
        const page: EntityShow = outcome.data;
        entity = {
          ...page,
          evidence: [...entity.evidence, ...page.evidence],
          aliases: [...entity.aliases, ...page.aliases],
          members: [...entity.members, ...page.members],
        };
        void loadEvidence(page.evidence);
        if (page.evidence.length + page.aliases.length + page.members.length > 0) {
          break;
        }
      }
    } else if (relation?.next_cursor) {
      const outcome = await call<RelationShow>("relation.show", withProject({ id: relation.relation.id, cursor: relation.next_cursor }));
      if (mine === detailSeq && outcome.data && relation) {
        relation = { ...outcome.data, evidence: [...relation.evidence, ...outcome.data.evidence] };
        void loadEvidence(outcome.data.evidence);
      }
      if (mine === detailSeq && !outcome.ok) {
        detailError = outcome.error ?? null;
      }
    }
    moreLoading = false;
  }

  /** 证据数；太多、没逐条核完时说明这是登记的数。 */
  function evidenceText(item: EntitySummary): string {
    return t(item.evidence_count_incomplete ? "graph.evidence.count.incomplete" : "graph.evidence.count", { count: item.evidence_count });
  }

  /** 关系行的副行：类型、证据数，聚合了几条基础关系时再加“合并 N 条”。 */
  function relationSub(item: RelationSummary): string {
    const parts = [typeName(item.type), t("graph.evidence.count", { count: item.evidence_count })];
    if ((item.base_edge_count ?? 1) > 1) {
      parts.push(t("graph.relation.base", { count: item.base_edge_count ?? 1 }));
    }
    return parts.join(" · ");
  }

  /** 实体的证据还没取全（已取的少于证据数）：“加载更多”放在证据后面。 */
  const evidencePending = $derived(entity !== null && entity.evidence.length < entity.entity.evidence_count);

  /**
   * 证据取全后游标还在时，剩下的是别名与成员，但核心也可能只剩空页。先替用户探一页（空页接着翻），
   * 探过之后游标还在才显示“加载更多别名与成员”；没有别名与成员的实体就不出现这个按钮。每个实体只探一次。
   */
  let restProbed = $state<string | null>(null);
  $effect(() => {
    const current = entity;
    if (current && current.next_cursor && !evidencePending && !moreLoading && restProbed !== current.entity.id) {
      restProbed = current.entity.id;
      untrack(() => void loadMore());
    }
  });
  const restButton = $derived(
    entity !== null && entity.next_cursor !== undefined && !evidencePending && restProbed === entity.entity.id && !moreLoading,
  );

  /** 关系按类型分组（实体详情里）。 */
  const incidentGroups = $derived.by(() => {
    const groups = new Map<string, RelationSummary[]>();
    for (const item of incident?.items ?? []) {
      const list = groups.get(item.type) ?? [];
      list.push(item);
      groups.set(item.type, list);
    }
    return [...groups.entries()];
  });

  // —— 证据所在文档的名字（doc.show 不带正文，逐份取一次） ——
  let names = $state<Record<string, string>>({});

  // 离开实体页后，证据的文件名、原文片段与主要信号都不再取下一条（BUG-10：这几路读取会接着拖慢别的页面）。
  let alive = true;
  onDestroy(() => {
    alive = false;
  });

  async function loadNames(evidence: readonly { document_id: string }[]): Promise<void> {
    const wanted = [...new Set(evidence.map((item) => item.document_id))].filter((doc) => names[doc] === undefined);
    await drain(
      wanted,
      6,
      async (doc) => {
        names[doc] = "";
        const outcome = await call<DocDetail>("doc.show", withProject({ document: doc }));
        const found = outcome.data?.document;
        names[doc] = found ? DOCUMENT_TYPE.name(found) || t("docs.note.untitled") : doc;
      },
      () => alive,
    );
  }

  /** 证据的文件名与原文片段一起取。 */
  async function loadEvidence(evidence: GraphEvidence[]): Promise<void> {
    await Promise.all([loadNames(evidence), loadSnippets(evidence)]);
  }

  // —— 证据的原文片段（`doc locate`，切片 10b）：按证据当时的解析代、主块与载荷修订核对，原文换过就不给片段 ——
  type Snippet = { state: "loading" } | { state: "none" } | { state: "superseded" } | { state: "exact"; located: DocLocate };
  let snippets = $state<Record<string, Snippet>>({});
  /** 本次详情里定位超过了核心的单次读取预算：剩下的证据不再逐条去撞，只说明一次。 */
  let locateBusy = $state(false);

  function evidenceKey(item: GraphEvidence): string {
    return `${item.base_relation_id ?? ""}|${item.mention_id}|${item.evidence_generation}`;
  }

  async function loadSnippets(evidence: GraphEvidence[]): Promise<void> {
    if (!available("doc.locate")) {
      return;
    }
    const mine = detailSeq;
    const wanted = locateBusy ? [] : evidence.filter((item) => snippets[evidenceKey(item)] === undefined);
    for (const item of wanted) {
      snippets[evidenceKey(item)] = locateParams(item, app.currentId) ? { state: "loading" } : { state: "none" };
    }
    const locate = async (item: GraphEvidence): Promise<void> => {
      const params = locateParams(item, app.currentId);
      if (!params) {
        return;
      }
      if (locateBusy) {
        delete snippets[evidenceKey(item)];
        return;
      }
      const outcome = await call<DocLocate>("doc.locate", params);
      if (outcome.error?.code === "CONFLICT") {
        // 超出读取预算或资料正在变化：这条以后再取（不记成没有片段），本次详情不再接着取
        delete snippets[evidenceKey(item)];
        if (mine === detailSeq) {
          locateBusy = true;
        }
        return;
      }
      const located = outcome.data;
      snippets[evidenceKey(item)] =
        located?.state === "exact" && located.windows.length > 0
          ? { state: "exact", located }
          : located?.state === "superseded"
            ? { state: "superseded" }
            : { state: "none" };
    };
    await drain(wanted, 4, locate, () => alive);
  }

  /** 关系的记录与两端：只有块 ID，到阅读器里滚到那一块并标出。 */
  /** 每次跳转递增：再点同一条证据或同一端也重新定位（阅读器按整个目标判断是否已经定位过）。 */
  let jumpStep = 0;

  function openBlock(document: string, block: string): void {
    jumpStep += 1;
    navigate({ page: "docs", filters: {}, doc: document, at: { query: "", block, step: jumpStep } });
  }

  function openEvidence(item: GraphEvidence): void {
    jumpStep += 1;
    const at = evidenceTarget(item, jumpStep);
    if (at) {
      navigate({ page: "docs", filters: {}, doc: item.document_id, at });
    }
  }

  // —— 显示 ——
  /** 置信度的显示：三位小数，换档时多保留几位（lib/confidence.ts 的 confidenceText）。 */
  function percent(value: number): string {
    return confidenceText(value);
  }

  function typeName(code: string): string {
    return view === "relations" ? label("relation.type", code) : entityType(code).name;
  }

  function secret(type: string): boolean {
    return entityType(type).secret;
  }

  const entityTypeGroups = $derived.by(() => {
    const groups = new Map<string, { id: string; name: string }[]>();
    for (const entry of currentRules().entity_types ?? []) {
      const list = groups.get(entry.category) ?? [];
      list.push({ id: entry.id, name: entry.name });
      groups.set(entry.category, list);
    }
    return [...groups.entries()];
  });
  const relationTypes = $derived(currentRules().relation_types ?? []);

  /** 大类子导航（原型）：大类的图标按本体 2.2 的大类（gui.md 9.3）；点大类展开它的类型，点类型筛选。 */
  const CATEGORY_ICON: Record<string, IconName> = {
    "网络与 Web 资产": "globe",
    "移动与互联网应用": "phone",
    "主机、设备与场所": "server",
    "系统与软件": "box",
    "云与基础设施": "cloud",
    "身份与权限": "id",
    "凭据与密钥": "key",
    "组织与人员": "user",
    "个人身份信息": "user",
    "金融": "card",
    "漏洞、事件与合规": "bug",
  };
  function categoryIcon(category: string): IconName {
    return CATEGORY_ICON[category] ?? "box";
  }
  let opened = $state<string | null>(untrack(() => (route.type ? entityType(route.type).category : null)));
  const activeCategory = $derived(view === "entities" && route.type ? entityType(route.type).category : null);

  let typesOpen = $state(false);
  function pickRelationType(code: string | undefined): void {
    typesOpen = false;
    setRoute({ type: code, selected: undefined }, false);
  }

  function pickType(type: string | undefined): void {
    setRoute({ view: "entities", type, selected: undefined }, false);
  }

  /** 证据的用途：已知的几种写中文，其余照原值。 */
  const ROLE_KEYS: Record<string, MessageKey> = {
    direct: "graph.role.direct",
    from: "graph.role.from",
    to: "graph.role.to",
  };
  function roleText(role: string): string {
    const key = ROLE_KEYS[role];
    return key ? t(key) : role;
  }

  /** 解析代次：第一次解析写“首次解析”（早期数据的首代记为 0），之后写第几次。 */
  function generationText(generation: number): string {
    return generation <= 1 ? t("graph.evidence.generation.first") : t("graph.evidence.generation", { generation });
  }

  /** “N 项处理失败”；核心没给失败数时不写数字。 */
  function failedText(status: ProjectionStatus): string {
    return status.failed !== undefined && status.failed > 0
      ? t("graph.failed", { count: status.failed.toLocaleString() })
      : t("graph.failed.some");
  }

  function projectionText(status: ProjectionStatus): string {
    if (status.state === "failed") {
      return failedText(status);
    }
    if (status.reason) {
      return t("graph.pending.reason", { reason: label("graph.reason", status.reason) });
    }
    return t("graph.pending", { count: status.pending ?? 0 });
  }
</script>

<svelte:window bind:innerWidth={width} />

{#snippet failedBox(p: ProjectionStatus)}
  <!-- 扫描完、只剩失败项（核心 #130 的 failed 状态）：后台不会自己补上，接到后台任务面板里图谱段的失败项（原因与重试） -->
  <div class="box warn">
    <div>{failedText(p)}</div>
    <div class="muted">{t("graph.failed.hint")}</div>
    <div class="row"><button type="button" onclick={() => openGraphFailures()}>{t("graph.failed.open")}</button></div>
  </div>
{/snippet}

{#snippet projectionBox(p: ProjectionStatus)}
  {#if rulesChanged(currentStatus()) > 0}
    <!-- 规则换版：浏览保留上次规则的发布，等用户同意重抽（不是“后台自动整理”） -->
    <RulesChangedBox />
  {:else if p.state === "backfill_required"}
    <div class="box warn">
      <div>{t("graph.backfill")}</div>
      {#if backfillRunnable}
        <div class="row">
          <button type="button" disabled={app.job !== null || projectArchived()} onclick={backfill}>{t("graph.backfill.run")}</button>
        </div>
      {:else}
        <div class="muted">{t("graph.backfill.cli")}</div>
      {/if}
    </div>
  {:else if p.state === "failed" && failuresViewable()}
    {@render failedBox(p)}
  {:else if p.state === "pending" && graphPipelineOn && p.reason !== "failed" && p.reason !== "partial_parse"}
    <!-- 后台流水线在推进图谱（D175 第 6 点）：只显示进度，不再需要点“重试”；“重试”只留给失败项 -->
    {@const behind = graphBehind(currentStatus())}
    <div class="box notice">
      <div>{behind ? t("graph.behind", { count: behind.left.toLocaleString() }) : projectionText(p)}</div>
      {#if behind && behind.total > 0}<progress max={behind.total} value={behind.done}></progress>{/if}
      <div class="muted small">{t("graph.behind.background")}</div>
      {#if (p.failed ?? 0) > 0 && failuresViewable()}
        <div class="muted small">{t("graph.failed.also", { count: (p.failed ?? 0).toLocaleString() })} <button type="button" class="link" onclick={() => openGraphFailures()}>{t("graph.failed.open")}</button></div>
      {/if}
    </div>
  {:else if p.state === "pending" || p.state === "failed"}
    {@const next = nextStep(p)}
    {@const failed = p.state === "failed" || p.reason === "failed"}
    <div class="box" class:warn={failed} class:notice={!failed}>
      <div>{projectionText(p)}</div>
      <div class="muted">{t(next.hint)}</div>
      {#if (next.retry && retryRunnable) || (next.backfill && backfillRunnable)}
        <div class="row">
          {#if next.retry && retryRunnable}
            <button type="button" disabled={app.job !== null || projectArchived()} onclick={() => retryGraph(p)}>{t("graph.retry")}</button>
          {/if}
          {#if next.backfill && backfillRunnable}
            <button type="button" disabled={app.job !== null || projectArchived()} onclick={backfill}>{t("graph.backfill.run")}</button>
          {/if}
        </div>
      {:else if next.retry || next.backfill}
        <div class="muted">{t(next.backfill ? "graph.next.cli.backfill" : "graph.next.cli")}</div>
      {/if}
    </div>
  {/if}
{/snippet}

{#snippet signalLine(evidence: ConfidenceEvidence | null, title: "confidence.signals" | "confidence.signals.entity")}
  {#if evidence && onlyStoredScore(evidence)}
    <div class="muted small">{t("confidence.stored")}</div>
  {:else if evidence && topSignals(evidence).length > 0}
    <div class="conf-signals">
      <span class="muted">{t(title)}</span>
      {#each topSignals(evidence) as entry (entry.signal)}
        <span class="tag" class:up={entry.delta > 0} class:down={entry.delta < 0}>{label("confidence.signal", entry.signal)} {entry.delta > 0 ? "↑" : "↓"}</span>
      {/each}
    </div>
  {/if}
{/snippet}

{#snippet stateTag(state: GraphState, retired: boolean)}
  <span class={`tag graph-${state}`}>{label("graph.state", state)}</span>
  {#if retired}<span class="tag">{t("graph.retired")}</span>{/if}
{/snippet}

{#snippet entityRef(id: string, type: string, text: string)}
  <button type="button" class="graph-ref" class:mono={secret(type)} title={t("graph.entity.open")} onclick={() => select(id)}>
    <span class="muted">{entityType(type).name}</span>
    <span class="graph-label"><SafeText value={text} mode="content" /></span>
  </button>
{/snippet}

{#snippet snippetOf(item: GraphEvidence)}
  {@const snippet = snippets[evidenceKey(item)]}
  {#if snippet?.state === "exact"}
    {@const window = snippet.located.windows[0]}
    {@const parts = window ? windowParts(window) : null}
    {#if window && parts}
      <!-- 资料原文：经 SafeText 按文本节点显示，命中处包在 mark 里 -->
      <span class="evid-excerpt reading" class:mono={entity !== null && secret(entity.entity.type)}>
        {#if window.excerpt.cut_before}…{/if}<SafeText value={parts.before} mode="content" />{#if parts.match !== ""}<mark class="find"><SafeText value={parts.match} mode="content" /></mark>{/if}<SafeText value={parts.after} mode="content" />{#if window.excerpt.cut_after}…{/if}
      </span>
    {/if}
  {:else if snippet?.state === "superseded"}
    <span class="evid-excerpt muted">{t("graph.evidence.superseded")}</span>
  {/if}
{/snippet}

{#snippet evidenceList(items: GraphEvidence[])}
  {#each items as item (evidenceKey(item))}
    {@const openable = !item.unavailable && item.block_id && item.span}
    <button type="button" class="evid" disabled={!openable} title={openable ? t("graph.evidence.open") : undefined} onclick={() => openEvidence(item)}>
      <span class="evid-loc">
        <Icon name="file" size={14} />
        {#if names[item.document_id]}
          <span class="ell"><SafeText value={names[item.document_id] ?? ""} /></span>
        {:else}
          <!-- 文件名还在取：不先露出文档编号 -->
          <span class="ell muted">{t("graph.evidence.name.loading")}</span>
        {/if}
        {#if item.unavailable}<span class="tag warn-tag">{t("graph.evidence.unavailable")}</span>{/if}
        {#if item.retired}<span class="tag">{t("graph.retired")}</span>{/if}
      </span>
      {@render snippetOf(item)}
      <span class="evid-meta">
        {label("graph.source", item.source)} · {roleText(item.role)} · {generationText(item.evidence_generation)}
      </span>
    </button>
  {:else}
    <div class="muted">—</div>
  {/each}
{/snippet}

<div class="list-detail entities-page" class:stacked>
  <nav class="subnav" hidden={stacked} aria-label={t("graph.filter.type")}>
    <button type="button" class:on={view === "entities" && !route.type} onclick={() => pickType(undefined)}>
      <Icon name="entities" /><span class="grow ell">{t("graph.nav.all")}</span>
      {#if totals}<span class="count" title={totals.complete ? undefined : t("graph.count.partial")}>{countBadge(totals.total)}</span>{/if}
    </button>
    {#each entityTypeGroups as [category, types] (category)}
      {@const open = opened === category || activeCategory === category}
      <button
        type="button"
        class:active-parent={activeCategory === category}
        aria-expanded={open}
        onclick={() => (opened = open && activeCategory !== category ? null : category)}
      >
        <Icon name={categoryIcon(category)} /><span class="grow ell">{category}</span>
        {#if totals}<span class="count" title={totals.complete ? undefined : t("graph.count.partial")}>{countBadge(categoryTotals.get(category))}</span>{/if}
        <Icon name={open ? "down" : "expand"} size={14} />
      </button>
      {#if open}
        {#each types as entry (entry.id)}
          <button type="button" class="sub" class:on={view === "entities" && route.type === entry.id} onclick={() => pickType(entry.id)}>
            <span class="grow ell">{entry.name}</span>
            {#if totals}<span class="count">{countBadge(totals.byType.get(entry.id))}</span>{/if}
          </button>
        {/each}
      {/if}
    {/each}
    {#if available("relation.list")}
      <div class="subnav-sep"></div>
      <button type="button" class:on={view === "relations"} onclick={() => setView("relations")}>
        <Icon name="relation" /><span class="grow ell">{t("graph.view.relations")}</span>
      </button>
    {/if}
  </nav>

  <section class="list-pane" hidden={stacked}>
    <div class="list-head">
      <h2 class="ell">
        {#if view === "relations"}{t("graph.view.relations")}{:else if route.type}{entityType(route.type).name}{:else}{t("graph.nav.all")}{/if}
      </h2>
    </div>
    {#if view === "entities" && (coreQuery || coreSort)}
      <div class="entity-find">
        {#if coreQuery}
          <input type="search" bind:value={queryInput} oninput={onQueryInput} placeholder={t("entities.find.placeholder")} aria-label={t("entities.find")} />
        {/if}
        {#if coreSort}
          <select aria-label={t("entities.sort")} value={route.sort ?? "evidence"} onchange={(event) => setRoute({ sort: event.currentTarget.value as EntitySort, selected: undefined }, false)}>
            {#each ENTITY_SORTS as key (key)}<option value={key}>{label("entities.sort", key)}</option>{/each}
          </select>
        {/if}
      </div>
    {/if}
    {#if view === "entities" && entities?.order_estimated}
      <div class="muted small">{t("entities.sort.estimated")}</div>
    {/if}
    {#if skippedCount > 0}
      <div class="muted small">{t("entities.skipped", { count: skippedCount })}</div>
    {/if}
    <div class="chip-row wrap list-chips" role="group" aria-label={t("graph.filter.state")}>
      <button type="button" class="chip" class:on={!route.state} title={t("graph.filter.state.default")} onclick={() => setRoute({ state: undefined, selected: undefined }, false)}>{t("graph.filter.state.default")}</button>
      {#each STATES as state (state)}
        <button type="button" class="chip" class:on={route.state === state} onclick={() => setRoute({ state, selected: undefined }, false)}>{label("graph.state", state)}</button>
      {/each}
    </div>
    {#if bandFilter}
      <div class="chip-row wrap list-chips" role="group" aria-label={t("confidence.filter")}>
        <button type="button" class="chip" class:on={!route.band} onclick={() => setRoute({ band: undefined, selected: undefined }, false)}>{t("confidence.all")}</button>
        {#each BANDS as band (band)}
          <button type="button" class="chip" class:on={route.band === band} onclick={() => setRoute({ band, selected: undefined }, false)}>{label("confidence.band", band)}</button>
        {/each}
      </div>
    {/if}
    {#if view === "relations"}
      <!-- 关系类型有五十多种：平时收成一个胶囊（当前类型），点开再列全部 -->
      <div class="chip-row wrap list-chips" role="group" aria-label={t("graph.filter.type")}>
        <button type="button" class="chip" class:on={route.type !== undefined} aria-expanded={typesOpen} onclick={() => (typesOpen = !typesOpen)}>
          {route.type ? label("relation.type", route.type) : t("graph.filter.type.all")}
          <Icon name={typesOpen ? "down" : "expand"} size={12} />
        </button>
        {#if typesOpen}
          <button type="button" class="chip" class:on={!route.type} onclick={() => pickRelationType(undefined)}>{t("graph.filter.type.all")}</button>
          {#each relationTypes as code (code)}
            <button type="button" class="chip" class:on={route.type === code} onclick={() => pickRelationType(code)}>{label("relation.type", code)}</button>
          {/each}
        {/if}
      </div>
    {/if}

    {#if projection}
      {@render projectionBox(projection)}
    {/if}
    <ErrorBox error={listError} />

    <div class="rows">
      {#if view === "entities"}
        {#each (entities?.items ?? []) as item (item.id)}
          {@render entityRow(item)}
        {:else}
          {@render emptyList()}
        {/each}
      {:else}
        {#each relations?.items ?? [] as item (item.id)}
          {@render relationRow(item)}
        {:else}
          {@render emptyList()}
        {/each}
      {/if}
    </div>
    {#if nextCursor || pageCursor}
      <div class="pager">
        <button type="button" class="sm" disabled={!pageCursor || listLoading} onclick={() => loadList()}>{t("graph.page.first")}</button>
        <button type="button" class="sm" disabled={!nextCursor || listLoading} onclick={() => loadList(nextCursor)}>{t("graph.page.next")}</button>
      </div>
    {/if}
  </section>

  <section class="detail-pane">
    {#if selected === null}
      <div class="empty center">{t("graph.select")}</div>
    {:else}
      <div class="dhead">
        {#if stacked}
          <button type="button" class="icon-button" title={t("doc.back")} onclick={() => setRoute({ selected: undefined }, false)}><Icon name="back" /></button>
        {/if}
        {#if entity}
          <Icon name={categoryIcon(entityType(entity.entity.type).category)} />
          <span class="dhead-title ell" class:mono={secret(entity.entity.type)}><SafeText value={entity.entity.label} mode="content" /></span>
        {:else if relation}
          <Icon name="relation" />
          <span class="dhead-title ell">{label("relation.type", relation.relation.type)}</span>
        {/if}
        {#if qaReady() && (entity || relation)}
          <span class="spacer"></span>
          <button
            type="button"
            class="sm"
            title={t("qa.ask.object")}
            onclick={() =>
              askWith({
                about: entity
                  ? { value: { type: "entity", id: entity.entity.id }, text: t("qa.about.entity") }
                  : { value: { type: "relation", id: relation!.relation.id }, text: t("qa.about.relation") },
              })}><Icon name="spark" size={14} /> {t("qa.ask.model")}</button
          >
        {/if}
      </div>
      <div class="dbody graph-detail">
        <ErrorBox error={detailError} />
        {#if detailPending}
          <div class="box notice">{t("graph.detail.pending")}</div>
          {#if detailPending.state !== "current"}{@render projectionBox(detailPending)}{/if}
        {/if}
        {#if detailLoading && !entity && !relation}
          <div class="muted">{t("app.loading")}</div>
        {/if}
        {#if entity}
          {@const summary = entity.entity}
          {#if entity.requested_id && entity.requested_id !== summary.id}
            <div class="box notice">{t("graph.detail.requested")}</div>
          {/if}
          <div class="tag-row">
            {@render stateTag(summary.state, summary.retired)}
            <span class="tag">{entityType(summary.type).name}</span>
            <span class={`tag band-${bandOfScore(summary.confidence)}`}>{label("confidence.band", bandOfScore(summary.confidence))}</span>
            <span class="tag">{t("graph.confidence", { value: percent(summary.confidence) })}</span>
            <span class="tag">{t("graph.detail.sources.tag", { sources: summary.sources.map((source) => label("graph.source", source)).join("、") })}</span>
          </div>
          {@render signalLine(entitySignals, "confidence.signals.entity")}
          {#if available("relation.list")}
            <!-- 图谱（G5）：以这个实体为起点看邻域 -->
            <div class="row"><button type="button" class="sm" onclick={() => navigate({ page: "graph", seed: summary.id })}><Icon name="graph" size={14} /> {t("graph.view.open")}</button></div>
          {/if}
          {#if secret(summary.type)}
            <div class="secret-line"><span class="secret-value mono"><SafeText value={summary.label} mode="content" /></span></div>
          {/if}
          <RelatedFindings kind="entity" id={summary.id} {marks} />
          <div class="section-title">{t("graph.detail.attributes")}</div>
          <dl class="facts">
            {#if summary.normalized !== undefined && summary.normalized !== summary.label}
              <dt>{t("graph.detail.normalized")}</dt>
              <dd class:mono={secret(summary.type)}><SafeText value={summary.normalized} mode="content" /></dd>
            {/if}
            <dt>{t("graph.detail.id")}</dt>
            <dd><code>{summary.id}</code></dd>
          </dl>

          <div class="section-title">{t(summary.evidence_count_incomplete ? "graph.detail.evidence.incomplete" : "graph.detail.evidence", { count: summary.evidence_count })}</div>
          {#if locateBusy}<div class="muted small">{t("graph.evidence.locate.busy")}</div>{/if}
          {@render evidenceList(entity.evidence)}
          <!-- 详情的游标依次分页证据、别名、成员：证据还没取全时按钮紧跟证据；证据取全了，剩下的是别名与成员，按钮挪到详情末尾 -->
          {#if entity.next_cursor && evidencePending}
            <div class="row"><button type="button" disabled={moreLoading} onclick={loadMore}>{t("graph.detail.more.entity")}</button></div>
          {/if}

          {#if available("relation.list")}
            <div class="section-title">{t("graph.detail.relations")}</div>
            {#each incidentGroups as [type, items] (type)}
              <div class="graph-rel-group">
                <div class="muted">{label("relation.type", type)}</div>
                {#each items as item (item.id)}
                  {@const other = item.from.id === summary.id ? item.to : item.from}
                  <div class="graph-rel-row">
                    <span class="muted">{item.from.id === summary.id ? "→" : "←"}</span>
                    {@render entityRef(other.id, other.type, other.label)}
                    {@render stateTag(item.state, item.retired)}
                    {#if (item.base_edge_count ?? 1) > 1}<span class="muted">{t("graph.relation.base", { count: item.base_edge_count ?? 1 })}</span>{/if}
                    <button type="button" class="link" onclick={() => select(item.id)}>{t("graph.relation.open")}</button>
                  </div>
                {/each}
              </div>
            {:else}
              <div class="muted">{incident ? t("graph.detail.relations.none") : t("app.loading")}</div>
            {/each}
            {#if incident?.next_cursor}
              <div class="muted">{t("graph.detail.relations.more", { count: RELATIONS_IN_DETAIL })}</div>
            {/if}
          {/if}

          {#if entity.aliases.length > 0}
            <div class="section-title">{t("graph.detail.aliases", { count: entity.aliases.length })}</div>
            {#each entity.aliases as alias (alias.id)}
              <div class="graph-rel-row">
                {#if alias.value.kind === "name"}
                  <span class:mono={secret(summary.type)}><SafeText value={alias.value.label} mode="content" /></span>
                {:else}
                  <span class="muted">{t("graph.alias.legacy")}</span><code>{alias.value.legacy_id}</code>
                {/if}
                <span class="muted">{label("graph.source", alias.source)}</span>
                {#if alias.retired}<span class="tag">{t("graph.retired")}</span>{/if}
              </div>
            {/each}
          {/if}

          {#if entity.members.length > 1}
            <div class="section-title">{t("graph.detail.members", { count: entity.members.length })}</div>
            {#each entity.members as member (member.id)}
              <div class="graph-rel-row">
                <span class:mono={secret(member.type)}><SafeText value={member.label ?? member.normalized ?? member.id} mode="content" /></span>
                <span class="muted">{entityType(member.type).name}</span>
                {#if member.retired}<span class="tag">{t("graph.retired")}</span>{/if}
              </div>
            {/each}
          {/if}
          {#if restButton}
            <div class="row"><button type="button" disabled={moreLoading} onclick={loadMore}>{t("graph.detail.more.rest")}</button></div>
          {/if}

        {:else if relation}
          {@const summary = relation.relation}
          {@const groups = evidenceByBase(relation.evidence)}
          {@const rband = relationBand(summary.confidence, summary.confidence_evidence)}
          <div class="tag-row">
            {@render stateTag(summary.state, summary.retired)}
            <span class={`tag band-${rband}`}>{label("confidence.band", rband)}</span>
            <span class="tag">{t("graph.confidence", { value: percent(summary.confidence) })}</span>
            <span class="tag">{t("graph.detail.sources.tag", { sources: summary.sources.map((source) => label("graph.source", source)).join("、") })}</span>
            {#if (summary.base_edge_count ?? 1) > 1}
              <span class="tag" title={t("graph.relation.base.hint")}>{t("graph.relation.base", { count: summary.base_edge_count ?? 1 })}</span>
            {/if}
          </div>
          {@render signalLine(summary.confidence_evidence ?? null, "confidence.signals")}
          {#if (summary.records ?? []).length > 0}
            <div class="section-title">{t("relation.records", { count: summary.records?.length ?? 0 })}</div>
            {#each summary.records ?? [] as record, index (index)}
              <div class="rel-record">
                <span class="evid-loc">
                  <Icon name="file" size={14} />
                  {#if names[record.document_id]}<span class="ell"><SafeText value={names[record.document_id] ?? ""} /></span>{/if}
                  <span class="tag">{label("relation.record.basis", record.basis)}</span>
                </span>
                <span class="row">
                  <button type="button" class="link" onclick={() => openBlock(record.document_id, record.from_block_id)}>{t("relation.record.from")}</button>
                  <button type="button" class="link" onclick={() => openBlock(record.document_id, record.to_block_id)}>{t("relation.record.to")}</button>
                </span>
              </div>
            {/each}
          {/if}
          <div class="section-title">{t("graph.detail.attributes")}</div>
          <dl class="facts">
            <dt>{t("graph.detail.from")}</dt>
            <dd>{@render entityRef(summary.from.id, summary.from.type, summary.from.label)}{#if summary.from.evidence_incomplete}<span class="muted small">{t("graph.endpoint.incomplete")}</span>{/if}</dd>
            <dt>{t("graph.detail.to")}</dt>
            <dd>{@render entityRef(summary.to.id, summary.to.type, summary.to.label)}{#if summary.to.evidence_incomplete}<span class="muted small">{t("graph.endpoint.incomplete")}</span>{/if}</dd>
            {#each relation.attributes as attribute (attribute.name)}
              <dt><SafeText value={attribute.name} /></dt>
              <dd><SafeText value={attribute.value} mode="content" /></dd>
            {/each}
            <dt>{t("graph.detail.id")}</dt>
            <dd><code>{summary.id}</code></dd>
          </dl>
          <div class="section-title">{t("evidence_count_incomplete" in summary && summary.evidence_count_incomplete ? "graph.detail.evidence.incomplete" : "graph.detail.evidence", { count: summary.evidence_count })}</div>
          {#if locateBusy}<div class="muted small">{t("graph.evidence.locate.busy")}</div>{/if}
          {#if groups.length > 1 || (summary.base_edge_count ?? 1) > 1}
            <!-- 聚合关系：证据按所属的基础关系分段 -->
            {#each groups as group, index (index)}
              <div class="graph-base-head muted">
                {t("graph.relation.base.of")}
                {#if group.base}<code title={group.base}>{shortId(group.base)}</code>{/if}
              </div>
              {@render evidenceList(group.items)}
            {/each}
          {:else}
            {@render evidenceList(relation.evidence)}
          {/if}
          {#if relation.next_cursor}
            <div class="row"><button type="button" disabled={moreLoading} onclick={loadMore}>{t("graph.detail.more")}</button></div>
          {/if}
        {/if}
      </div>
    {/if}
  </section>
</div>

{#snippet entityRow(item: EntitySummary)}
  {@const where = secret(item.type) && item.related ? relatedOf(item.related) : undefined}
  <button type="button" class="item" class:on={item.id === selected} onclick={() => select(item.id)}>
    <span class="item-icon"><Icon name={categoryIcon(entityType(item.type).category)} /></span>
    <span class="item-main">
      <span class="item-head">
        <span class="item-name ell" class:mono={secret(item.type)}><SafeText value={item.label} mode="content" /></span>
        <RiskMark mark={marks.of(item.id)} />
        {@render stateTag(item.state, item.retired)}
      </span>
      <span class="item-sub"
        ><span class="ell">{typeName(item.type)} · {evidenceText(item)}</span><span class="spacer"></span><span
          class={`tag band-${bandOfScore(item.confidence)}`}
          title={t("graph.confidence", { value: percent(item.confidence) })}>{label("confidence.band", bandOfScore(item.confidence))}</span
        ></span
      >
      {#if where !== undefined}
        <span class="item-sub related-line">
          {#if where.hosts.length === 0 && where.accounts.length === 0 && !where.incomplete}
            <span class="tag">{t("entities.related.none")}</span>
          {:else}
            {#if where.hosts.length > 0}<span class="ell">{t("entities.related.host")} <SafeText value={where.hosts.join("、")} />{#if !where.incomplete && where.moreHosts > 0}{` ${t("entities.related.more", { count: where.moreHosts })}`}{/if}</span>{/if}
            {#if where.accounts.length > 0}<span class="ell">{t("entities.related.account")} <SafeText value={where.accounts.join("、")} />{#if !where.incomplete && where.moreAccounts > 0}{` ${t("entities.related.more", { count: where.moreAccounts })}`}{/if}</span>{/if}
            {#if where.incomplete}<span class="tag">{t("entities.related.incomplete")}</span>{/if}
          {/if}
        </span>
      {/if}
    </span>
  </button>
{/snippet}

{#snippet relationRow(item: RelationSummary)}
  <button type="button" class="item" class:on={item.id === selected} onclick={() => select(item.id)}>
    <span class="item-icon"><Icon name="relation" /></span>
    <span class="item-main">
      <span class="item-head">
        <span class="item-name ell">
          <span class:mono={secret(item.from.type)}><SafeText value={item.from.label} mode="content" /></span>
          <span class="muted"> → </span>
          <span class:mono={secret(item.to.type)}><SafeText value={item.to.label} mode="content" /></span>
        </span>
        {@render stateTag(item.state, item.retired)}
      </span>
      <span class="item-sub">
        <span class="ell">{relationSub(item)}</span><span class="spacer"></span><span
          class={`tag band-${relationBand(item.confidence, item.confidence_evidence)}`}
          title={t("graph.confidence", { value: percent(item.confidence) })}>{label("confidence.band", relationBand(item.confidence, item.confidence_evidence))}</span
        >
      </span>
    </span>
  </button>
{/snippet}

{#snippet emptyList()}
  {#if listLoading}
    <div class="muted">{t("app.loading")}</div>
  {:else if projection?.state === "backfill_required" || listError}
    <!-- 原因已在上面说明 -->
  {:else if filtered}
    <div class="empty">{t("graph.empty.filtered")}</div>
  {:else if projection?.state === "current"}
    <div class="empty">{view === "relations" ? t("graph.empty.relations") : t("graph.empty.entities")}</div>
  {/if}
{/snippet}
