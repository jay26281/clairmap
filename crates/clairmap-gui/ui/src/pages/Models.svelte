<script lang="ts">
  // 应用设置 → 模型（gui.md 6.14、LLM-001、LLM-003、LLM-008）：配置列表（档位、去向、实测速度）、配置详情与核心的提醒、
  // 设为缺省、删除、连通测试、加一套配置、本机硬件能跑哪一档。
  //
  // API Key（LLM-001、红线 8、SEC-006）：只在密码输入框里；提交时读出、立刻清空输入框，只经 callWithPassword 这一次调用交给
  // Rust 一侧，不进任何状态、日志与错误信息。命令清单里 llm.config-add 没有标“要口令”时不显示这一栏。
  import type {
    LlmConfigAddResult,
    LlmConfigChangeResult,
    LlmConfigDetail,
    LlmConfigList,
    LlmConfigView,
    LlmHardware,
    LlmTestReport,
    LlmWarning,
  } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { bytesText, timeText } from "../lib/format";
  import { label, t } from "../lib/i18n";
  import {
    configAddParams,
    elapsedText,
    emptyForm,
    formProblem,
    leavesMachine,
    speedText,
    tierText,
    type ConfigForm,
  } from "../lib/llm";
  import { newToken } from "../lib/format";
  import { app, available, call, callWithPassword, cancelCall, manifestEntry, pushNotice, watchProgress } from "../lib/state.svelte";
  import { onDestroy, untrack } from "svelte";

  type Problem = { code: string; message: string; hint?: string } | null;

  let list = $state<LlmConfigList | null>(null);
  let selected = $state<string | null>(null);
  let detail = $state<LlmConfigDetail | null>(null);
  let error = $state<Problem>(null);
  let busy = $state(false);

  // —— 测试 ——
  let testing = $state<string | null>(null);
  let testQuick = $state(true);
  /** 测试的进度（核心每做完一项探针发一个 analyzing 事件：completed 是已完成数，files_seen 是总数）与取消。 */
  let testToken: string | null = null;
  let testProgress = $state<{ done: number; total: number } | null>(null);
  let cancelling = $state(false);
  let unwatch: (() => void) | null = null;
  let elapsed = $state(0);
  let timer: ReturnType<typeof setInterval> | null = null;
  /** 测试要几分钟：结束时这一页可能已经关了，那时不再改这里的状态（档位已由核心写回，下次打开时列表里就有）。 */
  let gone = false;
  let report = $state<LlmTestReport | null>(null);
  let testError = $state<Problem>(null);

  // —— 新增 ——
  let adding = $state(false);
  let form = $state<ConfigForm>(emptyForm());
  let keyInput = $state<HTMLInputElement | null>(null);
  let keyFilled = $state(false);
  let addError = $state<Problem>(null);
  /** 添加时核心给的提醒，跟着那一套配置走：配置删了或换了别的，就不再显示。 */
  let addWarnings = $state<{ name: string; warnings: LlmWarning[] } | null>(null);
  const keyReady = $derived(manifestEntry("llm.config-add")?.password_input === true);

  // —— 硬件 ——
  let hw = $state<LlmHardware | null>(null);
  let hwBusy = $state(false);

  const current = $derived(list?.configs.find((config) => config.name === selected) ?? null);

  async function load(): Promise<void> {
    const outcome = await call<LlmConfigList>("llm.config-list", {});
    list = outcome.data ?? null;
    error = outcome.ok ? null : (outcome.error ?? null);
    if (selected && !list?.configs.some((config) => config.name === selected)) {
      selected = null;
      detail = null;
    }
  }

  async function select(name: string): Promise<void> {
    if (selected === name) {
      return;
    }
    selected = name;
    detail = null;
    // 换了配置，测试方式回到“只测连通”（完整测试要几分钟，不该沿用上一次的选择）。
    if (testing === null) {
      testQuick = true;
    }
    if (report?.config.name !== name) {
      report = null;
      testError = null;
    }
    if (available("llm.config-show")) {
      const outcome = await call<LlmConfigDetail>("llm.config-show", { name });
      if (selected === name) {
        detail = outcome.data ?? null;
        if (!outcome.ok) {
          error = outcome.error ?? null;
        }
      }
    }
  }

  async function makeDefault(name: string): Promise<void> {
    busy = true;
    const outcome = await call<LlmConfigChangeResult>("llm.config-default", { name });
    busy = false;
    error = outcome.ok ? null : (outcome.error ?? null);
    await load();
  }

  /** 删除是破坏性命令：确认框由 Rust 一侧弹出（写明连同加密保存的 Key 一起删、不可恢复），界面不再自己确认。 */
  async function remove(name: string): Promise<void> {
    busy = true;
    const outcome = await call<LlmConfigChangeResult>("llm.config-remove", { name });
    busy = false;
    // 在确认框里点了取消：说一声，不算错误
    if (outcome.error?.code === "DENIED") {
      pushNotice(outcome.error.message, { sticky: false });
      return;
    }
    error = outcome.ok ? null : (outcome.error ?? null);
    if (outcome.ok) {
      pushNotice(t("llm.removed", { name }), { sticky: false });
      if (selected === name) {
        selected = null;
        detail = null;
        report = null;
      }
    }
    await load();
  }

  function stopTimer(): void {
    if (timer !== null) {
      clearInterval(timer);
      timer = null;
    }
  }

  async function runTest(name: string, quick = testQuick): Promise<void> {
    if (testing) {
      return;
    }
    testing = name;
    testQuick = quick;
    report = null;
    testError = null;
    elapsed = 0;
    testProgress = null;
    cancelling = false;
    timer = setInterval(() => (elapsed += 1), 1000);
    const token = newToken();
    testToken = token;
    unwatch = watchProgress(token, (progress) => {
      if (progress.phase === "analyzing") {
        testProgress = { done: progress.completed, total: progress.files_seen };
      }
    });
    const outcome = await call<LlmTestReport>("llm.test", { name, quick }, token);
    unwatch?.();
    unwatch = null;
    testToken = null;
    stopTimer();
    if (gone) {
      return;
    }
    testing = null;
    cancelling = false;
    // 没连上时以带报告的失败结束：报告照样显示。取消时报告里 interrupted 为真，档位没有写回。
    report = outcome.data ?? null;
    testError = outcome.ok || report?.interrupted ? null : (outcome.error ?? null);
    await load();
    if (selected === name && available("llm.config-show")) {
      detail = (await call<LlmConfigDetail>("llm.config-show", { name })).data ?? detail;
    }
  }

  async function cancelTest(): Promise<void> {
    if (testToken === null || cancelling) {
      return;
    }
    cancelling = true;
    if (!(await cancelCall(testToken))) {
      cancelling = false;
    }
  }

  /** 提醒带的处理建议（`llm.test_needed`、`llm.test_quick`）配“去测试”“测试连通”按钮；说明用核心的中文。 */
  function testAdvice(warning: LlmWarning): "full" | "quick" | null {
    const code = warning.advice?.code;
    return code === "llm.test_needed" ? "full" : code === "llm.test_quick" ? "quick" : null;
  }

  function openAdd(): void {
    adding = true;
    form = emptyForm();
    addError = null;
    addWarnings = null;
  }

  function closeAdd(): void {
    adding = false;
    if (keyInput) {
      keyInput.value = "";
    }
    keyFilled = false;
  }

  async function submitAdd(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (busy) {
      return;
    }
    const problem = formProblem(form);
    if (problem) {
      addError = { code: "USAGE", message: t(problem) };
      return;
    }
    // Key：读出来就清空输入框，只经这一次调用交出去。
    const input = keyInput;
    const secret = keyReady && input ? input.value : "";
    if (input) {
      input.value = "";
    }
    keyFilled = false;
    const params = configAddParams(form, secret !== "");
    busy = true;
    const outcome =
      secret !== ""
        ? await callWithPassword<LlmConfigAddResult>("llm.config-add", params, secret)
        : await call<LlmConfigAddResult>("llm.config-add", params);
    busy = false;
    if (!outcome.ok || !outcome.data) {
      addError = outcome.error ?? null;
      return;
    }
    addError = null;
    const added = outcome.data.config.name;
    adding = false;
    addWarnings = { name: added, warnings: outcome.data.warnings ?? [] };
    pushNotice(t(outcome.data.replaced ? "llm.replaced" : "llm.added", { name: added }), { sticky: false });
    await load();
    await select(added);
  }

  async function loadHw(): Promise<void> {
    if (hwBusy || !available("llm.hw")) {
      return;
    }
    hwBusy = true;
    hw = (await call<LlmHardware>("llm.hw", {})).data ?? null;
    hwBusy = false;
  }

  function memoryText(mb: number | undefined): string {
    return mb === undefined ? "" : bytesText(mb * 1024 * 1024);
  }

  function probeValue(name: string, value: number | undefined): string {
    if (value === undefined) {
      return "";
    }
    if (name === "speed") {
      return `${value.toFixed(1)} tok/s`;
    }
    if (name === "context") {
      return `${Math.round(value)} tokens`;
    }
    if (name === "accuracy") {
      return `${(value * 100).toFixed(0)}%`;
    }
    return String(value);
  }

  function kindCell(config: LlmConfigView): string {
    return label("llm.kind", config.kind);
  }

  onDestroy(() => {
    gone = true;
    stopTimer();
    unwatch?.();
  });
  // 从提示的“去测试”“去模型设置”进来（路由带配置名，可能带测试方式）：选中那一套，按要求测试。
  // 已经在这一页时路由变了也照办；同一个请求只办一次。
  let handled = "";
  const loaded = load();
  $effect(() => {
    const route = app.route;
    if (route.page !== "settings" || !route.target) {
      return;
    }
    const key = `${route.target}|${route.run ?? ""}|${app.historyTick}`;
    const target = route.target;
    const run = route.run;
    untrack(() => {
      if (key === handled) {
        return;
      }
      handled = key;
      void loaded.then(async () => {
        if (!list?.configs.some((config) => config.name === target)) {
          return;
        }
        await select(target);
        if (run && available("llm.test") && testing === null) {
          await runTest(target, run === "quick");
        }
      });
    });
  });
  void loadHw();
