<script lang="ts">
  // 审计日志查询（LOG-007）：按范围、动作、入口、结果与时间筛选，分页查看。
  // 事件里只有计数、ID、枚举与哈希；对象与补充信息仍按不可信文本显示。
  import type { LogQueryResult } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Pager from "../lib/components/Pager.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { localInputToRfc3339, timeText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import { call, withProject } from "../lib/state.svelte";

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

  function detailText(detail: unknown): string {
    return detail == null ? "" : JSON.stringify(detail);
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    void load(0);
  }

  void load(0);
</script>

<h1>{t("audit.title")}</h1>
<form class="filters" onsubmit={submit}>
  <label>
    <span>{t("audit.scope")}</span>
    <select bind:value={scope}>
      <option value="project">{t("audit.scope.project")}</option>
      <option value="global">{t("audit.scope.global")}</option>
      <option value="all">{t("audit.scope.all")}</option>
    </select>
  </label>
  <label>
    <span>{t("audit.action")}</span>
    <input type="text" bind:value={actions} spellcheck="false" placeholder={t("audit.action.placeholder")} />
  </label>
  <label>
    <span>{t("audit.via")}</span>
    <select bind:value={via}>
      <option value="">{t("audit.any")}</option>
      {#each VIAS as name}<option value={name}>{name}</option>{/each}
    </select>
  </label>
  <label>
    <span>{t("audit.outcome")}</span>
    <select bind:value={outcomeFilter}>
      <option value="">{t("audit.any")}</option>
      {#each OUTCOMES as name}<option value={name}>{label("outcome", name)}</option>{/each}
    </select>
  </label>
  <label>
    <span>{t("audit.since")}</span>
    <input type="datetime-local" bind:value={since} />
  </label>
  <label>
    <span>{t("audit.until")}</span>
    <input type="datetime-local" bind:value={until} />
  </label>
  <label class="inline">
    <input type="checkbox" bind:checked={oldestFirst} />
    <span>{t("audit.oldest.first")}</span>
  </label>
  <div>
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
  <Pager {offset} limit={LIMIT} total={result.total} onchange={load} />
  <table class="grid">
    <thead>
      <tr>
        <th>{t("audit.time")}</th>
        <th class="num">{t("audit.seq")}</th>
        <th>{t("audit.action")}</th>
        <th>{t("audit.outcome")}</th>
        <th>{t("audit.via")}</th>
        <th>{t("audit.target")}</th>
        <th>{t("audit.detail")}</th>
      </tr>
    </thead>
    <tbody>
      {#each result.events as event (`${event.scope}#${event.seq}`)}
        <tr>
          <td class="nowrap"><SafeText value={timeText(event.time)} /></td>
          <td class="num">{event.seq}</td>
          <td><SafeText value={event.action} /></td>
          <td><span class={`tag outcome-${event.outcome}`}>{label("outcome", event.outcome)}</span></td>
          <td><SafeText value={event.via} /></td>
          <td class="mono"><SafeText value={event.target ?? ""} /></td>
          <td class="mono detail"><div class="detail-box"><SafeText value={detailText(event.detail)} /></div></td>
        </tr>
      {:else}
        <tr><td colspan="7" class="muted">{t("audit.empty")}</td></tr>
      {/each}
    </tbody>
  </table>
  <Pager {offset} limit={LIMIT} total={result.total} onchange={load} />
{/if}
