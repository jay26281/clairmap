<script lang="ts">
  // 资料（gui.md 第 6.4 节）：项目里所有文档的家——导入的文件、展开出来的子文件、随手记。列表—详情页型：
  // 左边列表（筛选条、排序、分页），中间阅读器，右边检视器（出处、文件信息、动作）。筛选与选中写进路由，前进后退可恢复。
  // 筛选与排序是 doc.list 的参数（D136）；视图“导入记录”列出批次（batch.list）。
  import { untrack } from "svelte";

  import type { BatchList, DocList, DocumentSummary, ProvenanceList } from "../lib/commands";
  import DocEntities from "../lib/components/DocEntities.svelte";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import Pager from "../lib/components/Pager.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { bytesText, timeText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import { loadMentions } from "../lib/mentions.svelte";
  import { BATCH_TYPE, DOCUMENT_TYPE } from "../lib/registry";
  import {
    app,
    available,
    call,
    navigate,
    openNote,
    projectArchived,
    pushNotice,
    refreshStats,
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

  let offset = $state(0);
  let list = $state<DocList | null>(null);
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

  // 窗口宽度的断点（第 4.3 节）：检视器打开时总是占自己的一栏、挤窄阅读区（走查发现盖在详情上会截掉正文）；
  // ≥ 1440 三栏用宽一些的尺寸。< 960 不会出现（最小窗口 960）。
  const inspectorSide = $derived(width >= 1440);
  // < 1180 打开文档后列表收起、阅读区占满（阅读器上有“返回”）：走查时 960 上下三栏并排把正文挤到一行三四个字。
  const stacked = $derived(selected !== null && width < 1180);
  const filtered = $derived(
    Boolean(filters.kind || filters.status?.length || filters.type?.length || filters.source || filters.name),
  );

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
    });
  }

  async function load(next: number): Promise<void> {
    loading = true;
    const outcome = await call<DocList>("doc.list", params(next));
    if (outcome.data) {
      list = outcome.data;
      offset = next;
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

  // 筛选或视图变了就重新取第一页。
  $effect(() => {
    const key = JSON.stringify([filters, view]);
    void key;
    if (view === "batches") {
      void loadBatches();
    } else {
      void load(0);
    }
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

  // 选中的文档变了就取它的出处（检视器）。
  $effect(() => {
    const id = selected;
    provenance = null;
    inspectorError = null;
    if (id && available("doc.provenance")) {
      void call<ProvenanceList>("doc.provenance", withProject({ document: id, limit: 20 })).then((outcome) => {
        if (selected === id) {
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

  async function reparse(id: string): Promise<void> {
    reparseBusy = true;
    const outcome = await call("doc.reparse", withProject({ document: id }));
    reparseBusy = false;
    if (outcome.ok) {
      pushNotice(t("docs.reparse.queued"), { sticky: false });
      await refreshStats();
    } else {
      inspectorError = outcome.error ?? null;
    }
  }

  function rowSummary(doc: DocumentSummary): string {
    return bytesText(doc.size);
  }
</script>

<svelte:window bind:innerWidth={width} />

<div class="list-detail" class:with-inspector={selected !== null && app.inspectorOpen} class:inspector-side={inspectorSide} class:stacked>
  <section class="list-pane" hidden={stacked}>
    <div class="list-head">
      <h1>{t("docs.title")}{#if view === "docs" && list}<span class="count">{list.page.total}</span>{/if}</h1>
      {#if available("note.add")}
        <button type="button" disabled={projectArchived()} onclick={() => openNote()}><Icon name="note" size={16} /> {t("action.note")}</button>
      {/if}
    </div>
    <div class="seg" role="group">
      <button type="button" class:active={view === "docs"} onclick={() => navigate({ page: "docs", filters, view: "docs" })}>{t("docs.view.docs")}</button>
      {#if available("batch.list")}
        <button type="button" class:active={view === "batches"} onclick={() => navigate({ page: "docs", filters: {}, view: "batches" })}>{t("docs.view.batches")}</button>
      {/if}
    </div>

    {#if view === "docs"}
      {#if filters.batch || filters.parent}
        <div class="chips">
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
      {#if !filters.parent}
        <div class="filters">
          <input type="search" bind:value={nameInput} oninput={onName} placeholder={t("docs.filter.name")} />
          <div class="row">
            <select value={filters.kind ?? ""} onchange={(event) => setFilters({ ...filters, kind: (event.currentTarget.value || undefined) as DocFilters["kind"] })}>
              <option value="">{t("docs.kind.all")}</option>
              <option value="file">{t("docs.kind.file")}</option>
              <option value="note">{t("docs.kind.note")}</option>
            </select>
            <select value={filters.sort ?? "imported"} onchange={(event) => setFilters({ ...filters, sort: event.currentTarget.value as DocFilters["sort"] })}>
              <option value="imported">{t("docs.sort.imported")}</option>
              <option value="name">{t("docs.sort.name")}</option>
              <option value="size">{t("docs.sort.size")}</option>
              <option value="type">{t("docs.sort.type")}</option>
            </select>
            <button type="button" title={t("docs.sort.direction")} onclick={() => setFilters({ ...filters, desc: !filters.desc })}>
              {filters.desc ? t("docs.sort.desc") : t("docs.sort.asc")}
            </button>
          </div>
          <div class="state-filter" role="group" aria-label={t("docs.filter.status")}>
            {#each STATES as state}
              <button type="button" class={`chip-toggle state-${state}`} class:active={filters.status?.includes(state)} onclick={() => toggleStatus(state)}>
                {label("parse.state", state === "none" ? "unqueued" : state)}
              </button>
            {/each}
          </div>
          <div class="row">
            <input type="text" bind:value={typeInput} placeholder={t("docs.filter.type")} onchange={applyText} />
            <input type="text" bind:value={sourceInput} placeholder={t("docs.filter.source")} onchange={applyText} />
          </div>
          {#if filtered}<button type="button" class="link" onclick={clearFilters}>{t("docs.filter.clear")}</button>{/if}
        </div>
      {/if}
      <ErrorBox {error} />
      <div class="rows">
        {#each list?.documents ?? [] as doc (doc.document_id)}
          <button type="button" class="doc-row" class:active={doc.document_id === selected} onclick={() => open(doc)}>
            <Icon name={doc.first_method === "note" ? "note" : "docs"} size={16} />
            <span class="doc-name"><SafeText value={DOCUMENT_TYPE.name(doc) || t("docs.note.untitled")} /></span>
            {#if doc.parse_status && ABNORMAL.has(doc.parse_status)}
              <span class={`tag state-${doc.parse_status}`}>{label("parse.state", doc.parse_status)}</span>
            {/if}
            <span class="doc-sub muted">{rowSummary(doc)} · <SafeText value={timeText(doc.created_at)} /></span>
          </button>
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
          <button type="button" class="doc-row" onclick={() => BATCH_TYPE.open(summary.batch)}>
            <Icon name="batch" size={16} />
            <span class="doc-name"><SafeText value={timeText(summary.batch.created_at)} />
              {#if summary.batch.source}<span class="muted"> · <SafeText value={summary.batch.source} /></span>{/if}</span>
            <span class="tag">{label("batch.state", summary.batch.state)}</span>
            <span class="doc-sub muted">{t("overview.batch.counts", { imported: summary.counts.imported, duplicate: summary.counts.duplicate, failed: summary.counts.failed })}</span>
          </button>
        {:else}
          <div class="empty">{loading ? t("app.loading") : t("docs.batches.empty")}</div>
        {/each}
      </div>
    {/if}
  </section>

  <section class="detail-pane">
    {#if selected}
      {#key selected}
        <DocView id={selected} onClose={stacked ? closeDoc : undefined} at={route?.at} />
      {/key}
    {:else}
      <div class="empty center">{t("docs.select")}</div>
    {/if}
  </section>

  {#if selected && app.inspectorOpen}
    <aside class="inspector" aria-label={t("inspector.title")}>
      <div class="inspector-head">
        <h2>{t("inspector.title")}</h2>
        <button type="button" class="icon-button" title={t("action.inspector")} onclick={() => setInspectorOpen(false)}><Icon name="close" size={14} /></button>
      </div>
      <ErrorBox error={inspectorError} />
      <h3>{t("inspector.actions")}</h3>
      <div class="column">
        {#if available("doc.reparse")}
          <button type="button" disabled={reparseBusy || projectArchived()} onclick={() => reparse(selected)}><Icon name="parse" size={16} /> {t("docs.reparse")}</button>
        {/if}
        {#if provenance?.provenance[0]}
          {@const first = provenance.provenance[0]}
          <button type="button" onclick={() => navigate({ page: "docs", filters: { batch: first.batch_id } })}><Icon name="batch" size={16} /> {t("docs.same.batch")}</button>
        {/if}
      </div>
      <DocEntities onExtract={() => reextract(selected)} extractBusy={app.job !== null || projectArchived()} />
      {#if provenance}
        <h3>{t("inspector.provenance", { count: provenance.page.total })}</h3>
        {#each provenance.provenance as entry (entry.provenance_id)}
          <div class="prov">
            <div><span class="tag">{label("method", entry.method)}</span> <SafeText value={timeText(entry.imported_at)} /></div>
            {#if entry.path}<div class="path"><SafeText value={entry.path} /></div>{/if}
            {#if entry.source}<div class="muted"><SafeText value={entry.source} /></div>{/if}
          </div>
        {/each}
      {/if}
    </aside>
  {:else if selected}
    <button type="button" class="inspector-tab" title={t("action.inspector")} onclick={() => setInspectorOpen(true)}><Icon name="inspector" size={16} /></button>
  {/if}
</div>
