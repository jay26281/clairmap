<script lang="ts">
  // 应用设置（gui.md 第 6.14 节）：显示（遮挡模式）、导入策略、沙箱、模型、规则与词典、密钥、关于与自检。面板与表单页型，左侧小目录。
  // 遮挡模式在这里，不在顶栏（第 3.2 节）；长尾配置键按 config list 自动生成控件，核心加键时这里自动出现。
  import {
    activeText, latestOnly, MEMORY_PROTECTION_ENV, MEMORY_PROTECTION_KEY, MEMORY_PROTECTION_UNREADABLE, needsRestart, outOfStep, protectionSetting,
  } from "../lib/memory-protection";
  import type { ConfigChange, ConfigList, DoctorReport, KeyPathInfo, VersionInfo } from "../lib/commands";
  import ConfigField from "../lib/components/ConfigField.svelte";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import Models from "./Models.svelte";
  import Rules from "./Rules.svelte";
  import { label, t, type MessageKey } from "../lib/i18n";
  import { untrack } from "svelte";

  import { app, available, call, callBackground, callUrgent, navigate, pushNotice, setMask, type SettingsSection } from "../lib/state.svelte";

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
  type Failure = { code: string; message: string; hint?: string };
  /** 配置和自检各留各的错误，后回来的不清掉另一个的。 */
  let configError = $state<Failure | null>(null);
  let doctorError = $state<Failure | null>(null);
  let configLoaded = $state(false);
  /** 遮挡模式开关的结果：失败或没有生效时一定要说出来（安全相关的开关不能悄悄失败）。 */
  let maskError = $state<{ code: string; message: string; hint?: string } | null>(null);
  let maskBusy = $state(false);
  /** 自检正在进行（约十几秒到半分钟，要试启动沙箱）。 */
  let doctorBusy = $state(false);

  const prefix = $derived(SECTIONS.find((entry) => entry.id === section)?.prefix);
  const entries = $derived(
    (config?.entries ?? []).filter((entry) => prefix && entry.key.startsWith(prefix) && entry.key !== "display.mask_secrets"),
  );

  // 自检要十几秒。普通读取一次只跑一条，设置排在它后面的话，改完以后开关要灰十几秒，所以设置走优先的那条道。
  const refreshConfig = latestOnly(
    () => callUrgent<ConfigList>("config.list", {}),
    (outcome) => {
      config = outcome.data ?? null;
      configError = outcome.ok ? null : (outcome.error ?? null);
      configLoaded = true;
    },
    () => {},
  );
  /** 性能分区每次进来、改完、窗口重新得到焦点都要重查：走后台那条道，不挡用户自己点的读取。 */
  let doctorQuietly = false;
  const refreshDoctor = latestOnly(
    () => (doctorQuietly ? callBackground : call)<DoctorReport>("doctor", {}),
    (outcome) => {
      // 有错误级发现时命令以 CHECK_FAILED 结束，结果照样在 data 里。这次没取到就是不知道，不留上一次的。
      doctor = outcome.data ?? null;
      doctorError = outcome.data ? null : (outcome.error ?? null);
    },
    (on) => (doctorBusy = on),
  );

  async function loadConfig(): Promise<void> {
    if (available("config.list")) {
      await refreshConfig();
    }
  }

  async function runDoctor(quietly = false): Promise<void> {
    doctorQuietly = quietly;
    if (available("doctor")) {
      await refreshDoctor();
    }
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
      if ((current === "about" || current === "sandbox") && !doctor && !doctorBusy) {
        void runDoctor();
      }
      // 这一项可能在命令行或直接改文件改过：每次进来都重取，不用上一次的。
      if (current === "performance") {
        void refreshProtection();
      }
    });
  });

  // —— 性能：数据库内存保护（D202，gui.md 第 6.14 节） ——
  const protection = $derived(doctor?.database_memory_protection ?? null);
  const protectionValue = $derived(protectionSetting({ loaded: configLoaded, entries: config?.entries }, protection, doctorBusy));
  const protectionEnv = $derived(doctor?.findings.find((finding) => finding.code === MEMORY_PROTECTION_ENV) ?? null);
  const protectionUnreadable = $derived(doctor?.findings.find((finding) => finding.code === MEMORY_PROTECTION_UNREADABLE) ?? null);
  let protectionBusy = $state(false);
  let protectionError = $state<Failure | null>(null);
  /** 正在保存时窗口得到过焦点：存完补查一次。 */
  let focusedWhileSaving = false;

  /** `again`：两份回复对不上（查的当口又改过）时再查一次，只补一次。 */
  async function refreshProtection(again = true): Promise<void> {
    await Promise.all([loadConfig(), runDoctor(true)]);
    if (again && !protectionBusy && outOfStep(protectionValue, protection)) {
      await refreshProtection(false);
    }
  }

  // 桌面开着、另在命令行或文件里改了设置：回到窗口时重取，不等用户换页。
  function onWindowFocus(): void {
    if (section !== "performance") {
      return;
    }
    if (protectionBusy) {
      focusedWhileSaving = true;
    } else {
      void refreshProtection();
    }
  }

  /** 开不用确认。关回去时确认框只在 Rust 一侧弹，文字由核心给；点了取消，核心什么也不改。 */
  async function setProtection(event: Event & { currentTarget: HTMLInputElement }): Promise<void> {
    const on = event.currentTarget.checked;
    // 开关始终显示核心里的设置：先拨回去，改成了再跟着新结果变。
    event.currentTarget.checked = !on;
    if (protectionBusy) {
      return;
    }
    protectionBusy = true;
    const outcome = await call<ConfigChange>("config.set", { key: MEMORY_PROTECTION_KEY, value: on ? "true" : "false" });
    protectionError = outcome.ok ? null : (outcome.error ?? null);
    void runDoctor(true);
    await loadConfig();
    protectionBusy = false;
    if (focusedWhileSaving) {
      focusedWhileSaving = false;
      void refreshProtection();
    }
  }

  void loadConfig();
