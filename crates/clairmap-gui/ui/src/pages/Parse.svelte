<script lang="ts">
  // 解析进度（ING-005、LOG-005）：队列里各状态的任务数、失败原因，以及正在进行的运行。
  import { onDestroy, onMount } from "svelte";

  import type { ParseStatus } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import ParseSummaryView from "../lib/components/ParseSummaryView.svelte";
  import ProgressView from "../lib/components/ProgressView.svelte";
  import { label, t } from "../lib/i18n";
  import { app, call, navigate, startParse, withProject } from "../lib/state.svelte";

  let status = $state<ParseStatus | null>(null);
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);
  let timer: ReturnType<typeof setInterval> | null = null;
  let loading = false;

  const pending = $derived(
    status
      ? status.tasks
          .filter((task) => task.state === "queued" || task.state === "running")
          .reduce((sum, task) => sum + task.count, 0)
      : 0,
  );

  async function refresh(): Promise<void> {
    if (loading) {
      return;
    }
    loading = true;
    const outcome = await call<ParseStatus>("parse.status", withProject({}));
    status = outcome.data ?? status;
    error = outcome.ok ? null : (outcome.error ?? null);
    loading = false;
  }

  async function runParse(): Promise<void> {
    await startParse();
    await refresh();
  }

  onMount(() => {
    void refresh();
    // 有长操作在进行时每两秒刷新一次队列计数。
    timer = setInterval(() => {
      if (app.job) {
        void refresh();
      }
    }, 2000);
  });

  onDestroy(() => {
    if (timer) {
      clearInterval(timer);
    }
  });

  // 项目切换后重新读取。
  $effect(() => {
    void app.currentId;
    void refresh();
  });
</script>

<h1>{t("parse.title")}</h1>
<ErrorBox {error} />

{#if app.job}
  <ProgressView job={app.job} />
{/if}

{#if status}
  <div class="row">
    <button type="button" onclick={refresh}>{t("parse.refresh")}</button>
    <button type="button" class="primary" disabled={app.job !== null || pending === 0} onclick={runParse}>
      {t("parse.run")}
    </button>
    {#if status.running && !app.job}<span class="tag">{t("parse.running.elsewhere")}</span>{/if}
  </div>
  <table class="grid narrow">
    <thead>
      <tr><th>{t("parse.state")}</th><th class="num">{t("parse.count")}</th></tr>
    </thead>
    <tbody>
      {#each status.tasks as task}
        <tr><td>{label("task", task.state)}</td><td class="num">{task.count}</td></tr>
      {:else}
        <tr><td colspan="2" class="muted">{t("parse.empty")}</td></tr>
      {/each}
    </tbody>
  </table>
  {#if status.held}<div class="warn">{t("parse.status.held", { count: status.held })}</div>{/if}
  {#if status.awaiting_credentials}
    <div class="warn">{t("parse.status.credentials", { count: status.awaiting_credentials })}</div>
  {/if}
  {#if status.failures.length > 0}
    <h2>{t("parse.failures")}</h2>
    <table class="grid narrow">
      <thead>
        <tr><th>{t("parse.reason")}</th><th class="num">{t("parse.count")}</th></tr>
      </thead>
      <tbody>
        {#each status.failures as failure}
          <tr><td>{label("reason", failure.reason)}</td><td class="num">{failure.count}</td></tr>
        {/each}
      </tbody>
    </table>
  {/if}
{/if}

{#if app.lastParse}
  <h2>{t("parse.last")}</h2>
  <ErrorBox error={app.lastParse.error} />
  {#if app.lastParse.data}
    <ParseSummaryView parse={app.lastParse.data} />
  {/if}
{/if}

<div class="row">
  <button type="button" onclick={() => navigate({ page: "docs" })}>{t("parse.to.docs")}</button>
</div>
