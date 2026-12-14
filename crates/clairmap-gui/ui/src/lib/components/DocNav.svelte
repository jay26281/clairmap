<script lang="ts">
  // 资料导航（gui.md 第 6.4 节，D177，SCH-004）：上面是原始目录树，下面是分面。每个取值带计数（按“除本分面以外的全部条件”），
  // 点选即筛，同一分面可多选；目录名、来源、标签、类别名都是资料里或用户写的文字，只经 SafeText。计数取自 doc.facets。
  import { label, t } from "../i18n";
  import {
    FACET_ORDER,
    batchTime,
    facetText,
    type ClassList,
    isPicked,
    navParams,
    toggleEntityType,
    toggleFacet,
    type DocFacetKind,
    type DocFacets,
    type FacetValue,
    type NavFilters,
    type NavigationSource,
  } from "../navigation";
  import { categoryName, entityType } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import Icon from "./Icon.svelte";
  import SafeText from "./SafeText.svelte";
  import type { Failure } from "../graph-source";
  import { classList } from "../navigation-state.svelte";
  import { timeText } from "../format";

  let {
    source,
    filters,
    base,
    supported,
    onChange,
  }: {
    source: NavigationSource;
    /** 导航带来的筛选（路由里的）。 */
    filters: NavFilters;
    /** 资料页其余的筛选（种类、名称、类型），一并交给 doc.facets。 */
    base: Record<string, unknown>;
    /** 某个新筛选字段核心开放了没有。 */
    supported: (field: string) => boolean;
    onChange: (next: NavFilters) => void;
  } = $props();

  let facets = $state<DocFacets | null>(null);
  let loading = $state(false);
  let error = $state<Failure>(null);
  /** 目录的面包屑：本次会话里走过的目录与名字（路由里只有目录 ID）。 */
  let trail = $state<{ id: string; text: string }[]>([]);
  let openEntity = $state<string | null>(null);
  let classes = $state<ClassList | null>(null);
  void classList().then((list) => (classes = list));

  let seq = 0;
  $effect(() => {
    const key = JSON.stringify([filters, base]);
    void key;
    const mine = ++seq;
    const timer = setTimeout(() => {
      loading = true;
      // doc.facets 只给这几项新字段里核心开放了的；模拟来源全都接受。
      const nav = navParams(filters, source.kind === "mock" ? () => true : supported).params;
      // 以下划线开头的是界面自己的刷新标记，不交给核心。
      const params: Record<string, unknown> = { ...Object.fromEntries(Object.entries(base).filter(([key]) => !key.startsWith("_"))), ...nav };
      for (const field of ["source", "batch", "status"] as const) {
        const value = filters[field];
        if (value !== undefined && !(Array.isArray(value) && value.length === 0)) {
          params[field] = value;
        }
      }
      void source.facets(params).then((outcome) => {
        if (mine !== seq) {
          return;
        }
        loading = false;
        error = outcome.ok ? null : (outcome.error ?? null);
        facets = outcome.data ?? facets;
      });
    }, 150);
    return () => clearTimeout(timer);
  });

  // 路由里的目录不在面包屑里（如从别处回来）：面包屑只留到能对上的那一级。
  $effect(() => {
    const dir = filters.dir;
    if (dir === undefined) {
      trail = [];
    } else if (!trail.some((step) => step.id === dir)) {
      trail = [{ id: dir, text: t("nav.dir.current") }];
    }
  });

  const dirFacet = $derived(facets?.facets.find((facet) => facet.facet === "dir") ?? null);
  const others = $derived(
    FACET_ORDER.map((kind) => facets?.facets.find((facet) => facet.facet === kind)).filter(
      (facet): facet is NonNullable<typeof facet> => facet !== undefined && !facet.unavailable && facet.values.length > 0,
    ),
  );

  function enterDir(value: FacetValue): void {
    trail = [...trail, { id: value.value, text: facetText(value) }];
    onChange({ ...filters, dir: value.value, dir_direct: undefined });
  }

  function backTo(index: number): void {
    const step = trail[index];
    trail = trail.slice(0, index + 1);
    onChange({ ...filters, dir: step?.id, dir_direct: undefined });
  }

  function leaveDirs(): void {
    trail = [];
    onChange({ ...filters, dir: undefined, dir_direct: undefined });
  }

  /** 分面取值的显示：格式大类、所含实体、解析状态按代码取中文名；其余用核心给的显示名（不可信，经 SafeText）。 */
  function valueText(kind: DocFacetKind, value: FacetValue): { text: string; trusted: boolean } {
    switch (kind) {
      case "format":
        return { text: label("nav.format", value.value), trusted: true };
      case "entity":
        return { text: categoryName(value.value), trusted: true };
      case "status":
        return { text: label("parse.state", value.value), trusted: true };
      // 核心只给部分取值带显示名：没带的按分类表、固定文案或批次 ID 里的时间补上。
      case "category":
        if (value.value === "uncategorized") {
          return { text: t("nav.category.none"), trusted: true };
        }
        return { text: value.label ?? classes?.categories.find((entry) => entry.id === value.value)?.name ?? value.value, trusted: false };
      case "sensitivity":
        if (value.value === "unjudged") {
          return { text: t("nav.sensitivity.none"), trusted: true };
        }
        return { text: value.label ?? classes?.sensitivities.find((entry) => entry.id === value.value)?.name ?? value.value, trusted: false };
      case "batch": {
        const at = value.label ? null : batchTime(value.value);
        return at === null ? { text: facetText(value), trusted: false } : { text: t("nav.batch.at", { time: timeText(new Date(at).toISOString()) }), trusted: true };
      }
      default:
        return { text: facetText(value), trusted: false };
    }
  }

  const anyPicked = $derived(
    Object.entries(filters).some(([, value]) => value !== undefined && value !== false && !(Array.isArray(value) && value.length === 0)),
  );
