<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { t } from "../i18n";
  import { currentStatus, refreshPipeline } from "../pipeline-state.svelte";
  import { lossOf } from "../registered";
  import type { ReadingDocument, ReadingList } from "../reading-updates";
  import { app, available, call, callUrgent, projectArchived, pushNotice, registerOnly } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import Overlay from "./Overlay.svelte";
  import SafeText from "./SafeText.svelte";
  import type { Failure } from "../graph-source";

  let { visible = true }: { visible?: boolean } = $props();

  const LIMIT = 25;
  let previous = $state<(string | undefined)[]>([]);
  let cursor = $state<string>();
  let page = $state<ReadingList | null>(null);
  let loading = $state(false);
  let error = $state<Failure>(null);
  let saving = $state(new Set<string>());
  let queued = $state(new Set<string>());
  let request = 0;
  onDestroy(() => { request += 1; });

  const invalidation = $derived.by(() => {
    const status = currentStatus();
    const parse = status?.segments.find((segment) => segment.segment === "parse");
    const count = status?.reparse_changed?.counts?.documents;
    return [count, parse?.done, parse?.pending, parse?.running, parse?.failed].join("/");
  });

  async function load(project: string | null, requested: string | undefined): Promise<void> {
    const callId = ++request;
    loading = true;
    error = null;
    const result = await callUrgent<ReadingList>("doc.reparse-changed", {
      ...(project ? { project } : {}), ...(requested ? { after: requested } : {}), limit: LIMIT,
    });
    if (callId !== request || app.currentId !== project) {
      return;
    }
    loading = false;
    if (!result.ok || !result.data) {
      error = result.error ?? null;
      return;
    }
    const listed = result.data;
    page = listed;
    // 已排任务以核心当前状态为准。失败可再次点，重读完的由核心从名单移除。
    queued = new Set([...queued].filter((id) => !listed.documents.some(
      (row) => row.document_id === id && row.state !== "queued",
    )));
  }

  function nextPage(): void {
    if (page?.next_cursor) {
      previous = [...previous, cursor];
      cursor = page.next_cursor;
    }
  }

  function previousPage(): void {
    cursor = previous.at(-1);
    previous = previous.slice(0, -1);
  }

  $effect(() => {
    const project = app.currentId;
    const requested = cursor;
    invalidation;
    if (visible) {
      untrack(() => void load(project, requested));
    }
  });

  async function reparse(row: ReadingDocument): Promise<void> {
    const project = app.currentId;
    const id = row.document_id;
    saving = new Set(saving).add(id);
    error = null;
    const result = await call("doc.reparse", {
      ...(project ? { project } : {}), document: id, ...registerOnly("doc.reparse"),
    });
    if (app.currentId !== project) {
      return;
    }
    const remaining = new Set(saving);
    remaining.delete(id);
    saving = remaining;
    if (result.ok) {
      queued = new Set(queued).add(id);
      pushNotice(t("docs.reparse.queued"), { sticky: false, projectId: project });
      void refreshPipeline(true);
      if (visible) {
        void load(project, cursor);
      }
    } else if (!lossOf(result.data)?.held) {
      error = result.error ?? null;
    }
  }
</script>

{#if visible}
  <Overlay title={t("readingUpdates.list")} wide>
    <ErrorBox {error} />
    {#if loading}<p class="muted" role="status">{t("readingUpdates.checking")}</p>{/if}
    {#if page}
      {#if page.summary.documents === 0}
        <p>{t("readingUpdates.empty")}</p>
      {:else}
        <ul class="reading-list">
          {#each page.documents as row (row.document_id)}
            {@const busy = saving.has(row.document_id) || queued.has(row.document_id) || row.state === "queued"}
            {@const canReparse = row.state === "eligible" || row.state === "registered" || row.state === "failed"}
            <li>
              <div class="row">
                <strong><SafeText value={row.name ?? `${t("readingUpdates.note")} · ${row.document_id}`} /></strong>
                <button type="button" disabled={busy || !canReparse || projectArchived() || !available("doc.reparse")} onclick={() => reparse(row)}>
                  {t(busy ? "readingUpdates.queued" : "readingUpdates.reparse")}
                </button>
              </div>
              {#each row.reasons as reason (reason)}
                <div>{t(`readingUpdates.reason.${reason}`)}</div>
              {/each}
              {#if row.people !== undefined}
                <div>{t("readingUpdates.registered", { count: row.people.toLocaleString() })}</div>
                <div class="muted">{page.registered_guidance ?? t("readingUpdates.guidance")}</div>
              {:else}
                <div class="muted">{t("readingUpdates.unregistered")}</div>
              {/if}
              {#if row.failure_reason}<div class="muted"><SafeText value={row.failure_reason} /></div>{/if}
              {#if row.state !== "eligible" && row.state !== "registered" && row.next}
                <div class="muted"><SafeText value={row.next} /></div>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
      {#if previous.length > 0 || page.next_cursor}
        <div class="row">
          <button type="button" disabled={loading || previous.length === 0} onclick={previousPage}>{t("readingUpdates.previous")}</button>
          <span>{t("readingUpdates.page", { count: page.documents.length, total: page.summary.documents })}</span>
          <button type="button" disabled={loading || !page.next_cursor} onclick={nextPage}>{t("readingUpdates.next")}</button>
        </div>
      {/if}
    {/if}
  </Overlay>
{/if}

<style>
  .reading-list { list-style: none; margin: 0.5rem 0; padding: 0; }
  .reading-list li { padding: 0.75rem 0; border-bottom: 1px solid var(--line); }
  .reading-list .row { justify-content: space-between; }
</style>
