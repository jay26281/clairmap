<script lang="ts">
  // 审计（gui.md 第 6.15 节，LOG-002、LOG-007）：列表—详情页型。筛选与 log query 一一对应（范围、动作、入口、结果、时间）；
  // 选中一条在右边看全部字段；“校验审计链”逐条列出每条链的结论与第一处断点。
  // 事件里只有计数、ID、枚举与哈希；对象与补充信息仍按不可信文本显示。
  import type { LogEntry, LogQueryResult, LogVerifyReport } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import Pager from "../lib/components/Pager.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { localInputToRfc3339, timeText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import { auditFindingRoute } from "../lib/finding-drafts";
  import { app, available, call, navigate, withProject } from "../lib/state.svelte";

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
  let timeInvalid = $state(false);

  async function load(next: number): Promise<void> {
    loading = true;
    const action = actions
      .split(/[\s,，]+/)
      .map((name) => name.trim())
      .filter((name) => name !== "");
    const from = localInputToRfc3339(since);
    const to = localInputToRfc3339(until);
    // 时间写得认不出时不悄悄忽略它，提示后不查
    if ((since.trim() !== "" && from === null) || (until.trim() !== "" && to === null)) {
      timeInvalid = true;
      loading = false;
      return;
    }
    timeInvalid = false;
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
      // 检视器只留仍在结果里的那条：按时间等条件重查或翻页后，原来选中的事件可能已经不在了
      const shown = selected;
      selected = shown ? (outcome.data.events.find((event) => event.scope === shown.scope && event.seq === shown.seq) ?? null) : null;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    loading = false;
  }

  let selected = $state<LogEntry | null>(null);
  /** 选中的事件是“处置单条发现”时，对象跳那条发现的路由（#305）。 */
  const findingRoute = $derived(selected ? auditFindingRoute(selected, app.currentId) : null);
  let verify = $state<LogVerifyReport | null>(null);
  let verifying = $state(false);

  /** 重查后事件是新对象：按范围与序号认同一条，不按对象比较。 */
  function isSelected(event: LogEntry): boolean {
    return selected !== null && selected.scope === event.scope && selected.seq === event.seq;
  }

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

  const SCOPES = [
    ["project", "audit.scope.project"],
    ["global", "audit.scope.global"],
    ["all", "audit.scope.all"],
  ] as const;

  /** 范围是表头的胶囊（原型）：点了就按新范围重查。 */
  function setScope(next: "project" | "global" | "all"): void {
    scope = next;
    selected = null;
    void load(0);
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    void load(0);
  }

  void load(0);
</script>

