<script lang="ts">
  // 后台任务面板（gui.md 第 6.16 节，原“活动中心”）：上面是本窗口发起的前台长任务，接着是流水线各段（PipelineSection），
  // 再是刚完成的结果与最近的批次。核心还没有 pipeline.* 时退回原来的写法，加一句“待核心更新”。
  // 文字只有计数，不含文件名与内容（失败项的资料名经 SafeText）。
  import type { BatchList, LlmQueueReport } from "../commands";
  import { queueProgress } from "../llm";
  import { timeText } from "../format";
  import { label, t } from "../i18n";
  import { BATCH_TYPE } from "../registry";
  import { app, cancelCall, navigate, projectArchived, projectById, projectLabel, startAnalysis, startParse } from "../state.svelte";
  import Icon from "./Icon.svelte";
  import Overlay from "./Overlay.svelte";
  import PipelineSection from "./PipelineSection.svelte";
  import ProgressView from "./ProgressView.svelte";
  import { pipelineSource } from "../pipeline-state.svelte";
  import SafeText from "./SafeText.svelte";
  import { available, call, callBackground, withProject } from "../state.svelte";

  const source = pipelineSource();
  const jobProject = $derived(app.job ? projectById(app.job.projectId) : null);

  // 模型任务的进度事件只是当前这个任务的块数：另取整个队列的进度，任务在跑时每 3 秒刷新一次。
  // 打开面板时也取一次，看有没有“输入已变、当前没有候选”的资料（stale_done）；任务结束时再取一次。
  let queue = $state<LlmQueueReport | null>(null);
  const queued = $derived(queue ? queueProgress(queue.jobs) : null);
  const llmRunning = $derived(app.job?.kind === "llm" && app.job.projectId === app.currentId);
  const stale = $derived(queue?.stale_done ?? 0);
  let opened = false;
  $effect(() => {
    if (!available("llm.queue") || app.currentId === null) {
      return;
    }
    // 打开面板时取一次算用户发起的；之后每 3 秒的定时刷新是后台查询，不让闲置计时重新开始（负责人 2026-12-17 定）。
    const refresh = (background: boolean): void => {
      void (background ? callBackground : call)<LlmQueueReport>("llm.queue", withProject({})).then((outcome) => (queue = outcome.data ?? queue));
    };
    // 只有打开面板时那一次算用户发起的；任务开始、结束带出的重取是后台查询。
    refresh(opened);
    opened = true;
    if (!llmRunning) {
      return;
    }
    const timer = setInterval(() => refresh(true), 3000);
    return () => clearInterval(timer);
  });

  // 停止前台的风险分析：置起那次调用的中断标志，核心在下一个检查点收尾；结束后“刚完成”里写明已停止。
  let stopping = $state<string | null>(null);
  function stopJob(token: string): void {
    stopping = token;
    void cancelCall(token);
  }

  // “刚完成”只记本窗口发起的任务；命令行等别的入口做的导入从批次记录里取，列在下面。
  let batches = $state<BatchList | null>(null);
  if (available("batch.list")) {
    void call<BatchList>("batch.list", withProject({ limit: 5 })).then((outcome) => (batches = outcome.data ?? null));
  }
</script>

