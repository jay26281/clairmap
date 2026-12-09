<script lang="ts">
  // 分页：上一页、下一页与“第几条到第几条，共几条”。
  import { t } from "../i18n";

  let {
    offset,
    limit,
    total,
    onchange,
  }: { offset: number; limit: number; total: number; onchange: (offset: number) => void } = $props();

  const from = $derived(total === 0 ? 0 : offset + 1);
  const to = $derived(Math.min(offset + limit, total));
</script>

<div class="pager">
  <button type="button" disabled={offset <= 0} onclick={() => onchange(Math.max(0, offset - limit))}>
    {t("pager.previous")}
  </button>
  <span>{t("pager.range", { from, to, total })}</span>
  <button type="button" disabled={offset + limit >= total} onclick={() => onchange(offset + limit)}>
    {t("pager.next")}
  </button>
</div>
