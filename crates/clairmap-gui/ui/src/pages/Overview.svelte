<script lang="ts">
  // 概览（gui.md 第 6.3 节）：项目头、待处理摘要、数量、解析健康、最近导入。空项目时是一个大拖放区与“导入…”“记一条”。
  // 数量与待处理来自 project.stats（D136）；抽取的提及数来自 extract.status（G2）；实体、发现、资料构成等到对应模块落地后按能力发现出现。
  import { batchCountsText } from "../lib/batch-counts";
  import { byValue } from "../lib/value-order";
  import { onDestroy, untrack } from "svelte";

  import type { BatchList, ExtractStatus, LlmConfigList, LlmQueueReport, ProjectDetail } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { bytesText, timeText } from "../lib/format";
  import { countText, partialHint, type EntityTotals } from "../lib/graph";
  import { SEVERITIES, type FindingStats } from "../lib/findings";
  import { label, t } from "../lib/i18n";
  import { overviewFindingsText } from "../lib/overview-findings";
  import { etaText, queueProgress, tierText } from "../lib/llm";
  import { pickPaths } from "../lib/ipc";
  import { entitiesMoving, followRisk } from "../lib/follow-risk.svelte";
  import { unfinishedLeft } from "../lib/pipeline";
  import { anyPaused, currentStatus } from "../lib/pipeline-state.svelte";
  import { BATCH_TYPE, visiblePending } from "../lib/registry";
  import {
    app,
    available,
    availableAll,
    call,
    callUrgent,
    entityTotals,
    entityType,
    navigate,
    openNote,
    projectArchived,
    refreshStats,
    stage,
    startExtract,
    withProject,
  } from "../lib/state.svelte";

  let detail = $state<ProjectDetail | null>(null);
  let batches = $state<BatchList | null>(null);
  let extract = $state<ExtractStatus | null>(null);
  // 抽取状态回来前先放一张占位卡片。
  let extractLoading = $state(untrack(() => available("extract.status")));
  // 每一块读过没有：读过却没有结果，就在那一块写“没读到”，不整块不见。
  let extractRead = $state(false);
  let batchesRead = $state(false);
  let statsRead = $state(false);
  let modelsRead = $state(false);
  let queueRead = $state(false);
  // 高价值的类型（口令、密钥、账号、主机）排在前面，同档再按数量（试用评测第 4 节第 11 条）。
  const mentionCounts = $derived(byValue([...(extract?.mentions ?? [])].filter((entry) => entry.count > 0), (type) => entityType(type).secret));
  const extractFailed = $derived(extract?.tasks.find((task) => task.state === "failed")?.count ?? 0);

  let alive = true;
  onDestroy(() => {
    alive = false;
  });

  // 实体总数等首批高优先读取。抽取状态、模型队列和后台重读走普通通道，不挡首批。
  const blocks = new Set<Promise<unknown>>();
  let totalsDue: boolean | null = null;
  function countEntitiesWhenReady(): void {
    if (alive && totalsDue !== null && blocks.size === 0) {
      const urgentFirst = totalsDue;
      totalsDue = null;
      void countEntities(urgentFirst);
    }
  }
  function tracked<T>(read: Promise<T>): Promise<T> {
    blocks.add(read);
    const back = (): void => {
      blocks.delete(read);
      countEntitiesWhenReady();
    };
    read.then(back, back);
    return read;
  }
  let extractDue = false;
  let readingExtract = false;
  async function refreshExtract(): Promise<void> {
    if (!alive || !available("extract.status")) {
      return;
    }
    extractDue = true;
    if (readingExtract) {
      return;
    }
    readingExtract = true;
    extractLoading = true;
    try {
      // 读到就显示。在途的请求只留一个补读标记，串行返回，旧结果不会盖住新的。
      while (alive && extractDue) {
        extractDue = false;
        const result = await call<ExtractStatus>("extract.status", withProject({}));
        if (alive) {
          extract = result.data ?? null;
        }
      }
    } finally {
      readingExtract = false;
      if (alive) {
        extractLoading = false;
        extractRead = true;
      }
    }
  }

  async function runExtract(params: object): Promise<void> {
    const outcome = await startExtract(params);
    if (outcome && !outcome.ok) {
      error = outcome.error ?? null;
    }
    await refreshExtract();
  }
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);

  const stats = $derived(app.stats);
  const empty = $derived(stats !== null && stats.documents === 0);
  const pending = $derived(
    stats ? visiblePending().map((category) => ({ category, count: category.count(stats.attention) })) : [],
  );
  const parseCounts = $derived((stats?.parse ?? []).filter((entry) => entry.count > 0));
  /** 解析情况的分段条：颜色只表示状态（gui.md 9.2）。 */
  const STATE_COLOR: Record<string, string> = {
    parsed: "var(--ok)",
    done: "var(--ok)",
    pending: "var(--accent)",
    running: "var(--accent)",
    blocked: "var(--warn)",
    held: "var(--warn)",
    failed: "var(--danger)",
  };
  const archived = $derived(projectArchived());

  /** 风险发现的计数（finding stats，D186）：异步取，不挡首页；取到之前写“统计中”。 */
  const findingsShown = $derived(availableAll(["finding.stats", "finding.list", "finding.show"]));
  let findings = $state<FindingStats | null>(null);
  let findingsLoading = $state(untrack(() => findingsShown));
  /** 最近一次没读到。 */
  let findingsFailed = $state(false);
  /** 手里的计数是第几趟读到的。 */
  let findingsMark = $state<number | null>(null);
  let findingsSent = 0;
  let findingsLanded = 0;
  async function loadFindings(urgent = false): Promise<void> {
    if (!findingsShown) {
      return;
    }
    findingsLoading = true;
    const reading = follow.begin();
    const mine = (findingsSent += 1);
    try {
      // 重读没读到时留着上一次的，不退回“统计中”
      const outcome = await (urgent ? callUrgent : call)<FindingStats>("finding.stats", withProject({}));
      if (mine < findingsLanded) {
        // 晚发的已经读到了：早发的这时才回来，读没读到都不算
        return;
      }
      if (outcome.data) {
        findingsLanded = mine;
        findings = outcome.data;
        findingsMark = reading.mark;
      }
      findingsFailed = !outcome.ok;
    } finally {
      reading.end();
      findingsLoading = false;
    }
  }
  // 按覆盖状态写（试用反馈 22 号）：没追平时不写“没有发现”，有已算出的发现照常列数目并注明还没分析完。
  // 后台做完、资料重抽完：数字与说明自己换，不用离开再回来。
  const follow = followRisk(async () => {
    if (!alive) {
      return;
    }
    // 风险那块只等自己的结果。抽取状态和实体总数也发普通读取。
    const read = loadFindings();
    void refreshExtract();
    loadEntities();
    await read;
  }, () => findingsMark, () => findingsFailed);
  const findingsText = $derived(overviewFindingsText(findings, { extracting: follow.extracting, hand: follow.hand, left: follow.left, halted: follow.halt?.why ?? null, archived, unfinished: unfinishedLeft(currentStatus()), paused: anyPaused() }));
  const recurred = $derived(findings?.by_state.find((entry) => entry.code === "recurred")?.count ?? 0);

  async function load(): Promise<void> {
    const shown = await callUrgent<ProjectDetail>("project.show", withProject({}));
    if (!alive) {
      return;
    }
    detail = shown.data ?? null;
    error = shown.ok ? null : (shown.error ?? null);
    await loadStats(true);
    await loadBatches(true);
  }

  async function loadStats(urgent = false): Promise<void> {
    await refreshStats(urgent);
    statsRead = true;
  }

  async function loadBatches(urgent = false): Promise<void> {
    if (alive && available("batch.list")) {
      batches = (await (urgent ? callUrgent : call)<BatchList>("batch.list", withProject({ limit: 5 }))).data ?? null;
      batchesRead = true;
    }
  }

  /** 实体计数（entity stats 沿游标链求和）；图谱还没投影完时写成“至少”。 */
  let entities = $state<EntityTotals | null>(null);
  const entitiesCounted = $derived(availableAll(["entity.list", "entity.show", "entity.stats"]));
  let entitiesLoading = $state(untrack(() => entitiesCounted));

  function loadEntities(urgentFirst = false): void {
    // 卡片先占位（走查时指标卡从 3 张跳成 4 张），别的几块都回来了才开始数
    entitiesLoading = true;
    totalsDue = urgentFirst || totalsDue === true;
    countEntitiesWhenReady();
  }

  async function countEntities(urgentFirst: boolean): Promise<void> {
    try {
      const totals = await entityTotals({
        urgentFirst,
        moving: entitiesMoving,
        alive: () => alive,
        partial: (soFar) => {
          // 手里已经有数完的，数新的途中不换成半截的
          if (!entities || entities.counting) {
            entities = soFar;
          }
        },
      });
      if (alive) {
        entities = totals;
      }
    } finally {
      entitiesLoading = false;
    }
  }

  // 后台做完了：刚才只数了第一页的，再数全
  $effect(() => {
    const moving = entitiesMoving();
    untrack(() => {
      if (!moving && entities?.complete === false) {
        loadEntities();
      }
    });
  });

  /** 模型状态（G6）：有没有配置、缺省是哪一档、本项目的语义分析队列。 */
  let models = $state<LlmConfigList | null>(null);
  let queue = $state<LlmQueueReport | null>(null);
  const defaultModel = $derived(models?.configs.find((config) => config.is_default) ?? null);
  const queued = $derived(queue ? queueProgress(queue.jobs) : null);

  async function loadModels(urgent = false): Promise<void> {
    if (!available("llm.config-list")) {
      return;
    }
    models = (await (urgent ? callUrgent : call)<LlmConfigList>("llm.config-list", {})).data ?? null;
    modelsRead = true;
    if (alive && models && models.configs.length > 0 && available("llm.queue")) {
      void loadModelQueue();
    }
  }

  async function loadModelQueue(): Promise<void> {
    queue = (await call<LlmQueueReport>("llm.queue", withProject({}))).data ?? null;
    queueRead = true;
  }

  async function pick(kind: "files" | "folders"): Promise<void> {
    stage(await pickPaths(kind));
  }

  void refreshExtract();
  void tracked(loadFindings(true));
  void tracked(load());
  void tracked(loadModels(true));
  loadEntities(true);
  const entitiesPage = $derived(availableAll(["entity.list", "entity.show"]));
