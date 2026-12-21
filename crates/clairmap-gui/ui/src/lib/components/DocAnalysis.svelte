<script lang="ts">
  // 检视器“语义分析”（G6，LLM-004、LLM-006、LLM-010）：对这份资料做语义分析（llm run --document），列出模型候选
  // （llm candidates），点一条在阅读器里定位原文；表头映射的列可以撤销（llm column-revoke）、保存为本项目模板
  // （llm template-save，确认框由 Rust 一侧弹，文字来自核心）。
  // 候选的值、依据句与拒绝原因之外的文字都来自资料内容，一律经 SafeText 显示。
  import type {
    LlmCandidate,
    LlmCandidateList,
    LlmColumnRevokeResult,
    LlmConfigList,
    LlmRunReport,
    LlmSkip,
    LlmTemplatePreviewResult,
    LlmTemplateSaveResult,
  } from "../commands";
  import { onDestroy } from "svelte";

  import { label, t } from "../i18n";
  import { candidateGroups, selectedTemplateColumns } from "../llm";
  import { app, available, call, entityType, navigate, projectArchived, pushNotice, startAnalysis, withProject } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import Icon from "./Icon.svelte";
  import SafeText from "./SafeText.svelte";

  let { doc, onLocate }: { doc: string; onLocate: (candidate: LlmCandidate) => void } = $props();

  type Problem = { code: string; message: string; hint?: string } | null;

  let list = $state<LlmCandidateList | null>(null);
  let loading = $state(false);
  let showRejected = $state(false);
  let error = $state<Problem>(null);
  let skipped = $state<LlmSkip[]>([]);
  let models = $state<LlmConfigList | null>(null);
  let config = $state("");
  let task = $state("");
  let busy = $state(false);
  type TemplateTarget = { document: string; candidate: string; project?: string };
  let templatePreview = $state<{ target: TemplateTarget; data: LlmTemplatePreviewResult } | null>(null);
  let selectedColumns = $state<number[]>([]);
  const templateColumns = $derived(templatePreview ? [
    ...templatePreview.data.included_columns.map((entry) => ({ ...entry, revoked: false })),
    ...templatePreview.data.removed_columns.map((entry) => ({ ...entry, revoked: true })),
  ].sort((left, right) => left.column - right.column) : []);

  const archived = $derived(projectArchived());
  const groups = $derived(candidateGroups(list?.candidates ?? []));
  const runningHere = $derived(app.job?.kind === "llm");
  const TASKS = ["classify", "header_map", "block_extract"] as const;
  /** 分析是长操作：结束时检视器可能已经关了（换了资料或页面），那时不再改这里的状态。 */
  let gone = false;
  onDestroy(() => (gone = true));

  async function load(): Promise<void> {
    if (!available("llm.candidates")) {
      return;
    }
    loading = true;
    const outcome = await call<LlmCandidateList>("llm.candidates", withProject({ document: doc, rejected: showRejected }));
    if (gone) {
      return;
    }
    loading = false;
    list = outcome.data ?? null;
    error = outcome.ok ? null : (outcome.error ?? null);
  }

  async function analyze(): Promise<void> {
    skipped = [];
    const params: Record<string, unknown> = { document: doc };
    if (config !== "") {
      params.config = config;
    }
    if (task !== "") {
      params.task = task;
    }
    const outcome = await startAnalysis(params);
    if (!outcome || gone) {
      return;
    }
    const report: LlmRunReport | undefined = outcome.data;
    error = outcome.ok ? null : (outcome.error ?? null);
    skipped = report?.skipped ?? [];
    if (report && report.enqueued === 0 && report.results.length === 0 && skipped.length === 0) {
      pushNotice(t("analysis.doc.nothing"), { sticky: false });
    }
    if (report?.busy) {
      pushNotice(t("analysis.doc.busy"), { sticky: false });
    }
    await load();
  }

  async function revokeColumn(candidate: LlmCandidate): Promise<void> {
    if (!candidate.block_id) {
      return;
    }
    busy = true;
    const outcome = await call<LlmColumnRevokeResult>("llm.column-revoke", withProject({ document: doc, header: candidate.block_id }));
    busy = false;
    error = outcome.ok ? null : (outcome.error ?? null);
    if (outcome.data) {
      pushNotice(
        outcome.data.retired > 0 ? t("analysis.column.revoked", { count: outcome.data.retired }) : t("analysis.column.revoked.none"),
        { sticky: false },
      );
    }
    await load();
  }

  async function previewTemplate(candidate: LlmCandidate): Promise<void> {
    templatePreview = null;
    selectedColumns = [];
    const target = withProject({ document: doc, candidate: candidate.candidate_id });
    busy = true;
    const outcome = await call<LlmTemplatePreviewResult>("llm.template-preview", target);
    busy = false;
    if (gone || target.document !== doc || target.project !== (app.currentId ?? undefined)) {
      return;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    if (!outcome.ok || !outcome.data) {
      return;
    }
    selectedColumns = outcome.data.included_columns.map(({ column }) => column);
    templatePreview = { target, data: outcome.data };
  }

  async function reviewTemplate(): Promise<void> {
    const preview = templatePreview;
    templatePreview = null;
    if (!preview || preview.target.document !== doc || preview.target.project !== (app.currentId ?? undefined)) {
      return;
    }
    busy = true;
    // 要本人确认：确认框由 Rust 一侧弹出，界面不传 yes。
    const outcome = await call<LlmTemplateSaveResult>("llm.template-save", {
      ...preview.target,
      ...selectedTemplateColumns(preview.data, selectedColumns),
    });
    busy = false;
    if (!outcome.ok) {
      // 在确认框里点了取消时也走这里（“已取消，没有做任何改动”）。
      error = outcome.error ?? null;
      return;
    }
    error = null;
    if (outcome.data) {
      pushNotice(t(outcome.data.changed ? "analysis.template.saved" : "analysis.template.same", { columns: outcome.data.columns }), { sticky: false });
    }
  }

  function kindText(candidate: LlmCandidate): string {
    if (candidate.kind === "entity") {
      return entityType(candidate.label).name;
    }
    if (candidate.kind === "column") {
      return label("llm.coltype", candidate.label);
    }
    if (candidate.kind === "relation") {
      return label("relation.type", candidate.label);
    }
    return label("llm.cls", candidate.label);
  }

  /** 分类的值是核心固定表里的代码（类别、敏感度、要素）：有文案时换成中文，认不出的照写代码。 */
  function classificationValue(key: string, value: string): string {
    const prefix = key === "category" ? "llm.category" : key === "sensitivity" ? "llm.sensitivity" : key === "signals" ? "llm.signal" : null;
    if (prefix === null) {
      return value;
    }
    return value
      .split(",")
      .map((code) => label(prefix, code.trim()))
      .join("、");
  }

  if (available("llm.config-list")) {
    void call<LlmConfigList>("llm.config-list", {}).then((outcome) => (models = outcome.data ?? null));
  }
  void load();
</script>

<ErrorBox {error} />

{#if available("llm.run")}
  {#if models && models.configs.length === 0}
    <div class="muted">{t("overview.model.none")}</div>
    <button type="button" class="sm" onclick={() => navigate({ page: "settings", section: "models" })}>{t("overview.model.setup")}</button>
  {:else}
    <div class="analysis-run">
      <select bind:value={task} aria-label={t("analysis.doc.task")}>
        <option value="">{t("analysis.doc.task.all")}</option>
        {#each TASKS as name (name)}<option value={name}>{label("llm.task", name)}</option>{/each}
      </select>
      {#if models && models.configs.length > 1}
        <select bind:value={config} aria-label={t("analysis.doc.config")}>
          <option value="">{t("analysis.doc.config.auto")}</option>
          {#each models.configs as model (model.name)}<option value={model.name}>{model.name}</option>{/each}
        </select>
      {/if}
      <button type="button" class="primary sm" disabled={archived || app.job !== null} onclick={analyze}>
        <Icon name="spark" size={14} /> {t("analysis.doc.run")}
      </button>
    </div>
    {#if runningHere}<div class="muted">{t("analysis.doc.running")}</div>{/if}
  {/if}
{/if}

{#if skipped.length > 0}
  <div class="box warn">
    {#each skipped as skip, index (index)}
      <div>{label("llm.task", skip.task)}：<SafeText value={skip.advice?.message ?? skip.message} mode="content" /></div>
    {/each}
  </div>
{/if}

<div class="section-title">
  {t("analysis.doc.candidates", { count: list?.candidates.length ?? 0 })}
  {#if loading}<span class="muted small">{t("app.loading")}</span>{/if}
</div>
{#if list && (list.rejected_hidden > 0 || showRejected)}
  <label class="switch-row small">
    <input type="checkbox" bind:checked={showRejected} onchange={() => void load()} />
    {showRejected ? t("analysis.doc.rejected.shown") : t("analysis.doc.rejected.hidden", { count: list.rejected_hidden })}
  </label>
{/if}
{#if list && list.candidates.length === 0}
  <div class="muted">{t("analysis.doc.none")}</div>
{/if}

{#each groups as group (group.key)}
  <div class="cand-group">
    <div class="cand-kind">{label("llm.kind.candidate", group.key)} <span class="muted">{group.items.length}</span></div>
    {#each group.items as candidate (candidate.candidate_id)}
      {@const located = candidate.block_id !== undefined && candidate.offset !== undefined && candidate.length !== undefined}
      <div class="cand" class:rejected={candidate.state !== "accepted"}>
        <button type="button" class="cand-main" disabled={!located} title={located ? t("analysis.doc.locate") : ""} onclick={() => onLocate(candidate)}>
          <span class="tag">{kindText(candidate)}</span>
          {#if candidate.kind === "column" && candidate.value !== undefined && /^\d+$/.test(candidate.value)}
            <span>{t("analysis.column.index", { n: Number(candidate.value) + 1 })}</span>
          {:else if candidate.kind === "classification" && candidate.value}
            <SafeText value={classificationValue(candidate.label, candidate.value)} />
          {:else if candidate.value}<SafeText value={candidate.value} />{/if}
        </button>
        {#if candidate.evidence && candidate.evidence !== candidate.value}<div class="cand-evidence"><SafeText value={candidate.evidence} mode="content" /></div>{/if}
        {#if candidate.state !== "accepted"}
          <div class="small"><span class="tag state-failed">{label("llm.cand.state", candidate.state)}</span> {label("llm.reject", candidate.reason)}</div>
        {/if}
        <div class="muted small"><SafeText value={`${candidate.config} · ${candidate.model} · ${candidate.template}`} /></div>
        {#if candidate.kind === "column" && candidate.state === "accepted"}
          <div class="row">
            {#if available("llm.column-revoke") && candidate.block_id}
              <button type="button" class="sm" disabled={archived || busy} onclick={() => revokeColumn(candidate)}>{t("analysis.column.revoke")}</button>
            {/if}
            {#if available("llm.template-save") && available("llm.template-preview")}
              <button type="button" class="sm" disabled={archived || busy} onclick={() => previewTemplate(candidate)}>{t("analysis.template.save")}</button>
            {/if}
          </div>
          {#if templatePreview && templatePreview.target.candidate === candidate.candidate_id && templatePreview.target.document === doc && templatePreview.target.project === (app.currentId ?? undefined)}
            <fieldset class="box">
              <legend>{t("analysis.template.choose")}</legend>
              {#each templateColumns as entry (entry.column)}
                <label class="switch-row small">
                  <input type="checkbox" value={entry.column} bind:group={selectedColumns} />
                  {t(entry.revoked ? "analysis.template.revoked" : "analysis.template.column", { n: entry.column, type: label("llm.coltype", entry.label) })}
                </label>
              {/each}
              <div class="row">
                <button type="button" class="primary sm" disabled={archived || busy} onclick={reviewTemplate}>{t("analysis.template.review")}</button>
                <button type="button" class="sm" onclick={() => (templatePreview = null)}>{t("action.cancel")}</button>
              </div>
            </fieldset>
          {/if}
        {/if}
      </div>
    {/each}
  </div>
{/each}
