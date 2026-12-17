<script lang="ts">
  // 长操作的进度：阶段与计数（事件里没有路径与名称）。
  import { bytesText } from "../format";
  import { label, t } from "../i18n";
  import type { Job } from "../state.svelte";

  let { job }: { job: Job } = $props();

  const progress = $derived(job.progress);
  const total = $derived(progress ? progress.files_seen : 0);
  const done = $derived(progress ? progress.completed : 0);

  // 核心不发进度事件的长操作（风险分析）：显示已用时间，每秒更新。
  let now = $state(Date.now());
  $effect(() => {
    if (job.progress !== null) {
      return;
    }
    const timer = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(timer);
  });
  const elapsed = $derived(Math.max(0, Math.round((now - job.startedAt) / 1000)));
</script>

<div class="box progress" role="status">
  <div class="progress-title">
    {label("progress", job.kind)}
    {#if progress}<span class="tag">{label("phase", progress.phase)}</span>{/if}
  </div>
  {#if progress}
    <progress max={Math.max(total, 1)} value={Math.min(done, Math.max(total, 1))}></progress>
    <div class="muted">
      {#if progress.phase === "parsing"}
        {t("progress.parsing", { done, total })}
        {#if progress.remaining_secs}{t("progress.remaining", { secs: progress.remaining_secs })}{/if}
      {:else if progress.phase === "extracting"}
        {t("progress.extracting", { done, total })}
      {:else if progress.phase === "analyzing"}
        {t("progress.analyzing", { done, total })}
        {#if progress.remaining_secs}{t("progress.remaining", { secs: progress.remaining_secs })}{/if}
      {:else if progress.phase === "resuming"}
        {t("progress.resuming", { done: progress.resumed ?? 0 })}
      {:else}
        {t("progress.importing", { done, total, bytes: bytesText(progress.bytes_done) })}
        {#if progress.stalled > 0}{t("progress.stalled", { count: progress.stalled })}{/if}
      {/if}
    </div>
  {:else}
    <progress></progress>
    <div class="muted">{job.kind === "finding" ? t("progress.finding.elapsed", { secs: elapsed }) : t("progress.starting")}</div>
  {/if}
</div>