</script>

<nav class="doc-nav" aria-label={t("nav.title")}>
  <div class="doc-nav-head">
    <strong>{t("nav.title")}</strong>
    {#if facets}<span class="muted small">{t("nav.total", { count: facets.total.toLocaleString() })}</span>{/if}
    {#if facets?.summary_incomplete}<span class="tag warn" title={t("nav.counting.hint")}>{t("nav.counting")}</span>{/if}
    <span class="spacer"></span>
    {#if anyPicked}<button type="button" class="link" onclick={() => onChange({})}>{t("nav.clear")}</button>{/if}
  </div>
  <ErrorBox {error} />

  <!-- 原始目录树：第一级是导入根，按导入时记下的相对路径逐级展开 -->
  <div class="doc-nav-group">
    <div class="doc-nav-title">{t("nav.dir")}</div>
    {#if trail.length > 0}
      <div class="doc-nav-trail">
        <button type="button" class="link" onclick={leaveDirs}>{t("nav.dir.roots")}</button>
        {#each trail as step, index (step.id)}
          <span class="muted">/</span>
          <button type="button" class="link" class:on={index === trail.length - 1} onclick={() => backTo(index)}><SafeText value={step.text} /></button>
        {/each}
      </div>
      <label class="doc-nav-direct small">
        <input type="checkbox" checked={filters.dir_direct === true} onchange={(event) => onChange({ ...filters, dir_direct: event.currentTarget.checked || undefined })} />
        {t("nav.dir.direct")}
      </label>
    {/if}
    {#each dirFacet?.values ?? [] as value (value.value)}
      <button type="button" class="doc-nav-item" title={value.path ?? ""} onclick={() => enterDir(value)}>
        <Icon name="folder" size={14} />
        <span class="ell"><SafeText value={facetText(value)} /></span>
        <span class="count">{value.count.toLocaleString()}</span>
        {#if value.has_children}<Icon name="right" size={12} />{/if}
      </button>
    {:else}
      {#if facets && !loading}<div class="muted small">{trail.length > 0 ? t("nav.dir.leaf") : t("nav.dir.none")}</div>{/if}
    {/each}
  </div>

  {#each others as facet (facet.facet)}
    <div class="doc-nav-group">
      <div class="doc-nav-title">{label("nav.facet", facet.facet)}</div>
      {#each facet.values as value (value.value)}
        {@const shown = valueText(facet.facet, value)}
        {@const picked = isPicked(filters, facet.facet, value.value)}
        <div class="doc-nav-row">
          <button type="button" class="doc-nav-item" class:on={picked} aria-pressed={picked} onclick={() => onChange(toggleFacet(filters, facet.facet, value.value))}>
            <span class="ell">{#if shown.trusted}{shown.text}{:else}<SafeText value={shown.text} />{/if}</span>
            <span class="count">{value.count.toLocaleString()}</span>
          </button>
          {#if facet.facet === "entity" && (value.types?.length ?? 0) > 0}
            <button type="button" class="icon-button" title={t("nav.entity.types")} aria-expanded={openEntity === value.value} onclick={() => (openEntity = openEntity === value.value ? null : value.value)}>
              <Icon name={openEntity === value.value ? "down" : "right"} size={12} />
            </button>
          {/if}
        </div>
        {#if facet.facet === "entity" && openEntity === value.value}
          {#each value.types ?? [] as type (type.value)}
            {@const on = filters.entity_type?.includes(type.value) ?? false}
            <button type="button" class="doc-nav-item sub" class:on aria-pressed={on} onclick={() => onChange(toggleEntityType(filters, type.value))}>
              <span class="ell">{entityType(type.value).name}</span>
              <span class="count">{type.count.toLocaleString()}</span>
            </button>
          {/each}
        {/if}
      {/each}
      {#if facet.more}<div class="muted small">{t("nav.more")}</div>{/if}
    </div>
  {/each}
</nav>
