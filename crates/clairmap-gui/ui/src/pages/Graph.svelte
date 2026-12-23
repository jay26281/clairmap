<script lang="ts">
  // 图谱（gui.md 第 6.8 节，G5）：以实体为起点的邻域图与全项目总览。渲染用 Cytoscape.js，布局在随包的 Worker 里算（D135）。
  // 邻域经 lib/graph-source.ts：核心有 graph neighbors 时用它（一跳或两跳，带大类与相连边数），没有时退回 relation list --entity；
  // 双击或“展开邻居”逐个节点地取。画布上要显示的节点超过 2000 个时，新邻居按大类收成汇总节点，点开再展开。
  // 总览经 lib/graph-overview.ts：graph summary 求和；实体不超过 2000 个时全部放出，多了先按大类聚合，点开一个大类再放它的实体。
  // 左上角的筛选（大类、实体类型）在画布上隐藏不符合的节点，总览放实体时也按它取。
  // 标签来自资料：库只按纯文本画，交出去之前先按 SafeText 的规则把控制字符换成可见转义（plainText）；检视器里照旧经 SafeText。
  // 颜色取界面令牌（第 9.1 节），跟随明暗主题；候选的节点与边画虚线。没有风险数据之前不按风险着色。
  import { graphBehind, rulesChanged } from "../lib/pipeline";
  import { currentStatus, failuresViewable } from "../lib/pipeline-state.svelte";
  import type cytoscape from "cytoscape";
  import { onDestroy, onMount, untrack } from "svelte";

  import type { ProjectionStatus, RelationSummary } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import RulesChangedBox from "../lib/components/RulesChangedBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import {
    addEntities,
    addInduced,
    addNeighborhood,
    addSeed,
    entityCount,
    expandable,
    expandGroup,
    GROUP_THRESHOLD,
    groupSize,
    removeCategory,
    removeNode,
    setNodeInfo,
    setOverview,
    type ViewEdge,
    type ViewNode,
  } from "../lib/graph-view";
  import { CONNECT_BATCH, connect, fullCounts, loadCategory, streamSummary, wantedCounts, type SummaryTotals } from "../lib/graph-overview";
  import { graphSession } from "../lib/graph-session";
  import { graphNeighborsSource, relationListSource, type GraphSource } from "../lib/graph-source";
  import { label, t } from "../lib/i18n";
  import { runLayout } from "../lib/layout";
  import { plainText } from "../lib/safe-text";
  import {
    app,
    available,
    availableAll,
    call,
    categoryCodes,
    categoryName,
    categoryOrder,
    currentRules,
    entityType,
    navigate,
    openGraphFailures,
    withProject,
  } from "../lib/state.svelte";

  type Failure = { code: string; message: string; hint?: string } | null;

  const seed = $derived(app.route.page === "graph" ? (app.route.seed ?? null) : null);

  let container = $state<HTMLDivElement | null>(null);
  let cy: cytoscape.Core | null = null;
  // 画布的状态在页面外（lib/graph-session.ts）：换页再回来还在，按项目分
  const session = graphSession(untrack(() => app.currentId));
  const view = session.view;
  /** 视图变了就加一，派生值据此重算（Map 本身不是响应式的）。 */
  let version = $state(0);
  let selected = $state<string | null>(session.selected);
  let error = $state<Failure>(null);
  let busy = $state(false);
  let projection = $state<ProjectionStatus | null>(session.projection);
  let notice = $state<string | null>(session.notice);
  /** 用户拖动过的节点：重新布局时不动它们。 */
  const pinned = session.pinned;
  // 筛选：集合放在页面外，这里的两个列表只用来让界面跟着变
  let filterCategories = $state<string[]>([...session.filter.categories]);
  let filterTypes = $state<string[]>([...session.filter.types]);
  const categoryList = categoryCodes();
  /** 类型下拉里列的类型：选了大类时只列这些大类的。 */
  const typeChoices = $derived(
    (currentRules().entity_types ?? []).filter(
      (entry) => filterCategories.length === 0 || (entry.category_id !== undefined && filterCategories.includes(entry.category_id)),
    ),
  );
  const filtering = $derived(filterCategories.length > 0 || filterTypes.length > 0);
  function categoryOfNode(node: ViewNode): string | undefined {
    if (node.kind === "category") {
      return node.category;
    }
    if (node.kind === "entity") {
      return node.category ?? entityType(node.type).category_id;
    }
    return undefined;
  }
  function hiddenByFilter(node: ViewNode): boolean {
    if (node.kind === "group") {
      return false;
    }
    const category = categoryOfNode(node);
    if (filterCategories.length > 0 && (category === undefined || !filterCategories.includes(category))) {
      return true;
    }
    return node.kind === "entity" && filterTypes.length > 0 && !filterTypes.includes(node.type);
  }
  function setFilter(categories: string[], types: string[]): void {
    filterCategories = categories;
    // 选了大类后，不属于这些大类的类型去掉
    filterTypes = types.filter((type) => categories.length === 0 || categories.includes(entityType(type).category_id ?? ""));
    session.filter.categories = new Set(filterCategories);
    session.filter.types = new Set(filterTypes);
    void sync().then(fit);
  }
  function toggleCategory(code: string): void {
    setFilter(filterCategories.includes(code) ? filterCategories.filter((entry) => entry !== code) : [...filterCategories, code], filterTypes);
  }
  function toggleType(type: string): void {
    setFilter(filterCategories, filterTypes.includes(type) ? filterTypes.filter((entry) => entry !== type) : [...filterTypes, type]);
  }

  /** 检视器里“展开 N 个邻居”的 N（视图变了就重算）。 */
  function expandableNow(id: string): ReturnType<typeof expandable> {
    void version;
    return expandable(view, id);
  }
  /** 画布上一个节点都没有（大类节点也算）。 */
  const canvasEmpty = $derived.by(() => {
    void version;
    return view.nodes.size === 0;
  });
  const counts = $derived.by(() => {
    void version;
    void filterCategories;
    void filterTypes;
    let shown = 0;
    // 大类节点代表它的实体：计数里算上（总览按大类显示时不至于写“0 个节点”）
    let folded = 0;
    for (const node of view.nodes.values()) {
      if (node.kind === "category") {
        folded += node.count;
      }
      if ((node.kind === "entity" || node.kind === "category") && !hiddenByFilter(node)) {
        shown += node.kind === "entity" ? 1 : node.count;
      }
    }
    // 关系数：画布上的单条关系各算一条；总览与收起时的汇总边（没有类型）按它代表的关系数算，
    // 不然总览按大类显示时标题写“0 条关系”，画布上却有边（试用评测第 4 节第 10 条）。
    let edges = 0;
    for (const edge of view.edges.values()) {
      edges += edge.type === null ? (edge.count ?? 0) : 1;
    }
    return { nodes: entityCount(view) + folded, shown, edges };
  });
  // 视图里的对象是原地改的：交出副本，界面才知道它变了（如“展开邻居”之后 expanded 为真）
  const selectedNode = $derived.by((): ViewNode | null => {
    void version;
    const node = selected ? view.nodes.get(selected) : undefined;
    return node ? { ...node } : null;
  });
  const selectedEdge = $derived.by((): ViewEdge | null => {
    void version;
    return selected ? (view.edges.get(selected) ?? null) : null;
  });
  let selectedRelation = $state<RelationSummary | null>(null);
  const relationIndex = session.relations;

  // —— 样式：界面令牌 → Cytoscape 样式，主题切换时重设 ——
  function token(name: string): string {
    return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || "#888";
  }
  const SHAPES = ["ellipse", "round-rectangle", "rectangle", "diamond", "hexagon", "octagon", "round-triangle", "star", "barrel", "pentagon", "tag", "vee"] as const;
  function shapeOf(type: string): (typeof SHAPES)[number] {
    const index = categoryOrder(entityType(type).category);
    return SHAPES[index >= 0 ? index % SHAPES.length : 0] ?? "ellipse";
  }
  function stylesheet(): cytoscape.StylesheetJson {
    const text = token("--text-1");
    const muted = token("--text-3");
    // 边线用次要文字色：浅色主题下 --line-2 太淡
    const line = token("--text-3");
    const accent = token("--accent");
    const bg = token("--bg-1");
    return [
      {
        selector: "node",
        style: {
          "background-color": token("--bg-2"),
          "border-width": 1.5,
          "border-color": muted,
          shape: "data(shape)" as never,
          width: 18,
          height: 18,
          label: "data(label)",
          color: text,
          "font-size": 9,
          "font-family": token("--sans"),
          "text-valign": "bottom",
          "text-margin-y": 3,
          "text-max-width": "140px",
          "text-wrap": "ellipsis",
          "min-zoomed-font-size": 7,
          "text-background-color": bg,
          "text-background-opacity": 0.7,
          "text-background-padding": "1px",
        },
      },
      { selector: "node[?candidate]", style: { "border-style": "dashed" } },
      { selector: "node[?seed]", style: { "border-width": 3, "border-color": accent } },
      { selector: "node[?expanded]", style: { "background-color": token("--accent-bg") } },
      { selector: "node[?group]", style: { shape: "round-rectangle", width: 34, height: 22, "border-style": "double", "border-width": 3, "font-weight": "bold" } },
      { selector: "node[?category]", style: { shape: "round-rectangle", width: 44, height: 28, "border-width": 2, "font-weight": "bold", "font-size": 11, "background-color": token("--accent-bg") } },
      { selector: "node[?more]", style: { "text-wrap": "wrap" } },
      { selector: "node[?hidden]", style: { display: "none" } },
      { selector: "edge", style: { width: 1, "line-color": line, "curve-style": "straight", "target-arrow-shape": "triangle", "target-arrow-color": line, "arrow-scale": 0.6 } },
      { selector: "edge[?candidate]", style: { "line-style": "dashed" } },
      { selector: "edge[?group]", style: { "line-style": "dotted", "target-arrow-shape": "none" } },
      { selector: "edge[?overview]", style: { width: "data(weight)", "line-style": "solid", "target-arrow-shape": "triangle", opacity: 0.7 } },
      { selector: "edge:selected, edge.hover", style: { label: "data(label)", "font-size": 8, color: token("--text-2"), "text-rotation": "autorotate", "text-margin-y": -7, "text-background-color": bg, "text-background-opacity": 0.8, "line-color": accent, "target-arrow-color": accent, width: 2 } },
      { selector: "node:selected", style: { "border-color": accent, "border-width": 3, "overlay-opacity": 0 } },
    ];
  }

  // —— 视图 → 画布元素 ——
  /** 画布上的标签：按内容的规则转义控制字符（制表与换行不算），再把空白折成一个空格，免得一行标签被拆开。 */
  function canvasText(value: string): string {
    return plainText(value, currentRules().content).replace(/\s+/g, " ").trim();
  }
  /** 两行标签的第一行：按字符截到 24 个（与 text-max-width 140px 大致相当），超出的写省略号。 */
  function shortLabel(text: string): string {
    const chars = [...text];
    return chars.length > 24 ? `${chars.slice(0, 23).join("")}…` : text;
  }
  function nodeElement(node: ViewNode): cytoscape.ElementDefinition {
    if (node.kind === "group") {
      return {
        group: "nodes",
        data: { id: node.id, label: t("graph.view.group", { category: node.category, count: groupSize(node) }), group: true },
      };
    }
    if (node.kind === "category") {
      return {
        group: "nodes",
        data: { id: node.id, label: t("graph.view.group", { category: categoryName(node.category), count: node.count }), category: true, hidden: hiddenByFilter(node) },
      };
    }
    // 还没展开、还有邻居的节点在名字下面写“+N”（检视器里是“展开 N 个邻居”）；只知道关系数时只写“+”。
    // 两行标签要换行，库的省略号就不起作用了：名字先在这里截短。
    const left = expandable(view, node.id);
    const more = left && (left.count > 0 || left.atLeast) ? (left.exact ? `+${left.count}` : "+") : "";
    const states = [...view.edges.values()].filter((edge) => edge.source === node.id || edge.target === node.id).map((edge) => edge.state);
    return {
      group: "nodes",
      data: {
        id: node.id,
        label: more ? `${shortLabel(canvasText(node.label))}\n${more}` : canvasText(node.label),
        more: Boolean(more),
        hidden: hiddenByFilter(node),
        shape: shapeOf(node.type),
        seed: node.seed,
        expanded: node.expanded,
        // 节点没有自己的状态：相连的关系全是候选时画虚线
        candidate: states.length > 0 && states.every((state) => state === "candidate"),
      },
    };
  }
  function edgeElement(edge: ViewEdge): cytoscape.ElementDefinition {
    if (edge.types) {
      // 大类之间：线宽随关系数（对数）变粗
      return {
        group: "edges",
        data: {
          id: edge.id,
          source: edge.source,
          target: edge.target,
          label: t("graph.view.overview.edge", { count: edge.count }),
          overview: true,
          weight: Math.min(8, 1 + Math.log10(edge.count + 1) * 2),
        },
      };
    }
    const text = edge.type === null ? String(edge.count) : label("relation.type", edge.type) + (edge.count > 1 ? ` ×${edge.count}` : "");
    return {
      group: "edges",
      data: { id: edge.id, source: edge.source, target: edge.target, label: text, candidate: edge.state === "candidate", group: edge.type === null },
    };
  }

  /** 把视图同步到画布：删掉不在视图里的，加上新的，更新已有节点的数据；再给新节点算位置。 */
  async function sync(): Promise<void> {
    if (!cy) {
      return;
    }
    const current = cy;
    const fresh: string[] = [];
    current.batch(() => {
      current.elements().forEach((element) => {
        const id = element.id();
        if (!view.nodes.has(id) && !view.edges.has(id)) {
          element.remove();
        }
      });
      for (const node of view.nodes.values()) {
        const element = nodeElement(node);
        const existing = current.getElementById(node.id);
        if (existing.nonempty()) {
          existing.data(element.data);
        } else {
          const added = current.add(element);
          // 回到页面时照离开前的位置摆回去，不重新布局
          const saved = session.positions.get(node.id);
          if (saved) {
            added.position(saved);
            added.scratch("_placed", true);
          } else {
            fresh.push(node.id);
          }
        }
      }
      for (const edge of view.edges.values()) {
        const existing = current.getElementById(edge.id);
        if (existing.nonempty()) {
          existing.data(edgeElement(edge).data);
        } else {
          current.add(edgeElement(edge));
        }
      }
    });
    version += 1;
    if (fresh.length > 0) {
      await relayout(false);
    }
  }

  /** 在 Worker 里算布局；`all` 为假时已摆好的节点不动，只给新节点找位置。被拖动过的节点总是不动。 */
  async function relayout(all: boolean): Promise<void> {
    if (!cy) {
      return;
    }
    const current = cy;
    const nodes = current.nodes().map((node) => {
      const placed = node.scratch("_placed") === true;
      const position = node.position();
      // 实体带上大类：没有边的新节点按大类排成方阵，不散成一大片
      const model = view.nodes.get(node.id());
      const group = model?.kind === "entity" ? (model.category ?? entityType(model.type).category_id) : undefined;
      return placed
        ? { id: node.id(), x: position.x, y: position.y, fixed: pinned.has(node.id()) || !all, ...(group ? { group } : {}) }
        : { id: node.id(), ...(group ? { group } : {}) };
    });
    const edges = current.edges().map((edge) => ({ source: edge.source().id(), target: edge.target().id() }));
    const positions = await runLayout(nodes, edges);
    if (cy !== current) {
      return;
    }
    current.batch(() => {
      current.nodes().forEach((node) => {
        const at = positions[node.id()];
        if (at) {
          node.position(at);
          node.scratch("_placed", true);
        }
      });
    });
    fit();
  }

  // —— 取数据：经可替换的来源（lib/graph-source.ts），画布不关心用的是哪条命令 ——
  const source: GraphSource = available("graph.neighbors") ? graphNeighborsSource(call, withProject) : relationListSource(call, withProject);
  const overviewReady = availableAll(["graph.summary", "graph.neighbors", "entity.list"]);

  async function loadSeed(id: string): Promise<void> {
    stopFill();
    busy = true;
    error = null;
    const result = await source.seed(id);
    if (!result.endpoint) {
      error = result.error;
      projection = result.projection ?? projection;
      busy = false;
      return;
    }
    addSeed(view, result.endpoint);
    if (result.degree !== undefined) {
      setNodeInfo(view, [{ id: result.endpoint.id, category: entityType(result.endpoint.type).category_id ?? "", degree: result.degree }]);
    }
    selected = result.endpoint.id;
    await sync();
    await expand(result.endpoint.id);
    // 画布上原来就有很多节点（如总览）时，起点混在里面很难找：镜头移到它身上
    focusNode(result.endpoint.id);
    busy = false;
  }

  /** 选中一个节点，把镜头移过去（放大到看得清，不缩小）。 */
  function focusNode(id: string): void {
    selected = id;
    const node = cy?.getElementById(id);
    if (!cy || !node || node.empty()) {
      return;
    }
    cy.$(":selected").unselect();
    node.select();
    cy.animate({ center: { eles: node }, zoom: Math.max(cy.zoom(), 1.1) }, { duration: 300 });
  }

  async function expand(id: string, depth: 1 | 2 = 1): Promise<void> {
    busy = true;
    error = null;
    notice = null;
    const result = await source.neighbors(id, depth);
    error = result.error;
    projection = result.projection ?? projection;
    for (const relation of result.relations) {
      relationIndex.set(relation.id, relation);
    }
    const added = addNeighborhood(view, id, result.relations, (type) => entityType(type).category);
    setNodeInfo(view, result.nodes);
    if (result.relations.length === 0 && result.error === null) {
      notice = t("graph.view.none");
    } else if (added.dropped > 0) {
      notice = t("graph.view.dropped", { threshold: GROUP_THRESHOLD });
    } else if (added.grouped > 0) {
      notice = t("graph.view.grouped", { threshold: GROUP_THRESHOLD });
    } else if (result.truncated) {
      notice = source.twoHop ? t("graph.view.truncated.nodes", { count: result.nodes.length }) : t("graph.view.truncated", { count: result.relations.length });
    }
    await sync();
    busy = false;
  }

  async function openGroup(id: string): Promise<void> {
    if (!expandGroup(view, id)) {
      notice = t("graph.view.group.full", { threshold: GROUP_THRESHOLD });
      return;
    }
    selected = null;
    await sync();
  }

  // —— 项目总览：渐进加载（试用复测：526 份资料的项目首次出图要四十多秒） ——
  // 首页到了就先按大类画出来，续页边到边补计数；数完了实体不多就逐个大类放出实体、逐批连边，每一步都画上。
  // 加载期间画布照常可拖、可缩放、可选中查看；重新载入总览、清空、从实体页带起点进来、双击打开大类或切走页面时，后续请求不再发。
  let overviewSeq = 0;
  /** 加载进度（标题旁的一行）；载完为 null。 */
  let fill = $state<string | null>(null);
  function stopFill(): void {
    overviewSeq += 1;
    fill = null;
  }

  /**
   * 总览加载时同时进行的请求数。实测（526 份资料、调试构建）：并行 3 个反而更慢（全部载完 54.6 秒，逐个 39.4 秒），
   * 核心的读取是一个一个做的，并行只添争用；先逐个取，核心能并行读之后再调。
   */
  const FILL_PARALLEL = 1;
  /** 对每一项依次跑 `step`，同时至多 FILL_PARALLEL 个；某一步返回假（已取消）就不再开始新的，最后返回是否全部做完。 */
  async function inParallel<T>(items: readonly T[], step: (item: T) => Promise<boolean>): Promise<boolean> {
    let next = 0;
    let ok = true;
    const worker = async (): Promise<void> => {
      while (ok && next < items.length) {
        const item = items[next] as T;
        next += 1;
        if (!(await step(item))) {
          ok = false;
        }
      }
    };
    await Promise.all(Array.from({ length: Math.min(FILL_PARALLEL, items.length) }, worker));
    return ok;
  }

  function startOverviewCanvas(): void {
    view.nodes.clear();
    view.edges.clear();
    pinned.clear();
    session.positions.clear();
    selected = null;
  }

  function wantedOf(totals: SummaryTotals): { wanted: Map<string, number>; count: number } {
    const wanted = wantedCounts(totals, filterCategories, filterTypes, (type) => entityType(type).category_id);
    let count = 0;
    for (const value of wanted.values()) {
      count += value;
    }
    return { wanted, count };
  }

  /** 全项目总览：先清空画布。实体不超过阈值时全部放出，多了先按大类聚合。 */
  async function overview(): Promise<void> {
    stopFill();
    const mine = overviewSeq;
    const live = (): boolean => mine === overviewSeq && !destroyed;
    busy = true;
    error = null;
    notice = null;
    let full: { entities: number; relations: number } | null = null;
    let drawn = false;
    const loaded = await streamSummary(
      call,
      withProject,
      async (totals, page, pages, more) => {
        projection = totals.projection ?? projection;
        if (pages === 1) {
          full = fullCounts(page);
        }
        if (!more) {
          return;
        }
        // 还有续页：先按大类画出已经数到的，续页到了只更新计数（大类节点的位置不动）
        if (!drawn) {
          startOverviewCanvas();
        }
        const { wanted } = wantedOf(totals);
        setOverview(view, wanted, totals.relations);
        fill = full ? t("graph.view.loading.full", { entities: full.entities, relations: full.relations }) : t("graph.view.loading.summary", { entities: totals.entities, pages });
        await sync();
        if (!drawn) {
          drawn = true;
          busy = false;
          await relayout(true);
        }
      },
      live,
    );
    if (loaded.cancelled) {
      return;
    }
    if (!loaded.totals) {
      error = loaded.error;
      busy = false;
      fill = null;
      return;
    }
    if (loaded.error) {
      error = loaded.error;
    }
    const totals = loaded.totals;
    projection = totals.projection ?? projection;
    const { wanted, count: wantedCount } = wantedOf(totals);
    if (wantedCount === 0) {
      startOverviewCanvas();
      notice = t(filtering ? "graph.view.overview.empty" : "graph.view.overview.none");
      fill = null;
      busy = false;
      await sync();
      return;
    }
    if (wantedCount > GROUP_THRESHOLD) {
      setOverview(view, wanted, totals.relations);
      notice = t("graph.view.overview.grouped", { threshold: GROUP_THRESHOLD, count: wantedCount });
      fill = null;
      busy = false;
      await sync();
      if (!drawn) {
        await relayout(true);
      }
      return;
    }
    // 实体不多：逐个大类放出实体（替换掉大类节点），每放一个画一次
    if (!drawn) {
      startOverviewCanvas();
    }
    busy = false;
    let placed = 0;
    fill = t("graph.view.loading.entities", { done: placed, total: wantedCount });
    const placedAll = await inParallel([...wanted.keys()], async (code) => {
      placed += await placeCategory(code, false);
      if (!live()) {
        return false;
      }
      fill = t("graph.view.loading.entities", { done: placed, total: wantedCount });
      await sync();
      return true;
    });
    if (!placedAll) {
      return;
    }
    // 再分批连边（每批 50 个起点），几批同时取，连一批画一批
    const ids = [...view.nodes.values()].filter((node) => node.kind === "entity").map((node) => node.id);
    const chunks: string[][] = [];
    for (let start = 0; start < ids.length; start += CONNECT_BATCH) {
      chunks.push(ids.slice(start, start + CONNECT_BATCH));
    }
    let linked = 0;
    fill = t("graph.view.loading.edges", { done: linked, total: chunks.length });
    const linkedAll = await inParallel(chunks, async (chunk) => {
      await linkPlaced(chunk);
      if (!live()) {
        return false;
      }
      linked += 1;
      fill = t("graph.view.loading.edges", { done: linked, total: chunks.length });
      await sync();
      return true;
    });
    if (!linkedAll) {
      return;
    }
    fill = null;
    notice = loaded.complete ? null : t("graph.view.overview.partial");
    await relayout(true);
  }

  /** 放出一个大类的实体（按类型筛选），返回放了几个；`link` 为真时接着连它们与画布上已有实体之间的边。 */
  async function placeCategory(code: string, link: boolean): Promise<number> {
    const room = GROUP_THRESHOLD - entityCount(view);
    if (room <= 0) {
      notice = t("graph.view.group.full", { threshold: GROUP_THRESHOLD });
      return 0;
    }
    const listed = await loadCategory(call, withProject, code, filterTypes, room);
    if (listed.error) {
      error = listed.error;
    }
    removeCategory(view, code);
    addEntities(view, listed.entities);
    if (listed.more) {
      notice = t("graph.view.category.more", { category: categoryName(code), count: listed.entities.length });
    }
    if (link) {
      await linkPlaced(listed.entities.map((entity) => entity.id));
    }
    return listed.entities.length;
  }

  /** 连这些实体与画布上其他实体之间的边，并记下相连的边数。 */
  async function linkPlaced(ids: string[]): Promise<void> {
    const entities = ids.filter((id) => view.nodes.get(id)?.kind === "entity");
    if (entities.length === 0) {
      return;
    }
    const linked = await connect(call, withProject, entities);
    if (linked.error) {
      error = linked.error;
    }
    for (const relation of linked.relations) {
      relationIndex.set(relation.id, relation);
    }
    addInduced(view, linked.relations);
    setNodeInfo(
      view,
      linked.nodes.filter((node) => entities.includes(node.id)).map((node) => ({
        id: node.id,
        category: node.category,
        degree: node.degree,
        ...(node.counts_incomplete ? { remaining_neighbors: node.remaining_neighbors, counts_incomplete: true } : {}),
      })),
    );
  }

  async function openCategory(code: string): Promise<void> {
    stopFill();
    busy = true;
    error = null;
    notice = null;
    selected = null;
    await placeCategory(code, true);
    await sync();
    busy = false;
  }

  async function remove(id: string): Promise<void> {
    removeNode(view, id);
    pinned.delete(id);
    session.positions.delete(id);
    selected = null;
    await sync();
  }

  async function clear(): Promise<void> {
    stopFill();
    view.nodes.clear();
    view.edges.clear();
    pinned.clear();
    session.positions.clear();
    selected = null;
    projection = null;
    notice = null;
    await sync();
  }

  // 选中的关系：列表里给的摘要就够检视器用
  $effect(() => {
    const edge = selectedEdge;
    selectedRelation = edge && edge.type !== null ? (relationIndex.get(edge.id) ?? null) : null;
  });

  // —— 画布的生命周期与交互 ——
  let scheme: MediaQueryList | null = null;
  function restyle(): void {
    cy?.style(stylesheet());
  }

  onMount(() => {
    void start();
  });

  // Cytoscape 按需加载（单独的随包文件），不拖慢启动
  async function start(): Promise<void> {
    const { default: create } = await import("cytoscape");
    if (!container || destroyed) {
      return;
    }
    cy = create({
      container,
      style: stylesheet(),
      minZoom: 0.05,
      maxZoom: 4,
      boxSelectionEnabled: true,
      selectionType: "single",
    });
    cy.on("tap", "node, edge", (event) => {
      selected = event.target.id();
    });
    cy.on("tap", (event) => {
      if (event.target === cy) {
        selected = null;
      }
    });
    cy.on("dbltap", "node", (event) => {
      const id: string = event.target.id();
      const node = view.nodes.get(id);
      if (node?.kind === "group") {
        void openGroup(id);
      } else if (node?.kind === "category" && !busy) {
        void openCategory(node.category);
      } else if (node && !busy) {
        void expand(id);
      }
    });
    // 拖动过的节点固定在那里（gui.md 第 6.8 节“拖动固定位置”）
    cy.on("dragfree", "node", (event) => {
      pinned.add(event.target.id());
    });
    // 检视器开合、窗口缩放都会改画布的大小：告诉 Cytoscape，不然点击的坐标会偏
    resizer = new ResizeObserver(() => cy?.resize());
    resizer.observe(container);
    cy.on("mouseover", "edge", (event) => event.target.addClass("hover"));
    cy.on("mouseout", "edge", (event) => event.target.removeClass("hover"));
    scheme = window.matchMedia("(prefers-color-scheme: dark)");
    scheme.addEventListener("change", restyle);
    // 先把留在页面外的画布摆回来；起点已经在画布上就只选中它，不在才加进来并展开
    await sync();
    if (view.nodes.size > 0) {
      fit();
    }
    const id = untrack(() => seed);
    if (id && view.nodes.has(id)) {
      focusNode(id);
    } else if (id) {
      void loadSeed(id);
    } else if (view.nodes.size === 0 && overviewReady) {
      // 没有起点、画布也是空的：直接显示项目总览（实体多时照旧先按大类聚合）
      void overview();
    }
  }

  let destroyed = false;
  let resizer: ResizeObserver | null = null;
  onDestroy(() => {
    destroyed = true;
    resizer?.disconnect();
    scheme?.removeEventListener("change", restyle);
    // 留下画布的状态，回到图谱页时接着用
    cy?.nodes().forEach((node) => {
      session.positions.set(node.id(), { ...node.position() });
    });
    session.selected = selected;
    session.projection = projection;
    // 总览没载完就切走了：后续请求不再发，回来时说明画布不全
    session.notice = fill !== null ? t("graph.view.loading.stopped") : notice;
    cy?.destroy();
    cy = null;
  });

  // 路由换了起点（从实体页再次“在图谱中查看”）：加进当前画布并展开
  let lastSeed: string | null = untrack(() => seed);
  $effect(() => {
    const id = seed;
    if (id && id !== lastSeed && cy) {
      lastSeed = id;
      if (view.nodes.has(id)) {
        untrack(() => focusNode(id));
      } else {
        untrack(() => void loadSeed(id));
      }
    }
  });

  function openInEntities(id: string): void {
    navigate({ page: "entities", selected: id });
  }
  function openRelation(id: string): void {
    navigate({ page: "entities", view: "relations", selected: id });
  }
  /** 适应窗口，但节点少时不放得太大（标签会大得离谱）。 */
  function fit(): void {
    if (!cy) {
      return;
    }
    // 只按看得见的元素适应：筛选隐藏的节点不算
    const visible = cy.elements(":visible");
    cy.fit(visible.nonempty() ? visible : undefined, 40);
    if (cy.zoom() > 1.4) {
      cy.zoom(1.4);
      cy.center();
    }
  }
