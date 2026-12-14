<script lang="ts">
  // 检视器的“分类”一栏（gui.md 第 6.17 节）：资料的生效类别、敏感级别与标签，各带来源（人工 / 规则 / 模型）与依据。
  // 类别与级别的显示名取自核心的分类表（class.list）；自定义类别名、标签与依据都按不可信文字只经 SafeText。
  import { t, label } from "../i18n";
  import type { Classified, DocumentSummary } from "../commands";
  import type { ClassList } from "../navigation";
  import { classList } from "../navigation-state.svelte";
  import SafeText from "./SafeText.svelte";

  let { doc }: { doc: DocumentSummary } = $props();

  let classes = $state<ClassList | null>(null);
  void classList().then((list) => (classes = list));

  const categoryName = $derived(doc.category ? (classes?.categories.find((entry) => entry.id === doc.category?.value)?.name ?? doc.category.value) : null);
  const sensitivityName = $derived(
    doc.sensitivity ? (classes?.sensitivities.find((entry) => entry.id === doc.sensitivity?.value)?.name ?? doc.sensitivity.value) : null,
  );
  const tags = $derived(doc.tags ?? []);
</script>

{#snippet origin(item: Classified<string>)}
  <span class="tag">{label("classify.source", item.source)}</span>
  <!-- 人工设的值，依据只是发起的客户端（如 gui），不显示 -->
  {#if item.basis && item.source !== "human"}<span class="muted small"><SafeText value={item.basis} /></span>{/if}
{/snippet}

<div class="section-title">{t("classify.current")}</div>
<dl class="facts">
  <dt>{t("classify.category")}</dt>
  <dd>
    {#if doc.category && categoryName !== null}<SafeText value={categoryName} /> {@render origin(doc.category)}{:else}<span class="muted">{t("classify.none")}</span>{/if}
  </dd>
  <dt>{t("classify.sensitivity")}</dt>
  <dd>
    {#if doc.sensitivity && sensitivityName !== null}<SafeText value={sensitivityName} /> {@render origin(doc.sensitivity)}{:else}<span class="muted">{t("classify.none")}</span>{/if}
  </dd>
  <dt>{t("classify.tags")}</dt>
  <dd>
    {#each tags as item (item.value + item.source)}
      <div><SafeText value={item.value} /> {@render origin(item)}</div>
    {:else}
      <span class="muted">{t("classify.tags.none")}</span>
    {/each}
  </dd>
</dl>
