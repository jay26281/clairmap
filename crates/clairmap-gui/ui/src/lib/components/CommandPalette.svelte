<script lang="ts">
  // 命令框（Ctrl+K，gui.md 第 7.1、7.7 节）：查找页面、动作与资料。条目由动作注册表生成；资料按名称经 doc.list 查找。
  // 只出现核心有对应命令的动作（能力发现）；不可用的动作（如归档项目里的导入）保留并说明原因。
  import { onMount } from "svelte";

  import type { DocList } from "../commands";
  import { t } from "../i18n";
  import { DOCUMENT_TYPE, visibleActions, type ActionDef } from "../registry";
  import { askWith, qaReady } from "../qa-state.svelte";
  import { available, call, closeOverlay, navigate, projectArchived, withProject } from "../state.svelte";
  import Icon from "./Icon.svelte";
  import Overlay from "./Overlay.svelte";
  import SafeText from "./SafeText.svelte";

  let query = $state("");
  let selected = $state(0);
  let docs = $state<DocList["documents"]>([]);
  let input = $state<HTMLInputElement | null>(null);
  let blockedText = $state("");
  let timer: ReturnType<typeof setTimeout> | null = null;

  onMount(() => input?.focus());

  const actions = $derived.by(() => {
    const needle = query.trim().toLowerCase();
    return visibleActions().filter(
      (action) => action.id !== "palette" && (needle === "" || t(action.title).toLowerCase().includes(needle)),
    );
  });

  type Entry =
    | { kind: "action"; action: ActionDef }
    | { kind: "search"; query: string }
    | { kind: "entity"; query: string }
    | { kind: "ask"; query: string }
    | { kind: "doc"; doc: DocList["documents"][number] };
  // “在资料里检索”（第 6.6 节，G3）：有输入、核心有检索命令时出现；没有匹配的动作时排第一，回车直接检索。
  const searchEntry = $derived<Entry[]>(
    query.trim() !== "" && available("search.text") ? [{ kind: "search", query: query.trim() }] : [],
  );
  // “在实体里找”（试用评测第 4 节第 5 条）：有输入、核心有实体命令时出现，打开实体页并按值找。
  const entityEntry = $derived<Entry[]>(query.trim() !== "" && available("entity.list") ? [{ kind: "entity", query: query.trim() }] : []);
  // “问模型：……”（第 6.18 节）：有输入、问答可用、项目没归档时出现，选了就把这句放进问答的输入框。
  const askEntry = $derived<Entry[]>(query.trim() !== "" && qaReady() && !projectArchived() ? [{ kind: "ask", query: query.trim() }] : []);
  const entries = $derived<Entry[]>([
    ...actions.map((action) => ({ kind: "action" as const, action })),
    ...searchEntry,
    ...entityEntry,
    ...askEntry,
    ...docs.map((doc) => ({ kind: "doc" as const, doc })),
  ]);

  $effect(() => {
    const needle = query.trim();
    selected = 0;
    if (timer) {
      clearTimeout(timer);
    }
    if (needle === "" || !available("doc.list")) {
      docs = [];
      return;
    }
    timer = setTimeout(async () => {
      const outcome = await call<DocList>("doc.list", withProject({ name: needle, limit: 8 }));
      if (query.trim() === needle) {
        docs = outcome.data?.documents ?? [];
      }
    }, 200);
  });

  function choose(entry: Entry): void {
    if (entry.kind === "doc") {
      closeOverlay();
      DOCUMENT_TYPE.open(entry.doc);
      return;
    }
    if (entry.kind === "search") {
      navigate({ page: "search", query: entry.query });
      return;
    }
    if (entry.kind === "entity") {
      navigate({ page: "entities", view: "entities", q: entry.query });
      return;
    }
    if (entry.kind === "ask") {
      closeOverlay();
      askWith({ question: entry.query });
      return;
    }
    const reason = entry.action.blocked?.();
    if (reason) {
      blockedText = t(reason);
      return;
    }
    closeOverlay();
    void entry.action.run();
  }

  function onKeydown(event: KeyboardEvent): void {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      selected = Math.min(selected + 1, entries.length - 1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      selected = Math.max(selected - 1, 0);
    } else if (event.key === "Enter") {
      const entry = entries[selected];
      if (entry) {
        event.preventDefault();
        choose(entry);
      }
    }
  }
</script>

<Overlay title={t("palette.title")}>
  <input bind:this={input} type="search" class="wide-input" bind:value={query} placeholder={t("palette.placeholder")} onkeydown={onKeydown} />
  {#if blockedText}<div class="box warn">{blockedText}</div>{/if}
  <div class="pick-list">
    {#each entries as entry, index}
      <button type="button" class="pick-item" class:active={index === selected} onclick={() => choose(entry)}>
        {#if entry.kind === "action"}
          {#if entry.action.icon}<Icon name={entry.action.icon} size={16} />{/if}
          <span>{t(entry.action.title)}</span>
          {#if entry.action.shortcut}<kbd>{entry.action.shortcut}</kbd>{/if}
        {:else if entry.kind === "search"}
          <Icon name="search" size={16} />
          <span>{t("palette.search")}</span>
          <SafeText value={entry.query} />
        {:else if entry.kind === "entity"}
          <Icon name="user" size={16} />
          <span>{t("palette.entity")}</span>
          <SafeText value={entry.query} />
        {:else if entry.kind === "ask"}
          <Icon name="spark" size={16} />
          <span>{t("palette.ask")}</span>
          <SafeText value={entry.query} />
        {:else}
          <Icon name="docs" size={16} />
          <SafeText value={DOCUMENT_TYPE.name(entry.doc) || t("docs.note.untitled")} />
          <span class="muted">{t("palette.doc")}</span>
        {/if}
      </button>
    {:else}
      <div class="muted">{t("palette.empty")}</div>
    {/each}
  </div>
</Overlay>
