<script lang="ts">
  // 有的部分没读出来、照常算了风险的资料（gui.md 第 6.16 节）：几份、哪几份。`hint` 由所在的页面给。
  import { t } from "../i18n";
  import { partlyReadText, type PartlyReadHint } from "../pipeline";
  import { closeOverlay, navigate } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  let { hint }: { hint: PartlyReadHint | undefined } = $props();

  const more = $derived(hint ? hint.total - hint.documents.length : 0);

  function open(document: string): void {
    closeOverlay();
    navigate({ page: "docs", filters: {}, doc: document });
  }
</script>

{#if hint}
  <div class="box warn" role="status">
    <div>{partlyReadText(hint)}</div>
    {#each hint.documents as item (item.document_id)}
      <div class="row">
        <SafeText value={item.file_name ?? item.document_id} />
        <button type="button" class="link" onclick={() => open(item.document_id)}>{t("unpublished.open")}</button>
      </div>
    {/each}
    {#if more > 0}<div class="muted small">{t("unpublished.more", { count: more.toLocaleString() })}</div>{/if}
  </div>
{/if}
