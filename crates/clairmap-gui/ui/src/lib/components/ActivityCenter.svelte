<script lang="ts">
  // 活动中心（gui.md 第 6.16 节）：进行中的长任务（导入、解析、抽取、语义分析）与刚完成的结果；点结果进对应页面。
  // 文字只有计数，不含文件名与内容。
  import type { BatchList, LlmQueueReport } from "../commands";
  import { queueProgress } from "../llm";
  import { timeText } from "../format";
  import { label, t } from "../i18n";
  import { BATCH_TYPE } from "../registry";
  import { app, navigate, projectById, projectTitle, startParse } from "../state.svelte";
  import Icon from "./Icon.svelte";
  import Overlay from "./Overlay.svelte";
  import ProgressView from "./ProgressView.svelte";
  import SafeText from "./SafeText.svelte";
  import { available, call, withProject } from "../state.svelte";

  const jobProject = $derived(app.job ? projectById(app.job.projectId) : null);

  // 模型任务的进度事件只是当前这个任务的块数：另取整个队列的进度，任务在跑时每 3 秒刷新一次。
  let queue = $state<LlmQueueReport | null>(null);
  const queued = $derived(queue ? queueProgress(queue.jobs) : null);
  const llmRunning = $derived(app.job?.kind === "llm" && app.job.projectId === app.currentId);
  $effect(() => {
    if (!llmRunning || !available("llm.queue")) {
      return;
    }
    const refresh = (): void => {
      void call<LlmQueueReport>("llm.queue", withProject({})).then((outcome) => (queue = outcome.data ?? queue));
    };
    refresh();
    const timer = setInterval(refresh, 3000);
    return () => clearInterval(timer);
  });

  // “刚完成”只记本窗口发起的任务；命令行等别的入口做的导入从批次记录里取，列在下面。
  let batches = $state<BatchList | null>(null);
  if (available("batch.list")) {
    void call<BatchList>("batch.list", withProject({ limit: 5 })).then((outcome) => (batches = outcome.data ?? null));
  }
</script>

<Overlay title={t("activity.title")} side>
  <h3>{t("activity.running")}</h3>
  {#if app.job}
    {#if jobProject && jobProject.id !== app.currentId}
      <div class="muted">{t("activity.project")} <SafeText value={projectTitle(jobProject)} /></div>
    {/if}
    <ProgressView job={app.job} />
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
    {#if available("parse.run")}
      <div class="row">
        <button type="button" onclick={() => startParse()}><Icon name="parse" size={16} /> {t("action.parse")}</button>
      </div>
    {/if}
  {/if}

  <h3>{t("activity.recent")}</h3>
  {#each app.activity as item (item.id)}
    {@const owner = projectById(item.projectId)}
    <div class="activity-item" class:failed={!item.ok}>
      <span class="tag">{label("activity.kind", item.kind)}</span>
      <SafeText value={item.text} mode="content" />
      {#if owner && owner.id !== app.currentId}<span class="muted"><SafeText value={projectTitle(owner)} /></span>{/if}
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
