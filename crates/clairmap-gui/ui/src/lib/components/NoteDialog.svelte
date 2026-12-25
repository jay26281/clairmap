<script lang="ts">
  // 记一条（gui.md 第 6.11 节，NTE-001、NTE-002）：一段文字加来源，存成当前项目的一份文档，与导入的文件一样进入解析。
  // Ctrl+Enter 保存；内容与已有文档相同时提示并给出原文档的链接。
  import { onMount } from "svelte";

  import type { NoteAddResult } from "../commands";
  import { timeText } from "../format";
  import { t } from "../i18n";
  import type { Outcome } from "../ipc";
  import { app, call, closeOverlay, navigate, noteRegisterOnly, pushActivity, pushNotice, refreshStats, withProject } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import Overlay from "./Overlay.svelte";
  import SafeText from "./SafeText.svelte";

  let text = $state(app.notePrefill);
  let source = $state("");
  let busy = $state(false);
  let last = $state<Outcome<NoteAddResult> | null>(null);
  let input = $state<HTMLTextAreaElement | null>(null);

  onMount(() => {
    app.notePrefill = "";
    input?.focus();
  });

  async function save(fromClipboard: boolean): Promise<void> {
    if (busy || (!fromClipboard && text.trim() === "")) {
      return;
    }
    busy = true;
    const from = source.trim();
    last = await call<NoteAddResult>(
      "note.add",
      withProject({
        ...(fromClipboard ? { from_clipboard: true } : { text }),
        ...(from === "" ? {} : { source: from }),
        ...noteRegisterOnly(),
      }),
    );
    busy = false;
    const result = last.data;
    if (!result) {
      return;
    }
    await refreshStats();
    if (result.duplicate || result.restored || result.kept_category) {
      // 重复：留在对话框里，给出原文档的链接。
      return;
    }
    const route = { page: "docs" as const, filters: {}, doc: result.document_id, ...(result.note_id ? { note: result.note_id } : {}) };
    pushActivity({ kind: "note", ok: true, text: t("notes.saved"), route });
    pushNotice(t("notes.saved"), { action: { label: t("notes.open"), route }, sticky: false });
    closeOverlay();
  }

  function onKeydown(event: KeyboardEvent): void {
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void save(false);
    }
  }
</script>

<Overlay title={t("notes.title")} wide>
  <div class="muted">{t("notes.hint")}</div>
  <div class="form wide">
    <label>
      <span>{t("notes.text")}</span>
      <textarea bind:this={input} bind:value={text} rows="10" spellcheck="false" placeholder={t("notes.text.placeholder")} onkeydown={onKeydown}></textarea>
    </label>
    <label>
      <span>{t("import.source")}</span>
      <input type="text" bind:value={source} maxlength="200" placeholder={t("import.source.placeholder")} />
    </label>
  </div>
  {#if last}
    <ErrorBox error={last.error} />
    {#if last.data && (last.data.duplicate || last.data.restored || last.data.kept_category)}
      {@const result = last.data}
      <div class="box warn">
        {t(result.restored ? "notes.saved.restored" : "notes.saved.existing")}
        {#if result.category_not_used}{t("notes.category.unused")}{/if}
        {#if result.kept_category}{t("notes.category.kept")}{/if}
        {#if result.duplicate}{t("notes.duplicate")} <SafeText value={timeText(result.duplicate.first_imported_at)} />{/if}
        <button type="button" class="link" onclick={() => navigate({ page: "docs", filters: {}, doc: result.document_id, ...(result.note_id ? { note: result.note_id } : {}) })}>{t("notes.open")}</button>
      </div>
    {/if}
  {/if}
  <div class="row end">
    <button type="button" disabled={busy} onclick={() => save(true)}>{t("notes.clipboard")}</button>
    <button type="button" class="primary" disabled={busy || text.trim() === ""} onclick={() => save(false)}>
      {t("notes.save")} <kbd>Ctrl+Enter</kbd>
    </button>
  </div>
</Overlay>
