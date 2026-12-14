<script lang="ts">
  // 应用设置（gui.md 第 6.14 节）：显示（遮挡模式）、导入策略、沙箱、模型、规则与词典、密钥、关于与自检。面板与表单页型，左侧小目录。
  // 遮挡模式在这里，不在顶栏（第 3.2 节）；长尾配置键按 config list 自动生成控件，核心加键时这里自动出现。
  import { activeFromFindings, HIGH_THROUGHPUT_ENV, HIGH_THROUGHPUT_KEY, needsRestart, throughputSetting } from "../lib/throughput";
  import type { ConfigChange, ConfigList, DoctorReport, KeyPathInfo, VersionInfo } from "../lib/commands";
  import ConfigField from "../lib/components/ConfigField.svelte";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import Models from "./Models.svelte";
  import Rules from "./Rules.svelte";
  import { label, t, type MessageKey } from "../lib/i18n";
  import { untrack } from "svelte";

  import { app, available, call, navigate, pushNotice, setMask, throughput, type SettingsSection } from "../lib/state.svelte";

  type Group = "settings.group.general" | "settings.group.analysis" | "settings.group.other";
  const SECTIONS: {
    id: SettingsSection;
    title: MessageKey;
    group: Group;
    prefix?: string;
    requires: Parameters<typeof available>[0];
  }[] = [
    { id: "display", title: "settings.display", group: "settings.group.general", prefix: "display.", requires: "config.get" },
    { id: "import", title: "settings.import", group: "settings.group.general", prefix: "import.", requires: "config.list" },
    { id: "sandbox", title: "settings.sandbox", group: "settings.group.general", prefix: "sandbox.", requires: "config.list" },
    { id: "performance", title: "settings.performance", group: "settings.group.general", requires: "config.list" },
    { id: "keys", title: "settings.keys", group: "settings.group.general", requires: "key.path" },
    { id: "models", title: "settings.models", group: "settings.group.analysis", requires: "llm.config-list" },
    { id: "rules", title: "settings.rules", group: "settings.group.analysis", requires: "rule.list" },
    { id: "about", title: "settings.about", group: "settings.group.other", requires: "version" },
  ];

  const sections = $derived(SECTIONS.filter((section) => available(section.requires)));
  const section = $derived(app.route.page === "settings" ? (app.route.section ?? "display") : "display");

  let config = $state<ConfigList | null>(null);
  let doctor = $state<DoctorReport | null>(null);
  let keys = $state<KeyPathInfo | null>(null);
  let version = $state<VersionInfo | null>(null);
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);
  /** 遮挡模式开关的结果：失败或没有生效时一定要说出来（安全相关的开关不能悄悄失败）。 */
  let maskError = $state<{ code: string; message: string; hint?: string } | null>(null);
  let maskBusy = $state(false);
  /** 自检正在进行（约十几秒到半分钟，要试启动沙箱）。 */
  let doctorBusy = $state(false);

  const prefix = $derived(SECTIONS.find((entry) => entry.id === section)?.prefix);
  const entries = $derived(
    (config?.entries ?? []).filter((entry) => prefix && entry.key.startsWith(prefix) && entry.key !== "display.mask_secrets"),
  );

  async function loadConfig(): Promise<void> {
    if (available("config.list")) {
      const outcome = await call<ConfigList>("config.list", {});
      config = outcome.data ?? null;
      if (!outcome.ok) {
        error = outcome.error ?? null;
      }
    }
  }

  async function runDoctor(): Promise<void> {
    if (doctorBusy) {
      return;
    }
    doctorBusy = true;
    const outcome = await call<DoctorReport>("doctor", {});
    // 有错误级发现时命令以 CHECK_FAILED 结束，结果照样在 data 里。
    doctor = outcome.data ?? doctor;
    error = outcome.data ? null : (outcome.error ?? null);
    doctorBusy = false;
  }

  async function toggleMask(): Promise<void> {
    if (app.mask === null || maskBusy) {
      return;
    }
    const wanted = !app.mask;
    maskBusy = true;
    maskError = null;
    const outcome = await setMask(wanted);
    if (!outcome.ok) {
      maskError = outcome.error ?? { code: "INTERNAL", message: t("error.ipc") };
    } else if (app.mask !== wanted) {
      // 写进了全局配置，但生效值没变：项目层或环境变量仍然决定着它。
      const source = outcome.data?.entry.source ?? "";
      maskError = { code: "CONFLICT", message: t("settings.mask.not.applied", { source: label("config.source", source) }) };
    } else {
      pushNotice(wanted ? t("settings.mask.on") : t("settings.mask.off"), { sticky: false });
    }
    maskBusy = false;
    await loadConfig();
  }

  // 切到某一分区时取它要的数据；只跟踪分区本身，取回来的结果不再触发（自检不会重复启动）。
  $effect(() => {
    const current = section;
    untrack(() => {
      if (current === "keys" && !keys) {
        void call<KeyPathInfo>("key.path", {}).then((outcome) => (keys = outcome.data ?? null));
      }
      if (current === "about" && !version) {
        void call<VersionInfo>("version", {}).then((outcome) => (version = outcome.data ?? null));
      }
      if ((current === "about" || current === "sandbox" || current === "performance") && !doctor && available("doctor")) {
        void runDoctor();
      }
    });
  });

  // —— 性能：高吞吐模式（D178，gui.md 第 6.14 节） ——
  const highThroughput = $derived(throughputSetting(config?.entries));
  const htActive = $derived(activeFromFindings(doctor?.findings) ?? throughput.active);
  const htEnv = $derived(doctor?.findings.find((finding) => finding.code === HIGH_THROUGHPUT_ENV) ?? null);
  let htBusy = $state(false);
  let htError = $state<{ code: string; message: string; hint?: string } | null>(null);

  /** 打开要人确认：确认框只在 Rust 一侧弹，文本由核心给；关闭不需要确认。 */
  async function setHighThroughput(on: boolean): Promise<void> {
    if (htBusy) {
      return;
    }
    htBusy = true;
    const outcome = on
      ? await call<ConfigChange>("config.set", { key: HIGH_THROUGHPUT_KEY, value: "true" })
      : await call("config.unset", { key: HIGH_THROUGHPUT_KEY });
    // 在确认框里点了“取消”时核心不改任何东西，回来的是“已取消”的说明，照常显示。
    htError = outcome.ok ? null : (outcome.error ?? null);
    htBusy = false;
    await loadConfig();
  }

  void loadConfig();
