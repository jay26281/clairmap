<script lang="ts">
  // 文档列表（ING-007）：分页列出当前项目的文档；可以只看某个批次，或某个容器文档展开出来的子文档。
  import type { DocList } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Pager from "../lib/components/Pager.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { bytesText, timeText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import { app, call, navigate, withProject } from "../lib/state.svelte";

  let { batch, parent }: { batch?: string; parent?: string } = $props();

  const LIMIT = 100;
  let offset = $state(0);
  let list = $state<DocList | null>(null);
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);
  let loading = $state(false);

  async function load(next: number): Promise<void> {
    loading = true;
    const outcome = await call<DocList>(
      "doc.list",
      withProject({
        limit: LIMIT,
        offset: next,
        ...(batch ? { batch } : {}),
        ...(parent ? { parent } : {}),
      }),
    );
    if (outcome.data) {
      list = outcome.data;
      offset = next;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    loading = false;
  }

  void load(0);
</script>

<h1>{t("docs.title")}</h1>
{#if batch || parent}
  <div class="box">
    {#if batch}<div>{t("docs.filter.batch")} <code>{batch}</code></div>{/if}
    {#if parent}<div>{t("docs.filter.parent")} <code>{parent}</code></div>{/if}
    <div class="row">
      <button type="button" onclick={() => navigate({ page: "docs" })}>{t("docs.filter.clear")}</button>
    </div>
  </div>
{/if}
<ErrorBox {error} />

{#if list}
  <Pager {offset} limit={LIMIT} total={list.page.total} onchange={load} />
  <table class="grid">
    <thead>
      <tr>
        <th>{t("docs.name")}</th>
        <th>{t("docs.parse")}</th>
        <th class="num">{t("docs.size")}</th>
        <th>{t("docs.source")}</th>
        <th>{t("docs.created")}</th>
      </tr>
    </thead>
    <tbody>
      {#each list.documents as doc (doc.document_id)}
        <tr>
          <td>
            <button
              type="button"
              class="link"
              onclick={() => navigate({ page: "doc", id: doc.document_id, back: app.route })}
            >
              <SafeText value={doc.first_file_name ?? doc.document_id} />
            </button>
            {#if doc.first_method && doc.first_method !== "file"}
              <span class="tag">{label("method", doc.first_method)}</span>
            {/if}
          </td>
          <td><span class={`tag state-${doc.parse_status ?? "none"}`}>{label("parse.state", doc.parse_status ?? "none")}</span></td>
          <td class="num">{bytesText(doc.size)}</td>
          <td><SafeText value={doc.first_source ?? ""} /></td>
          <td><SafeText value={timeText(doc.created_at)} /></td>
        </tr>
      {:else}
        <tr><td colspan="5" class="muted">{loading ? t("app.loading") : t("docs.empty")}</td></tr>
      {/each}
    </tbody>
  </table>
  <Pager {offset} limit={LIMIT} total={list.page.total} onchange={load} />
{:else if loading}
  <div class="muted">{t("app.loading")}</div>
{/if}
