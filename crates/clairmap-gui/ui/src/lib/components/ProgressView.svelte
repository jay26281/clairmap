<script lang="ts">
  // 长操作的进度：阶段与计数（事件里没有路径与名称）。
  import { bytesText } from "../format";
  import { label, t } from "../i18n";
  import type { Job } from "../state.svelte";

  let { job }: { job: Job } = $props();

  const progress = $derived(job.progress);
  const total = $derived(progress ? progress.files_seen : 0);
  const done = $derived(progress ? progress.completed : 0);
</script>

<div class="box progress" role="status">
  <div class="progress-title">
    {job.kind === "import" ? t("progress.import") : t("progress.parse")}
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
    <div class="muted">{t("progress.starting")}</div>
  {/if}
</div>
