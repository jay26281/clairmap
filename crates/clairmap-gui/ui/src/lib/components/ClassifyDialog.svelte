<script lang="ts">
  // 设置分类（gui.md 第 6.17 节“在哪里设”，doc.classify）：单份或多份资料的类别、敏感级别与人工标签。只改人工的值，规则与模型的判断不受影响；
  // 人工设的值不被重新分类覆盖。类别与级别取自核心的分类表（class.list），不写死。标签是用户写的文字。
  import { t } from "../i18n";
  import type { ClassList, DocClassifyParams, Sensitivity } from "../navigation";
  import { classList, navigationSource } from "../navigation-state.svelte";
  import { classifyTarget, closeOverlay, projectArchived, pushNotice } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import Overlay from "./Overlay.svelte";
  import SafeText from "./SafeText.svelte";
  import type { Failure } from "../graph-source";

  const source = navigationSource();
  const documents = classifyTarget.documents;

  let classes = $state<ClassList | null>(null);
  void classList().then((list) => (classes = list));

  /** "" 不改；"-" 清除人工设的值；其余是分类表里的 ID。 */
  let category = $state("");
  let sensitivity = $state("");
  let addTags = $state("");
  let removeTags = $state("");
  let busy = $state(false);
  let error = $state<Failure>(null);

  /** 用逗号、顿号或换行分开的标签：去首尾空白、去重，丢掉空的。 */
  function splitTags(text: string): string[] {
    return [...new Set(text.split(/[,，、\n]/).map((tag) => tag.trim()).filter((tag) => tag !== ""))];
  }

  const params = $derived.by((): DocClassifyParams => {
    const tag = splitTags(addTags);
    const untag = splitTags(removeTags);
    return {
      documents,
      ...(category === "-" ? { clear_category: true } : category !== "" ? { category } : {}),
      ...(sensitivity === "-" ? { clear_sensitivity: true } : sensitivity !== "" ? { sensitivity: sensitivity as Sensitivity } : {}),
      ...(tag.length > 0 ? { tag } : {}),
      ...(untag.length > 0 ? { untag } : {}),
    };
  });
  const changes = $derived(Object.keys(params).length > 1);
  const tooLong = $derived(splitTags(addTags).some((tag) => [...tag].length > 64));

  async function save(): Promise<void> {
    if (!source || busy || !changes || tooLong) {
      return;
    }
    busy = true;
    const outcome = await source.classify(params);
    busy = false;
    error = outcome.ok ? null : (outcome.error ?? null);
    if (outcome.data) {
      pushNotice(t("classify.done", { count: outcome.data.documents }));
      classifyTarget.done += 1;
      closeOverlay();
    }
  }
</script>

<Overlay title={documents.length > 1 ? t("classify.title.many", { count: documents.length }) : t("classify.title")}>
  {#if !source}
    <div class="muted">{t("classify.pending.core")}</div>
  {:else}
    <div class="form-grid">
      <label for="classify-category">{t("classify.category")}</label>
      <select id="classify-category" bind:value={category}>
        <option value="">{t("classify.keep")}</option>
        <option value="-">{t("classify.clear.category")}</option>
        {#each classes?.categories ?? [] as entry (entry.id)}
          <option value={entry.id}>{entry.name}</option>
        {/each}
      </select>
      <label for="classify-sensitivity">{t("classify.sensitivity")}</label>
      <select id="classify-sensitivity" bind:value={sensitivity}>
        <option value="">{t("classify.keep")}</option>
        <option value="-">{t("classify.clear.sensitivity")}</option>
        {#each classes?.sensitivities ?? [] as entry (entry.id)}
          <option value={entry.id}>{entry.name}</option>
        {/each}
      </select>
      <label for="classify-tag">{t("classify.tag.add")}</label>
      <input id="classify-tag" bind:value={addTags} placeholder={t("classify.tag.placeholder")} />
      <label for="classify-untag">{t("classify.tag.remove")}</label>
      <input id="classify-untag" bind:value={removeTags} placeholder={t("classify.tag.placeholder")} />
    </div>
    {#if splitTags(addTags).length > 0}
      <div class="muted small">{t("classify.tag.preview")} {#each splitTags(addTags) as tag (tag)}<span class="tag"><SafeText value={tag} /></span> {/each}</div>
    {/if}
    {#if tooLong}<div class="box warn">{t("classify.tag.long")}</div>{/if}
    <div class="muted small">{t("classify.hint")}</div>
    <ErrorBox {error} />
    <div class="row">
      <span class="spacer"></span>
      <button type="button" onclick={closeOverlay}>{t("classify.cancel")}</button>
      <button type="button" class="primary" disabled={!changes || busy || tooLong || projectArchived()} onclick={save}>{t("classify.save")}</button>
    </div>
  {/if}
</Overlay>
