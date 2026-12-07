<script lang="ts">
  // 结构视图（PRV-001）：逐块列出内容、类型与位置，和命令行 doc show 的排法一致，便于核对。
  // 所有文字都经 SafeText（PRV-002）。
  import type { BlockKind, ContentBlock } from "../commands";
  import { locatorParts, type GroupKey, type LayoutItem } from "../doc-layout";
  import { label, t } from "../i18n";
  import SafeText from "./SafeText.svelte";

  let { items, find = "" }: { items: LayoutItem[]; find?: string } = $props();

  function groupText(key: GroupKey): string {
    const parts: string[] = [];
    if (key.sheet !== null) {
      parts.push(t("doc.group.sheet"));
    }
    if (key.slide !== null) {
      parts.push(t("doc.group.slide", { number: key.slide }));
    }
    if (key.page !== null) {
      parts.push(t("doc.group.page", { number: key.page }));
    }
    return parts.join(" · ");
  }

  /** 块类型之外要标出来的属性：键、属性名、作者这些来自资料的文字单独交给 SafeText。 */
  function kindNote(kind: BlockKind): string {
    switch (kind.type) {
      case "heading":
        return t("doc.kind.heading", { level: kind.level ?? 1 });
      case "image":
        return kind.width != null && kind.height != null
          ? t("doc.kind.image.size", { width: kind.width, height: kind.height })
          : t("doc.kind.image");
      case "revision":
        return label("doc.revision", kind.change);
      case "member":
        return label("doc.entry", kind.entry);
      default:
        return label("doc.kind", kind.type);
    }
  }

  function untrustedLabel(block: ContentBlock): string | null {
    const kind = block.kind;
    if (kind.type === "key_value") {
      return kind.key ?? null;
    }
    if (kind.type === "metadata") {
      return kind.name ?? null;
    }
    if (kind.type === "comment" || kind.type === "revision") {
      return kind.author ?? null;
    }
    if (kind.type === "code") {
      return kind.language ?? null;
    }
    return null;
  }
</script>

<div class="preview">
  {#each items as item}
    {#if item.type === "group"}
      <div class="group">
        {#if item.key.member !== null}<span class="group-member"><SafeText value={item.key.member} /></span>{/if}
        {groupText(item.key)}
        {#if item.key.sheet !== null}<SafeText value={item.key.sheet} />{/if}
      </div>
    {:else if item.type === "table"}
      <div class="table-wrap">
        {#if item.table}
          <div class="marker">
            {t("doc.table", { rows: item.table.kind.rows ?? 0, columns: item.table.kind.columns ?? 0 })}
            {#if item.table.hidden}<span class="tag warn-tag">{label("hidden", item.table.hidden)}</span>{/if}
          </div>
        {:else}
          <div class="marker">{t("doc.table.continued")}</div>
        {/if}
        {#if item.rows.length > 0}
          <table class="cells">
            <tbody>
              {#each item.rows as row, rowIndex}
                <tr>
                  <th class="num">{item.firstRow + rowIndex + 1}</th>
                  {#each row as cell}
                    <td
                      class:hidden-cell={cell?.block.hidden != null}
                      class:ocr={cell?.block.origin === "ocr"}
                      data-block={cell?.block.id}
                    >
                      {#if cell}<SafeText value={cell.block.text} mode="content" {find} />{/if}
                    </td>
                  {/each}
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
        {#if item.omitted > 0}<div class="muted">{t("doc.table.omitted", { count: item.omitted })}</div>{/if}
      </div>
    {:else}
      {@const block = item.block}
      {@const where = locatorParts(block.locator)}
      {@const extra = untrustedLabel(block)}
      <div class={`block kind-${block.kind.type}`} class:hidden-block={block.hidden != null} data-block={block.id}>
        <div class="gutter">
          {#if where.cell !== null}<SafeText value={where.cell} />{/if}
          {where.rest}
        </div>
        <div class="body">
          {#if block.kind.type !== "paragraph" && block.kind.type !== "text_line"}
            <span class="marker">{kindNote(block.kind)}</span>
          {/if}
          {#if extra !== null}<span class="key"><SafeText value={extra} /></span>{/if}
          {#if block.hidden}<span class="tag warn-tag">{label("hidden", block.hidden)}</span>{/if}
          {#if block.origin !== "native"}<span class="tag">{label("origin", block.origin)}</span>{/if}
          {#if block.kind.type === "image" && block.kind.ocr}
            <span class="tag">{label("ocr", block.kind.ocr)}</span>
          {/if}
          <span class="text"><SafeText value={block.text} mode="content" {find} /></span>
        </div>
      </div>
    {/if}
  {/each}
</div>