<div class="audit-page" class:with-detail={selected !== null}>
  <section class="audit-main">
    <div class="audit-head">
      <div class="row">
        <h2 class="grow">{t("audit.title")}</h2>
        <div class="chip-row">
          {#each SCOPES as [value, key]}
            <button type="button" class="chip" class:on={scope === value} onclick={() => setScope(value)}>{t(key)}</button>
          {/each}
        </div>
        {#if available("log.verify")}
          <button type="button" class="sm" disabled={verifying} onclick={runVerify}><Icon name="check" size={14} /> {t("audit.verify")}</button>
        {/if}
      </div>
      <form class="audit-filters" onsubmit={submit}>
        <select bind:value={via} aria-label={t("audit.via")}>
          <option value="">{t("audit.via")}：{t("audit.any")}</option>
          {#each VIAS as name}<option value={name}>{name}</option>{/each}
        </select>
        <select bind:value={outcomeFilter} aria-label={t("audit.outcome")}>
          <option value="">{t("audit.outcome")}：{t("audit.any")}</option>
          {#each OUTCOMES as name}<option value={name}>{label("outcome", name)}</option>{/each}
        </select>
        <input type="text" class="action-input" bind:value={actions} spellcheck="false" placeholder={t("audit.action.placeholder")} aria-label={t("audit.action")} />
        <!-- 不用 datetime-local：WebView2 按它自己的界面语言画占位（英文的 mm/dd/yyyy） -->
        <input type="text" class="time-input" class:invalid={timeInvalid && since.trim() !== "" && localInputToRfc3339(since) === null} bind:value={since} spellcheck="false" placeholder={t("audit.since.placeholder")} aria-label={t("audit.since")} title={t("audit.time.format")} />
        <input type="text" class="time-input" class:invalid={timeInvalid && until.trim() !== "" && localInputToRfc3339(until) === null} bind:value={until} spellcheck="false" placeholder={t("audit.until.placeholder")} aria-label={t("audit.until")} title={t("audit.time.format")} />
        <label class="inline"><input type="checkbox" bind:checked={oldestFirst} /><span>{t("audit.oldest.first")}</span></label>
        <button type="submit" class="primary sm" disabled={loading}>{t("audit.query")}</button>
        {#if result}<span class="muted small">{t("audit.count", { count: result.total })}</span>{/if}
      </form>
      {#if timeInvalid}<div class="danger-text small">{t("audit.time.invalid")}</div>{/if}
    </div>
    <div class="audit-body">
      <ErrorBox {error} />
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
      {#if result}
        {#if result.skipped && result.skipped.length > 0}
          <div class="box warn">
            {t("audit.skipped", { count: result.skipped.length })}
            {#each result.skipped as chain}
              <div><SafeText value={chain.scope} /> · {label("chain", chain.reason)}</div>
            {/each}
          </div>
        {/if}
        <table class="tbl">
          <thead>
            <tr><th>{t("audit.time")}</th><th>{t("audit.action")}</th><th>{t("audit.outcome")}</th><th>{t("audit.via")}</th><th>{t("audit.target")}</th></tr>
          </thead>
          <tbody>
            {#each result.events as event (`${event.scope}#${event.seq}`)}
              <!-- 整行可点；键盘用“动作”一格里的按钮 -->
              <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
              <tr class="click" class:on={isSelected(event)} onclick={() => (selected = event)}>
                <td class="nowrap"><SafeText value={timeText(event.time)} /></td>
                <td class="mono"><button type="button" class="row-button" onclick={() => (selected = event)}><SafeText value={event.action} /></button></td>
                <td><span class:danger-text={event.outcome !== "success"}>{label("outcome", event.outcome)}</span></td>
                <td><SafeText value={event.via} /></td>
                <td class="ell target-cell"><SafeText value={event.target ?? ""} /></td>
              </tr>
            {:else}
              <tr><td colspan="5" class="empty">{t("audit.empty")}</td></tr>
            {/each}
          </tbody>
        </table>
        {#if result.total > LIMIT}
          <Pager {offset} limit={LIMIT} total={result.total} onchange={load} />
        {/if}
      {/if}
    </div>
  </section>

  {#if selected}
    <aside class="inspector" aria-label={t("audit.detail")}>
      <div class="ihead">
        <span class="ihead-title grow">{t("audit.event")}</span>
        <button type="button" class="icon-button" title={t("overlay.close")} onclick={() => (selected = null)}><Icon name="close" size={14} /></button>
      </div>
      <div class="ibody">
        <dl class="facts">
          <dt>{t("audit.time")}</dt><dd><SafeText value={timeText(selected.time)} /></dd>
          <dt>{t("audit.action")}</dt><dd class="mono"><SafeText value={selected.action} /></dd>
          <dt>{t("audit.seq")}</dt><dd>{selected.seq}</dd>
          <dt>{t("audit.scope")}</dt><dd class="mono"><SafeText value={selected.scope} /></dd>
          <dt>{t("audit.outcome")}</dt><dd>{label("outcome", selected.outcome)}</dd>
          <dt>{t("audit.via")}</dt><dd><SafeText value={selected.via} /></dd>
          <dt>{t("audit.target")}</dt>
          <dd class="mono">
            <!-- 处置单条发现的对象可点，跳那条发现（gui.md 第 6.15 节）；批量（对象是项目编号）与其余动作照旧是文字 -->
            {#if findingRoute}
              <button type="button" class="link mono" title={t("audit.target.finding")} onclick={() => navigate(findingRoute)}><SafeText value={selected.target ?? ""} /></button>
            {:else}
              <SafeText value={selected.target ?? ""} />
            {/if}
          </dd>
        </dl>
        {#if selected.detail != null}
          <div class="section-title">{t("audit.detail")}</div>
          <pre class="detail-box"><SafeText value={detailText(selected.detail)} mode="content" /></pre>
        {/if}
      </div>
    </aside>
  {/if}
</div>
