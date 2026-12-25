<script lang="ts">
  // 记一条（gui.md 第 6.11 节，NTE-001、NTE-002）：一段文字加来源，存成当前项目的一份文档，与导入的文件一样进入解析。
  // Ctrl+Enter 保存；内容与已有文档相同时提示并给出原文档的链接。
  import { onMount } from "svelte";

  import type { NoteAddResult } from "../commands";
  import { originSource, shortId } from "../doc-notes";
  import { timeText } from "../format";
  import { t } from "../i18n";
  import type { Outcome } from "../ipc";
  import { app, call, closeOverlay, navigate, noteRegisterOnly, pushActivity, pushNotice, refreshStats, withProject, type Route } from "../state.svelte";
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

  /** 只有新记下的这条才带编号；没有新记时回来的是最早那条的，几条里要哪条由用户在资料页选。 */
  function routeTo(result: NoteAddResult): Extract<Route, { page: "docs" }> {
    return { page: "docs", filters: {}, doc: result.document_id, ...(result.created_note && result.note_id ? { note: result.note_id } : {}) };
  }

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
    if (result.duplicate || result.restored || result.kept_category || result.category_not_used) {
      // 重复：留在对话框里，给出原文档的链接。
      return;
    }
    const route = routeTo(result);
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
    {#if last.data && (last.data.duplicate || last.data.restored || last.data.kept_category || last.data.category_not_used)}
      {@const result = last.data}
      <div class="box warn">
        {#if result.restored}<div>{t("notes.saved.restored")}</div>{/if}
        {#if result.existing_notes?.length}
          <div>{t(result.created_note ? "notes.duplicate.added" : "notes.duplicate.none", { count: result.existing_notes_total ?? result.existing_notes.length })}</div>
          {#each result.existing_notes as entry (entry.note_id)}
            <div>
              {#if entry.origin}<SafeText value={originSource(entry.origin)} /> · {timeText(entry.origin.recorded_at)} · {/if}<span class="mono">{shortId(entry.note_id)}</span>
            </div>
          {/each}
          {#if (result.existing_notes_total ?? 0) > result.existing_notes.length}
            <div class="muted small">{t("notes.duplicate.more", { count: result.existing_notes.length })}</div>
          {/if}
        {:else}
          <!-- 重新登记的以前可能是文件，也可能是删掉的随手记，不说它是文件 -->
          {#if !result.restored}{t(result.created_note ? "notes.duplicate.file.added" : "notes.duplicate.file")}{/if}
          {#if result.duplicate}{t("notes.duplicate")} <SafeText value={timeText(result.duplicate.first_imported_at)} />{/if}
        {/if}
        {#if result.category_not_used}<div>{t("notes.category.unused")}</div>{/if}
        {#if result.kept_category}<div>{t("notes.category.kept")}</div>{/if}
        <button type="button" class="link" onclick={() => navigate(routeTo(result))}>{t("notes.open")}</button>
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
