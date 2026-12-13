<script lang="ts">
  // 阅读视图里的表格（PRV-001）：首行与工作表的列号（A、B、C）固定在表格顶部，工作表的行号固定在左边；
  // 长单元格先收起，点一下展开。隐藏的单元格照样醒目地标出来。
  import type { TableItem } from "../doc-layout";
  import { label, t } from "../i18n";
  import { columnName } from "../reading";
  import SafeText from "./SafeText.svelte";

  let { item, sheet = false, find = "" }: { item: TableItem; sheet?: boolean; find?: string } = $props();

  const columns = $derived(Array.from({ length: item.columns }, (_, index) => index));
  // 首行当表头：只在表格从头开始（不是接上一页的续表）、而且不止一行时。
  const headed = $derived(item.table !== null && item.firstRow === 0 && item.rows.length > 1);
  const head = $derived(headed ? (item.rows[0] ?? null) : null);
  const body = $derived(headed ? item.rows.slice(1) : item.rows);
  const bodyStart = $derived(item.firstRow + (headed ? 1 : 0));

  // 点单元格展开或收起：在表格外层统一处理；正在选中文字（要复制）时不切换。
  function toggle(event: MouseEvent): void {
    if ((window.getSelection()?.toString() ?? "") !== "") {
      return;
    }
    const target = event.target;
    const cell = target instanceof Element ? target.closest("td[data-block], th[data-block]") : null;
    if (cell instanceof HTMLElement) {
      cell.classList.toggle("expanded");
    }
  }

  // 列宽（试用评测第 4 节第 7 条）：缺省按内容自适应，主机名、IP 这类不带空格的词不在中间折行，表格放不下就横向滚动；
  // 拖列头右边的把手可以手动调宽或调窄（本次打开有效）。
  let widths = $state<Record<number, number>>({});
  const sized = $derived(Object.keys(widths).length > 0);

  function startResize(event: PointerEvent, column: number): void {
    event.preventDefault();
    event.stopPropagation();
    const th = (event.currentTarget as HTMLElement).closest("th");
    const startX = event.clientX;
    const startWidth = th?.getBoundingClientRect().width ?? 120;
    const move = (next: PointerEvent): void => {
      widths = { ...widths, [column]: Math.max(48, Math.round(startWidth + next.clientX - startX)) };
    };
    const up = (): void => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  }

  function cellTitle(hidden: string | null | undefined): string {
    return hidden ? `${label("hidden", hidden)} · ${t("doc.cell.toggle")}` : t("doc.cell.toggle");
  }
</script>

<div class="r-table-block">
  {#if item.table === null}
    <div class="marker">{t("doc.table.continued")}</div>
  {:else if item.table.hidden && !sheet}
    <!-- 工作表的隐藏标在工作表标签上（DocView），这里只标普通表格 -->
    <span class="tag warn-tag">{label("hidden", item.table.hidden)}</span>
  {/if}
  {#if item.rows.length > 0}
    <!-- 展开单元格只是方便鼠标阅读；键盘用户在结构视图里能看到完整内容。 -->
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="r-table-wrap" onclick={toggle}>
      <table class="r-table" class:sheet class:sized>
        <colgroup>
          {#if sheet}<col />{/if}
          {#each columns as column}<col style:width={widths[column] !== undefined ? `${widths[column]}px` : undefined} />{/each}
        </colgroup>
        {#if sheet || head}
          <thead>
            {#if sheet}
              <tr class="letters">
                <th class="corner"></th>
                {#each columns as column}
                  <th>{columnName(column)}<!-- svelte-ignore a11y_no_static_element_interactions --><span class="col-grip" title={t("doc.table.resize")} onpointerdown={(event) => startResize(event, column)} onclick={(event) => event.stopPropagation()}></span></th>
                {/each}
              </tr>
            {/if}
            {#if head}
              <tr class="head-row">
                {#if sheet}<th class="num">{item.firstRow + 1}</th>{/if}
                {#each head as cell, column}
                  <th
                    class:hidden-cell={cell?.block.hidden != null}
                    data-block={cell?.block.id}
                    title={cell ? cellTitle(cell.block.hidden) : undefined}
                  >
                    {#if cell}<div class="cell-text"><SafeText value={cell.block.text} mode="content" {find} /></div>{/if}
                    <!-- svelte-ignore a11y_no_static_element_interactions -->
                    {#if !sheet}<span class="col-grip" title={t("doc.table.resize")} onpointerdown={(event) => startResize(event, column)} onclick={(event) => event.stopPropagation()}></span>{/if}
                  </th>
                {/each}
              </tr>
            {/if}
          </thead>
        {/if}
        <tbody>
          {#each body as row, rowIndex}
            <tr>
              {#if sheet}<th class="num">{bodyStart + rowIndex + 1}</th>{/if}
              {#each row as cell}
                <td
                  class:hidden-cell={cell?.block.hidden != null}
                  class:ocr={cell?.block.origin === "ocr"}
                  data-block={cell?.block.id}
                  title={cell ? cellTitle(cell.block.hidden) : undefined}
                >
                  {#if cell}<div class="cell-text"><SafeText value={cell.block.text} mode="content" {find} /></div>{/if}
                </td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
  {#if item.omitted > 0}<div class="muted">{t("doc.table.omitted", { count: item.omitted })}</div>{/if}
</div>
