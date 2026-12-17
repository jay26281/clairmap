<script lang="ts">
  // 应用设置 → 规则与词典（gui.md 第 6.14 节）：抽取状态、规则包与规则（启用、停用、看定义、试规则、跑样例）、词典。
  // 规则的启停对当前项目生效（rule.enable / rule.disable 写项目层配置）；改了以后已抽取的文档按旧规则集指纹算“过时”，
  // 这里给“按新规则重抽”。试规则的文本与命中都来自用户与资料，一律经 SafeText。
  import { tick, untrack } from "svelte";

  import type {
    DictList,
    ExtractStatus,
    PackRow,
    RuleDetail,
    RuleList,
    RuleRow,
    RuleTestResult,
  } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { label, t } from "../lib/i18n";
  import { confidenceText } from "../lib/confidence";
  import { app, available, call, entityType, projectArchived, replaceRoute, startExtract, withProject } from "../lib/state.svelte";

  type Failure = { code: string; message: string; hint?: string } | null;

  const target = $derived(app.route.page === "settings" ? (app.route.target ?? null) : null);
  const openPack = $derived(target === null ? null : (target.split("/")[0] ?? null));

  let status = $state<ExtractStatus | null>(null);
  let packs = $state<PackRow[]>([]);
  let rules = $state<RuleRow[]>([]);
  let detail = $state<RuleDetail | null>(null);
  let dicts = $state<DictList | null>(null);
  let error = $state<Failure>(null);
  let busy = $state(false);
  /** 规则包还没取回来（装配规则集要一会儿）。 */
  let packsLoading = $state(true);
  let testText = $state("");
  let testResult = $state<RuleTestResult | null>(null);
  let testError = $state<Failure>(null);
  let testing = $state(false);

  const queued = $derived(status?.tasks.find((task) => task.state === "queued")?.count ?? 0);
  const failed = $derived(status?.tasks.find((task) => task.state === "failed")?.count ?? 0);
  const readOnly = $derived(projectArchived());

  async function loadStatus(): Promise<void> {
    if (available("extract.status")) {
      const outcome = await call<ExtractStatus>("extract.status", withProject({}));
      status = outcome.data ?? null;
      if (!outcome.ok) {
        error = outcome.error ?? null;
      }
    }
  }

  async function loadPacks(): Promise<void> {
    const outcome = await call<RuleList>("rule.list", withProject({}));
    packs = outcome.data?.packs ?? [];
    packsLoading = false;
    if (!outcome.ok) {
      error = outcome.error ?? null;
    }
  }

  async function loadRules(pack: string): Promise<void> {
    const outcome = await call<RuleList>("rule.list", withProject({ pack, rules: true }));
    rules = outcome.data?.rules ?? [];
    // 从别处（检视器的“规则”）跳来时，把选中的规则滚到眼前
    await tick();
    document.querySelector(".rule-row.selected")?.scrollIntoView({ block: "center" });
  }

  async function loadDetail(reference: string): Promise<void> {
    if (!available("rule.show")) {
      return;
    }
    const outcome = await call<RuleDetail>("rule.show", withProject({ target: reference }));
    detail = outcome.data ?? null;
    if (!outcome.ok) {
      error = outcome.error ?? null;
    }
  }

  function select(next: string | null): void {
    testResult = null;
    testError = null;
    replaceRoute({ page: "settings", section: "rules", target: next ?? undefined });
  }

  // 选中的包变了取它的规则，选中的规则变了取它的定义；只跟踪路由里的选择。
  $effect(() => {
    const pack = openPack;
    const reference = target;
    untrack(() => {
      if (pack !== null) {
        void loadRules(pack);
      } else {
        rules = [];
      }
      detail = null;
      if (reference !== null && reference.includes("/")) {
        void loadDetail(reference);
      }
    });
  });

  async function toggle(targetRef: string, enabled: boolean): Promise<void> {
    busy = true;
    const outcome = await call(enabled ? "rule.disable" : "rule.enable", withProject({ target: targetRef }));
    busy = false;
    error = outcome.ok ? null : (outcome.error ?? null);
    await Promise.all([loadPacks(), loadStatus()]);
    if (openPack !== null) {
      await loadRules(openPack);
    }
    if (target !== null && target.includes("/")) {
      await loadDetail(target);
    }
  }

  async function extract(params: object): Promise<void> {
    const outcome = await startExtract(params);
    if (outcome && !outcome.ok) {
      error = outcome.error ?? null;
    }
    await loadStatus();
  }

  async function test(withText: boolean): Promise<void> {
    if (target === null) {
      return;
    }
    testing = true;
    const params = withText ? { target, text: testText } : { target };
    const outcome = await call<RuleTestResult>("rule.test", withProject(params));
    testing = false;
    testResult = outcome.data ?? null;
    testError = outcome.data ? null : (outcome.error ?? null);
  }

  void loadStatus();
  void loadPacks();
  if (available("dict.list")) {
    void call<DictList>("dict.list", withProject({})).then((outcome) => (dicts = outcome.data ?? null));
  }
