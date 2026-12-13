<script lang="ts">
  // 压缩包、邮件这类容器的“子件里的实体”（试用评测第 4 节第 4 条）：容器本身往往没有实体，实体都在展开出来的子件里。
  // 列出直接子件（doc.list --parent），逐个取它的实体（entity.list --doc，每份至多 CAP 个），汇总成“子件里有 N 个实体”
  // 与按类型的计数，每个子件可以点进去。只看直接子件；子件里再套的容器要点进去再看。
  // 子件名是资料里的文字，只经 SafeText。核心以后若能一次给出“含子孙”的实体，就换成那一次调用。
  import type { DocList, DocumentSummary, EntityList } from "../commands";
  import { t } from "../i18n";
  import { DOCUMENT_TYPE } from "../registry";
  import { available, call, entityType, navigate, withProject } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  let { doc }: { doc: string } = $props();

  /** 列多少个子件、每个子件数到多少个实体为止。 */
  const CHILD_LIMIT = 100;
  const CAP = 200;

  let children = $state<DocumentSummary[]>([]);
  let moreChildren = $state(false);
  let counts = $state<Record<string, number>>({});
  let types = $state<Record<string, Set<string>>>({});
  let loading = $state(false);

  const ready = available("doc.list") && available("entity.list");
  const total = $derived(Object.values(counts).reduce((sum, count) => sum + count, 0));
  const byType = $derived(
    Object.entries(types)
      .map(([type, ids]) => ({ type, count: ids.size }))
      .sort((a, b) => b.count - a.count),
  );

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
    // 三个一批地取，免得一下子压上几十个调用
    for (let index = 0; index < children.length; index += 3) {
      const batch = children.slice(index, index + 3);
      const results = await Promise.all(
        batch.map((child) => call<EntityList>("entity.list", withProject({ doc: child.document_id, limit: CAP }))),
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
      {loading ? t("children.entities.loading", { done: Object.keys(counts).length, total: children.length }) : t("children.entities.total", { count: total, children: children.length })}
    </div>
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
