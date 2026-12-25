<script lang="ts">
  // 规则或模型词表变过、或没用上词表时的提示（gui.md 第 6.16 节）：说明哪份词表变了、多少份资料在等，给“按新规则重抽”（extract run --stale）。
  // 重抽要用户点了才开始（ADR-0045 D155）；做完以后核心不再报，提示随状态消失。
  import { t } from "../i18n";
  import { reextractText } from "../pipeline";
  import { currentStatus, refreshPipeline } from "../pipeline-state.svelte";
  import { app, available, hasArg, navigate, projectArchived, startExtract } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  /** `lead`：先写的一句（发现页用来说明为什么先重抽）；给了就算状态还没取到也显示。 */
  /** `next`：点了以后会做完什么。 */
  let { lead = "", next = "" }: { lead?: string; next?: string } = $props();

  const hint = $derived(currentStatus()?.reextract);
  const text = $derived(reextractText(hint));
  const extracting = $derived(app.job?.kind === "extract" && app.job.projectId === app.currentId);
  const runnable = $derived(available("extract.run") && hasArg("extract.run", "stale"));

  function restale(): void {
    void startExtract({ stale: true }).then(() => refreshPipeline(true));
  }
</script>

{#if text !== "" || lead !== ""}
  <div class="box notice">
    {#if lead !== ""}<div>{lead}</div>{/if}
    {#if text !== ""}<div class:muted={lead !== ""}><SafeText value={text} mode="content" /></div>{/if}
    {#if hint?.dictionary_unreadable}
      <!-- 现在重抽一定失败，只写说明。 -->
    {:else if extracting}
      <div role="status">{t("reextract.running")}</div>
    {:else if runnable && hint?.judgements_at_risk}
      <!-- 直接重抽补不回来：主要按钮给配模型，重抽退成文字链接，不和“点一次会做完这些”一起出现。 -->
      <div class="row">
        <button type="button" onclick={() => navigate({ page: "settings", section: "models" })}>{t("reextract.hold.models")}</button>
        <button type="button" class="link" disabled={app.job !== null || projectArchived()} onclick={restale}>{t("reextract.hold.anyway")}</button>
      </div>
    {:else if runnable}
      {#if next !== ""}<div class="muted">{next}</div>{/if}
      <div class="row">
        <button type="button" disabled={app.job !== null || projectArchived()} onclick={restale}>{t("rules.stale.run")}</button>
      </div>
    {:else}
      <div class="muted">{t("rules.changed.cli")}</div>
    {/if}
  </div>
{/if}
