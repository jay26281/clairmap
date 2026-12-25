<script lang="ts">
  // 规则变更后的提示（gui.md 第 6.16 节“等待条件”，ADR-0045 D155）：核心在规则换版后不自动重抽，浏览保留上次规则的发布；
  // 实体页与图谱页在这里说明，并给“开始重抽”（extract run --stale）。重抽要用户点了才开始。
  import { t } from "../i18n";
  import { reextractText, rulesChanged } from "../pipeline";
  import { currentStatus, refreshPipeline } from "../pipeline-state.svelte";
  import { app, available, hasArg, projectArchived, startExtract } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  let { banner = false }: { banner?: boolean } = $props();

  const count = $derived(rulesChanged(currentStatus()));
  const hint = $derived(currentStatus()?.reextract);
  const runnable = $derived(available("extract.run") && hasArg("extract.run", "stale"));

  function restale(): void {
    void startExtract({ stale: true }).then(() => refreshPipeline(true));
  }
</script>

{#if count > 0}
  <div class="box notice" class:graph-banner={banner}>
    {#if hint?.dictionary_unreadable}
      <!-- 现在重抽一定失败，只写说明。 -->
      <div><SafeText value={reextractText(hint)} mode="content" /></div>
    {:else}
      <div>{t("rules.changed", { count: count.toLocaleString() })}</div>
      {#if hint?.judgements_at_risk}<div>{t("reextract.hold")}</div>{/if}
      {#if runnable}
        <div class="row">
          <button type="button" class="primary" disabled={app.job !== null || projectArchived()} onclick={restale}>{t("pipeline.action.restale")}</button>
        </div>
      {:else}
        <div class="muted">{t("rules.changed.cli")}</div>
      {/if}
    {/if}
  </div>
{/if}
