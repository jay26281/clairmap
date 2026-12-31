<script lang="ts">
  import { t } from "../i18n";
  import { currentStatus } from "../pipeline-state.svelte";
  import { available, openOverlay } from "../state.svelte";

  const hint = $derived(currentStatus()?.reparse_changed);
</script>

{#if hint?.unavailable || hint?.checking || (hint?.counts?.documents ?? 0) > 0}
  <div class="box notice row">
    {#if hint?.unavailable}
      <span>{t("readingUpdates.unavailable")}</span>
    {:else if hint?.checking}
      <span role="status">{t("readingUpdates.checking")}</span>
    {:else if hint?.counts}
      <span>{t("readingUpdates.count", { count: hint.counts.documents.toLocaleString() })}</span>
    {/if}
    {#if available("doc.reparse-changed")}
      <button type="button" onclick={() => openOverlay("reading-updates")}>{t("readingUpdates.list")}</button>
    {/if}
  </div>
{/if}
