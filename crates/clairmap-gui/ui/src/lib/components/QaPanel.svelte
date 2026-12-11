<script lang="ts">
  // 问答面板（gui.md 第 6.18 节，Ctrl+J）：在任何页面从右侧打开，占检视器的位置；与问答页是同一份对话，“展开”转到问答页。
  // 打开时把当前看的资料、实体或关系作为“关于”，可去掉（选区的原文锚点等活证据入口有了再接）。
  // 不是模态：可以一边开着面板，一边点引用去阅读器核对。
  import { untrack } from "svelte";

  import { t } from "../i18n";
  import type { QaAbout } from "../qa";
  import { loadConversations, newConversation, openConversation, qa, toggleQaPanel } from "../qa-state.svelte";
  import { app, navigate, projectArchived } from "../state.svelte";
  import Icon from "./Icon.svelte";
  import QaChat from "./QaChat.svelte";
  import SafeText from "./SafeText.svelte";

  /** 当前页面上看的对象。 */
  function currentObject(): { value: QaAbout; text: string } | null {
    const route = app.route;
    if (route.page === "docs" && route.doc) {
      return { value: { type: "document", id: route.doc }, text: t("qa.about.document") };
    }
    if (route.page === "entities" && route.selected) {
      return route.selected.startsWith("rel_")
        ? { value: { type: "relation", id: route.selected }, text: t("qa.about.relation") }
        : { value: { type: "entity", id: route.selected }, text: t("qa.about.entity") };
    }
    return null;
  }

  let about = $state(untrack(currentObject));

  untrack(() => {
    void loadConversations().then(() => {
      if (qa.current === null && qa.conversations[0]) {
        void openConversation(qa.conversations[0].conversation_id);
      } else if (qa.current !== null && qa.turns.length === 0) {
        void openConversation(qa.current);
      }
    });
  });

  function expand(): void {
    toggleQaPanel(false);
    navigate({ page: "qa", ...(qa.current ? { conversation: qa.current } : {}) });
  }
</script>

<aside class="qa-panel" aria-label={t("qa.panel")}>
  <div class="ihead">
    <Icon name="spark" size={14} />
    <span class="ell qa-panel-title">{#if qa.conversation}<SafeText value={qa.conversation.title} />{:else}{t("nav.qa")}{/if}</span>
    <span class="spacer"></span>
    <button type="button" class="icon-button" title={t("qa.new")} disabled={projectArchived() || qa.live !== null} onclick={newConversation}><Icon name="plus" size={14} /></button>
    <button type="button" class="icon-button" title={t("qa.expand")} onclick={expand}><Icon name="out" size={14} /></button>
    <button type="button" class="icon-button" title={t("qa.panel.close")} onclick={() => toggleQaPanel(false)}><Icon name="close" size={14} /></button>
  </div>
  <QaChat compact {about} onClearAbout={() => (about = null)} />
</aside>
