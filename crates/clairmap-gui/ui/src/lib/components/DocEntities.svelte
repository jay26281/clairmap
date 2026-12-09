<script lang="ts">
  // 检视器的“本文的实体”与“命中的规则”（gui.md 第 6.5 节）：按实体类型分组列出本文的提及，点一个值在阅读器里高亮它的全部位置，
  // 再点跳到下一处；规则按命中数列出，点一条高亮它的命中，旁边可以去规则页看这条规则。
  // 值来自资料，一律经 SafeText；遮挡模式开着时核心给的凭据类原文已是占位。
  import { label, t } from "../i18n";
  import { displayValue, groupBy } from "../mention-marks";
  import { clearFocus, LIST_CAP, LOCATE_CAP, mentions, setFocus, type Focus } from "../mentions.svelte";
  import { available, categoryOrder, entityType, navigate } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  let { onExtract, extractBusy = false }: { onExtract?: () => void; extractBusy?: boolean } = $props();

  /** 默认每类先列这么多个值，其余点“更多”。 */
  const SHOWN = 8;
  let expanded = $state<Record<string, boolean>>({});

  // 按大类分组（本体规范 2.2 的行序），大类里按类型、类型里按值，多的在前。
  const byCategory = $derived(
    groupBy(mentions.rows, (row) => entityType(row.type).category)
      .sort((a, b) => categoryOrder(a.key) - categoryOrder(b.key))
      .map((category) => ({
        category: category.key,
        types: groupBy(category.items, (row) => row.type).map((group) => ({
          type: group.key,
          count: group.items.length,
          values: groupBy(group.items, displayValue).map((entry) => ({ value: entry.key, count: entry.items.length })),
        })),
      })),
  );
  const byRule = $derived(groupBy(mentions.rows.filter((row) => row.rule), (row) => row.rule ?? ""));
  const locatedCount = $derived(Object.keys(mentions.located).length);
  // 在阅读器里点中的那一处提及
  const picked = $derived(
    mentions.focus?.kind === "mention" ? mentions.rows.find((row) => row.id === (mentions.focus as { id: string }).id) : undefined,
  );
  const pickedLoc = $derived(picked ? mentions.located[picked.id] : undefined);

  function active(focus: Focus): boolean {
    return mentions.focus !== null && JSON.stringify(mentions.focus) === JSON.stringify(focus);
  }

  /** 秘密值（本体里可作秘密的类型）用等宽字体（第 8.2 节）。 */
  function secret(type: string): boolean {
    return entityType(type).secret;
  }
</script>

{#if picked}
  <div class="ent-picked">
    <div class="card-head">
      <strong>{entityType(picked.type).name}</strong>
      <button type="button" class="link" onclick={clearFocus}>{t("entities.picked.clear")}</button>
    </div>
    <div class:mono={secret(picked.type)}><SafeText value={picked.raw} mode="content" /></div>
    {#if picked.normalized && picked.normalized !== picked.raw}
      <div class="muted">{t("entities.normalized")} <SafeText value={picked.normalized} mode="content" /></div>
    {/if}
    <div class="meta-row">
      <span class="muted">{t("entities.confidence", { value: Math.round(picked.confidence * 100) })}</span>
      {#each picked.flags ?? [] as flag}<span class="tag">{label("mention.flag", flag)}</span>{/each}
      {#if picked.rule}<span class="muted"><SafeText value={picked.rule} /></span>{/if}
    </div>
    {#each pickedLoc?.attributes ?? [] as attribute}
      <div class="muted"><SafeText value={`${attribute.name} = ${attribute.value}`} /></div>
    {/each}
  </div>
{/if}

<h3>{t("entities.title", { count: mentions.rows.length })}</h3>
{#if mentions.loading}
  <div class="muted">{t("app.loading")}</div>
{:else if mentions.rows.length === 0}
  <div class="muted">{t("entities.none")}</div>
{:else}
  {#if mentions.truncated}<div class="muted">{t("entities.truncated", { count: LIST_CAP })}</div>{/if}
  {#if mentions.masked}<div class="muted">{t("entities.masked")}</div>{/if}
  {#each byCategory as category (category.category)}
  {#if category.category !== ""}<div class="ent-category muted">{category.category}</div>{/if}
  {#each category.types as group (group.type)}
    <div class="ent-group">
      <button
        type="button"
        class="ent-type"
        class:active={active({ kind: "type", type: group.type })}
        onclick={() => setFocus({ kind: "type", type: group.type })}
      >
        <span>{entityType(group.type).name}</span><span class="badge">{group.count}</span>
      </button>
      {#each expanded[group.type] ? group.values : group.values.slice(0, SHOWN) as entry (entry.value)}
        <button
          type="button"
          class="ent-value"
          class:active={active({ kind: "value", type: group.type, value: entry.value })}
          class:mono={secret(group.type)}
          title={t("entities.value.title")}
          onclick={() => setFocus({ kind: "value", type: group.type, value: entry.value })}
        >
          <span class="ent-text"><SafeText value={entry.value} mode="content" /></span>
          {#if entry.count > 1}<span class="muted">×{entry.count}</span>{/if}
        </button>
      {/each}
      {#if group.values.length > SHOWN && !expanded[group.type]}
        <button type="button" class="link" onclick={() => (expanded[group.type] = true)}>
          {t("entities.more", { count: group.values.length - SHOWN })}
        </button>
      {/if}
    </div>
  {/each}
  {/each}
  {#if mentions.locating}
    <div class="muted">{t("entities.locating", { done: locatedCount, total: Math.min(mentions.rows.length, LOCATE_CAP) })}</div>
  {:else if mentions.rows.length > LOCATE_CAP}
    <div class="muted">{t("entities.locate.capped", { count: LOCATE_CAP })}</div>
  {/if}
{/if}

{#if byRule.length > 0}
  <h3>{t("entities.rules", { count: byRule.length })}</h3>
  {#each byRule as group (group.key)}
    <div class="ent-rule">
      <button
        type="button"
        class="ent-value"
        class:active={active({ kind: "rule", rule: group.key })}
        onclick={() => setFocus({ kind: "rule", rule: group.key })}
      >
        <span class="ent-text"><SafeText value={group.key} /></span><span class="muted">×{group.items.length}</span>
      </button>
      {#if available("rule.show")}
        <button
          type="button"
          class="link"
          title={t("entities.rule.open")}
          onclick={() => navigate({ page: "settings", section: "rules", target: group.key })}
        >
          {t("entities.rule.open.short")}
        </button>
      {/if}
    </div>
  {/each}
{/if}

{#if onExtract && available("extract.run")}
  <div class="column">
    <button type="button" disabled={extractBusy} onclick={onExtract}>{t("entities.extract")}</button>
  </div>
{/if}
