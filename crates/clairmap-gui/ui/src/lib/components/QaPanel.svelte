<script lang="ts">
  // 问答面板（gui.md 第 6.18 节，Ctrl+J）：在任何页面从右侧打开，占检视器的位置；与问答页是同一份对话，“展开”转到问答页。
  // 打开时把当前看的资料、实体或关系作为“关于”，可去掉（选区的原文锚点等活证据入口有了再接）。
  // 不是模态：可以一边开着面板，一边点引用去阅读器核对。
  import { untrack } from "svelte";

  import type { DocDetail, EntityShow, RelationShow } from "../commands";
  import { label, t } from "../i18n";
  import { shortName, type QaAbout } from "../qa";
  import { DOCUMENT_TYPE } from "../registry";
  import { loadConversations, newConversation, openConversation, qa, toggleQaPanel } from "../qa-state.svelte";
  import { app, available, call, entityType, navigate, projectArchived, withProject } from "../state.svelte";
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

  let about = $state(untrack(() => (qa.pendingAbout ? $state.snapshot(qa.pendingAbout) : currentObject())));
  /**
   * 从别处带着“关于”来问（选区问模型、问这份资料）：缺省开新会话，不接在上一个会话后面（试用评测第 4 节第 8 条）；
   * 记下上一个会话，给一个“接在上一个会话后”的按钮。
   */
  const startedFresh = untrack(() => qa.pendingAbout !== null);
  let previous = $state<string | null>(null);
  async function freshFor(): Promise<void> {
    if (qa.live !== null) {
      return;
    }
    previous = qa.current ?? qa.conversations[0]?.conversation_id ?? null;
    await newConversation();
  }
  async function continuePrevious(): Promise<void> {
    const id = previous;
    previous = null;
    if (id) {
      await openConversation(id);
    }
  }

  /**
   * “关于”写上对象的名字（资料名或文件名、实体的类型与值、关系的类型），截断到 24 个字，经 SafeText 显示。
   * 取不到时保留“当前资料”这类通用说法。名字来自资料，只作文本。
   */
  async function nameOf(value: QaAbout): Promise<string | null> {
    if (value.type === "document" && available("doc.show")) {
      const shown = await call<DocDetail>("doc.show", withProject({ document: value.id }));
      const doc = shown.data?.document;
      return doc ? t("qa.about.named.document", { name: shortName(DOCUMENT_TYPE.name(doc) || t("docs.note.untitled")) }) : null;
    }
    if (value.type === "entity" && available("entity.show")) {
      const shown = await call<EntityShow>("entity.show", withProject({ id: value.id, limit: 1 }));
      const entity = shown.data?.entity;
      return entity ? `${entityType(entity.type).name}：${shortName(entity.label)}` : null;
    }
    if (value.type === "relation" && available("relation.show")) {
      const shown = await call<RelationShow>("relation.show", withProject({ id: value.id, limit: 1 }));
      const relation = shown.data?.relation;
      return relation ? t("qa.about.named.relation", { name: label("relation.type", relation.type) }) : null;
    }
    return null;
  }

  function keyOf(value: QaAbout): string {
    return value.type === "source_location" || value.type === "source_locations" ? "" : `${value.type}:${value.id}`;
  }

  /** 换上对象的名字（等名字期间换了“关于”或去掉了就不改）。 */
  function name(start: { value: QaAbout; text: string }): void {
    void nameOf(start.value).then((found) => {
      if (found && about && keyOf(about.value) === keyOf(start.value)) {
        about = { value: start.value, text: found };
      }
    });
  }

  untrack(() => {
    qa.pendingAbout = null;
    if (about) {
      name(about);
    }
  });

  // 面板已经开着时又从别处点了“问这份资料”“问模型”：换成新的“关于”。
  $effect(() => {
    const pending = qa.pendingAbout ? $state.snapshot(qa.pendingAbout) : null;
    if (pending) {
      untrack(() => {
        qa.pendingAbout = null;
        about = pending;
        name(pending);
        void freshFor();
      });
    }
  });

  untrack(() => {
    void loadConversations().then(() => {
      if (startedFresh) {
        void freshFor();
        return;
      }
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
  {#if previous !== null && qa.current === null && qa.live === null}
    <div class="qa-fresh muted small">
      <span>{t("qa.fresh")}</span>
      <button type="button" class="link" onclick={continuePrevious}>{t("qa.fresh.continue")}</button>
    </div>
  {/if}
  <QaChat compact {about} onClearAbout={() => (about = null)} />
</aside>