</script>

<div class="graph-page" class:with-inspector={selected !== null}>
  <div class="graph-toolbar">
    <h2>{t("nav.graph")}</h2>
    <span class="muted small">
      {filtering ? t("graph.view.counts.filtered", { shown: counts.shown, nodes: counts.nodes }) : t("graph.view.counts", { nodes: counts.nodes, edges: counts.edges })}
    </span>
    {#if fill}<span class="muted small graph-fill" role="status"><span class="spin"><Icon name="loader" size={12} /></span> {fill}</span>{/if}
    <span class="grow"></span>
    {#if overviewReady}
      <button type="button" class="sm" disabled={busy} onclick={overview}><Icon name="overview" size={14} /> {t("graph.view.overview")}</button>
    {/if}
    <button type="button" class="sm" disabled={busy || counts.nodes === 0} onclick={() => relayout(true)}>{t("graph.view.relayout")}</button>
    <button type="button" class="sm" disabled={counts.nodes === 0} onclick={fit}>{t("graph.view.fit")}</button>
    <button type="button" class="sm" disabled={busy || counts.nodes === 0} onclick={clear}>{t("graph.view.clear")}</button>
  </div>
  {#if categoryList.length > 0}
    <!-- 左上角的筛选（第 6.8 节）：大类可多选；类型在下拉里多选，选了大类时只列这些大类的类型 -->
    <div class="graph-filter">
      <span class="muted small">{t("graph.filter.category")}</span>
      {#each categoryList as code (code)}
        <button type="button" class="chip" class:on={filterCategories.includes(code)} onclick={() => toggleCategory(code)}>{categoryName(code)}</button>
      {/each}
      <details class="graph-types">
        <summary class="chip" class:on={filterTypes.length > 0}>
          {filterTypes.length > 0 ? t("graph.filter.types.some", { count: filterTypes.length }) : t("graph.filter.type.all")}
        </summary>
        <div class="graph-types-list">
          {#each typeChoices as entry (entry.id)}
            <label class="switch-row"><input type="checkbox" checked={filterTypes.includes(entry.id)} onchange={() => toggleType(entry.id)} /> {entry.name}</label>
          {/each}
        </div>
      </details>
      {#if filtering}<button type="button" class="link" onclick={() => setFilter([], [])}>{t("graph.filter.clear")}</button>{/if}
    </div>
  {/if}
  {#if projection && projection.state !== "current" && rulesChanged(currentStatus()) > 0}
    <RulesChangedBox banner />
  {:else if projection?.state === "failed"}
    <!-- 只剩失败项：后台不会自己补上，不写“还在更新”；接到后台任务面板里图谱段的失败项 -->
    <div class="box warn graph-banner">
      {projection.failed !== undefined && projection.failed > 0 ? t("graph.failed", { count: projection.failed.toLocaleString() }) : t("graph.failed.some")}
      {#if failuresViewable()}<button type="button" class="link" onclick={() => openGraphFailures()}>{t("graph.failed.open")}</button>{/if}
    </div>
  {:else if projection && projection.state !== "current"}
    {@const behind = graphBehind(currentStatus())}
    <div class="box notice graph-banner">{behind ? t("graph.behind", { count: behind.left.toLocaleString() }) : t("graph.view.projection")}</div>
  {/if}
  {#if notice}<div class="box notice graph-banner">{notice}</div>{/if}
  <ErrorBox {error} />

  <div class="graph-body">
    <!-- 画布：Cytoscape 画在 canvas 上；节点与边的文字都按纯文本画（plainText） -->
    <div class="graph-canvas" bind:this={container} aria-label={t("nav.graph")} role="img"></div>
    {#if canvasEmpty && !busy}
      <div class="graph-empty">
        <Icon name="graph" size={34} />
        <div>{t("graph.view.empty")}</div>
        <div class="row">
          {#if overviewReady}
            <button type="button" class="primary" onclick={overview}>{t("graph.view.overview")}</button>
          {/if}
          {#if available("entity.list")}
            <button type="button" onclick={() => navigate({ page: "entities" })}>{t("graph.view.empty.go")}</button>
          {/if}
        </div>
      </div>
    {/if}
    {#if busy}<div class="graph-busy muted">{t("app.loading")}</div>{/if}
    {#if !busy && filtering && !canvasEmpty && counts.shown === 0}
      <div class="graph-empty"><div>{t("graph.view.filtered.none")}</div></div>
    {/if}

    {#if selected !== null}
      <aside class="inspector graph-inspector" aria-label={t("graph.view.inspector")}>
        <div class="inspector-head">
          <span class="grow">{t("graph.view.inspector")}</span>
          <button type="button" class="icon-button" title={t("overlay.close")} onclick={() => (selected = null)}><Icon name="close" size={14} /></button>
        </div>
        {#if selectedNode?.kind === "entity"}
          <div class="graph-insp-title" class:mono={entityType(selectedNode.type).secret}><SafeText value={selectedNode.label} mode="content" /></div>
          <div class="muted small">{entityType(selectedNode.type).name} · {entityType(selectedNode.type).category}</div>
          {@const left = expandableNow(selectedNode.id)}
          <div class="stack graph-actions">
            <button type="button" disabled={busy} onclick={() => expand(selectedNode.id)}>
              {selectedNode.expanded
                ? t("graph.view.expand.again")
                : left?.atLeast
                  ? t("graph.view.expand.incomplete", { count: left.count })
                  : left && left.count > 0
                  ? t(left.exact ? "graph.view.expand.count" : "graph.view.expand.relations", { count: left.count })
                  : t("graph.view.expand")}
            </button>
            {#if source.twoHop}
              <button type="button" disabled={busy} onclick={() => expand(selectedNode.id, 2)}>{t("graph.view.expand.two")}</button>
            {/if}
            <button type="button" onclick={() => openInEntities(selectedNode.id)}>{t("graph.view.open.entity")}</button>
            <button type="button" onclick={() => remove(selectedNode.id)}>{t("graph.view.remove")}</button>
          </div>
          <div class="muted small">{t("graph.view.hint")}</div>
        {:else if selectedNode?.kind === "category"}
          <div class="graph-insp-title">{categoryName(selectedNode.category)}</div>
          <div class="muted small">{t("graph.view.category.detail", { count: selectedNode.count })}</div>
          <div class="stack graph-actions">
            <button type="button" disabled={busy} onclick={() => openCategory(selectedNode.category)}>{t("graph.view.category.open")}</button>
          </div>
        {:else if selectedNode?.kind === "group"}
          <div class="graph-insp-title">{selectedNode.category}</div>
          <div class="muted small">{t("graph.view.group.detail", { count: groupSize(selectedNode) })}</div>
          <div class="stack graph-actions">
            <button type="button" onclick={() => openGroup(selectedNode.id)}>{t("graph.view.group.open")}</button>
          </div>
        {:else if selectedEdge && selectedRelation}
          {@const relation = selectedRelation}
          <div class="graph-insp-title">{label("relation.type", relation.type)}</div>
          <dl class="facts">
            <dt>{t("graph.detail.from")}</dt>
            <dd class:mono={entityType(relation.from.type).secret}><SafeText value={relation.from.label} mode="content" /></dd>
            <dt>{t("graph.detail.to")}</dt>
            <dd class:mono={entityType(relation.to.type).secret}><SafeText value={relation.to.label} mode="content" /></dd>
            <dt>{t("graph.view.state")}</dt>
            <dd>{label("graph.state", relation.state)}</dd>
            {#if (relation.base_edge_count ?? 1) > 1}
              <dt>{t("graph.view.merged")}</dt>
              <dd>{t("graph.relation.base", { count: relation.base_edge_count ?? 1 })}</dd>
            {/if}
          </dl>
          <div class="stack graph-actions">
            <button type="button" onclick={() => openRelation(relation.id)}>{t("graph.view.open.relation")}</button>
          </div>
        {:else if selectedEdge?.types}
          <div class="graph-insp-title">{t("graph.view.overview.edge", { count: selectedEdge.count })}</div>
          <div class="chip-row wrap">
            {#each selectedEdge.types as type (type)}<span class="chip">{label("relation.type", type)}</span>{/each}
          </div>
        {:else if selectedEdge}
          <div class="muted">{t("graph.view.group.edge", { count: selectedEdge.count })}</div>
        {/if}
      </aside>
    {/if}
  </div>
</div>
