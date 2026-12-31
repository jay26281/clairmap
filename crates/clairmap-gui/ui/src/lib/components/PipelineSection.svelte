<script lang="ts">
  // 后台任务面板里的流水线各段（gui.md 第 6.16 节，ADR-0052 D175 第 6 点）：每段一行，进度、速率、预计剩余、状态，
  // 暂停与恢复（本窗口会话状态）；等待条件一行一句说明并给动作；失败数可点开，列出失败项（资料名经 SafeText）与原因说明。
  import { label, t } from "../i18n";
  import { timeText } from "../format";
  import {
    attemptTime,
    etaParts,
    overallMessage,
    remainingOf,
    shownState,
    shownSegments,
    waitAction,
    type PipelineFailure,
    type PipelineSegment,
    type PipelineSource,
    type SegmentStatus,
    type WaitAction,
    type WaitCount, notReadText, unsupportedText } from "../pipeline";
  import { allPaused, currentOverall, currentStatus, isPaused, refreshPipeline, setAllPaused, setPaused } from "../pipeline-state.svelte";
  import { openingKey } from "../project-opening";
  import { app, available, closeOverlay, failuresFocus, hasArg, navigate, projectArchived, pushNotice, startExtract, startParse } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import Icon from "./Icon.svelte";
  import ReadingUpdateHintBox from "./ReadingUpdateHintBox.svelte";
  import ReextractBox from "./ReextractBox.svelte";
  import SafeText from "./SafeText.svelte";
  import NotReadList from "./NotReadList.svelte";
  import OcrSkippedBox from "./OcrSkippedBox.svelte";
  import PartlyReadBox from "./PartlyReadBox.svelte";
  import UnpublishedBox from "./UnpublishedBox.svelte";
  import type { Failure } from "../graph-source";

  let { source }: { source: PipelineSource } = $props();

  const status = $derived(currentStatus());
  const total = $derived(currentOverall());

  // —— 失败项 ——
  let open = $state<PipelineSegment | null>(null);
  let reason = $state("");
  let items = $state<PipelineFailure[]>([]);
  let next = $state<string | undefined>(undefined);
  let loading = $state(false);
  let error = $state<Failure>(null);

  async function loadFailures(segment: PipelineSegment, more = false): Promise<void> {
    loading = true;
    const outcome = await source.failures({
      segment,
      limit: 50,
      ...(reason !== "" ? { reason: [reason] } : {}),
      ...(more && next ? { cursor: next } : {}),
    });
    loading = false;
    if (open !== segment) {
      return;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    if (outcome.data) {
      items = more ? [...items, ...outcome.data.items] : outcome.data.items;
      next = outcome.data.next_cursor;
    }
  }

  function toggleFailures(segment: PipelineSegment): void {
    if (open === segment) {
      open = null;
      return;
    }
    open = segment;
    reason = "";
    items = [];
    next = undefined;
    void loadFailures(segment);
  }

  function pickReason(segment: PipelineSegment, value: string): void {
    reason = value;
    void loadFailures(segment);
  }

  /** 重试只登记，之后由后台处理（D174 第 3 点）。 */
  async function retry(segment: PipelineSegment, scope: { doc: string[] } | { reason: string[] } | { all: true }): Promise<void> {
    const outcome = await source.retry({ segment, ...scope });
    if (outcome.data) {
      pushNotice(t("pipeline.retried", { count: outcome.data.requeued }));
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    await refreshPipeline(true);
    await loadFailures(segment);
  }

  function retryAll(segment: PipelineSegment): void {
    void retry(segment, reason !== "" ? { reason: [reason] } : { all: true });
  }

  // 从实体页、图谱页的“查看原因与重试”打开时，直接展开那一段的失败项并滚到它
  let failuresBox = $state<HTMLElement | null>(null);
  $effect(() => {
    const focus = failuresFocus.segment;
    if (focus === null || !status) {
      return;
    }
    failuresFocus.segment = null;
    if (open !== focus) {
      toggleFailures(focus);
    }
  });
  $effect(() => {
    failuresBox?.scrollIntoView({ block: "nearest" });
  });

  function openDoc(document: string): void {
    closeOverlay();
    navigate({ page: "docs", filters: {}, doc: document });
  }

  // —— 等待条件的动作 ——
  function actionReady(action: WaitAction): boolean {
    switch (action) {
      case "backfill":
        return available("extract.run") && hasArg("extract.run", "all") && !projectArchived();
      case "restale":
        return available("extract.run") && hasArg("extract.run", "stale") && !projectArchived();
      case "registered":
        return available("parse.run") && hasArg("parse.run", "ocr_pending") && !projectArchived();
      default:
        return true;
    }
  }

  function runAction(action: WaitAction): void {
    switch (action) {
      case "password":
      case "held":
        closeOverlay();
        navigate({ page: "pending" });
        return;
      case "doctor":
      case "llm_settings":
        closeOverlay();
        navigate(action === "llm_settings" ? { page: "settings", section: "models" } : { page: "settings" });
        return;
      case "backfill":
        // 回填与重抽必须经用户同意（ADR-0045 D155、用户 2026-12-13）：点了才开始。
        void startExtract({ all: true }).then(() => refreshPipeline(true));
        return;
      case "restale":
        void startExtract({ stale: true }).then(() => refreshPipeline(true));
        return;
      case "registered":
        // 不带确认：没有影响的照做，会让人失效的核心留下并列出名单，由名单上逐份确认。
        void startParse({ ocr_pending: true }).then(() => refreshPipeline());
        return;
    }
  }

  function waitText(wait: WaitCount): string {
    return t(`pipeline.wait.${wait.condition}` as "pipeline.wait.held", { count: wait.count });
  }

  function etaText(segment: SegmentStatus): string {
    const eta = etaParts(segment.eta_secs);
    return eta ? t(`pipeline.eta.${eta.unit}` as "pipeline.eta.minutes", { value: eta.value }) : "";
  }
</script>

<div class="pipe-head">
  {#if total}
    {@const message = overallMessage(total, allPaused())}
    <span>{t(message.key, message.vars)}</span>
    {#if total.failed > 0}<span class="tag warn">{t("pipeline.failed", { count: total.failed })}</span>{/if}
  {:else if app.opening}
    <!-- 项目库还没打开好时不取状态，写明卡在哪，不一直说在读。 -->
    <span class="muted" role="status">{t(openingKey(app.opening))}</span>
  {:else}
    <span class="muted">{t("pipeline.loading")}</span>
  {/if}
  <span class="spacer"></span>
  {#if allPaused()}
    <button type="button" class="sm" onclick={() => setAllPaused(false)}><Icon name="play" size={14} /> {t("pipeline.resume.all")}</button>
  {:else}
    <button type="button" class="sm" onclick={() => setAllPaused(true)}><Icon name="pause" size={14} /> {t("pipeline.pause.all")}</button>
  {/if}
</div>
<div class="muted small">{t("pipeline.pause.session")}</div>
{#if notReadText(status?.not_read) !== ""}<div class="box warn" role="status">{notReadText(status?.not_read)}<NotReadList hint={status?.not_read} /></div>{/if}
<UnpublishedBox hint={status?.unpublished} />
<ReadingUpdateHintBox />
<ReextractBox />
<OcrSkippedBox hint={status?.ocr_skipped} />
<PartlyReadBox hint={status?.partly_read} />
{#if unsupportedText(status?.not_read) !== ""}<div class="muted small">{unsupportedText(status?.not_read)}<NotReadList hint={status?.not_read} unsupported /></div>{/if}

{#if status}
  {#each shownSegments(status) as segment (segment.segment)}
    {@const shown = shownState(segment, isPaused(segment.segment))}
    {@const unit = label("pipeline.unit", segment.unit)}
    <div class="pipe-seg" class:off={shown === "disabled"}>
      <div class="pipe-seg-head">
        <strong>{label("pipeline.segment", segment.segment)}</strong>
        <span class="tag pipe-state-{shown}">{label("pipeline.state", shown)}</span>
        <span class="spacer"></span>
        {#if shown !== "disabled"}
          {#if isPaused(segment.segment)}
            <button type="button" class="link" onclick={() => setPaused(segment.segment, false)}>{t("pipeline.resume")}</button>
          {:else}
            <button type="button" class="link" onclick={() => setPaused(segment.segment, true)}>{t("pipeline.pause")}</button>
          {/if}
        {/if}
      </div>
      {#if shown !== "disabled" && segment.total > 0}
        <progress max={segment.total} value={segment.done}></progress>
        <div class="pipe-seg-line muted small">
          <span>{t("pipeline.counts", { done: segment.done.toLocaleString(), total: segment.total.toLocaleString(), unit })}</span>
          {#if remainingOf(segment) > 0 && segment.rate_per_min !== undefined}
            <span>{t("pipeline.rate", { rate: Math.round(segment.rate_per_min).toLocaleString(), unit })}</span>
          {/if}
          {#if remainingOf(segment) > 0 && etaText(segment) !== ""}<span>{etaText(segment)}</span>{/if}
          {#if segment.failed > 0}
            <button type="button" class="link warn-text" aria-expanded={open === segment.segment} onclick={() => toggleFailures(segment.segment)}>
              {t("pipeline.failed", { count: segment.failed })}
            </button>
          {/if}
        </div>
      {/if}
      {#if (segment.partial ?? 0) > 0}
        <div class="muted small">{t("pipeline.partial", { count: segment.partial ?? 0 })}</div>
      {/if}
      {#if segment.summary_pending && (segment.segment === "extract" || segment.segment === "graph")}
        <div class="muted small">{t(`pipeline.upkeep.${segment.segment}`)}</div>
      {/if}
      <!-- 重抽提示已经写在上面，各段不再重复“规则已变”那一行。 -->
      {#each (segment.waiting ?? []).filter((wait) => !(status.reextract && wait.condition === "rules_changed")) as wait (wait.condition)}
        {@const action = waitAction(wait.condition)}
        {#if shown !== "disabled" || wait.condition === "llm_disabled"}
          <div class="pipe-wait">
            <span>{waitText(wait)}</span>
            {#if action && actionReady(action)}
              <button type="button" class="sm" class:primary={action === "backfill" || action === "restale"} disabled={(action === "backfill" || action === "restale" || action === "registered") && app.job !== null} onclick={() => runAction(action)}>
                {t(`pipeline.action.${action}` as "pipeline.action.held")}
              </button>
            {/if}
          </div>
        {/if}
      {/each}
      {#if open === segment.segment}
        <div class="pipe-failures" bind:this={failuresBox}>
          <div class="row">
            {#if (segment.failed_by_reason ?? []).length > 1}
              <select aria-label={t("pipeline.failures.reason")} value={reason} onchange={(event) => pickReason(segment.segment, event.currentTarget.value)}>
                <option value="">{t("pipeline.failures.all")}</option>
                {#each segment.failed_by_reason ?? [] as entry (entry.reason)}
                  <option value={entry.reason}>{label("pipeline.reason", entry.reason)} · {entry.count}</option>
                {/each}
              </select>
            {/if}
            <span class="spacer"></span>
            <button type="button" class="sm" disabled={items.every((item) => !item.retryable)} onclick={() => retryAll(segment.segment)}>{t("pipeline.retry.all")}</button>
          </div>
          <ErrorBox {error} />
          {#each items as item (item.document_id + (item.job_id ?? "") + (item.channel ?? ""))}
            <div class="pipe-failure">
              <div class="pipe-failure-name">
                {#if item.file_name}<SafeText value={item.file_name} />{:else}<span class="muted">{t("pipeline.failures.note")}</span>{/if}
              </div>
              <div class="muted small">{item.reason_text}{#if attemptTime(item.last_attempt_at)} · {timeText(item.last_attempt_at)}{/if}{#if item.attempts > 0} · {t("pipeline.failures.attempts", { count: item.attempts })}{/if}</div>
              <div class="row">
                {#if item.retryable}
                  <button type="button" class="link" onclick={() => retry(segment.segment, { doc: [item.document_id] })}>{t("pipeline.retry")}</button>
                {:else}
                  <span class="muted small">{t("pipeline.failures.final")}</span>
                {/if}
                <button type="button" class="link" onclick={() => openDoc(item.document_id)}>{t("pipeline.failures.open")}</button>
              </div>
              {#if item.next_step}<div class="muted small">{t("pipeline.failures.next", { step: item.next_step })}</div>{/if}
            </div>
          {:else}
            {#if !loading}<div class="muted">{t("pipeline.failures.none")}</div>{/if}
          {/each}
          {#if next}
            <button type="button" class="link" disabled={loading} onclick={() => loadFailures(segment.segment, true)}>{t("pipeline.failures.more")}</button>
          {/if}
        </div>
      {/if}
    </div>
  {/each}
{/if}
