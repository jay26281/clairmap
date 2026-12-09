<script lang="ts">
  // 导入（ING-001、ING-015）：选择或拖入文件与文件夹，填来源，导入并接着解析；完成后给出批次报告。
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import ParseSummaryView from "../lib/components/ParseSummaryView.svelte";
  import ProgressView from "../lib/components/ProgressView.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { bytesText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import { pickPaths } from "../lib/ipc";
  import { app, navigate, stage, startImport } from "../lib/state.svelte";

  let recursive = $state(true);
  let source = $state("");

  const report = $derived(app.lastImport?.data ?? null);
  const problems = $derived(
    report ? report.items.filter((item) => item.status === "failed" || item.status === "skipped") : [],
  );

  async function pick(kind: "files" | "folders"): Promise<void> {
    stage(await pickPaths(kind));
  }

  function remove(path: string): void {
    app.staged = app.staged.filter((entry) => entry !== path);
  }
</script>

<h1>{t("import.title")}</h1>

<div class="dropzone">
  <div>{t("import.drop.hint")}</div>
  <div class="row">
    <button type="button" disabled={app.job !== null} onclick={() => pick("files")}>{t("import.pick.files")}</button>
    <button type="button" disabled={app.job !== null} onclick={() => pick("folders")}>{t("import.pick.folders")}</button>
  </div>
</div>

{#if app.staged.length > 0}
  <h2>{t("import.staged", { count: app.staged.length })}</h2>
  <ul class="paths">
    {#each app.staged as path (path)}
      <li>
        <span class="path"><SafeText value={path} /></span>
        <button type="button" disabled={app.job !== null} onclick={() => remove(path)}>{t("import.remove")}</button>
      </li>
    {/each}
  </ul>
  <div class="form">
    <label class="inline">
      <input type="checkbox" bind:checked={recursive} />
      <span>{t("import.recursive")}</span>
    </label>
    <label>
      <span>{t("import.source")}</span>
      <input type="text" bind:value={source} maxlength="200" placeholder={t("import.source.placeholder")} />
    </label>
    <div>
      <button
        type="button"
        class="primary"
        disabled={app.job !== null}
        onclick={() => startImport({ recursive, source })}
      >
        {t("import.start")}
      </button>
    </div>
  </div>
{/if}

{#if app.job}
  <ProgressView job={app.job} />
{/if}

{#if app.lastImport}
  <ErrorBox error={app.lastImport.error} />
  {#if report}
    <h2>{t("import.report.title")}</h2>
    <div class="box">
      <div>
        {t("import.report.counts", {
          seen: report.counts.files_seen,
          imported: report.counts.imported,
          duplicate: report.counts.duplicate,
          failed: report.counts.failed,
          skipped: report.counts.skipped,
          bytes: bytesText(report.counts.bytes_new),
        })}
      </div>
      <div class="muted">
        {t("import.report.batch")} <code>{report.batch.batch_id}</code>
        {#if report.resumed}<span class="tag">{t("import.report.resumed")}</span>{/if}
      </div>
      {#if report.counts.dirs_not_recursive}
        <div class="warn">{t("import.report.not.recursive", { count: report.counts.dirs_not_recursive })}</div>
      {/if}
      {#if report.limits_hit && report.limits_hit.length > 0}
        <div class="warn">{t("import.report.limits")}</div>
      {/if}
      <div class="row">
        <button type="button" onclick={() => navigate({ page: "docs", batch: report.batch.batch_id })}>
          {t("import.report.docs")}
        </button>
        <button type="button" onclick={() => navigate({ page: "parse" })}>{t("import.report.parse")}</button>
      </div>
    </div>
    {#if report.parse}
      <ParseSummaryView parse={report.parse} />
    {/if}
    {#if problems.length > 0}
      <h2>{t("import.report.problems", { count: problems.length })}</h2>
      <table class="grid">
        <thead>
          <tr><th>{t("import.item.path")}</th><th>{t("import.item.status")}</th><th>{t("import.item.reason")}</th></tr>
        </thead>
        <tbody>
          {#each problems as item}
            <tr>
              <td class="path"><SafeText value={item.path} /></td>
              <td>{label("import.status", item.status)}</td>
              <td>{label("import.reason", item.reason)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if report.omitted}<div class="muted">{t("import.report.omitted", { count: report.omitted })}</div>{/if}
    {/if}
  {/if}
{/if}