</script>

<svelte:window onfocus={onWindowFocus} />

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
    <ErrorBox error={configError} />
    <ErrorBox error={doctorError} />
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
        <h3>{t("mp.title")}</h3>
        <p class="muted">{t("mp.explain")}</p>
        {#if protectionValue === "on" || protectionValue === "off"}
          <label class="switch-row">
            <input
              type="checkbox"
              class="switch"
              role="switch"
              aria-label={t("mp.title")}
              checked={protectionValue === "on"}
              disabled={protectionBusy}
              onchange={setProtection}
            />
            <span class="muted">{protectionBusy ? t("mp.saving") : protectionValue === "on" ? t("mp.on") : t("mp.off")}</span>
          </label>
        {/if}
        <div class="mp-state">
          <span>{t("mp.configured")}</span>
          <strong>
            {#if protectionValue === "on"}{t("mp.on")}
            {:else if protectionValue === "off"}{t("mp.off")}
            {:else if protectionValue === "loading"}{t("mp.checking")}
            {:else if protectionValue === "unsupported"}{t("mp.pending.core")}
            {:else if protectionValue === "unreadable"}{t("mp.unreadable")}
            {:else}{t("mp.unknown")}{/if}
          </strong>
          <span>{t("mp.actual")}</span>
          <strong>{t(activeText(protection, doctorBusy))}</strong>
        </div>
        {#if needsRestart(protectionValue, protection)}<div class="box notice">{t("mp.restart")}</div>{/if}
        {#if protectionUnreadable}<div class="box warn">{protectionUnreadable.message}</div>{/if}
        {#if protectionEnv}<div class="box warn">{protectionEnv.message}</div>{/if}
        <ErrorBox error={protectionError} />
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
            <button type="button" disabled={doctorBusy} onclick={() => void runDoctor()}>{t("settings.doctor.run")}</button>
          </div>
          {#if doctorBusy}<div class="muted">{t("settings.doctor.running")}</div>{/if}
          {#if doctor}
            <div>{t("mp.title")}：{t(activeText(protection, doctorBusy))}</div>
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
