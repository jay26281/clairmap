<script lang="ts">
  import { untrack } from "svelte";
  import type { DocDetail } from "../commands";
  import type { FindingDocumentPlaces } from "../findings";
  import { t } from "../i18n";
  import { callUrgent } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  let { document, initial, revision, incomplete }: { document: FindingDocumentPlaces; initial?: string[]; revision?: number; incomplete?: boolean } = $props();
  let expanded = $state(untrack(() => initial !== undefined));
  let request = 0;
  let loaded = $state<string[]>();
  let loadedTotal = $state<number>();
  let loadedIncomplete = $state(false);
  let paths = $derived(loaded ?? initial ?? []);
  let total = $derived(loadedTotal ?? (initial ? document.place_count : undefined));
  let loading = $state(false);
  let failed = $state(false);

  async function load() {
    if (loading) return;
    const current = ++request;
    const readFrom = revision;
    loading = true;
    failed = false;
    try {
      const reply = await callUrgent<DocDetail>("doc.show", {
        project: document.project_id, document: document.document_id,
        places: true, place_offset: paths.length,
      });
      if (current !== request || readFrom !== revision) return;
      const page = reply.data?.import_places;
      if (reply.ok && page) {
        loadedTotal = page.place_count;
        loadedIncomplete = page.places_incomplete ?? false;
        loaded = [...paths, ...page.places].slice(0, page.place_count);
      } else {
        failed = true;
      }
    } finally {
      if (current === request && readFrom === revision) loading = false;
    }
  }

  $effect(() => {
    if (revision === undefined) return;
    untrack(() => {
      request++;
      loaded = undefined;
      loadedTotal = undefined;
      loadedIncomplete = false;
      loading = false;
      failed = false;
      if (expanded) void load();
    });
  });
</script>

<details bind:open={expanded} ontoggle={(event) => { if (event.currentTarget.open && total === undefined) void load(); }}>
  <summary>
    <SafeText value={document.filename || document.document_id} />
    <span>{t(incomplete || loadedIncomplete ? "findings.places.at_least" : "findings.places.count", { count: total ?? document.place_count })}</span>
  </summary>
  <div class="muted small">{t("findings.places.imported")}</div>
  {#if loading}<div role="status">{t("findings.places.loading")}</div>{/if}
  {#if failed}<div role="status">{t("findings.places.unavailable")}</div>{/if}
  {#if loadedIncomplete}<div>{t("findings.places.incomplete")}</div>{/if}
  {#if total === 0 && !incomplete && !loadedIncomplete}<div>{t("findings.places.empty")}</div>{/if}
  {#if paths.length > 0}
    <ul>
      {#each paths as path}
        <li><SafeText value={path} /></li>
      {/each}
    </ul>
  {/if}
  {#if failed || (total !== undefined && paths.length < total)}
    <button type="button" class="link" disabled={loading} onclick={load}>{t("findings.places.next")}</button>
  {/if}
</details>

<style>
  details { min-width: 0; overflow-wrap: anywhere; }
  summary { cursor: pointer; }
  ul { margin-block: 4px; padding-inline-start: 24px; }
</style>