</script>

<div class="settings">
  <nav class="subnav" aria-label={t("nav.settings")}>
    {#each sections as entry, index (entry.id)}
      {#if sections[index - 1]?.group !== entry.group}<div class="grp">{t(entry.group)}</div>{/if}
      <button type="button" class:on={section === entry.id} onclick={() => navigate({ page: "settings", section: entry.id })}>
        {t(entry.title)}
      </button>
    {/each}
  </nav>
  <div class="panel-page">
    <ErrorBox {error} />
    {#if section === "display"}
      <h2 class="section-h">{t("settings.display")}</h2>
      <div class="form-grid">
        <span class="form-label">{t("settings.mask")}</span>
        <label class="switch-row">
          <input
            type="checkbox"
            class="switch"
            role="switch"
            checked={app.mask === true}
            disabled={app.mask === null || maskBusy}
            onchange={toggleMask}
          />
          <span class="muted">{maskBusy ? t("settings.mask.saving") : app.mask ? t("config.on") : t("config.off")}</span>
        </label>
        <div class="form-help">
          {t("settings.mask.hint")}
          <!-- 遮挡不再扩展（ADR-0046）：照实列出它覆盖的命令行命令；界面不做“显示明文”之类的入口。 -->
          <ul class="mask-scope">
            <li>{t("settings.mask.scope.reveal")}</li>
            <li>{t("settings.mask.scope.only")}</li>
          </ul>
          <div>{t("settings.mask.scope.gui")}</div>
        </div>
        <span class="form-label">{t("settings.theme")}</span>
        <span class="muted">{t("settings.theme.system")}</span>
      </div>
      <ErrorBox error={maskError} />
    {/if}

    <!-- 配置类的分区（导入策略、沙箱）没有自己的卡片标题，在顶上写分区名 -->
    {#if section === "import" || section === "sandbox"}
      <h2 class="section-h">{t(section === "import" ? "settings.import" : "settings.sandbox")}</h2>
    {/if}
    {#if section === "sandbox" && !doctor && doctorBusy}
      <div class="muted">{t("settings.doctor.running")}</div>
    {/if}
    {#if section === "sandbox" && doctor?.sandbox}
      <section class="card">
        <h2>{t("settings.sandbox.level")}</h2>
        <dl class="facts">
          <dt>{t("settings.sandbox.actual")}</dt><dd>{t("settings.sandbox.value", { level: doctor.sandbox.trial?.level ?? doctor.sandbox.expected.level })}</dd>
          <dt>{t("settings.sandbox.min")}</dt><dd>{t("settings.sandbox.value", { level: doctor.sandbox.min_level })}</dd>
        </dl>
        <div class="muted">{t("settings.sandbox.hint")}</div>
      </section>
    {/if}

    {#if prefix && entries.length > 0}
      <section class="card">
        {#each entries as entry (entry.key)}
          {#key `${entry.key}|${JSON.stringify(entry.value)}|${entry.source}`}
            <ConfigField {entry} onchange={loadConfig} />
          {/key}
        {/each}
      </section>
    {/if}

    {#if section === "performance"}
      <h2 class="section-h">{t("settings.performance")}</h2>
      <section class="card">
        <h3>{t("ht.title")}</h3>
        {#if !highThroughput}
          <div class="muted">{t("ht.pending.core")}</div>
        {:else}
          <p class="muted">{t("ht.explain")}</p>
          <div class="ht-state">
            <span>{t("ht.configured")}</span><strong>{highThroughput.configured ? t("ht.on") : t("ht.off")}</strong>
            <span>{t("ht.actual")}</span>
            <strong>{htActive === null ? t("ht.actual.unknown") : htActive ? t("ht.actual.on") : t("ht.actual.off")}</strong>
          </div>
          {#if needsRestart(highThroughput, htActive)}<div class="box notice">{t("ht.restart")}</div>{/if}
          {#if htEnv}<div class="box warn">{htEnv.message}</div>{/if}
          <ErrorBox error={htError} />
          <div class="row">
            {#if highThroughput.configured}
              <button type="button" disabled={htBusy} onclick={() => setHighThroughput(false)}>{t("ht.turn.off")}</button>
            {:else}
              <button type="button" class="danger" disabled={htBusy} onclick={() => setHighThroughput(true)}>{t("ht.turn.on")}</button>
            {/if}
          </div>
          <div class="muted small">{t("ht.confirm.note")}</div>
        {/if}
      </section>
    {/if}

    {#if section === "models"}
      <h2 class="section-h">{t("settings.models")}</h2>
      <Models />
    {/if}

    {#if section === "rules"}
      <section class="card">
        <h2>{t("settings.rules")}</h2>
        <Rules />
      </section>
    {/if}

    {#if section === "keys" && keys}
      <section class="card">
        <h2>{t("settings.keys")}</h2>
        <dl class="facts">
          <dt>{t("settings.keys.dir")}</dt><dd class="path"><SafeText value={keys.key_dir.path} /></dd>
          <dt>{t("settings.keys.master")}</dt><dd class="path"><SafeText value={keys.master_key.path} /> {#if !keys.master_key.exists}<span class="tag warn">{t("settings.keys.missing")}</span>{/if}</dd>
        </dl>
        <div class="muted">{t("settings.keys.backup")}</div>
      </section>
    {/if}

    {#if section === "about"}
      <section class="card">
        <h2>{t("settings.about")}</h2>
        {#if version}<div><strong><SafeText value={version.product} /></strong> <SafeText value={version.version} /></div>{/if}
        {#if doctor}<div class="muted"><SafeText value={doctor.platform} /></div>{/if}
      </section>
      {#if available("doctor")}
        <section class="card">
          <div class="card-head">
            <h2>{t("settings.doctor")}</h2>
            <button type="button" disabled={doctorBusy} onclick={runDoctor}>{t("settings.doctor.run")}</button>
          </div>
          {#if doctorBusy}<div class="muted">{t("settings.doctor.running")}</div>{/if}
          {#if doctor}
            <div>{t("settings.doctor.summary", { errors: doctor.summary.errors, warnings: doctor.summary.warnings, infos: doctor.summary.infos })}</div>
            {#each doctor.findings as finding}
              <div class={`finding level-${finding.level}`}>
                <span class="tag">{label("finding", finding.level)}</span>
                <SafeText value={finding.message} mode="content" />
                {#if finding.fix}<div class="hint"><SafeText value={finding.fix} mode="content" /></div>{/if}
              </div>
            {/each}
          {/if}
        </section>
      {/if}
    {/if}
  </div>
</div>
