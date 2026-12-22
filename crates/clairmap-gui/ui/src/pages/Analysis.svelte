<script lang="ts">
  // 语义分析（G6，LLM-009）：本项目的模型任务队列，进度与剩余时间；暂停、恢复（接着处理）、取消一个或全部；
  // 项目的模型词表撤销与恢复收集。分析的入口在资料的检视器“语义分析”里（llm run --document）。
  import { onDestroy, untrack } from "svelte";

  import type { DocDetail, LlmConfigList, LlmJobView, LlmModelDictionaryChange, LlmModelDictionaryUnknownSources, LlmModelDictionaryUpgrade, LlmQueueReport } from "../lib/commands";
  import DictionarySourceNotice from "../lib/components/DictionarySourceNotice.svelte";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { timeText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import { etaText, pausedChunks, queueProgress } from "../lib/llm";
  import { DOCUMENT_TYPE } from "../lib/registry";
  import { app, available, call, callBackground, navigate, projectArchived, pushNotice, resumeAnalysis, startAnalysis, withProject } from "../lib/state.svelte";

  type Problem = { code: string; message: string; hint?: string } | null;

  let queue = $state<LlmQueueReport | null>(null);
  let models = $state<LlmConfigList | null>(null);
  let showAll = $state(false);
  let error = $state<Problem>(null);
  let busy = $state(false);
  let dictionary = $state<{ revoked: boolean; unchanged?: boolean } | null>(null);
  let dictionaryNotice = $state<LlmModelDictionaryUnknownSources>();
  let dictionaryUpgrade = $state<LlmModelDictionaryUpgrade>();
  let dictionaryRead = 0;
  let dictionaryApplied = 0;
  let names = $state<Record<string, string>>({});

  const archived = $derived(projectArchived());
  const progress = $derived(queue ? queueProgress(queue.jobs) : { active: 0, done: 0, total: 0 });
  const running = $derived(app.job?.kind === "llm");
  const OPEN = new Set(["queued", "running", "paused"]);

  /** `background`：定时刷新发的，不是用户发起的，不让闲置计时重新开始（负责人 2026-12-17 定）。 */
  async function load(background = false): Promise<void> {
    const outcome = await (background ? callBackground : call)<LlmQueueReport>("llm.queue", withProject({ all: showAll }));
    if (outcome.data) {
      queue = outcome.data;
      void loadNames(outcome.data.jobs, background);
    }
    if (!outcome.ok) {
      error = outcome.error ?? null;
    }
  }

  async function loadNames(jobs: LlmJobView[], background: boolean): Promise<void> {
    const wanted = [...new Set(jobs.map((job) => job.document_id))].filter((doc) => names[doc] === undefined).slice(0, 60);
    for (const doc of wanted) {
      names[doc] = "";
    }
    let next = 0;
    const worker = async (): Promise<void> => {
      while (next < wanted.length) {
        const doc = wanted[next];
        next += 1;
        if (doc === undefined) {
          continue;
        }
        const found = (await (background ? callBackground : call)<DocDetail>("doc.show", withProject({ document: doc }))).data?.document;
        names[doc] = found ? DOCUMENT_TYPE.name(found) || t("docs.note.untitled") : doc;
      }
    };
    await Promise.all(Array.from({ length: 4 }, worker));
  }

  async function control(name: "llm.queue-pause" | "llm.queue-cancel", params: object, done: string): Promise<void> {
    busy = true;
    const outcome = await call<LlmQueueReport>(name, withProject(params));
    busy = false;
    error = outcome.ok ? null : (outcome.error ?? null);
    if (outcome.data) {
      queue = { ...outcome.data, jobs: showAll ? outcome.data.jobs : outcome.data.jobs.filter((job) => OPEN.has(job.state)) };
      pushNotice(done, { sticky: false });
    }
    await load();
  }

  async function resume(): Promise<void> {
    const run = resumeAnalysis();
    // 处理队列是长操作：先刷新一次，让“已暂停”马上消失；结束后再刷新。
    setTimeout(() => void load(), 500);
    const outcome = await run;
    if (outcome && !outcome.ok) {
      error = outcome.error ?? null;
    }
    await load();
  }

  /**
   * 输入已变（如重新解析）、当前没有候选的资料（llm queue 的 stale_done）：只给入口，不自动重跑（ADR-0045 D155）。
   * 份数不带资料清单，所以入口是 llm run --all：核心跳过输入没变的已完成任务，没分析过的资料也会一起排队。
   */
  async function rerunStale(): Promise<void> {
    const run = startAnalysis({ all: true });
    setTimeout(() => void load(), 500);
    const outcome = await run;
    if (outcome && !outcome.ok) {
      error = outcome.error ?? null;
    }
    await load();
  }

  /** 取消可以重新入队，所以直接执行（核心也不要求确认）。 */
  async function cancelAll(): Promise<void> {
    await control("llm.queue-cancel", { all: true }, t("analysis.cancelled.all"));
  }

  async function loadDictionary(background = false): Promise<void> {
    if (!available("llm.dictionary-list")) {
      return;
    }
    const read = ++dictionaryRead;
    const outcome = await (background ? callBackground : call)<{ revoked: boolean; unknown_sources?: LlmModelDictionaryUnknownSources; upgrade?: LlmModelDictionaryUpgrade }>("llm.dictionary-list", withProject({}));
    if (read > dictionaryApplied && outcome.ok && outcome.data) {
      dictionaryApplied = read;
      const { revoked, unknown_sources, upgrade } = outcome.data;
      dictionaryNotice = unknown_sources;
      dictionaryUpgrade = upgrade;
      if (dictionary?.revoked !== revoked) {
        dictionary = { revoked };
      }
    }
  }

  async function undoDictionaryUpgrade(): Promise<void> {
    busy = true;
    const outcome = await call<{ restored: number }>("llm.dictionary-undo-upgrade", withProject({}));
    busy = false;
    if (outcome.error?.code === "DENIED") {
      pushNotice(outcome.error.message, { sticky: false });
      return;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    if (outcome.data) {
      dictionaryApplied = ++dictionaryRead;
      dictionaryUpgrade = undefined;
      pushNotice(t("analysis.dictionary.restoredUpgrade", { restored: outcome.data.restored }), { sticky: false });
      void loadDictionary();
    }
  }

  /** 撤销词表是破坏性命令：确认框由 Rust 一侧弹出；恢复收集直接执行。 */
  async function changeDictionary(resumeIt: boolean, unknownOnly = false): Promise<void> {
    busy = true;
    const outcome = await call<LlmModelDictionaryChange>(resumeIt ? "llm.dictionary-resume" : "llm.dictionary-revoke", withProject(unknownOnly ? { unknown_only: true } : {}));
    busy = false;
    if (outcome.error?.code === "DENIED") {
      pushNotice(outcome.error.message, { sticky: false });
      return;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    if (outcome.data) {
      const { revoked, changed, stopped_unknown, discarded_unknown } = outcome.data;
      dictionary = { revoked, unchanged: !changed && !unknownOnly };
      // 已完成的写入作废在它之前发出的词表读取，再发一次读取核对状态。
      dictionaryApplied = ++dictionaryRead;
      if (revoked || unknownOnly) {
        dictionaryNotice = undefined;
      }
      if (stopped_unknown !== undefined && discarded_unknown !== undefined) {
        pushNotice(t("analysis.dictionary.unknownStopped", { discarded: discarded_unknown, stopped: stopped_unknown }), { sticky: false });
      }
      void loadDictionary();
    }
  }

  // 一直刷新：有任务在跑或排着时每 3 秒，空闲时每 10 秒（命令行或别的窗口入队的任务也能看到）。
  let timer: ReturnType<typeof setInterval> | null = null;
  let period = 0;
  $effect(() => {
    const wanted = running || progress.active > 0 ? 3000 : 10000;
    untrack(() => {
      if (wanted !== period) {
        if (timer !== null) {
          clearInterval(timer);
        }
        period = wanted;
        timer = setInterval(() => {
          void load(true);
          void loadDictionary(true);
        }, wanted);
      }
    });
  });
  onDestroy(() => {
    if (timer !== null) {
      clearInterval(timer);
    }
  });

  void load();
  void loadDictionary();
  if (available("llm.config-list")) {
    void call<LlmConfigList>("llm.config-list", {}).then((outcome) => (models = outcome.data ?? null));
  }
</script>

<div class="panel-page">
  <header class="page-head">
    <div class="grow">
      <h1>{t("nav.analysis")}</h1>
      <div class="muted">{t("analysis.hint")}</div>
    </div>
  </header>
  <ErrorBox {error} />

  {#if models && models.configs.length === 0}
    <section class="card">
      <div>{t("overview.model.none")}</div>
      <div class="row"><button type="button" class="primary sm" onclick={() => navigate({ page: "settings", section: "models" })}>{t("overview.model.setup")}</button></div>
    </section>
  {/if}

  <section class="card">
    <div class="card-head">
      <h2>{t("analysis.queue")}</h2>
      <div class="row">
        {#if queue?.paused}<span class="tag warn-tag">{t("overview.model.paused")}</span>{/if}
        {#if running}<span class="tag">{t("analysis.running")}</span>{/if}
      </div>
    </div>
    {#if queue}
      <div>
        {#if progress.active > 0}
          {t("overview.model.queue", { jobs: progress.active, done: progress.done, total: progress.total })}{#if queue.eta_seconds} · {t("overview.model.eta", { eta: etaText(queue.eta_seconds) })}{/if}
        {:else}
          {t("overview.model.idle")}
        {/if}
      </div>
      {#if progress.total > 0}
        <div class="seg-bar"><i style:width="{(progress.done / progress.total) * 100}%" style:background="var(--accent)"></i></div>
      {/if}
      {#if queue.paused}
        <div class="muted small">{t("analysis.paused")}</div>
      {/if}
      {#if (queue.stale_done ?? 0) > 0}
        <div class="row">
          <span>{t("analysis.stale", { count: queue.stale_done ?? 0 })}</span>
          {#if available("llm.run")}
            <button type="button" class="sm" disabled={archived || app.job !== null} onclick={rerunStale}>{t("analysis.stale.rerun")}</button>
          {/if}
        </div>
        <div class="muted small">{t("analysis.stale.cost")}</div>
      {/if}
      <div class="row queue-actions">
        {#if available("llm.queue-resume")}
          <button type="button" class="primary sm" disabled={archived || app.job !== null || (!queue.paused && progress.active === 0)} onclick={resume}>
            <Icon name="play" size={14} /> {queue.paused ? t("analysis.resume") : t("analysis.process")}
          </button>
        {/if}
        {#if available("llm.queue-pause")}
          <button type="button" class="sm" disabled={archived || busy || queue.paused || progress.active === 0} onclick={() => control("llm.queue-pause", {}, t("analysis.paused"))}>
            <Icon name="pause" size={14} /> {t("analysis.pause")}
          </button>
        {/if}
        {#if available("llm.queue-cancel")}
          <button type="button" class="sm" disabled={archived || busy || progress.active === 0} onclick={cancelAll}>{t("analysis.cancel.all")}</button>
        {/if}
        <span class="spacer"></span>
        <label class="switch-row"><input type="checkbox" bind:checked={showAll} onchange={() => void load()} /> {t("analysis.show.all")}</label>
      </div>

      {#if queue.jobs.length > 0}
        <table class="tbl jobs">
          <thead>
            <tr>
              <th>{t("analysis.col.doc")}</th>
              <th>{t("analysis.col.task")}</th>
              <th>{t("analysis.col.state")}</th>
              <th>{t("analysis.col.progress")}</th>
              <th>{t("analysis.col.eta")}</th>
              <th>{t("analysis.col.config")}</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {#each queue.jobs as job (job.job_id)}
              <tr>
                <td>
                  <button type="button" class="link" onclick={() => navigate({ page: "docs", filters: {}, doc: job.document_id })}>
                    <SafeText value={names[job.document_id] || job.document_id.slice(0, 13)} />
                  </button>
                  <div class="muted small">{timeText(job.created_at)}{#if job.priority !== "normal"} · {label("llm.priority", job.priority)}{/if}</div>
                </td>
                <td>{label("llm.task", job.task)}</td>
                <td>
                  <span class={`tag state-${job.state}`}>{label("llm.state", job.state)}</span>
                  {#if job.error}<div class="muted small"><SafeText value={job.error} mode="content" /></div>{/if}
                </td>
                <td>
                  <!-- 暂停后回到排队的任务恢复时从第 0 块重做：不写裸的 N/M，免得恢复后看着像退回了 0/M -->
                  {#if pausedChunks(job) !== null}
                    {t("analysis.progress.paused", { done: job.chunks_done, total: job.chunks_total })}
                    <div class="muted small">{t("analysis.progress.redo")}</div>
                  {:else}
                    {job.chunks_done} / {job.chunks_total}
                  {/if}
                </td>
                <td class="muted">{OPEN.has(job.state) ? etaText(job.eta_seconds) : ""}</td>
                <td class="mono"><SafeText value={job.config} /></td>
                <td>
                  {#if OPEN.has(job.state) && available("llm.queue-cancel")}
                    <button type="button" class="sm" disabled={archived || busy} onclick={() => control("llm.queue-cancel", { job: job.job_id }, t("analysis.cancelled.one"))}>{t("analysis.cancel")}</button>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {:else}
        <div class="muted empty-note">{t(showAll ? "analysis.empty.all" : "analysis.empty")}</div>
      {/if}
    {/if}
  </section>

  {#if available("llm.dictionary-list") || available("llm.dictionary-revoke") || available("llm.dictionary-resume")}
    <section class="card">
      <div class="card-head"><h2>{t("analysis.dictionary")}</h2></div>
      <div class="muted">{t("analysis.dictionary.hint")}</div>
      <DictionarySourceNotice notice={dictionaryNotice} />
      {#if dictionaryUpgrade}
        <div class="box" role="status">
          {dictionaryUpgrade.message}
          {#if !dictionaryUpgrade.restorable}{dictionaryUpgrade.fix}{/if}
        </div>
      {/if}
      <div class="row queue-actions">
        {#if dictionaryUpgrade?.restorable && available("llm.dictionary-undo-upgrade")}
          <button type="button" class="sm" disabled={archived || busy} onclick={undoDictionaryUpgrade}>{t("analysis.dictionary.undoUpgrade")}</button>
        {/if}
        {#if available("llm.dictionary-revoke")}
          {#if dictionaryNotice}
            <button type="button" class="sm" disabled={archived || busy} onclick={() => changeDictionary(false, true)}>{t("analysis.dictionary.revokeUnknown")}</button>
          {/if}
          <button type="button" class="sm" disabled={archived || busy} onclick={() => changeDictionary(false)}>{t("analysis.dictionary.revoke")}</button>
        {/if}
        {#if available("llm.dictionary-resume")}
          <button type="button" class="sm" disabled={archived || busy} onclick={() => changeDictionary(true)}>{t("analysis.dictionary.resume")}</button>
        {/if}
      </div>
      {#if dictionary}
        <div class="box">
          {t(dictionary.revoked ? "analysis.dictionary.revoked" : "analysis.dictionary.collecting")}{#if dictionary.unchanged}{t("analysis.dictionary.unchanged")}{/if}
        </div>
      {/if}
    </section>
  {/if}
</div>