</script>

<div class="muted">{t("rules.scope")}</div>
<ErrorBox {error} />

{#if status}
  <h3>{t("rules.status")}</h3>
  <dl class="facts">
    <dt>{t("rules.status.documents")}</dt>
    <dd>{status.documents_extracted}</dd>
    <dt>{t("rules.status.mentions")}</dt>
    <dd>{status.mentions.reduce((sum, entry) => sum + entry.count, 0)}</dd>
    <dt>{t("rules.status.ruleset")}</dt>
    <dd><code title={status.ruleset}>{status.ruleset.slice(0, 12)}</code></dd>
  </dl>
  <div class="row">
    {#if status.documents_stale > 0}
      <span class="tag warn-tag">{t("rules.stale", { count: status.documents_stale })}</span>
      {#if available("extract.run")}
        <button type="button" disabled={readOnly || app.job !== null} onclick={() => extract({ stale: true })}>{t("rules.stale.run")}</button>
      {/if}
    {/if}
    {#if queued > 0 && available("extract.run")}
      <button type="button" disabled={readOnly || app.job !== null} onclick={() => extract({})}>{t("rules.queue.run", { count: queued })}</button>
    {/if}
    {#if failed > 0}
      <span class="tag state-failed">{t("rules.failed", { count: failed })}</span>
      {#if available("extract.run")}
        <button type="button" disabled={readOnly || app.job !== null} onclick={() => extract({ retry_failed: true })}>{t("rules.failed.run")}</button>
      {/if}
    {/if}
  </div>
  {#each status.failures as failure (failure.reason)}
    <div class="muted">{label("reason", failure.reason)} × {failure.count}</div>
  {/each}
{/if}

<h3>{packsLoading ? t("rules.packs.loading") : t("rules.packs", { count: packs.length })}</h3>
{#if packsLoading}<div class="muted">{t("rules.loading")}</div>{/if}
<div class="rule-table">
  {#each packs as pack (pack.id)}
    <div class="rule-row pack-row" class:open={openPack === pack.id}>
      <input
        type="checkbox"
        checked={pack.enabled}
        disabled={busy || readOnly || pack.invalid || !available(pack.enabled ? "rule.disable" : "rule.enable")}
        title={pack.enabled ? t("rules.disable") : t("rules.enable")}
        aria-label={t(pack.enabled ? "rules.disable.named" : "rules.enable.named", { name: pack.name })}
        onchange={() => toggle(pack.id, pack.enabled)}
      />
      <button type="button" class="link rule-name" onclick={() => select(openPack === pack.id ? null : pack.id)}>
        <SafeText value={pack.name} />
      </button>
      <span class="muted"><SafeText value={`${pack.id} ${pack.version}`} /></span>
      <span class="tag">{label("rules.origin", pack.origin)}</span>
      {#if !pack.signed}<span class="tag warn-tag">{t("rules.unsigned")}</span>{/if}
      {#if pack.invalid}<span class="tag state-failed">{t("rules.invalid")}</span>{/if}
      {#if pack.warnings > 0}<span class="tag warn-tag">{t("rules.warnings", { count: pack.warnings })}</span>{/if}
      <span class="muted">{t("rules.enabled.count", { enabled: pack.enabled_rules, total: pack.rules })}</span>
    </div>
    {#if openPack === pack.id}
      <div class="rule-children">
        {#each rules as rule (rule.reference)}
          <div class="rule-row" class:selected={target === rule.reference}>
            <input
              type="checkbox"
              checked={rule.enabled}
              disabled={busy || readOnly || !pack.enabled || !available(rule.enabled ? "rule.disable" : "rule.enable")}
              title={rule.enabled ? t("rules.disable") : t("rules.enable")}
              aria-label={t(rule.enabled ? "rules.disable.named" : "rules.enable.named", { name: rule.name })}
              onchange={() => toggle(rule.reference, rule.enabled)}
            />
            <button type="button" class="link rule-name" onclick={() => select(target === rule.reference ? pack.id : rule.reference)}>
              <SafeText value={rule.name} />
            </button>
            <span class={`tag sev-${rule.severity}`}>{label("severity", rule.severity)}</span>
            <span class="muted">{label("rule.category", rule.category)}</span>
            {#if rule.produces}<span class="muted">→ {entityType(rule.produces).name}</span>{/if}
          </div>
          {#if target === rule.reference && detail?.rule}
            {@const def = detail.rule}
            {@const positive = detail.rule.examples?.positive ?? []}
            {@const negative = detail.rule.examples?.negative ?? []}
            <div class="rule-detail">
              <dl class="facts">
                <dt>{t("rules.reference")}</dt>
                <dd><code><SafeText value={rule.reference} /></code></dd>
                <dt>{t("rules.matcher")}</dt>
                <dd>{label("rules.matcher", def.matcher.type)}</dd>
                {#if (def.validators ?? []).length > 0}
                  <dt>{t("rules.validators")}</dt>
                  <dd>{(def.validators ?? []).join("、")}</dd>
                {/if}
                {#if def.confidence != null}
                  <dt>{t("rules.confidence")}</dt>
                  <dd>{def.confidence}</dd>
                {/if}
                {#if (def.tags ?? []).length > 0}
                  <dt>{t("rules.tags")}</dt>
                  <dd><SafeText value={(def.tags ?? []).join("、")} /></dd>
                {/if}
                {#if (def.context?.required ?? []).length > 0}
                  <dt>{t("rules.required")}</dt>
                  <dd><SafeText value={(def.context?.required ?? []).join("、")} /></dd>
                {/if}
              </dl>
              {#if positive.length + negative.length > 0}
                <details>
                  <summary>{t("rules.examples", { positive: positive.length, negative: negative.length })}</summary>
                  {#each positive as example}
                    <div class="example"><span class="tag">{t("rules.example.positive")}</span> <code><SafeText value={example.text} mode="content" /></code></div>
                  {/each}
                  {#each negative as example}
                    <div class="example"><span class="tag">{t("rules.example.negative")}</span> <code><SafeText value={example.text} mode="content" /></code></div>
                  {/each}
                </details>
              {/if}
              {#if available("rule.test")}
                <div class="rule-test">
                  <textarea rows="3" placeholder={t("rules.test.placeholder")} bind:value={testText}></textarea>
                  <div class="row">
                    <button type="button" disabled={testing || testText.trim() === ""} onclick={() => test(true)}>{t("rules.test.run")}</button>
                    <button type="button" disabled={testing} onclick={() => test(false)}>{t("rules.test.samples")}</button>
                  </div>
                  <ErrorBox error={testError} />
                  {#if testResult}
                    {#if testResult.samples}
                      {@const sampleFailures = testResult.samples.failed ?? []}
                      <div class:warn={sampleFailures.length > 0}>
                        {t("rules.samples.result", { passed: testResult.samples.passed, failed: sampleFailures.length })}
                      </div>
                      {#each sampleFailures as failure}
                        <div class="muted">
                          {failure.positive ? t("rules.example.positive") : t("rules.example.negative")} #{failure.index + 1}：{label("rules.sample", failure.kind)}
                        </div>
                      {/each}
                    {:else if testResult.hits.length === 0}
                      <div class="muted">{t("rules.test.none")}</div>
                    {:else}
                      {#each testResult.hits as hit}
                        <div class="example">
                          <code><SafeText value={hit.raw} mode="content" /></code>
                          {#if hit.normalized && hit.normalized !== hit.raw}<span class="muted">→ <SafeText value={hit.normalized} mode="content" /></span>{/if}
                          <span class="muted">{confidenceText(hit.confidence)}</span>
                        </div>
                      {/each}
                    {/if}
                  {/if}
                </div>
              {/if}
            </div>
          {/if}
        {:else}
          <div class="muted">{t("app.loading")}</div>
        {/each}
      </div>
    {/if}
  {/each}
</div>

{#if dicts}
  <h3>{t("rules.dicts", { count: dicts.items.length })}</h3>
  <div class="rule-table">
    {#each dicts.items as dict (dict.id)}
      <div class="rule-row">
        <span class:muted={!dict.enabled}><SafeText value={dict.name} /></span>
        <span class="muted"><SafeText value={`${dict.id} ${dict.version}`} /></span>
        <span class="tag">{label("dict.kind", dict.kind)}</span>
        <span class="tag">{label("dict.scope", dict.scope)}</span>
        {#if !dict.signed}<span class="tag warn-tag">{t("rules.unsigned")}</span>{/if}
        <span class="muted">{t("rules.dict.entries", { count: dict.entries })}</span>
      </div>
    {/each}
  </div>
{/if}