<Overlay title={t("activity.title")} side>
  <h3>{t("pipeline.foreground")}</h3>
  {#if app.job}
    {#if jobProject && jobProject.id !== app.currentId}
      <div class="muted">{t("activity.project")} <SafeText value={projectLabel(jobProject)} /></div>
    {/if}
    <ProgressView job={app.job} />
    {#if app.job.kind === "finding"}
      <!-- 风险分析（BUG-11）：核心在步骤之间看中断标志，停下时做完的部分已提交，结果标出 interrupted。 -->
      {@const token = app.job.token}
      <div class="row">
        <button type="button" class="sm" disabled={stopping === token} onclick={() => stopJob(token)}>{stopping === token ? t("activity.stopping") : t("activity.stop")}</button>
        {#if app.job.projectId === app.currentId}
          <button type="button" class="link" onclick={() => navigate({ page: "findings", filters: {} })}>{t("activity.open")}</button>
        {/if}
      </div>
    {/if}
    {#if app.job.kind === "llm" && app.job.projectId === app.currentId}
      {#if queued && queued.total > 0}
        <progress max={queued.total} value={queued.done}></progress>
        <div class="muted">{t("activity.llm.queue", { jobs: queued.active, done: queued.done, total: queued.total })}</div>
      {/if}
      <!-- 模型任务（LLM-009）：暂停在正在处理的块做完后生效；取消会中止进行中的调用。 -->
      <div class="row">
        {#if available("llm.queue-pause")}
          <button type="button" class="sm" onclick={() => call("llm.queue-pause", withProject({}))}><Icon name="pause" size={14} /> {t("analysis.pause")}</button>
        {/if}
        {#if available("llm.queue-cancel")}
          <button type="button" class="sm" onclick={() => call("llm.queue-cancel", withProject({ all: true }))}>{t("analysis.cancel.all")}</button>
        {/if}
        <button type="button" class="link" onclick={() => navigate({ page: "analysis" })}>{t("activity.open")}</button>
      </div>
    {/if}
  {:else}
    <div class="muted">{t("activity.idle")}</div>
    {#if available("parse.run") && !source}
      <div class="row">
        <button type="button" onclick={() => startParse()}><Icon name="parse" size={16} /> {t("action.parse")}</button>
      </div>
    {/if}
  {/if}

  <h3>{t("pipeline.title")}</h3>
  {#if source}
    <PipelineSection {source} />
  {:else}
    <div class="muted">{t("pipeline.pending.core")}</div>
  {/if}
  {#if stale > 0}
    <!-- 输入已变的资料（ADR-0045 D155）：只给入口，不自动重跑；入口与语义分析页的一样，是 llm run --all。 -->
    <div class="row">
      <span>{t("analysis.stale", { count: stale })}</span>
      {#if available("llm.run")}
        <button type="button" class="sm" disabled={projectArchived() || app.job !== null} onclick={() => void startAnalysis({ all: true })}>{t("analysis.stale.rerun")}</button>
      {/if}
    </div>
    <div class="muted small">{t("analysis.stale.cost")}</div>
  {/if}

  <h3>{t("activity.recent")}</h3>
  {#each app.activity as item (item.id)}
    {@const owner = projectById(item.projectId)}
    <div class="activity-item" class:failed={!item.ok}>
      <span class="tag">{label("activity.kind", item.kind)}</span>
      <SafeText value={item.text} mode="content" />
      {#if owner && owner.id !== app.currentId}<span class="muted"><SafeText value={projectLabel(owner)} /></span>{/if}
      {#if item.route && item.projectId === app.currentId}
        {@const route = item.route}
        <button type="button" class="link" onclick={() => navigate(route)}>{t("activity.open")}</button>
      {/if}
    </div>
  {:else}
    <div class="muted">{t("activity.none")}</div>
  {/each}
  <div class="muted">{t("activity.window.only")}</div>

  {#if batches && batches.batches.length > 0}
    <h3>{t("activity.batches")}</h3>
    {#each batches.batches as summary (summary.batch.batch_id)}
      <div class="activity-item">
        <span class="tag">{label("batch.state", summary.batch.state)}</span>
        <SafeText value={timeText(summary.batch.finished_at ?? summary.batch.created_at)} />
        <span>{t("overview.batch.counts", { imported: summary.counts.imported, duplicate: summary.counts.duplicate, failed: summary.counts.failed })}</span>
        <button type="button" class="link" onclick={() => BATCH_TYPE.open(summary.batch)}>{t("activity.open")}</button>
      </div>
    {/each}
  {/if}
</Overlay>
