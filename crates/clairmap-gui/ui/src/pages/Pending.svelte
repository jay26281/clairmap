<script lang="ts">
  // 待处理（gui.md 第 6.10 节，D127）：等人决定的事放在一处。G1 有三类：需要口令的加密文件、解析失败、暂缓的压缩包；
  // 类别由注册表登记（lib/registry.ts 的 PENDING），新类别不改这一页的结构。
  //
  // 口令（PRS-006、LLM-001）：安全输入框不回显、不自动填充、不进任何持久状态；提交时经 Rust 一侧直接交给核心
  // （run_command_with_password，只有命令清单里标着要口令的 password.add 接受），交出后立刻清空输入框。
  import type { DocList, ParseRun, ParseStatus, PasswordAddResult } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import ParseSummaryView from "../lib/components/ParseSummaryView.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { timeText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import { DOCUMENT_TYPE, visiblePending, type PendingCategory } from "../lib/registry";
  import {
    app,
    available,
    call,
    callWithPassword,
    manifestEntry,
    projectArchived,
    pushActivity,
    refreshStats,
    startParse,
    withProject,
  } from "../lib/state.svelte";

  type Category = PendingCategory["id"];

  let docs = $state<Record<Category, DocList | null>>({ password: null, failed: null, held: null });
  let status = $state<ParseStatus | null>(null);
  let later = $state<Set<Category>>(new Set());
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);
  let busy = $state(false);

  let passwordInput = $state<HTMLInputElement | null>(null);
  let passwordFilled = $state(false);
  let passwordResult = $state<PasswordAddResult | null>(null);
  let lastRun = $state<ParseRun | null>(null);

  const categories = $derived(visiblePending());
  const counts = $derived(app.stats?.attention ?? null);
  const archived = $derived(projectArchived());
  const passwordReady = $derived(manifestEntry("password.add")?.password_input === true);
  const shown = $derived(
    categories.filter((category) => counts && category.count(counts) > 0 && !later.has(category.id)),
  );
  const postponed = $derived(
    categories.filter((category) => counts && category.count(counts) > 0 && later.has(category.id)),
  );

  async function load(): Promise<void> {
    await refreshStats();
    if (available("parse.status")) {
      status = (await call<ParseStatus>("parse.status", withProject({}))).data ?? null;
    }
    for (const category of categories) {
      const outcome = await call<DocList>("doc.list", withProject({ status: [category.status], limit: 50 }));
      docs[category.id] = outcome.data ?? null;
    }
  }

  /** 交出口令：读出输入框的值、立刻清空，只经 callWithPassword 这一次调用交给 Rust 一侧。 */
  async function submitPassword(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const input = passwordInput;
    if (!input || input.value === "" || busy) {
      return;
    }
    const secret = input.value;
    input.value = "";
    passwordFilled = false;
    busy = true;
    const outcome = await callWithPassword<PasswordAddResult>("password.add", withProject({}), secret);
    busy = false;
    error = outcome.ok ? null : (outcome.error ?? null);
    passwordResult = outcome.data ?? null;
    if (outcome.data) {
      pushActivity({
        kind: "password",
        ok: outcome.ok,
        text: t("pending.password.done", { requeued: outcome.data.requeued }),
      });
    }
    await load();
  }

  async function runParse(params: object): Promise<void> {
    busy = true;
    const outcome = await startParse(params);
    busy = false;
    if (outcome) {
      error = outcome.ok ? null : (outcome.error ?? null);
      lastRun = outcome.data ?? null;
    }
    await load();
  }

  function postpone(id: Category): void {
    later = new Set([...later, id]);
  }

  function restore(): void {
    later = new Set();
  }

  void load();
</script>

<div class="panel-page">
  <h1>{t("nav.pending")}</h1>
  <ErrorBox {error} />
  {#if archived}<div class="box warn">{t("action.blocked.archived")}</div>{/if}

  {#if counts && shown.length === 0 && postponed.length === 0}
    <div class="empty">{t("pending.none")}</div>
  {/if}

  {#each shown as category (category.id)}
    <section class="card">
      <div class="card-head">
        <h2>{t(category.title)} <span class="badge">{counts ? category.count(counts) : 0}</span></h2>
        <button type="button" class="link" onclick={() => postpone(category.id)}>{t("pending.later")}</button>
      </div>
      <div class="muted">{t(category.hint)}</div>

      {#if category.id === "password"}
        {#if passwordReady}
          <form class="row password-form" onsubmit={submitPassword} autocomplete="off">
            <input
              bind:this={passwordInput}
              type="password"
              autocomplete="new-password"
              spellcheck="false"
              aria-label={t("pending.password.input")}
              placeholder={t("pending.password.input")}
              oninput={(event) => (passwordFilled = event.currentTarget.value !== "")}
            />
            <button type="submit" class="primary" disabled={busy || archived || !passwordFilled}>{t("pending.password.submit")}</button>
          </form>
          <div class="muted">{t("pending.password.note")}</div>
        {/if}
        {#if passwordResult}
          <div class="box">{t("pending.password.done", { requeued: passwordResult.requeued })}</div>
          {#if passwordResult.parse}<ParseSummaryView parse={passwordResult.parse} />{/if}
        {/if}
      {:else if category.id === "failed"}
        {#if status && status.failures.length > 0}
          <div class="reasons">
            {#each status.failures as failure}
              <span class="tag">{label("reason", failure.reason)} {failure.count}</span>
            {/each}
          </div>
        {/if}
        <div class="row">
          <button type="button" class="primary" disabled={busy || archived || app.job !== null} onclick={() => runParse({ retry_failed: true })}>
            {t("pending.failed.retry")}
          </button>
        </div>
      {:else if category.id === "held"}
        <div class="row">
          <button type="button" class="primary" disabled={busy || archived || app.job !== null} onclick={() => runParse({ resume_held: true })}>
            {t("pending.held.resume")}
          </button>
        </div>
      {/if}

      {#if docs[category.id]}
        {@const list = docs[category.id]}
        <div class="rows">
          {#each list?.documents ?? [] as doc (doc.document_id)}
            <div class="list-row">
              <button type="button" class="link" onclick={() => DOCUMENT_TYPE.open(doc)}>
                <SafeText value={DOCUMENT_TYPE.name(doc) || t("docs.note.untitled")} />
              </button>
              <span class="muted"><SafeText value={timeText(doc.created_at)} /></span>
              {#if category.id === "held"}
                <button type="button" disabled={busy || archived || app.job !== null} onclick={() => runParse({ resume_held: true, document: doc.document_id })}>
                  {t("pending.held.resume.one")}
                </button>
              {/if}
            </div>
          {/each}
          {#if list && list.page.total > list.documents.length}
            <div class="muted">{t("pending.more", { count: list.page.total - list.documents.length })}</div>
          {/if}
        </div>
      {/if}
    </section>
  {/each}

  {#if lastRun}<ParseSummaryView parse={lastRun} />{/if}

  {#if postponed.length > 0}
    <div class="muted">
      {t("pending.postponed", { count: postponed.length })}
      <button type="button" class="link" onclick={restore}>{t("pending.show.all")}</button>
    </div>
  {/if}
</div>
