<script lang="ts">
  // 图谱放不下新结果的资料（gui.md 第 6.16 节）：说明是哪几份、连累几份，给“打开资料”去点“改回文本”。
  // `hint` 由所在的页面给：流水线面板取流水线状态，发现页取发现自己的覆盖说明。改回来、处理完以后核心不再报，提示随之消失。
  import { t } from "../i18n";
  import { notAnalyzedCause, unpublishedText, type UnpublishedHint } from "../pipeline";
  import { closeOverlay, navigate } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  let { hint }: { hint: UnpublishedHint | undefined } = $props();

  const text = $derived(unpublishedText(hint));
  const more = $derived(hint ? hint.total - hint.documents.length : 0);

  function open(document: string): void {
    closeOverlay();
    navigate({ page: "docs", filters: {}, doc: document });
  }
</script>

{#if hint && text !== ""}
  <div class="box warn" role="status">
    <div>{text}</div>
    {#each hint.documents as item (item.document_id)}
      <div class="row">
        <SafeText value={item.file_name ?? item.document_id} />
        <button type="button" class="link" onclick={() => open(item.document_id)}>{t(item.command ? "unpublished.revert" : "unpublished.open")}</button>
        {#if item.reprocessing}<span class="muted small">{t("unpublished.item.reprocessing")}</span>
        {:else if item.not_analyzed}<span class="muted small">{t("unpublished.never.item", { cause: notAnalyzedCause(item.not_analyzed) })}</span>
        {:else if item.reason !== "budget_exceeded"}<span class="muted small">{t("unpublished.failed")}</span>
        {:else if !item.command}<span class="muted small">{t("unpublished.other")}</span>{/if}
        {#if item.command}<span class="muted small">{t("unpublished.split")}</span>{/if}
      </div>
    {/each}
    {#if more > 0}<div class="muted small">{t("unpublished.more", { count: more.toLocaleString() })}</div>{/if}
  </div>
{/if}