</script>

<ErrorBox {error} />

<section class="card">
  <div class="card-head">
    <h2>{t("llm.configs")}</h2>
    {#if available("llm.config-add")}
      <button type="button" disabled={adding} onclick={openAdd}><Icon name="plus" /> {t("llm.add")}</button>
    {/if}
  </div>
  <div class="muted">{t("llm.configs.hint")}</div>
  {#if list && list.configs.length === 0}
    <div class="empty-note">{t("llm.none")}</div>
  {:else if list}
    <table class="tbl models">
      <thead>
        <tr>
          <th>{t("llm.col.name")}</th>
          <th>{t("llm.col.model")}</th>
          <th>{t("llm.col.kind")}</th>
          <th>{t("llm.col.tier")}</th>
          <th>{t("llm.col.speed")}</th>
          <th>{t("llm.col.tested")}</th>
        </tr>
      </thead>
      <tbody>
        {#each list.configs as config (config.name)}
          <tr class="click" class:on={selected === config.name} onclick={() => select(config.name)}>
            <td>
              <button type="button" class="row-button" onclick={() => select(config.name)}><SafeText value={config.name} /></button>
              {#if config.is_default}<span class="tag accent">{t("llm.default")}</span>{/if}
            </td>
            <td class="mono"><SafeText value={config.model} /></td>
            <td>
              {#if leavesMachine(config.kind)}<span class="egress" title={t("llm.egress")}><Icon name="out" />{kindCell(config)}</span>
              {:else}{kindCell(config)}{/if}
            </td>
            <td>{#if tierText(config)}{tierText(config)}{#if config.tier_source}<span class="muted small"> · {label("llm.tier.source", config.tier_source)}</span>{/if}{:else}<span class="muted">{t("llm.untested")}</span>{/if}</td>
            <td>{speedText(config)}</td>
            <td class="muted">{timeText(config.tested_at)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</section>

{#if adding}
  <section class="card">
    <h2>{t("llm.add")}</h2>
    <form class="form-grid" onsubmit={submitAdd} autocomplete="off">
      <label class="form-label" for="llm-name">{t("llm.form.name")}</label>
      <input id="llm-name" bind:value={form.name} spellcheck="false" placeholder="team-27b" />
      <label class="form-label" for="llm-protocol">{t("llm.form.protocol")}</label>
      <select id="llm-protocol" bind:value={form.protocol}>
        <option value="openai">{t("llm.protocol.openai")}</option>
        <option value="anthropic">{t("llm.protocol.anthropic")}</option>
      </select>
      <label class="form-label" for="llm-url">{t("llm.form.url")}</label>
      <input id="llm-url" bind:value={form.base_url} spellcheck="false" />
      <div class="form-help">{t("llm.form.url.hint")}</div>
      <label class="form-label" for="llm-model">{t("llm.form.model")}</label>
      <input id="llm-model" bind:value={form.model} spellcheck="false" />
      <label class="form-label" for="llm-kind">{t("llm.form.kind")}</label>
      <select id="llm-kind" bind:value={form.kind}>
        <option value="">{t("llm.form.kind.auto")}</option>
        <option value="local">{t("llm.kind.local")}</option>
        <option value="self-hosted">{t("llm.kind.self-hosted")}</option>
        <option value="online">{t("llm.kind.online")}</option>
      </select>
      <div class="form-help">{t("llm.form.kind.hint")}</div>
      <label class="form-label" for="llm-key">{t("llm.form.key")}</label>
      {#if keyReady}
        <input
          id="llm-key"
          bind:this={keyInput}
          type="password"
          autocomplete="new-password"
          spellcheck="false"
          oninput={(event) => (keyFilled = event.currentTarget.value !== "")}
        />
        <div class="form-help">{t(keyFilled ? "llm.form.key.filled" : "llm.form.key.hint")}</div>
      {:else}
        <span class="muted">{t("llm.form.key.cli")}</span>
      {/if}
      <label class="form-label" for="llm-tier">{t("llm.form.tier")}</label>
      <input id="llm-tier" bind:value={form.tier} spellcheck="false" placeholder="2B" class="short" />
      <div class="form-help">{t("llm.form.tier.hint")}</div>
      <span class="form-label"></span>
      <label class="switch-row"><input type="checkbox" bind:checked={form.default} /> {t("llm.form.default")}</label>
      <span class="form-label"></span>
      <label class="switch-row"><input type="checkbox" bind:checked={form.replace} /> {t("llm.form.replace")}</label>
      <span class="form-label"></span>
      <div class="row">
        <button type="submit" class="primary" disabled={busy}>{t("llm.form.save")}</button>
        <button type="button" onclick={closeAdd}>{t("action.cancel")}</button>
      </div>
    </form>
    <ErrorBox error={addError} />
  </section>
{/if}


{#if current}
  <section class="card">
    <div class="card-head">
      <h2><SafeText value={current.name} /></h2>
      <div class="row">
        {#if !current.is_default && available("llm.config-default")}
          <button type="button" class="sm" disabled={busy} onclick={() => makeDefault(current.name)}>{t("llm.make.default")}</button>
        {/if}
        {#if available("llm.config-remove")}
          <button type="button" class="sm" disabled={busy} onclick={() => remove(current.name)}>{t("llm.remove")}</button>
        {/if}
      </div>
    </div>
    <dl class="facts">
      <dt>{t("llm.form.protocol")}</dt><dd>{label("llm.protocol", current.protocol)}</dd>
      <dt>{t("llm.form.url")}</dt><dd class="mono"><SafeText value={current.base_url} /></dd>
      <dt>{t("llm.form.model")}</dt><dd class="mono"><SafeText value={current.model} /></dd>
      <dt>{t("llm.col.kind")}</dt>
      <dd>
        {kindCell(current)}{#if !current.kind_declared}<span class="muted"> · {t("llm.kind.inferred")}</span>{/if}
        {#if detail?.address}<span class="muted"> · {label("llm.address", detail.address)}</span>{/if}
      </dd>
      <dt>{t("llm.col.tier")}</dt><dd>{tierText(current) || t("llm.untested")}</dd>
      {#if current.speed}<dt>{t("llm.col.speed")}</dt><dd>{t("llm.speed.both", { gen: current.speed.generate_tps.toFixed(1), prompt: current.speed.prompt_tps.toFixed(0) })}</dd>{/if}
      {#if current.context_tokens}<dt>{t("llm.context")}</dt><dd>{current.context_tokens} tokens</dd>{/if}
      {#if current.structured}<dt>{t("llm.structured")}</dt><dd>{label("llm.structured", current.structured)}</dd>{/if}
      <dt>{t("llm.form.key")}</dt><dd>{current.has_api_key ? t("llm.key.stored") : t("llm.key.none")}</dd>
      <dt>{t("llm.created")}</dt><dd>{timeText(current.created_at)}</dd>
    </dl>
    {#if addWarnings && addWarnings.name === current.name && addWarnings.warnings.length > 0}
      <div class="box warn">
        {#each addWarnings.warnings as warning (warning.code)}
          {@const test = testAdvice(warning)}
          <div>
            <SafeText value={warning.advice?.message ?? warning.message} mode="content" />
            {#if test && available("llm.test") && testing === null}
              <button type="button" class="sm" onclick={() => runTest(current.name, test === "quick")}>{test === "quick" ? t("notice.test.quick") : t("llm.warn.go.test")}</button>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
    {#if detail?.warnings && detail.warnings.length > 0}
      <div class="box warn">
        <!-- 去向的提醒照核心返回的原文显示 -->
        {#each detail.warnings as warning (warning.code)}<div><SafeText value={warning.message} mode="content" /></div>{/each}
      </div>
    {/if}

    {#if available("llm.test")}
      <div class="test-bar row">
        <button type="button" class="primary sm" disabled={testing !== null} onclick={() => runTest(current.name)}>{t("llm.test")}</button>
        <label class="switch-row"><input type="radio" name="llm-test-mode" checked={testQuick} onchange={() => (testQuick = true)} disabled={testing !== null} /> {t("llm.test.quick")}</label>
        <label class="switch-row"><input type="radio" name="llm-test-mode" checked={!testQuick} onchange={() => (testQuick = false)} disabled={testing !== null} /> {t("llm.test.full")}</label>
      </div>
      {#if testing === current.name}
        <div class="muted">{t(testQuick ? "llm.test.running.quick" : "llm.test.running.full", { elapsed: elapsedText(elapsed) })}</div>
        <div class="row test-progress">
          {#if testProgress}
            <progress max={Math.max(testProgress.total, 1)} value={Math.min(testProgress.done, testProgress.total)}></progress>
            <span class="muted">{t("llm.test.progress", { done: testProgress.done, total: testProgress.total })}</span>
          {:else}
            <progress></progress>
          {/if}
          <button type="button" class="sm" disabled={cancelling} onclick={cancelTest}>{cancelling ? t("llm.test.cancelling") : t("llm.test.cancel")}</button>
        </div>
      {:else if testing}
        <div class="muted">{t("llm.test.other", { name: testing })}</div>
      {/if}
      {#if report && report.config.name === current.name}
        <ErrorBox error={testError} />
        {#if report.interrupted}<div class="box">{t("llm.test.interrupted")}</div>{/if}
        <table class="tbl probes">
          <thead><tr><th>{t("llm.probe")}</th><th>{t("llm.probe.result")}</th><th>{t("llm.probe.value")}</th><th>{t("llm.probe.time")}</th></tr></thead>
          <tbody>
            {#each report.probes as probe, index (index)}
              <tr>
                <td>{label("llm.probe", probe.name)}</td>
                <td>
                  <span class="tag" class:ok={probe.passed} class:state-failed={!probe.passed}>{probe.passed ? t("llm.probe.pass") : t("llm.probe.fail")}</span>
                  {#if probe.note}<span class="muted"> <SafeText value={probe.note} mode="content" /></span>{/if}
                </td>
                <td>{probeValue(probe.name, probe.value)}</td>
                <td class="muted">{probe.duration_ms < 60000 ? `${(probe.duration_ms / 1000).toFixed(1)} 秒` : elapsedText(Math.round(probe.duration_ms / 1000))}</td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#if report.suggested_tier !== undefined || report.applied_tier !== undefined}
          <div>
            {#if report.suggested_tier !== undefined}{t("llm.test.suggested", { tier: report.suggested_tier })}{/if}
            {#if report.applied_tier !== undefined}{t("llm.test.applied", { tier: report.applied_tier })}{/if}
          </div>
        {/if}
        {#if report.warnings && report.warnings.length > 0}
          <div class="box warn">
            {#each report.warnings as warning (warning.code)}<div><SafeText value={warning.message} mode="content" /></div>{/each}
          </div>
        {/if}
      {/if}
    {/if}
  </section>
{/if}

{#if available("llm.hw")}
  <section class="card">
    <div class="card-head">
      <h2><Icon name="cpu" /> {t("llm.hw")}</h2>
      <button type="button" class="sm" disabled={hwBusy} onclick={loadHw}>{t("llm.hw.refresh")}</button>
    </div>
    {#if hwBusy && !hw}<div class="muted">{t("llm.hw.loading")}</div>{/if}
    {#if hw}
      <div>
        {t("llm.hw.cpu", { cores: hw.physical_cores ?? hw.logical_cores, threads: hw.logical_cores })}{#if hw.isa.length > 0}（<SafeText value={hw.isa.join(" ")} />）{/if}
        {#if hw.memory_total_mb !== undefined} · {t("llm.hw.memory", { total: memoryText(hw.memory_total_mb), free: memoryText(hw.memory_available_mb) })}{/if}
        · {#if hw.gpus.length > 0}{#each hw.gpus as gpu, index (index)}{#if index > 0}、{/if}<SafeText value={gpu.vendor} />{#if gpu.memory_mb} {memoryText(gpu.memory_mb)}{/if}{/each}{:else}{t(hw.gpu_detection ? "llm.hw.nogpu" : "llm.hw.gpu.unknown")}{/if}
      </div>
      <div class="hw-tier">{t("llm.hw.suggested", { tier: hw.suggested_tier })}</div>
      {#if hw.recommendations.length > 0}
        <table class="tbl">
          <thead><tr><th>{t("llm.col.tier")}</th><th>{t("llm.hw.class")}</th><th>{t("llm.hw.quant")}</th><th>{t("llm.hw.mem")}</th><th></th></tr></thead>
          <tbody>
            {#each hw.recommendations as rec, index (index)}
              <tr class:on={rec.tier === hw.suggested_tier}>
                <td>{rec.tier} 档</td>
                <td><SafeText value={rec.model_class} /></td>
                <td><SafeText value={rec.quantization} /></td>
                <td>{memoryText(rec.memory_mb)}</td>
                <td class="muted"><SafeText value={rec.note} mode="content" /></td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
      {#each hw.notes as note, index (index)}<div class="muted"><SafeText value={note} mode="content" /></div>{/each}
    {/if}
  </section>
{/if}

