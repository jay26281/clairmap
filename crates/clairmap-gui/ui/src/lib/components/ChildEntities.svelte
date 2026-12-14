<script lang="ts">
  // 压缩包、邮件这类容器的“子件里的实体”（试用评测第 4 节第 4 条）：容器本身往往没有实体，实体都在展开出来的子件里。
  // 汇总：核心能一次给出“本件加全部子孙”的实体时（entity.list --doc --descendants，核心 #120，已去重），用它数合计与按类型的计数，
  // 套在里面的容器也算在内；不能时退回把直接子件的实体并起来。核心 #139 起分出“本件”与“仅子件”（第 13.41 节），
  // 这时按类型的计数只数仅在子件里的（本件的实体在上面已经列出）。
  // 列表：直接子件（doc.list --parent），每个子件数到 CAP 个为止（能带子孙时也带上），可以点进去。
  // 子件名是资料里的文字，只经 SafeText。
  import { addPage, emptySummary, type ChildSummary } from "../child-entities";
  import type { DocList, DocumentSummary, EntityList } from "../commands";
  import { t } from "../i18n";
  import { DOCUMENT_TYPE } from "../registry";
  import { available, call, entityType, hasArg, navigate, withProject } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  let { doc }: { doc: string } = $props();

  /** 列多少个子件、每个子件数到多少个实体为止。 */
  const CHILD_LIMIT = 100;
  const CAP = 200;
  /** 汇总时至多数这么多个实体，免得一个巨大的压缩包拖住检视器。 */
  const SUMMARY_MAX = 5000;

  let children = $state<DocumentSummary[]>([]);
  let moreChildren = $state(false);
  let counts = $state<Record<string, number>>({});
  let types = $state<Record<string, Set<string>>>({});
  let loading = $state(false);
  /** 核心给出的汇总（含全部子孙、已去重）；null 表示核心不能，退回按直接子件并起来。 */
  let summary = $state<(ChildSummary & { capped: boolean }) | null>(null);
  const descendants = hasArg("entity.list", "descendants");

  const ready = available("doc.list") && available("entity.list");
  const total = $derived(summary ? summary.total : Object.values(counts).reduce((sum, count) => sum + count, 0));
  const byType = $derived(
    (summary ? Object.entries(summary.byType) : Object.entries(types).map(([type, ids]): [string, number] => [type, ids.size]))
      .map(([type, count]) => ({ type, count }))
      .sort((a, b) => b.count - a.count),
  );

  async function loadSummary(id: string): Promise<void> {
    let acc = emptySummary();
    let first = true;
    let cursor: string | undefined;
    do {
      const outcome = await call<EntityList>("entity.list", withProject({ doc: id, descendants: true, limit: 1000, ...(cursor ? { cursor } : {}) }));
      if (id !== doc || !outcome.data) {
        return;
      }
      acc = addPage(acc, outcome.data, first);
      first = false;
      cursor = outcome.data.next_cursor;
    } while (cursor && acc.total < SUMMARY_MAX);
    summary = { ...acc, capped: cursor !== undefined };
  }

  async function load(id: string): Promise<void> {
    if (!ready) {
      return;
    }
    loading = true;
    const listed = await call<DocList>("doc.list", withProject({ parent: id, limit: CHILD_LIMIT, offset: 0 }));
    if (id !== doc) {
      return;
    }
    children = listed.data?.documents ?? [];
    moreChildren = (listed.data?.page.total ?? 0) > children.length;
    counts = {};
    types = {};
    summary = null;
    if (descendants) {
      void loadSummary(id);
    }
    // 三个一批地取，免得一下子压上几十个调用
    for (let index = 0; index < children.length; index += 3) {
      const batch = children.slice(index, index + 3);
      const results = await Promise.all(
        batch.map((child) => call<EntityList>("entity.list", withProject({ doc: child.document_id, ...(descendants ? { descendants: true } : {}), limit: CAP }))),
      );
      if (id !== doc) {
        return;
      }
      const nextCounts = { ...counts };
      const nextTypes = { ...types };
      batch.forEach((child, position) => {
        const items = results[position]?.data?.items ?? [];
        nextCounts[child.document_id] = items.length;
        for (const item of items) {
          (nextTypes[item.type] ??= new Set()).add(item.id);
        }
      });
      counts = nextCounts;
      types = nextTypes;
    }
    loading = false;
  }

  $effect(() => {
    void load(doc);
  });

  function countText(count: number | undefined): string {
    return count === undefined ? "…" : count >= CAP ? `${CAP}+` : String(count);
  }

  function open(child: DocumentSummary): void {
    navigate({ page: "docs", filters: {}, doc: child.document_id });
  }
</script>

{#if ready && children.length > 0}
  <section class="child-entities">
    <h3>{t("children.entities.title")}</h3>
    <div class="muted small">
      {loading ? t("children.entities.loading", { done: Object.keys(counts).length, total: children.length }) : summary ? t(summary.capped ? "children.entities.summary.capped" : "children.entities.summary", { count: total }) : t("children.entities.total", { count: total, children: children.length })}
    </div>
    {#if summary?.split}
      <div class="muted small">{t(summary.capped ? "children.entities.split.capped" : "children.entities.split", { own: summary.own ?? 0, only: summary.onlyChildren ?? 0 })}</div>
      {#if byType.length > 0}<div class="muted small">{t("children.entities.only.types")}</div>{/if}
    {/if}
    {#if byType.length > 0}
      <div class="child-types">
        {#each byType as entry (entry.type)}<span class="tag">{entityType(entry.type).name} {entry.count}</span>{/each}
      </div>
    {/if}
    {#each children as child (child.document_id)}
      <button type="button" class="child-row" onclick={() => open(child)}>
        <span class="ell"><SafeText value={DOCUMENT_TYPE.name(child) || child.document_id} /></span>
        <span class="count">{countText(counts[child.document_id])}</span>
      </button>
    {/each}
    {#if moreChildren}<div class="muted small">{t("children.entities.more", { count: CHILD_LIMIT })}</div>{/if}
  </section>
{/if}
