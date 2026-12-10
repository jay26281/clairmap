<script lang="ts">
  // 图谱（gui.md 第 6.8 节，G5）：以实体为起点的邻域图。渲染用 Cytoscape.js，布局在随包的 Worker 里算（D135）。
  // 数据经 lib/graph-source.ts：现在用 entity.show 与 relation.list --entity，核心有了 graph neighbors 再换实现；
  // 双击或“展开邻居”逐个节点地取。画布上要显示的节点超过 2000 个时，新邻居按大类收成汇总节点，点开再展开。
  // 标签来自资料：库只按纯文本画，交出去之前先按 SafeText 的规则把控制字符换成可见转义（plainText）；检视器里照旧经 SafeText。
  // 颜色取界面令牌（第 9.1 节），跟随明暗主题；候选的节点与边画虚线。没有风险数据之前不按风险着色。
  import type cytoscape from "cytoscape";
  import { onDestroy, onMount, untrack } from "svelte";

  import type { ProjectionStatus, RelationSummary } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import {
    addNeighborhood,
    addSeed,
    entityCount,
    expandGroup,
    GROUP_THRESHOLD,
    groupSize,
    removeNode,
    type ViewEdge,
    type ViewNode,
  } from "../lib/graph-view";
  import { graphSession } from "../lib/graph-session";
  import { relationListSource, type GraphSource } from "../lib/graph-source";
  import { label, t } from "../lib/i18n";
  import { runLayout } from "../lib/layout";
  import { plainText } from "../lib/safe-text";
  import { app, available, call, categoryOrder, currentRules, entityType, navigate, withProject } from "../lib/state.svelte";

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

  const counts = $derived.by(() => {
    void version;
    return { nodes: entityCount(view), edges: [...view.edges.values()].filter((edge) => edge.type !== null).length };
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
      { selector: "edge", style: { width: 1, "line-color": line, "curve-style": "straight", "target-arrow-shape": "triangle", "target-arrow-color": line, "arrow-scale": 0.6 } },
      { selector: "edge[?candidate]", style: { "line-style": "dashed" } },
      { selector: "edge[?group]", style: { "line-style": "dotted", "target-arrow-shape": "none" } },
      { selector: "edge:selected, edge.hover", style: { label: "data(label)", "font-size": 8, color: token("--text-2"), "text-rotation": "autorotate", "text-margin-y": -7, "text-background-color": bg, "text-background-opacity": 0.8, "line-color": accent, "target-arrow-color": accent, width: 2 } },
      { selector: "node:selected", style: { "border-color": accent, "border-width": 3, "overlay-opacity": 0 } },
    ];
  }

  // —— 视图 → 画布元素 ——
  /** 画布上的标签：按内容的规则转义控制字符（制表与换行不算），再把空白折成一个空格，免得一行标签被拆开。 */
  function canvasText(value: string): string {
    return plainText(value, currentRules().content).replace(/\s+/g, " ").trim();
  }
  function nodeElement(node: ViewNode): cytoscape.ElementDefinition {
    if (node.kind === "group") {
      return {
        group: "nodes",
        data: { id: node.id, label: t("graph.view.group", { category: node.category, count: groupSize(node) }), group: true },
      };
    }
    const states = [...view.edges.values()].filter((edge) => edge.source === node.id || edge.target === node.id).map((edge) => edge.state);
    return {
      group: "nodes",
      data: {
        id: node.id,
        label: canvasText(node.label),
        shape: shapeOf(node.type),
        seed: node.seed,
        expanded: node.expanded,
        // 节点没有自己的状态：相连的关系全是候选时画虚线
        candidate: states.length > 0 && states.every((state) => state === "candidate"),
      },
    };
  }
  function edgeElement(edge: ViewEdge): cytoscape.ElementDefinition {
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
      return placed
        ? { id: node.id(), x: position.x, y: position.y, fixed: pinned.has(node.id()) || !all }
        : { id: node.id() };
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
  const source: GraphSource = relationListSource(call, withProject);

  async function loadSeed(id: string): Promise<void> {
    busy = true;
    error = null;
    const result = await source.seed(id);
    if (!result.endpoint) {
      error = result.error;
      busy = false;
      return;
    }
    addSeed(view, result.endpoint);
    selected = result.endpoint.id;
    await sync();
    await expand(result.endpoint.id);
    busy = false;
  }

  async function expand(id: string): Promise<void> {
    busy = true;
    error = null;
    notice = null;
    const result = await source.neighbors(id);
    error = result.error;
    projection = result.projection ?? projection;
    for (const relation of result.relations) {
      relationIndex.set(relation.id, relation);
    }
    const added = addNeighborhood(view, id, result.relations, (type) => entityType(type).category);
    if (result.relations.length === 0 && result.error === null) {
      notice = t("graph.view.none");
    } else if (result.truncated) {
      notice = t("graph.view.truncated", { count: result.relations.length });
    } else if (added.grouped > 0) {
      notice = t("graph.view.grouped", { threshold: GROUP_THRESHOLD });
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

  async function remove(id: string): Promise<void> {
    removeNode(view, id);
    pinned.delete(id);
    session.positions.delete(id);
    selected = null;
    await sync();
  }

  async function clear(): Promise<void> {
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
      selected = id;
    } else if (id) {
      void loadSeed(id);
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
    session.notice = notice;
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
        selected = id;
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
    cy.fit(undefined, 40);
    if (cy.zoom() > 1.4) {
      cy.zoom(1.4);
      cy.center();
    }
  }
</script>

<div class="graph-page" class:with-inspector={selected !== null}>
  <div class="graph-toolbar">
    <h2>{t("nav.graph")}</h2>
    <span class="muted small">{t("graph.view.counts", { nodes: counts.nodes, edges: counts.edges })}</span>
    <span class="grow"></span>
    <button type="button" class="sm" disabled={busy || counts.nodes === 0} onclick={() => relayout(true)}>{t("graph.view.relayout")}</button>
    <button type="button" class="sm" disabled={counts.nodes === 0} onclick={fit}>{t("graph.view.fit")}</button>
    <button type="button" class="sm" disabled={busy || counts.nodes === 0} onclick={clear}>{t("graph.view.clear")}</button>
  </div>
  {#if projection && projection.state !== "current"}
    <div class="box notice graph-banner">{t("graph.view.projection")}</div>
  {/if}
  {#if notice}<div class="box notice graph-banner">{notice}</div>{/if}
  <ErrorBox {error} />

  <div class="graph-body">
    <!-- 画布：Cytoscape 画在 canvas 上；节点与边的文字都按纯文本画（plainText） -->
    <div class="graph-canvas" bind:this={container} aria-label={t("nav.graph")} role="img"></div>
    {#if counts.nodes === 0 && !busy}
      <div class="graph-empty">
        <Icon name="graph" size={34} />
        <div>{t("graph.view.empty")}</div>
        {#if available("entity.list")}
          <button type="button" onclick={() => navigate({ page: "entities" })}>{t("graph.view.empty.go")}</button>
        {/if}
      </div>
    {/if}
    {#if busy}<div class="graph-busy muted">{t("app.loading")}</div>{/if}

    {#if selected !== null}
      <aside class="inspector graph-inspector" aria-label={t("graph.view.inspector")}>
        <div class="inspector-head">
          <span class="grow">{t("graph.view.inspector")}</span>
          <button type="button" class="icon-button" title={t("overlay.close")} onclick={() => (selected = null)}><Icon name="close" size={14} /></button>
        </div>
        {#if selectedNode?.kind === "entity"}
          <div class="graph-insp-title" class:mono={entityType(selectedNode.type).secret}><SafeText value={selectedNode.label} mode="content" /></div>
          <div class="muted small">{entityType(selectedNode.type).name} · {entityType(selectedNode.type).category}</div>
          <div class="stack graph-actions">
            <button type="button" disabled={busy} onclick={() => expand(selectedNode.id)}>
              {selectedNode.expanded ? t("graph.view.expand.again") : t("graph.view.expand")}
            </button>
            <button type="button" onclick={() => openInEntities(selectedNode.id)}>{t("graph.view.open.entity")}</button>
            <button type="button" onclick={() => remove(selectedNode.id)}>{t("graph.view.remove")}</button>
          </div>
          <div class="muted small">{t("graph.view.hint")}</div>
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
        {:else if selectedEdge}
          <div class="muted">{t("graph.view.group.edge", { count: selectedEdge.count })}</div>
        {/if}
      </aside>
    {/if}
  </div>
</div>
