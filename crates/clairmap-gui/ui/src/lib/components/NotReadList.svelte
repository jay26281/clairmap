<script lang="ts">
  // 没读到内容的资料是哪几份（gui.md 第 6.16 节）。`unsupported` 为真时只列还不支持的，否则只列本来该读、没读成的。
  import { t } from "../i18n";
  import { notReadKind, type NotReadHint } from "../pipeline";
  import { closeOverlay, navigate } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  let { hint, unsupported = false }: { hint: NotReadHint | undefined; unsupported?: boolean } = $props();

  const rows = $derived((hint?.documents ?? []).filter((item) => (item.kind === "unsupported") === unsupported));
  const total = $derived((unsupported ? hint?.unsupported : hint?.total) ?? 0);

  function open(document: string): void {
    closeOverlay();
    navigate({ page: "docs", filters: {}, doc: document });
  }
</script>

{#each rows as item (item.document_id)}
  <div class="row">
    <SafeText value={item.file_name ?? item.document_id} />
    {#if !unsupported}<span class="muted small">{notReadKind(item.kind)}</span>{/if}
    <button type="button" class="link" onclick={() => open(item.document_id)}>{t("unpublished.open")}</button>
  </div>
{/each}
{#if hint && total > rows.length}<div class="muted small">{t("not_read.more", { count: (total - rows.length).toLocaleString(), command: hint.command })}</div>{/if}
