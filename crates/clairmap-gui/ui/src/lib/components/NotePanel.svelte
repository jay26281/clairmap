<script lang="ts">
  // 检视器的“笔记”分页（10b，NTE-003）：版本历史（`note history`）、查看旧版（`note show --version`）、
  // 编辑（`note edit`，带开始编辑时的版本 `base_version`）与删除（`note delete`，确认框在 Rust 一侧）。
  // 正文来自资料，查看时只经 SafeText 渲染；编辑框里的正文是表单状态，不当 HTML。
  // 编辑时别人（或另一个窗口）先改了：核心返回 CONFLICT，这里说清楚并给“重新载入”，草稿不悄悄覆盖。
  import { onDestroy, untrack } from "svelte";

  import type { DeleteResult, NoteEditResult, NoteHistory, NoteOrigin, NoteVersion, NoteVersionInfo } from "../commands";
  import { originSource } from "../doc-notes";
  import { timeText } from "../format";
  import { t } from "../i18n";
  import type { Outcome } from "../ipc";
  import { deleteSummary, hlcTime, writeEnding } from "../lifecycle";
  import { available, call, projectArchived, pushNotice, refreshStats, withProject } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import Icon from "./Icon.svelte";
  import SafeText from "./SafeText.svelte";

  let {
    note,
    doc,
    origin,
    others = 0,
    onEdited,
    onDeleted,
    onBusy,
    onDraft,
    onStale,
  }: {
    note: string;
    /** 阅读器里正在看的资料：重新载入后当前版本是另一份资料时切过去。 */
    doc: string;
    /** 有几条同正文的、或这一条对不上筛选时给：它的来源、时间与第几版，编辑框里写明是哪一条。 */
    origin?: NoteOrigin | undefined;
    /** 另有几条正文相同的笔记（不受影响）。 */
    others?: number;
    /**
     * 编辑提交后笔记的当前版本是一份新文档：页面据此切到它。编号与旧资料（`from`）用保存那一刻的，
     * 页面这时选着的可能已是别的：要不要切由页面判断。 */
    onEdited: (document: string, note: string, from: string) => void;
    /** 删掉了：同样由页面判断要不要关掉这份资料。 */
    onDeleted: (note: string, from: string) => void;
    /** 正在读写：这时页面不让换到另一条。 */
    onBusy?: (note: string, busy: boolean) => void;
    /** 有没有还没存上的改动：有的时候那条就算没了，页面也先不撤面板。 */
    onDraft?: (note: string, unsaved: boolean) => void;
    /** 别处改过（冲突、那条没了）：页面重读有哪几条。 */
    onStale?: () => void;
  } = $props();

  type Failure = { code: string; message: string; hint?: string } | null;

  /** 一次读多少字节（核心上限 16384）；编辑要整篇原文，按 next_offset 接着读。 */
  const WINDOW = 16384;
  /** 编辑框最多载入这么多字节；更长的笔记在这里只看不改（核心上限 16 MiB，编辑框放不下那么多）。 */
  const EDIT_MAX = 1024 * 1024;

  let history = $state<NoteHistory | null>(null);
  let error = $state<Failure>(null);
  let busy = $state(false);
  /** 正在看的旧版本（null 为不看）。 */
  let viewing = $state<{ info: NoteVersionInfo; text: string; truncated: boolean } | null>(null);
  /** 编辑中：开始编辑时的版本与草稿。 */
  let editing = $state<{ base: string; text: string; original: string } | null>(null);
  /** 提交时核心说笔记已被改过。 */
  let conflict = $state(false);
  let gone = false;
  /** 正在保存：结果回来之前不能说“没有保存”。 */
  let saving = false;
  const unsaved = $derived(editing !== null && editing.text !== editing.original);

  const current = $derived(history?.versions.find((version) => version.state === "current") ?? null);

  async function loadHistory(cursor?: string): Promise<void> {
    const outcome = await call<NoteHistory>("note.history", withProject({ note, limit: 50, ...(cursor ? { cursor } : {}) }));
    if (gone) {
      return;
    }
    if (outcome.data) {
      history = cursor && history ? { ...outcome.data, versions: [...history.versions, ...outcome.data.versions] } : outcome.data;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
  }

  /** 读一个版本的原文，最多 `max` 字节；读不完时 `truncated` 为真。 */
  async function readText(version: string, max: number): Promise<{ text: string; truncated: boolean } | null> {
    let offset = 0;
    let text = "";
    for (;;) {
      const outcome = await call<NoteVersion>("note.show", withProject({ note, version, offset, limit: WINDOW }));
      if (gone) {
        return null;
      }
      if (!outcome.data) {
        error = outcome.error ?? null;
        return null;
      }
      text += outcome.data.window.text;
      const next = outcome.data.window.next_offset;
      if (next === undefined) {
        return { text, truncated: false };
      }
      if (next >= max) {
        return { text, truncated: true };
      }
      offset = next;
    }
  }

  async function view(info: NoteVersionInfo): Promise<void> {
    busy = true;
    const read = await readText(info.version_id, WINDOW * 4);
    busy = false;
    if (read) {
      viewing = { info, ...read };
    }
  }

  async function startEdit(): Promise<void> {
    if (!current) {
      return;
    }
    busy = true;
    const read = await readText(current.version_id, EDIT_MAX);
    busy = false;
    if (!read) {
      return;
    }
    if (read.truncated) {
      error = { code: "USAGE", message: t("note.edit.too.long") };
      return;
    }
    conflict = false;
    viewing = null;
    editing = { base: current.version_id, text: read.text, original: read.text };
  }

  async function save(): Promise<void> {
    if (!editing || busy) {
      return;
    }
    if (editing.text.trim() === "") {
      error = { code: "USAGE", message: t("note.edit.empty") };
      return;
    }
    // 面板可能在等的时候就撤下了，那时再读到的是页面现在的
    const at = { note, doc };
    busy = true;
    saving = true;
    const outcome = await call<NoteEditResult>("note.edit", withProject({ note, base_version: editing.base, text: editing.text }));
    saving = false;
    // 收尾的几次读取做完之前一直算在忙，不让换到另一条
    await settleEdit(outcome, at);
    busy = false;
  }

  async function settleEdit(outcome: Outcome<NoteEditResult>, at: { note: string; doc: string }): Promise<void> {
    const ending = writeEnding(outcome);
    if (ending !== "done") {
      onStale?.();
      if (gone) {
        // 面板已经不在，报错没处显示
        pushNotice(t("note.edit.failed", { message: ending === "conflict" ? t("note.edit.conflict.short") : (outcome.error?.message ?? "") }));
        return;
      }
    }
    if (ending === "conflict") {
      conflict = true;
      error = null;
      return;
    }
    if (ending !== "done" || !outcome.data) {
      error = outcome.error ?? null;
      return;
    }
    const result = outcome.data;
    editing = null;
    error = null;
    if (result.unchanged) {
      pushNotice(t("note.edit.unchanged"), { sticky: false });
      return;
    }
    pushNotice(t("note.edit.saved"), { sticky: false });
    await Promise.all([loadHistory(), refreshStats()]);
    onEdited(result.document_id, at.note, at.doc);
  }

  /** 冲突之后重新载入：取最新的历史与当前版本的原文作为新的编辑起点；放弃刚才的草稿。 */
  async function reload(): Promise<void> {
    conflict = false;
    editing = null;
    await loadHistory();
    if (gone) {
      return;
    }
    if (current && current.document_id !== doc) {
      onEdited(current.document_id, note, doc);
    }
    await startEdit();
  }

  async function remove(): Promise<void> {
    const at = { note, doc };
    busy = true;
    const outcome = await call<DeleteResult>("note.delete", withProject({ note }));
    await settleDelete(outcome, at);
    busy = false;
  }

  async function settleDelete(outcome: Outcome<DeleteResult>, at: { note: string; doc: string }): Promise<void> {
    const ending = writeEnding(outcome);
    if (ending === "cancelled") {
      pushNotice(outcome.error?.message ?? "", { sticky: false });
      return;
    }
    if (ending !== "done" || !outcome.data) {
      error = outcome.error ?? null;
      onStale?.();
      if (gone) {
        pushNotice(t("note.delete.failed", { message: outcome.error?.message ?? "" }));
      }
      return;
    }
    pushNotice(t("note.deleted", { summary: deleteSummary(outcome.data) }), { sticky: true });
    await refreshStats();
    onDeleted(at.note, at.doc);
  }

  untrack(() => void loadHistory());
  $effect(() => onBusy?.(note, busy));
  $effect(() => onDraft?.(note, unsaved));
  onDestroy(() => {
    gone = true;
    onDraft?.(note, false);
    // 换到另一条或离开时，写到一半的改动不留：说一声，免得以为存上了。正在保存的等结果回来再说
    if (!saving && editing && editing.text !== editing.original) {
      pushNotice(t("note.edit.dropped"), { sticky: false });
    }
  });
</script>

<ErrorBox {error} />
{#if conflict}
  <div class="box warn">
    <div>{t("note.edit.conflict")}</div>
    <div class="row">
      <button type="button" class="sm" disabled={busy} onclick={reload}>{t("note.edit.reload")}</button>
    </div>
  </div>
{/if}

{#if editing}
  <div class="section-title">{t("note.edit.title")}</div>
  {#if origin || others > 0}
    <div class="muted small note-which">
      {#if origin}{t("note.origin.this")}<SafeText value={originSource(origin)} /> · {timeText(origin.recorded_at)} · {t("note.origin.version", { version: origin.version })}。{/if}{#if others > 0}{t("note.origin.others", { count: others })}。{/if}
    </div>
  {/if}
  <textarea class="note-edit" bind:value={editing.text} rows="12" spellcheck="false" aria-label={t("note.edit.title")}></textarea>
  <div class="row">
    <button type="button" class="sm primary" disabled={busy || conflict || editing.text === editing.original} onclick={save}>{t("note.edit.save")}</button>
    <button type="button" class="sm" disabled={busy} onclick={() => ((editing = null), (conflict = false))}>{t("note.edit.cancel")}</button>
  </div>
{:else}
  <div class="chip-row wrap">
    {#if available("note.edit") && available("note.show")}
      <button type="button" class="sm" disabled={busy || !current || projectArchived()} onclick={startEdit}><Icon name="note" size={14} /> {t("note.edit")}</button>
    {/if}
    {#if available("note.delete")}
      <button type="button" class="sm danger" disabled={busy || projectArchived()} onclick={remove}><Icon name="trash" size={14} /> {t("note.delete")}</button>
    {/if}
  </div>
{/if}

{#if viewing}
  <div class="section-title">
    {t("note.version.viewing", { time: hlcTime(viewing.info.created_hlc) })}
    <button type="button" class="link" onclick={() => (viewing = null)}>{t("note.version.close")}</button>
  </div>
  <div class="note-text"><SafeText value={viewing.text} mode="content" /></div>
  {#if viewing.truncated}<div class="muted">{t("note.version.truncated")}</div>{/if}
{/if}

{#if history}
  <div class="section-title">{t("note.history", { count: history.versions.length })}</div>
  {#each history.versions as version (version.version_id)}
    <div class="prov note-version" class:on={viewing?.info.version_id === version.version_id}>
      <div>
        <span class="tag">{t(version.state === "current" ? "note.version.current" : "note.version.old")}</span>
        {hlcTime(version.created_hlc)}
      </div>
      {#if available("note.show")}
        <button type="button" class="link" disabled={busy} onclick={() => view(version)}>{t("note.version.view")}</button>
      {/if}
    </div>
  {/each}
  {#if history.next_cursor}
    <button type="button" class="sm" onclick={() => loadHistory(history?.next_cursor)}>{t("note.history.more")}</button>
  {/if}
{/if}