</script>

{#snippet unread(retry: () => Promise<void>)}
  <div class="row"><span class="muted">{t("overview.unread")}</span> <button type="button" class="sm" onclick={() => void retry()}>{t("notice.retry")}</button></div>
{/snippet}

<div class="panel-page">
  <ErrorBox {error} />
  {#if detail}
    <header class="page-head">
      <div class="grow">
        {#if detail.company_name && !detail.is_default}<div class="eyebrow"><SafeText value={detail.company_name} /></div>{/if}
        <h1>
          <SafeText value={detail.project_name ?? detail.short_name ?? detail.company_name ?? (detail.is_default ? t("project.default.name") : detail.id)} />
        </h1>
        <div class="meta-line">
          {#if detail.is_default}<span class="tag">{t("project.default")}</span>{/if}
          {#if detail.status !== "active"}<span class="tag warn">{label("project.status", detail.status)}</span>{/if}
          {#if detail.project_type}<span><SafeText value={detail.project_type} /></span>{/if}
          {#if detail.period_start || detail.period_end}
            <span><SafeText value={`${detail.period_start ?? "…"} 至 ${detail.period_end ?? "…"}`} /></span>
          {/if}
          {#if detail.authorization}<span>{t("overview.authorization")}<SafeText value={detail.authorization} /></span>{/if}
        </div>
        {#if detail.is_default}<div class="muted hint">{t("overview.default.hint")}</div>{/if}
      </div>
      {#if available("project.set")}
        <button type="button" onclick={() => navigate({ page: "project-settings", section: "basic" })}><Icon name="note" /> {t("overview.edit")}</button>
      {/if}
    </header>
  {/if}

  {#if empty}
    <section class="drop">
      <Icon name="import" size={34} />
      <div class="drop-title">{t("overview.empty.title")}</div>
      <div>{t("overview.empty")}</div>
      <div class="row">
        {#if available("import")}
          <button type="button" class="primary" disabled={archived || app.job !== null} onclick={() => pick("files")}><Icon name="import" /> {t("action.import.files")}</button>
          <button type="button" disabled={archived || app.job !== null} onclick={() => pick("folders")}><Icon name="projects" /> {t("action.import.folders")}</button>
        {/if}
        {#if available("note.add")}
          <button type="button" disabled={archived} onclick={() => openNote()}><Icon name="note" /> {t("action.note")}</button>
        {/if}
      </div>
    </section>
  {:else}
    {#if statsRead && !stats}
      <section class="card">
        <div class="card-head"><h2>{t("nav.pending")}</h2></div>
        {@render unread(loadStats)}
      </section>
    {:else if pending.some((entry) => entry.count > 0)}
      <div class="section-title"><Icon name="inbox" size={14} />{t("nav.pending")}</div>
      <section class="card flush">
        {#each pending as entry (entry.category.id)}
          {#if entry.count > 0}
            <button type="button" class="line-item" onclick={() => navigate({ page: "pending" })}>
              <Icon name={entry.category.icon} />
              <span class="grow">{t(entry.category.title)}</span>
              <span class="badge">{entry.count}</span>
              <span class="link-text">{t("overview.handle")}</span>
            </button>
          {/if}
        {/each}
      </section>
    {/if}

    <section class="metrics">
      {#if stats}
      <button type="button" class="card metric" onclick={() => navigate({ page: "docs", filters: { kind: "file" } })}>
        <span class="metric-k">{t("overview.files")}</span><span class="metric-v">{stats.files}</span>
        <span class="metric-sub">{t("overview.size")} {bytesText(stats.total_size)}</span>
      </button>
      <button type="button" class="card metric" onclick={() => navigate({ page: "docs", filters: { kind: "note" } })}>
        <span class="metric-k">{t("overview.notes")}</span><span class="metric-v">{stats.notes}</span>
      </button>
      <button type="button" class="card metric" onclick={() => navigate({ page: "docs", filters: {}, view: "batches" })}>
        <span class="metric-k">{t("overview.batches")}</span><span class="metric-v">{stats.batches}</span>
      </button>
      {:else if !statsRead}
        <div class="card metric">
          <span class="metric-k">{t("overview.files")} · {t("overview.notes")} · {t("overview.batches")}</span>
          <span class="metric-v muted">—</span><span class="metric-sub">{t("overview.extract.loading")}</span>
        </div>
      {:else}
        <div class="card metric">
          <span class="metric-k">{t("overview.files")} · {t("overview.notes")} · {t("overview.batches")}</span>
          <span class="metric-sub"><span class="muted">{t("overview.unread")}</span> <button type="button" class="sm" onclick={() => void loadStats()}>{t("notice.retry")}</button></span>
        </div>
      {/if}
      {#if entitiesCounted && !entities && !entitiesLoading}
        <div class="card metric">
          <span class="metric-k">{t("overview.entities")}</span>
          <span class="metric-sub"><span class="muted">{t("overview.unread")}</span> <button type="button" class="sm" onclick={() => loadEntities()}>{t("notice.retry")}</button></span>
        </div>
      {:else if entitiesCounted}
        <button type="button" class="card metric" onclick={() => navigate({ page: "entities" })}>
          <span class="metric-k">{t("overview.entities")}</span>
          {#if entities}
            <span class="metric-v">{countText(entities.total, entities.complete)}</span>
            {#if partialHint(entities)}<span class="metric-sub">{t(partialHint(entities)!)}</span>{/if}
          {:else}
            <span class="metric-v muted">—</span><span class="metric-sub">{t("overview.extract.loading")}</span>
          {/if}
        </button>
      {/if}
    </section>

    {#if findingsShown}
      <section class="card findings-card">
        <div class="card-head">
          <h2>{t("overview.findings")}</h2>
          <button type="button" class="link" onclick={() => navigate({ page: "findings", filters: {} })}>{t("overview.findings.open")}</button>
        </div>
        {#if findings && findingsText.counts}
          <div class="severity-counts">
            {#each SEVERITIES as severity (severity)}
              {@const count = findings.by_severity.find((entry) => entry.code === severity)?.count ?? 0}
              {#if count > 0}
                <button type="button" class="chip" onclick={() => navigate({ page: "findings", filters: { severity } })}>
                  <span class={`risk-dot risk-${severity}`}></span>{label("finding.severity", severity)} {count}
                </button>
              {/if}
            {/each}
            {#if recurred > 0}
              <button type="button" class="chip" onclick={() => navigate({ page: "findings", filters: { state: "recurred" } })}>{t("overview.findings.recurred", { count: recurred })}</button>
            {/if}
          </div>
        {/if}
        {#if !findings && !findingsLoading && !follow.extracting}
          <div class="row"><span class="muted">{t("findings.halt.unread.none")}</span> <button type="button" class="sm" onclick={() => follow.retry()}>{t("findings.halt.reread")}</button></div>
        {:else if findingsText.lead || findingsText.key}
          <div class="row">
            <span class="muted">{findingsText.lead ?? ""}{findingsText.key ? t(findingsText.key, findingsText.vars) : ""}{findingsText.tail ?? ""}</span>
            {#if findingsText.reread}<button type="button" class="sm" onclick={() => follow.retry()}>{t("findings.halt.reread")}</button>{/if}
          </div>
        {/if}
      </section>
    {/if}

    <div class="two-col">
      <section class="card">
        <div class="card-head"><h2>{t("overview.parse")}</h2></div>
        {#if stats}
        {@const documents = Math.max(stats.documents, 1)}
        <div class="seg-bar">
          {#each parseCounts as entry (entry.state)}
            <i style:width="{(entry.count / documents) * 100}%" style:background={STATE_COLOR[entry.state] ?? "var(--risk-info)"}></i>
          {/each}
        </div>
        <div class="kv-list">
          {#each parseCounts as entry (entry.state)}
            <span class="muted">{label("parse.state", entry.state)}</span>
            <button type="button" class="link" onclick={() => navigate({ page: "docs", filters: { status: [entry.state] } })}>{entry.count}</button>
          {/each}
        </div>
        {:else if !statsRead}
          <div class="muted">{t("overview.extract.loading")}</div>
        {:else}
          {@render unread(loadStats)}
        {/if}
      </section>

      {#if batches && batches.batches.length > 0}
        <section class="card">
          <div class="card-head">
            <h2>{t("overview.recent")}</h2>
            <button type="button" class="link" onclick={() => navigate({ page: "docs", filters: {}, view: "batches" })}>{t("overview.recent.all")}</button>
          </div>
          {#each batches.batches as summary (summary.batch.batch_id)}
            <button type="button" class="line-item ruled" onclick={() => BATCH_TYPE.open(summary.batch)}>
              <span class="grow">
                <span class="block"><SafeText value={summary.batch.source ?? timeText(summary.batch.created_at)} /></span>
                <span class="block muted small">{#if summary.batch.source}<SafeText value={timeText(summary.batch.created_at)} /> · {/if}{label("batch.state", summary.batch.state)}</span>
              </span>
              <span class="muted">{batchCountsText(summary.counts)}</span>
            </button>
          {/each}
        </section>
      {:else if batchesRead && !batches}
        <section class="card">
          <div class="card-head"><h2>{t("overview.recent")}</h2></div>
          {@render unread(loadBatches)}
        </section>
      {:else if !batchesRead && available("batch.list")}
        <section class="card">
          <div class="card-head"><h2>{t("overview.recent")}</h2></div>
          <div class="muted">{t("overview.extract.loading")}</div>
        </section>
      {/if}
    </div>


    {#if models}
      <section class="card model-card">
        <div class="card-head">
          <h2><Icon name="spark" /> {t("overview.model")}</h2>
          <button type="button" class="link" onclick={() => navigate({ page: "settings", section: "models" })}>{t("overview.model.settings")}</button>
        </div>
        {#if models.configs.length === 0}
          <div class="muted">{t("overview.model.none")}</div>
          <div class="row"><button type="button" class="primary sm" onclick={() => navigate({ page: "settings", section: "models" })}>{t("overview.model.setup")}</button></div>
        {:else}
          <div>
            {#if defaultModel}
              {t("overview.model.default")}<SafeText value={defaultModel.name} />
              · {tierText(defaultModel) || t("llm.untested")} · {label("llm.kind", defaultModel.kind)}
            {:else}
              {t("overview.model.count", { count: models.configs.length })}
            {/if}
          </div>
          {#if queue && queued}
            <div class="muted">
              {#if queued.active > 0}
                {t("overview.model.queue", { jobs: queued.active, done: queued.done, total: queued.total })}{#if queue.eta_seconds} · {t("overview.model.eta", { eta: etaText(queue.eta_seconds) })}{/if}
                {#if queue.paused}<span class="tag warn-tag">{t("overview.model.paused")}</span>{/if}
              {:else}
                {t("overview.model.idle")}
              {/if}
            </div>
            {#if queued.total > 0}
              <div class="seg-bar"><i style:width="{(queued.done / queued.total) * 100}%" style:background="var(--accent)"></i></div>
            {/if}
            {#if available("llm.run")}
              <div class="row"><button type="button" class="link" onclick={() => navigate({ page: "analysis" })}>{t("overview.model.queue.open")}</button></div>
            {/if}
          {:else if queueRead}
            {@render unread(loadModels)}
          {/if}
        {/if}
      </section>
    {:else if modelsRead}
      <section class="card model-card">
        <div class="card-head"><h2><Icon name="spark" /> {t("overview.model")}</h2></div>
        {@render unread(loadModels)}
      </section>
    {:else if available("llm.config-list")}
      <section class="card model-card">
        <div class="card-head"><h2><Icon name="spark" /> {t("overview.model")}</h2></div>
        <div class="muted">{t("overview.extract.loading")}</div>
      </section>
    {/if}
    {#if extract}
      <section class="card">
        <div class="card-head">
          <h2>{t("overview.extract")}</h2>
          {#if available("rule.list")}
            <button type="button" class="link" onclick={() => navigate({ page: "settings", section: "rules" })}>{t("overview.extract.rules")}</button>
          {/if}
        </div>
        <div class="muted">{t("overview.extract.documents", { count: extract.documents_extracted })}</div>
        {#if mentionCounts.length > 0}
          <div class="chip-row wrap counts">
            {#each mentionCounts as entry (entry.type)}
              {#if entitiesPage}
                <button
                  type="button"
                  class="chip"
                  title={t("overview.extract.entities")}
                  onclick={() => navigate({ page: "entities", type: entry.type })}
                >
                  {entityType(entry.type).name}<b>{entry.count}</b>
                </button>
              {:else}
                <span class="chip">{entityType(entry.type).name}<b>{entry.count}</b></span>
              {/if}
            {/each}
          </div>
        {/if}
        {#if extract.documents_stale > 0 || extractFailed > 0}
          <div class="row">
            {#if extract.documents_stale > 0}
              <span class="tag warn-tag">{t("rules.stale", { count: extract.documents_stale })}</span>
              {#if available("extract.run")}
                <button type="button" class="sm" disabled={archived || app.job !== null} onclick={() => runExtract({ stale: true })}>{t("rules.stale.run")}</button>
              {/if}
            {/if}
            {#if extractFailed > 0}
              <span class="tag state-failed">{t("rules.failed", { count: extractFailed })}</span>
              {#if available("extract.run")}
                <button type="button" class="sm" disabled={archived || app.job !== null} onclick={() => runExtract({ retry_failed: true })}>{t("rules.failed.run")}</button>
              {/if}
            {/if}
          </div>
        {/if}
      </section>
    {:else if extractLoading}
      <section class="card">
        <div class="card-head"><h2>{t("overview.extract")}</h2></div>
        <div class="muted">{t("overview.extract.loading")}</div>
      </section>
    {:else if extractRead}
      <section class="card">
        <div class="card-head"><h2>{t("overview.extract")}</h2></div>
        {@render unread(refreshExtract)}
      </section>
    {/if}
  {/if}
</div>
