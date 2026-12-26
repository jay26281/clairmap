<script lang="ts">
  // 图片没有识别文字的资料（gui.md 第 6.16 节）：几份、哪几份、怎么补做。`hint` 由所在的页面给，补做完以后核心不再报。
  import { t } from "../i18n";
  import { ocrSkippedText, type OcrSkippedHint } from "../pipeline";
  import { closeOverlay, navigate } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  let { hint }: { hint: OcrSkippedHint | undefined } = $props();

  const more = $derived(hint ? hint.total - hint.documents.length : 0);

  function open(document: string): void {
    closeOverlay();
    navigate({ page: "docs", filters: {}, doc: document });
  }
</script>

{#if hint}
  <div class="box warn" role="status">
    <div>{ocrSkippedText(hint)}</div>
    {#each hint.documents as item (item.document_id)}
      <div class="row">
        <SafeText value={item.file_name ?? item.document_id} />
        <button type="button" class="link" onclick={() => open(item.document_id)}>{t("unpublished.open")}</button>
      </div>
    {/each}
    {#if more > 0}<div class="muted small">{t("unpublished.more", { count: more.toLocaleString() })}</div>{/if}
    {#if hint.retry_command}
      <div class="muted small">{t("ocr_skipped.failed", { count: (hint.failed ?? 0).toLocaleString() })}</div>
      <code>{hint.retry_command}</code>
    {/if}
    {#if hint.command}
      <div class="muted small">{t("ocr_skipped.how")}</div>
      <code>{hint.command}</code>
    {/if}
  </div>
{/if}
