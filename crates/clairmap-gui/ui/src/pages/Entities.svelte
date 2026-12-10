<script lang="ts">
  // 实体与关系（gui.md 第 6.7 节，G4 第一部分；GRF-001，切片 9b 的 entity / relation 命令）：只读的列表、详情与证据。
  // 核心按原值输出（ADR-0046），标签、规范值、别名、属性都来自资料，一律经 SafeText 显示。
  // 列表按游标分页（核心不给总数）；图谱投影没完成时空页不代表没有：projection 的状态照实说明，旧项目给出“补建图谱”。
  // 证据点开在阅读器里定位到原块与区间；原证据不可核对时不给入口（不拿当前块冒充旧证据）。
  // 写操作（确认、驳回、合并、拆分、别名）等切片 9b 第二段；风险发现等 M2，入口都先不出现。
  import { untrack } from "svelte";

  import type {
    DocDetail,
    EntityList,
    EntityShow,
    EntitySummary,
    GraphEvidence,
    GraphState,
    ProjectionStatus,
    RelationList,
    RelationShow,
    RelationSummary,
  } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { evidenceTarget } from "../lib/graph";
  import { label, t } from "../lib/i18n";
  import { DOCUMENT_TYPE } from "../lib/registry";
  import {
    app,
    available,
    call,
    currentRules,
    entityType,
    hasArg,
    navigate,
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

  const projection = $derived<ProjectionStatus | null>(
    (view === "relations" ? relations?.projection : entities?.projection) ?? null,
  );
  const nextCursor = $derived(view === "relations" ? relations?.next_cursor : entities?.next_cursor);
  const filtered = $derived(route.type !== undefined || route.state !== undefined);
  const backfillRunnable = $derived(available("extract.run") && hasArg("extract.run", "all"));

  async function loadList(cursor?: string): Promise<void> {
    listSeq += 1;
    const mine = listSeq;
    listLoading = true;
    listError = null;
    const params = {
      ...(route.type ? { type: route.type } : {}),
      ...(route.state ? { state: route.state } : {}),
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
      const outcome = await call<EntityList>("entity.list", withProject(params));
      if (mine !== listSeq) {
        return;
      }
      entities = outcome.data ?? null;
      listError = outcome.ok ? null : (outcome.error ?? null);
    }
    pageCursor = cursor;
    listLoading = false;
  }

  // 视图或筛选变了：从首页重新列。
  $effect(() => {
    void [view, route.type, route.state];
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
      setRoute({ view: next, type: undefined }, false);
    }
  }

  function select(id: string): void {
    setRoute({ selected: id });
  }

  async function backfill(): Promise<void> {
    await startExtract({ all: true });
    await loadList();
  }

  // —— 详情 ——
  let entity = $state<EntityShow | null>(null);
  let relation = $state<RelationShow | null>(null);
  let incident = $state<RelationList | null>(null);
  let detailError = $state<Failure>(null);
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
      void loadNames(relation?.evidence ?? []);
    } else {
      const outcome = await call<EntityShow>("entity.show", withProject({ id }));
      if (mine !== detailSeq) {
        return;
      }
      entity = outcome.data ?? null;
      detailError = outcome.ok ? null : (outcome.error ?? null);
      void loadNames(entity?.evidence ?? []);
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

  /** 详情按同一个游标依次分页证据、别名、基础成员：接着取，追加到已有的后面。 */
  async function loadMore(): Promise<void> {
    const mine = detailSeq;
    moreLoading = true;
    if (entity?.next_cursor) {
      const outcome = await call<EntityShow>("entity.show", withProject({ id: entity.entity.id, cursor: entity.next_cursor }));
      if (mine === detailSeq && outcome.data && entity) {
        entity = {
          ...outcome.data,
          evidence: [...entity.evidence, ...outcome.data.evidence],
          aliases: [...entity.aliases, ...outcome.data.aliases],
          members: [...entity.members, ...outcome.data.members],
        };
        void loadNames(outcome.data.evidence);
      }
      if (mine === detailSeq && !outcome.ok) {
        detailError = outcome.error ?? null;
      }
    } else if (relation?.next_cursor) {
      const outcome = await call<RelationShow>("relation.show", withProject({ id: relation.relation.id, cursor: relation.next_cursor }));
      if (mine === detailSeq && outcome.data && relation) {
        relation = { ...outcome.data, evidence: [...relation.evidence, ...outcome.data.evidence] };
        void loadNames(outcome.data.evidence);
      }
      if (mine === detailSeq && !outcome.ok) {
        detailError = outcome.error ?? null;
      }
    }
    moreLoading = false;
  }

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

  async function loadNames(evidence: GraphEvidence[]): Promise<void> {
    const wanted = [...new Set(evidence.map((item) => item.document_id))].filter((doc) => names[doc] === undefined);
    let next = 0;
    const worker = async (): Promise<void> => {
      while (next < wanted.length) {
        const doc = wanted[next];
        next += 1;
        if (doc === undefined) {
          continue;
        }
        names[doc] = "";
        const outcome = await call<DocDetail>("doc.show", withProject({ document: doc }));
        const found = outcome.data?.document;
        names[doc] = found ? DOCUMENT_TYPE.name(found) || t("docs.note.untitled") : doc;
      }
    };
    await Promise.all(Array.from({ length: 6 }, worker));
  }

  function openEvidence(item: GraphEvidence): void {
    const at = evidenceTarget(item);
    if (at) {
      navigate({ page: "docs", filters: {}, doc: item.document_id, at });
    }
  }

  // —— 显示 ——
  function percent(value: number): string {
    return `${Math.round(value * 100)}%`;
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

  function projectionText(status: ProjectionStatus): string {
    if (status.reason) {
      return t("graph.pending.reason", { reason: label("graph.reason", status.reason) });
    }
    return t("graph.pending", { count: status.pending ?? 0 });
  }
</script>

<svelte:window bind:innerWidth={width} />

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

{#snippet evidenceList(items: GraphEvidence[])}
  {#each items as item (item.mention_id + item.evidence_generation)}
    <div class="graph-evidence">
      <div class="graph-evidence-head">
        <span class="doc-name"><SafeText value={names[item.document_id] || item.document_id} /></span>
        {#if item.unavailable}
          <span class="tag warn-tag">{t("graph.evidence.unavailable")}</span>
        {:else if item.block_id && item.span}
          <button type="button" class="link" onclick={() => openEvidence(item)}>{t("graph.evidence.open")}</button>
        {/if}
      </div>
      <div class="muted graph-evidence-meta">
        <span>{label("graph.source", item.source)}</span>
        <span>·</span>
        <span title={t("graph.evidence.role")}><SafeText value={item.role} /></span>
        <span>·</span>
        <span>{t("graph.evidence.generation", { generation: item.evidence_generation })}</span>
        {#if item.retired}<span class="tag">{t("graph.retired")}</span>{/if}
      </div>
    </div>
  {:else}
    <div class="muted">—</div>
  {/each}
{/snippet}

<div class="list-detail" class:stacked>
  <section class="list-pane" hidden={stacked}>
    <div class="list-head">
      <h1>{t("graph.title")}</h1>
    </div>
    {#if available("relation.list")}
      <div class="seg" role="group" aria-label={t("graph.view.label")}>
        <button type="button" class:active={view === "entities"} onclick={() => setView("entities")}>{t("graph.view.entities")}</button>
        <button type="button" class:active={view === "relations"} onclick={() => setView("relations")}>{t("graph.view.relations")}</button>
      </div>
    {/if}
    <div class="filters">
      <div class="row graph-filters">
        <select
          aria-label={t("graph.filter.type")}
          value={route.type ?? ""}
          onchange={(event) => setRoute({ type: event.currentTarget.value || undefined, selected: undefined }, false)}
        >
          <option value="">{t("graph.filter.type.all")}</option>
          {#if view === "relations"}
            {#each relationTypes as code (code)}
              <option value={code}>{label("relation.type", code)}</option>
            {/each}
          {:else}
            {#each entityTypeGroups as [category, types] (category)}
              <optgroup label={category}>
                {#each types as entry (entry.id)}<option value={entry.id}>{entry.name}</option>{/each}
              </optgroup>
            {/each}
          {/if}
        </select>
        <select
          aria-label={t("graph.filter.state")}
          value={route.state ?? ""}
          onchange={(event) => setRoute({ state: (event.currentTarget.value || undefined) as GraphState | undefined, selected: undefined }, false)}
        >
          <option value="">{t("graph.filter.state.default")}</option>
          {#each STATES as state (state)}<option value={state}>{label("graph.state", state)}</option>{/each}
        </select>
      </div>
      {#if filtered}
        <button type="button" class="link" onclick={() => setRoute({ type: undefined, state: undefined }, false)}>{t("docs.filter.clear")}</button>
      {/if}
    </div>

    {#if projection?.state === "backfill_required"}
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
    {:else if projection?.state === "pending"}
      <div class="box notice">{projectionText(projection)}</div>
    {/if}
    <ErrorBox error={listError} />

    <div class="rows">
      {#if view === "entities"}
        {#each entities?.items ?? [] as item (item.id)}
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
        <button type="button" disabled={!pageCursor || listLoading} onclick={() => loadList()}>{t("graph.page.first")}</button>
        <button type="button" disabled={!nextCursor || listLoading} onclick={() => loadList(nextCursor)}>{t("graph.page.next")}</button>
      </div>
    {/if}
  </section>

  <section class="detail-pane">
    {#if selected === null}
      <div class="empty center">{t("graph.select")}</div>
    {:else}
      <div class="graph-detail">
        {#if stacked}
          <div class="doc-toolbar"><button type="button" onclick={() => setRoute({ selected: undefined }, false)}>{t("doc.back")}</button></div>
        {/if}
        <ErrorBox error={detailError} />
        {#if detailLoading && !entity && !relation}
          <div class="muted">{t("app.loading")}</div>
        {/if}
        {#if entity}
          {@const summary = entity.entity}
          <h1 class="graph-title" class:mono={secret(summary.type)}><SafeText value={summary.label} mode="content" /></h1>
          {#if entity.requested_id && entity.requested_id !== summary.id}
            <div class="box notice">{t("graph.detail.requested")}</div>
          {/if}
          <div class="doc-meta">
            <span>{entityType(summary.type).name}</span>
            <span class="muted">·</span>
            {@render stateTag(summary.state, summary.retired)}
            <span class="muted">·</span>
            <span>{t("graph.confidence", { value: percent(summary.confidence) })}</span>
            <span class="muted">·</span>
            <span>{summary.sources.map((source) => label("graph.source", source)).join("、")}</span>
          </div>
          <dl class="facts">
            {#if summary.normalized !== undefined && summary.normalized !== summary.label}
              <dt>{t("graph.detail.normalized")}</dt>
              <dd class:mono={secret(summary.type)}><SafeText value={summary.normalized} mode="content" /></dd>
            {/if}
            <dt>{t("graph.detail.id")}</dt>
            <dd><code>{summary.id}</code></dd>
          </dl>

          <h2>{t("graph.detail.evidence", { count: summary.evidence_count })}</h2>
          {@render evidenceList(entity.evidence)}

          {#if available("relation.list")}
            <h2>{t("graph.detail.relations")}</h2>
            {#each incidentGroups as [type, items] (type)}
              <div class="graph-rel-group">
                <div class="muted">{label("relation.type", type)}</div>
                {#each items as item (item.id)}
                  {@const other = item.from.id === summary.id ? item.to : item.from}
                  <div class="graph-rel-row">
                    <span class="muted">{item.from.id === summary.id ? "→" : "←"}</span>
                    {@render entityRef(other.id, other.type, other.label)}
                    {@render stateTag(item.state, item.retired)}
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
            <h2>{t("graph.detail.aliases", { count: entity.aliases.length })}</h2>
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
            <h2>{t("graph.detail.members", { count: entity.members.length })}</h2>
            {#each entity.members as member (member.id)}
              <div class="graph-rel-row">
                <span class:mono={secret(member.type)}><SafeText value={member.label ?? member.normalized ?? member.id} mode="content" /></span>
                <span class="muted">{entityType(member.type).name}</span>
                {#if member.retired}<span class="tag">{t("graph.retired")}</span>{/if}
              </div>
            {/each}
          {/if}

          {#if entity.next_cursor}
            <div class="row"><button type="button" disabled={moreLoading} onclick={loadMore}>{t("graph.detail.more")}</button></div>
          {/if}
        {:else if relation}
          {@const summary = relation.relation}
          <h1 class="graph-title">{label("relation.type", summary.type)}</h1>
          <div class="doc-meta">
            {@render stateTag(summary.state, summary.retired)}
            <span class="muted">·</span>
            <span>{t("graph.confidence", { value: percent(summary.confidence) })}</span>
            <span class="muted">·</span>
            <span>{summary.sources.map((source) => label("graph.source", source)).join("、")}</span>
          </div>
          <dl class="facts">
            <dt>{t("graph.detail.from")}</dt>
            <dd>{@render entityRef(summary.from.id, summary.from.type, summary.from.label)}</dd>
            <dt>{t("graph.detail.to")}</dt>
            <dd>{@render entityRef(summary.to.id, summary.to.type, summary.to.label)}</dd>
            {#each relation.attributes as attribute (attribute.name)}
              <dt><SafeText value={attribute.name} /></dt>
              <dd><SafeText value={attribute.value} mode="content" /></dd>
            {/each}
            <dt>{t("graph.detail.id")}</dt>
            <dd><code>{summary.id}</code></dd>
          </dl>
          <h2>{t("graph.detail.evidence", { count: summary.evidence_count })}</h2>
          {@render evidenceList(relation.evidence)}
          {#if relation.next_cursor}
            <div class="row"><button type="button" disabled={moreLoading} onclick={loadMore}>{t("graph.detail.more")}</button></div>
          {/if}
        {/if}
      </div>
    {/if}
  </section>
</div>

{#snippet entityRow(item: EntitySummary)}
  <button type="button" class="doc-row" class:active={item.id === selected} onclick={() => select(item.id)}>
    <Icon name="entities" size={16} />
    <span class="doc-name" class:mono={secret(item.type)}><SafeText value={item.label} mode="content" /></span>
    {#if item.state !== "candidate" || item.retired}{@render stateTag(item.state, item.retired)}{/if}
    <span class="doc-sub muted">{typeName(item.type)} · {t("graph.evidence.count", { count: item.evidence_count })}</span>
  </button>
{/snippet}

{#snippet relationRow(item: RelationSummary)}
  <button type="button" class="doc-row" class:active={item.id === selected} onclick={() => select(item.id)}>
    <Icon name="entities" size={16} />
    <span class="doc-name">
      <span class:mono={secret(item.from.type)}><SafeText value={item.from.label} mode="content" /></span>
      <span class="muted"> → </span>
      <span class:mono={secret(item.to.type)}><SafeText value={item.to.label} mode="content" /></span>
    </span>
    {#if item.state !== "candidate" || item.retired}{@render stateTag(item.state, item.retired)}{/if}
    <span class="doc-sub muted">{typeName(item.type)} · {t("graph.evidence.count", { count: item.evidence_count })}</span>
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
