<script lang="ts">
  // 审计（gui.md 第 6.15 节，LOG-002、LOG-007）：列表—详情页型。筛选与 log query 一一对应（范围、动作、入口、结果、时间）；
  // 选中一条在右边看全部字段；“校验审计链”逐条列出每条链的结论与第一处断点。
  // 事件里只有计数、ID、枚举与哈希；对象与补充信息仍按不可信文本显示。
  import type { LogEntry, LogQueryResult, LogVerifyReport } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Pager from "../lib/components/Pager.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { localInputToRfc3339, timeText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import { available, call, withProject } from "../lib/state.svelte";

  const LIMIT = 50;
  const VIAS = ["cli", "gui", "mcp", "watch", "plugin", "sync", "api"] as const;
  const OUTCOMES = ["success", "failure", "denied"] as const;

  let scope = $state<"project" | "global" | "all">("project");
  let actions = $state("");
  let via = $state("");
  let outcomeFilter = $state("");
  let since = $state("");
  let until = $state("");
  let oldestFirst = $state(false);

  let offset = $state(0);
  let result = $state<LogQueryResult | null>(null);
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);
  let loading = $state(false);

  async function load(next: number): Promise<void> {
    loading = true;
    const action = actions
      .split(/[\s,，]+/)
      .map((name) => name.trim())
      .filter((name) => name !== "");
    const from = localInputToRfc3339(since);
    const to = localInputToRfc3339(until);
    const params = {
      limit: LIMIT,
      offset: next,
      oldest_first: oldestFirst,
      ...(action.length > 0 ? { action } : {}),
      ...(via === "" ? {} : { via }),
      ...(outcomeFilter === "" ? {} : { outcome: outcomeFilter }),
      ...(from === null ? {} : { since: from }),
      ...(to === null ? {} : { until: to }),
    };
    const outcome = await call<LogQueryResult>(
      "log.query",
      scope === "project" ? withProject(params) : { ...params, [scope]: true },
    );
    if (outcome.data) {
      result = outcome.data;
      offset = next;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    loading = false;
  }

  let selected = $state<LogEntry | null>(null);
  let verify = $state<LogVerifyReport | null>(null);
  let verifying = $state(false);

  function detailText(detail: unknown): string {
    return detail == null ? "" : JSON.stringify(detail, null, 2);
  }

  async function runVerify(): Promise<void> {
    verifying = true;
    const outcome = await call<LogVerifyReport>("log.verify", {});
    verify = outcome.data ?? null;
    error = outcome.data ? null : (outcome.error ?? null);
    verifying = false;
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    void load(0);
  }

  void load(0);
</script>

<div class="list-detail audit">
  <section class="list-pane">
    <div class="list-head">
      <h1>{t("audit.title")}</h1>
      {#if available("log.verify")}
        <button type="button" disabled={verifying} onclick={runVerify}>{t("audit.verify")}</button>
      {/if}
    </div>
    <form class="filters" onsubmit={submit}>
      <div class="row">
        <select bind:value={scope} aria-label={t("audit.scope")}>
          <option value="project">{t("audit.scope.project")}</option>
          <option value="global">{t("audit.scope.global")}</option>
          <option value="all">{t("audit.scope.all")}</option>
        </select>
        <select bind:value={via} aria-label={t("audit.via")}>
          <option value="">{t("audit.via")}：{t("audit.any")}</option>
          {#each VIAS as name}<option value={name}>{name}</option>{/each}
        </select>
        <select bind:value={outcomeFilter} aria-label={t("audit.outcome")}>
          <option value="">{t("audit.outcome")}：{t("audit.any")}</option>
          {#each OUTCOMES as name}<option value={name}>{label("outcome", name)}</option>{/each}
        </select>
      </div>
      <input type="text" bind:value={actions} spellcheck="false" placeholder={t("audit.action.placeholder")} aria-label={t("audit.action")} />
      <div class="row">
        <label class="compact"><span>{t("audit.since")}</span><input type="datetime-local" bind:value={since} /></label>
        <label class="compact"><span>{t("audit.until")}</span><input type="datetime-local" bind:value={until} /></label>
      </div>
      <div class="row">
        <label class="inline"><input type="checkbox" bind:checked={oldestFirst} /><span>{t("audit.oldest.first")}</span></label>
        <button type="submit" class="primary" disabled={loading}>{t("audit.query")}</button>
      </div>
    </form>
    <ErrorBox {error} />
    {#if result}
      {#if result.skipped && result.skipped.length > 0}
        <div class="box warn">
          {t("audit.skipped", { count: result.skipped.length })}
          {#each result.skipped as chain}
            <div><SafeText value={chain.scope} /> · {label("chain", chain.reason)}</div>
          {/each}
        </div>
      {/if}
      <div class="rows">
        {#each result.events as event (`${event.scope}#${event.seq}`)}
          <button type="button" class="doc-row" class:active={selected === event} onclick={() => (selected = event)}>
            <span class={`tag outcome-${event.outcome}`}>{label("outcome", event.outcome)}</span>
            <span class="doc-name"><SafeText value={event.action} /></span>
            <span class="doc-sub muted"><SafeText value={timeText(event.time)} /> · <SafeText value={event.via} /></span>
          </button>
        {:else}
          <div class="empty">{t("audit.empty")}</div>
        {/each}
      </div>
      {#if result.total > LIMIT}
        <Pager {offset} limit={LIMIT} total={result.total} onchange={load} />
      {/if}
    {/if}
  </section>

  <section class="detail-pane padded">
    {#if verify}
      <section class="card">
        <div class="card-head">
          <h2>{t("audit.verify.title")}</h2>
          <button type="button" class="link" onclick={() => (verify = null)}>{t("overlay.close")}</button>
        </div>
        <div>{t("audit.verify.summary", { chains: verify.summary.chains, intact: verify.summary.intact, broken: verify.summary.broken, unreadable: verify.summary.unreadable })}</div>
        <table class="grid">
          <tbody>
            {#each verify.chains as chain}
              <tr>
                <td class="mono"><SafeText value={chain.scope} /></td>
                <td><span class={`tag chain-${chain.status}`}>{label("chain.status", chain.status)}</span></td>
                <td class="num">{chain.events}</td>
                <td>
                  {#if chain.first_break}{t("audit.verify.break", { seq: chain.first_break.seq })} <SafeText value={chain.first_break.reason} />{/if}
                  {#if chain.issue}{label("chain", chain.issue)}{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </section>
    {/if}
    {#if selected}
      <h2><SafeText value={selected.action} /></h2>
      <dl class="facts">
        <dt>{t("audit.time")}</dt><dd><SafeText value={timeText(selected.time)} /></dd>
        <dt>{t("audit.seq")}</dt><dd>{selected.seq}</dd>
        <dt>{t("audit.scope")}</dt><dd class="mono"><SafeText value={selected.scope} /></dd>
        <dt>{t("audit.outcome")}</dt><dd>{label("outcome", selected.outcome)}</dd>
        <dt>{t("audit.via")}</dt><dd><SafeText value={selected.via} /></dd>
        <dt>{t("audit.target")}</dt><dd class="mono"><SafeText value={selected.target ?? ""} /></dd>
      </dl>
      {#if selected.detail != null}
        <h3>{t("audit.detail")}</h3>
        <pre class="detail-box"><SafeText value={detailText(selected.detail)} mode="content" /></pre>
      {/if}
    {:else if !verify}
      <div class="empty center">{t("audit.select")}</div>
    {/if}
  </section>
</div>
