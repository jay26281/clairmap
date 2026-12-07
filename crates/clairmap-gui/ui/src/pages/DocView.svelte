<script lang="ts">
  // 文档预览（PRV-001、PRV-002）：把解析出来的内容块按结构排成纯文本——标题、段落、表格、键值、容器成员。
  // 所有文字都经 SafeText 以文本节点显示；原文件不在界面里打开，图片与外部资源一概不加载。
  import type { BlockKind, ContentBlock, DocDetail } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Pager from "../lib/components/Pager.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { layout, locatorParts, type GroupKey } from "../lib/doc-layout";
  import { bytesText, timeText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import { call, navigate, withProject, type Route } from "../lib/state.svelte";

  let { id, back }: { id: string; back: Route } = $props();

  const LIMIT = 200;
  let offset = $state(0);
  let detail = $state<DocDetail | null>(null);
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);
  let loading = $state(false);

  const items = $derived(detail?.content ? layout(detail.content.blocks) : []);
  const self = $derived<Route>({ page: "doc", id, back });
  // 文档的解析状态（待解析、已解析、失败……）；parse.state 说的是这一代结果是不是最新的，是另一回事。
  // doc.show 的 document 不一定带 parse_status（那是 doc.list 算出来的）；没有时用最新一代的任务状态，两者的取值与文案各是一套。
  const status = $derived(detail?.document.parse_status ?? detail?.parse?.task_state ?? "none");
  const statusText = $derived(
    detail?.document.parse_status
      ? label("parse.state", detail.document.parse_status)
      : detail?.parse
        ? label("task", detail.parse.task_state)
        : label("parse.state", "none"),
  );

  async function load(next: number): Promise<void> {
    loading = true;
    const outcome = await call<DocDetail>(
      "doc.show",
      withProject({ document: id, content: true, limit: LIMIT, offset: next }),
    );
    if (outcome.data) {
      detail = outcome.data;
      offset = next;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    loading = false;
  }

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

  void load(0);
</script>

<div class="row">
  <button type="button" onclick={() => navigate(back)}>{t("doc.back")}</button>
</div>
<ErrorBox {error} />

{#if detail}
  <h1><SafeText value={detail.document.first_file_name ?? detail.document.document_id} /></h1>
  <dl class="facts">
    <dt>{t("doc.id")}</dt>
    <dd><code>{detail.document.document_id}</code></dd>
    <dt>{t("docs.size")}</dt>
    <dd>{bytesText(detail.document.size)}</dd>
    <dt>{t("docs.created")}</dt>
    <dd><SafeText value={timeText(detail.document.created_at)} /></dd>
    {#if detail.document.first_source}
      <dt>{t("docs.source")}</dt>
      <dd><SafeText value={detail.document.first_source} /></dd>
    {/if}
    <dt>{t("doc.sha256")}</dt>
    <dd><code>{detail.document.sha256}</code></dd>
    {#if detail.parse}
      <dt>{t("docs.parse")}</dt>
      <dd>
        <span class={`tag state-${status}`}>{statusText}</span>
        {#if detail.parse.state === "superseded"}<span class="tag">{t("doc.superseded")}</span>{/if}
        {#if detail.parse.failure_reason}<span>{label("reason", detail.parse.failure_reason)}</span>{/if}
      </dd>
      {#if detail.parse.detected || detail.parse.parser_id}
        <dt>{t("doc.format")}</dt>
        <dd>
          <SafeText value={detail.parse.detected ?? ""} />
          {#if detail.parse.encoding}<span class="muted"><SafeText value={detail.parse.encoding} /></span>{/if}
          {#if detail.parse.parser_id}
            <span class="muted"><SafeText value={detail.parse.parser_id} /></span>
          {/if}
        </dd>
      {/if}
      {#if detail.parse.quality && detail.parse.quality.length > 0}
        <dt>{t("doc.quality")}</dt>
        <dd>
          {#each detail.parse.quality as flag}<span class="tag warn-tag">{label("quality", flag)}</span>{/each}
        </dd>
      {/if}
      {#if detail.parse.members}
        <dt>{t("doc.members")}</dt>
        <dd>
          {t("doc.members.counts", {
            listed: detail.parse.members.listed,
            published: detail.parse.members.published,
          })}
          <button type="button" class="link" onclick={() => navigate({ page: "docs", parent: id })}>
            {t("doc.members.open")}
          </button>
        </dd>
      {/if}
    {/if}
    {#if detail.location}
      <dt>{t("doc.location")}</dt>
      <dd>
        {#each detail.location.containers as container}
          <button
            type="button"
            class="link"
            onclick={() => navigate({ page: "doc", id: container.document_id, back: self })}
          >
            <SafeText value={container.name} />
          </button>
          <span class="muted"> › </span>
        {/each}
        <SafeText value={detail.location.member_name} />
      </dd>
    {/if}
  </dl>

  {#if detail.content}
    {#if detail.content.page.total > LIMIT}
      <Pager {offset} limit={LIMIT} total={detail.content.page.total} onchange={load} />
    {/if}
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
                        <td class:hidden-cell={cell?.block.hidden != null} class:ocr={cell?.block.origin === "ocr"}>
                          {#if cell}<SafeText value={cell.block.text} mode="content" />{/if}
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
          <div class={`block kind-${block.kind.type}`} class:hidden-block={block.hidden != null}>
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
              <span class="text"><SafeText value={block.text} mode="content" /></span>
            </div>
          </div>
        {/if}
      {:else}
        <div class="muted">{loading ? t("app.loading") : t("doc.empty")}</div>
      {/each}
    </div>
    {#if detail.parse && detail.parse.omitted_blocks > 0}
      <div class="warn">{t("doc.omitted", { count: detail.parse.omitted_blocks })}</div>
    {/if}
    {#if detail.content.page.total > LIMIT}
      <Pager {offset} limit={LIMIT} total={detail.content.page.total} onchange={load} />
    {/if}
  {:else}
    <div class="box muted">{t("doc.no.content")}</div>
  {/if}
{:else if loading}
  <div class="muted">{t("app.loading")}</div>
{/if}
