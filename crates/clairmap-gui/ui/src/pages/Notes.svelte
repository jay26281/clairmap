<script lang="ts">
  // 随手记（ING-015）：输入或粘贴一段文字，存成当前项目的一份文档；也可以直接从剪贴板新建。
  import type { NoteAddResult } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import ParseSummaryView from "../lib/components/ParseSummaryView.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { bytesText, timeText } from "../lib/format";
  import { t } from "../lib/i18n";
  import type { Outcome } from "../lib/ipc";
  import { app, call, navigate, withProject } from "../lib/state.svelte";

  let text = $state("");
  let source = $state("");
  let busy = $state(false);
  let last = $state<Outcome<NoteAddResult> | null>(null);

  async function save(fromClipboard: boolean): Promise<void> {
    busy = true;
    const from = source.trim();
    last = await call<NoteAddResult>(
      "note.add",
      withProject({
        ...(fromClipboard ? { from_clipboard: true } : { text }),
        ...(from === "" ? {} : { source: from }),
      }),
    );
    if (last.ok && !fromClipboard) {
      text = "";
    }
    busy = false;
  }
</script>

<h1>{t("notes.title")}</h1>
<div class="muted">{t("notes.hint")}</div>
<div class="form wide">
  <label>
    <span>{t("notes.text")}</span>
    <textarea bind:value={text} rows="12" spellcheck="false" placeholder={t("notes.text.placeholder")}></textarea>
  </label>
  <label>
    <span>{t("import.source")}</span>
    <input type="text" bind:value={source} maxlength="200" placeholder={t("import.source.placeholder")} />
  </label>
  <div class="row">
    <button type="button" class="primary" disabled={busy || text.trim() === ""} onclick={() => save(false)}>
      {t("notes.save")}
    </button>
    <button type="button" disabled={busy} onclick={() => save(true)}>{t("notes.clipboard")}</button>
  </div>
</div>

{#if last}
  <ErrorBox error={last.error} />
  {#if last.data}
    {@const result = last.data}
    <div class="box">
      <div>
        {result.created_document ? t("notes.saved") : t("notes.saved.existing")}
        <span class="muted">{bytesText(result.size)}</span>
      </div>
      {#if result.duplicate}
        <div class="warn">
          {t("notes.duplicate")} <SafeText value={timeText(result.duplicate.first_imported_at)} />
        </div>
      {/if}
      <div class="row">
        <button
          type="button"
          onclick={() => navigate({ page: "doc", id: result.document_id, back: app.route })}
        >
          {t("notes.open")}
        </button>
      </div>
    </div>
    {#if result.parse}<ParseSummaryView parse={result.parse} />{/if}
  {/if}
{/if}
