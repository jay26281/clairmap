<script lang="ts">
  // 导入面板（gui.md 第 6.4 节，ING-001、ING-006、ING-015）：待导入清单、来源、是否包含子文件夹与“更多选项”。
  // 拖入、点顶栏“导入”、Ctrl+O 都打开它；点“开始导入”后面板关闭，进度在活动中心，完成时提示计数并可把资料筛到这一批。
  // 选项都是 import 命令的参数（ARC-007），界面不另加。
  import { t } from "../i18n";
  import { pickPaths } from "../ipc";
  import { app, hasArg, projectArchived, stage, startImport } from "../state.svelte";
  import type { ClassList } from "../navigation";
  import { classList, navigationSource } from "../navigation-state.svelte";
  import Overlay from "./Overlay.svelte";
  import SafeText from "./SafeText.svelte";

  let recursive = $state(true);
  let source = $state("");
  let more = $state(false);
  let depth = $state("");
  let include = $state("");
  let exclude = $state("");
  let maxSize = $state("");
  let skipHidden = $state(false);
  let noOcr = $state(false);
  // 每次打开都是没勾的，不记住上次（D201）。
  const importTakesReadAs = hasArg("import", "read_as");
  let readAsTable = $state(false);
  // 按批次的人工类别与标签（gui.md 第 6.4、6.17 节，ING-017）：分类表来自核心，`import` 接受这两个参数时才传。
  const classifyOn = navigationSource() !== null;
  const importTakesClass = hasArg("import", "category");
  let classes = $state<ClassList | null>(null);
  if (classifyOn) {
    void classList().then((list) => (classes = list));
  }
  let category = $state("");
  let tagText = $state("");

  const archived = $derived(projectArchived());
  const depthValue = $derived(depth.trim() === "" ? null : Number(depth));
  const depthInvalid = $derived(depthValue !== null && !(Number.isInteger(depthValue) && depthValue >= 0));

  function patterns(text: string): string[] {
    return text
      .split(/[\n,]/)
      .map((part) => part.trim())
      .filter((part) => part !== "");
  }

  async function pick(kind: "files" | "folders"): Promise<void> {
    stage(await pickPaths(kind));
  }

  function remove(path: string): void {
    app.staged = app.staged.filter((entry) => entry !== path);
  }

  async function begin(): Promise<void> {
    await startImport({
      recursive,
      source,
      depth: depthInvalid ? null : depthValue,
      include: patterns(include),
      exclude: patterns(exclude),
      maxSize,
      skipHidden,
      noOcr,
      readAsTable,
      ...(importTakesClass && category !== "" ? { category } : {}),
      ...(importTakesClass ? { tags: [...new Set(tagText.split(/[,，、]/).map((tag) => tag.trim()).filter((tag) => tag !== ""))] } : {}),
    });
  }
</script>

<Overlay title={t("import.title")} wide>
  {#if archived}
    <div class="box warn">{t("action.blocked.archived")}</div>
  {/if}
  <div class="row">
    <button type="button" disabled={app.job !== null || archived} onclick={() => pick("files")}>{t("import.pick.files")}</button>
    <button type="button" disabled={app.job !== null || archived} onclick={() => pick("folders")}>{t("import.pick.folders")}</button>
    <span class="muted">{t("import.drop.hint")}</span>
  </div>

  {#if app.staged.length > 0}
    <h3>{t("import.staged", { count: app.staged.length })}</h3>
    <ul class="paths">
      {#each app.staged as path (path)}
        <li>
          <span class="path"><SafeText value={path} /></span>
          <button type="button" class="link" onclick={() => remove(path)}>{t("import.remove")}</button>
        </li>
      {/each}
    </ul>
  {/if}

  <div class="form">
    {#if classifyOn}
      <label>
        <span>{t("import.category")}</span>
        <select bind:value={category}>
          <option value="">{t("import.category.auto")}</option>
          {#each classes?.categories ?? [] as entry (entry.id)}
            <option value={entry.id}>{entry.name}</option>
          {/each}
        </select>
      </label>
      <label>
        <span>{t("import.tags")}</span>
        <input type="text" bind:value={tagText} maxlength="400" />
      </label>
      {#if !importTakesClass}<div class="muted small">{t("import.class.pending")}</div>{/if}
    {/if}
    <label>
      <span>{t("import.source")}</span>
      <input type="text" bind:value={source} maxlength="200" placeholder={t("import.source.placeholder")} />
    </label>
    <label class="inline">
      <input type="checkbox" bind:checked={recursive} />
      <span>{t("import.recursive")}</span>
    </label>
    {#if importTakesReadAs}
      <label class="inline">
        <input type="checkbox" bind:checked={readAsTable} />
        <span>{t("import.read.table")}</span>
      </label>
      <div class="muted small">{t("import.read.table.hint")}</div>
    {/if}
    <button type="button" class="link" onclick={() => (more = !more)}>{more ? t("import.more.hide") : t("import.more")}</button>
    {#if more}
      <label>
        <span>{t("import.depth")}</span>
        <input type="text" inputmode="numeric" bind:value={depth} placeholder={t("import.depth.placeholder")} />
        {#if depthInvalid}<span class="field-error">{t("import.depth.invalid")}</span>{/if}
      </label>
      <label>
        <span>{t("import.include")}</span>
        <input type="text" bind:value={include} placeholder={t("import.patterns.placeholder")} />
      </label>
      <label>
        <span>{t("import.exclude")}</span>
        <input type="text" bind:value={exclude} placeholder={t("import.patterns.placeholder")} />
      </label>
      <label>
        <span>{t("import.max.size")}</span>
        <input type="text" bind:value={maxSize} placeholder={t("import.max.size.placeholder")} />
      </label>
      <label class="inline">
        <input type="checkbox" bind:checked={skipHidden} />
        <span>{t("import.skip.hidden")}</span>
      </label>
      <label class="inline">
        <input type="checkbox" bind:checked={noOcr} />
        <span>{t("import.no.ocr")}</span>
      </label>
    {/if}
  </div>

  <div class="row end">
    {#if app.job}<span class="muted">{t("action.blocked.busy")}</span>{/if}
    <button
      type="button"
      class="primary"
      disabled={app.staged.length === 0 || app.job !== null || archived || depthInvalid}
      onclick={begin}
    >
      {t("import.start")}
    </button>
  </div>
</Overlay>
