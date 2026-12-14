<script lang="ts">
  // 阅读视图里的一个内容块（PRV-001）：按块的类型排成标题、段落、列表、代码、键值、批注等，不再标出“标题 1”“代码”之类的类型名。
  // 文字一律经 SafeText（PRV-002）；隐藏内容照样醒目地标出来，位置放在鼠标提示里。
  import type { ContentBlock } from "../commands";
  import { locatorTitle } from "../doc-titles";
  import { bytesText } from "../format";
  import { label, t } from "../i18n";
  import type { Inline, MdPiece } from "../markdown";
  import SafeText from "./SafeText.svelte";

  // md：Markdown 文档的段落块按行认出的片段（见 markdown.ts）；显示顺序要与 pieceTexts 一致，查找的第几处才对得上。
  let { block, find = "", md = null }: { block: ContentBlock; find?: string; md?: MdPiece[] | null } = $props();

  /** Markdown 片段，标题另带在本块里的序号（目录跳转用）。 */
  const pieces = $derived.by(() => {
    let heading = 0;
    return (md ?? []).map((piece) => ({ piece, heading: piece.type === "heading" ? heading++ : -1 }));
  });

  const kind = $derived(block.kind);
  const level = $derived(Math.min(Math.max(kind.level ?? 1, 1), 5));
  const listLevel = $derived(Math.min(Math.max(kind.level ?? 1, 1), 6));
  const title = $derived.by(() => {
    const parts = [locatorTitle(block.locator)];
    if (block.origin === "ocr") {
      parts.push(t("doc.ocr.line"));
    }
    return parts.filter((part) => part !== "").join(" · ");
  });
  const flagged = $derived(block.hidden != null || (block.origin !== "native" && block.origin !== "ocr"));
</script>

<!-- 行内片段：链接的文字与地址都只是文字，不可点击（PRV-002）。顺序与 inlineTexts 一致。 -->
{#snippet inline(list: Inline[])}
  {#each list as part}
    {#if part.type === "code"}
      <code class="r-icode"><SafeText value={part.text} mode="content" {find} /></code>
    {:else if part.type === "strong"}
      <strong><SafeText value={part.text} mode="content" {find} /></strong>
    {:else if part.type === "link"}
      <span class="r-link"><SafeText value={part.text} mode="content" {find} /></span>
      <span class="r-url">(<SafeText value={part.url} mode="content" {find} />)</span>
    {:else}
      <SafeText value={part.text} mode="content" {find} />
    {/if}
  {/each}
{/snippet}

<div
  class={`r-block r-${kind.type}`}
  class:r-hidden={block.hidden != null}
  class:r-ocr={block.origin === "ocr"}
  data-block={block.id}
  title={title === "" ? undefined : title}
>
  {#if flagged}
    <div class="r-flags">
      {#if block.hidden}<span class="tag warn-tag">{label("hidden", block.hidden)}</span>{/if}
      {#if block.origin !== "native" && block.origin !== "ocr"}<span class="tag">{label("origin", block.origin)}</span>{/if}
    </div>
  {/if}
  {#if md !== null}
    {#each pieces as { piece, heading }}
      {#if piece.type === "heading"}
        <svelte:element
          this={`h${Math.min(Math.max(piece.level, 1), 5) + 1}`}
          class="r-heading"
          data-md-heading={heading}
        >
          {@render inline(piece.inline)}
        </svelte:element>
      {:else if piece.type === "para"}
        <p class="r-p">{@render inline(piece.inline)}</p>
      {:else if piece.type === "quote"}
        <blockquote class="r-quote">{@render inline(piece.inline)}</blockquote>
      {:else if piece.type === "list"}
        {#each piece.items as item}
          <div class={`r-li lvl-${item.level}`} class:r-ol={item.marker !== null}>
            {#if item.marker !== null}<span class="r-ol-mark">{item.marker}</span>{/if}
            {@render inline(item.inline)}
          </div>
        {/each}
      {:else if piece.type === "code"}
        {#if piece.open && piece.lang !== ""}<div class="r-code-lang"><SafeText value={piece.lang} /></div>{/if}
        <pre class="r-code" class:cont-top={!piece.open} class:cont-bottom={!piece.close}><SafeText
            value={piece.text}
            mode="content"
            {find}
          /></pre>
      {:else if piece.type === "table"}
        <div class="r-table-wrap">
          <table class="r-table r-md-table">
            {#if piece.head !== null}
              <thead>
                <tr class="head-row">
                  {#each piece.head as cell}<th>{@render inline(cell)}</th>{/each}
                </tr>
              </thead>
            {/if}
            <tbody>
              {#each piece.rows as row}
                <tr>
                  {#each row as cell}<td>{@render inline(cell)}</td>{/each}
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {:else}
        <hr class="r-rule" />
      {/if}
    {/each}
  {:else if kind.type === "heading"}
    <svelte:element this={`h${level + 1}`} class="r-heading">
      <SafeText value={block.text} mode="content" {find} />
    </svelte:element>
  {:else if kind.type === "list_item"}
    <div class={`r-li lvl-${listLevel}`}><SafeText value={block.text} mode="content" {find} /></div>
  {:else if kind.type === "code"}
    {#if kind.language}<div class="r-code-lang"><SafeText value={kind.language} /></div>{/if}
    <pre class="r-code"><SafeText value={block.text} mode="content" {find} /></pre>
  {:else if kind.type === "key_value" || kind.type === "metadata"}
    <div class="r-kv">
      <span class="r-key"><SafeText value={kind.type === "key_value" ? kind.key : kind.name} /></span>
      <span class="r-val"><SafeText value={block.text} mode="content" {find} /></span>
    </div>
  {:else if kind.type === "image"}
    <div class="r-image">
      <span class="r-image-label">
        {kind.width != null && kind.height != null
          ? t("doc.kind.image.size", { width: kind.width, height: kind.height })
          : t("doc.kind.image")}
      </span>
      {#if kind.ocr}<span class="tag">{label("ocr", kind.ocr)}</span>{/if}
      {#if block.text !== ""}<span class="r-image-text"><SafeText value={block.text} mode="content" {find} /></span>{/if}
    </div>
  {:else if kind.type === "comment" || kind.type === "notes"}
    <aside class="r-aside">
      <div class="r-aside-head">
        {label("doc.kind", kind.type)}
        {#if kind.author}<span class="r-author"><SafeText value={kind.author} /></span>{/if}
      </div>
      <div class="r-aside-text"><SafeText value={block.text} mode="content" {find} /></div>
    </aside>
  {:else if kind.type === "revision"}
    <p class="r-p">
      <span class="r-rev-label">
        {label("doc.revision", kind.change)}
        {#if kind.author}<SafeText value={kind.author} />{/if}
      </span>
      <span class={kind.change === "deleted" ? "r-del" : "r-ins"}><SafeText value={block.text} mode="content" {find} /></span>
    </p>
  {:else if kind.type === "member"}
    <div class="r-member-row">
      <span class="tag">{label("doc.entry", kind.entry)}</span>
      <span class="r-member-name"><SafeText value={block.text} mode="content" {find} /></span>
      {#if kind.size != null}<span class="muted">{bytesText(kind.size)}</span>{/if}
    </div>
  {:else if kind.type === "text_line"}
    <div class="r-line"><SafeText value={block.text} mode="content" {find} /></div>
  {:else}
    <p class="r-p"><SafeText value={block.text} mode="content" {find} /></p>
  {/if}
</div>
