<script lang="ts">
  // 问答页（gui.md 第 6.18 节）：左侧本项目的对话列表（按最近变动，可改名、删除），右侧是对话。
  // 与问答面板（Ctrl+J）是同一份对话：状态在 lib/qa-state.svelte.ts。对话标题来自用户的题目，经 SafeText 显示。
  import { untrack } from "svelte";

  import Icon from "../lib/components/Icon.svelte";
  import QaChat from "../lib/components/QaChat.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { t } from "../lib/i18n";
  import { hlcTime } from "../lib/lifecycle";
  import { deleteConversation, loadConversations, newConversation, openConversation, qa, renameConversation, toggleQaPanel } from "../lib/qa-state.svelte";
  import { app, projectArchived } from "../lib/state.svelte";

  let renaming = $state<{ id: string; title: string } | null>(null);

  untrack(() => {
    // 页面打开时收起面板（同一份对话，不必两处都开）。
    toggleQaPanel(false);
    void loadConversations().then(() => {
      const wanted = app.route.page === "qa" ? app.route.conversation : undefined;
      const id = wanted ?? qa.current ?? qa.conversations[0]?.conversation_id ?? null;
      void openConversation(id);
    });
  });

  async function saveTitle(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (renaming) {
      const { id, title } = renaming;
      renaming = null;
      await renameConversation(id, title);
    }
  }
</script>

<div class="qa-page">
  <section class="qa-list" aria-label={t("qa.list")}>
    <div class="list-head">
      <h1>{t("nav.qa")}</h1>
      <span class="spacer"></span>
      <button type="button" class="sm" disabled={projectArchived() || qa.live !== null} onclick={newConversation}><Icon name="plus" size={14} /> {t("qa.new")}</button>
    </div>
    {#each qa.conversations as conversation (conversation.conversation_id)}
      <div class="qa-conv" class:on={qa.current === conversation.conversation_id}>
        {#if renaming?.id === conversation.conversation_id}
          <form class="row" onsubmit={saveTitle}>
            <input bind:value={renaming.title} aria-label={t("qa.rename")} maxlength="80" />
            <button type="submit" class="sm">{t("qa.rename.save")}</button>
          </form>
        {:else}
          <button type="button" class="qa-conv-open" onclick={() => openConversation(conversation.conversation_id)}>
            <span class="item-name ell"><SafeText value={conversation.title} /></span>
            <span class="muted small">{hlcTime(conversation.updated_hlc)} · {t("qa.turns", { count: conversation.turn_count })}</span>
          </button>
          {#if !projectArchived()}
            <button type="button" class="icon-button" title={t("qa.rename")} onclick={() => (renaming = { id: conversation.conversation_id, title: conversation.title })}><Icon name="note" size={14} /></button>
            <button type="button" class="icon-button" title={t("qa.delete")} disabled={qa.live?.conversation_id === conversation.conversation_id} onclick={() => deleteConversation(conversation.conversation_id)}><Icon name="trash" size={14} /></button>
          {/if}
        {/if}
      </div>
    {:else}
      {#if qa.listLoaded}<div class="empty">{t("qa.list.empty")}</div>{/if}
    {/each}
    {#if qa.listCursor}
      <button type="button" class="sm" onclick={() => loadConversations(true)}>{t("qa.list.more")}</button>
    {/if}
  </section>
  <section class="qa-main">
    {#if qa.conversation}
      <div class="dhead"><span class="dhead-title ell"><SafeText value={qa.conversation.title} /></span></div>
    {/if}
    <QaChat />
  </section>
</div>
