<script lang="ts">
  // 应用设置（gui.md 第 6.14 节）：显示（遮挡模式）、导入策略、沙箱、密钥、关于与自检。面板与表单页型，左侧小目录。
  // 遮挡模式在这里，不在顶栏（第 3.2 节）；长尾配置键按 config list 自动生成控件，核心加键时这里自动出现。
  import type { ConfigList, DoctorReport, KeyPathInfo, VersionInfo } from "../lib/commands";
  import ConfigField from "../lib/components/ConfigField.svelte";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { label, t, type MessageKey } from "../lib/i18n";
  import { app, available, call, navigate, setMask, type SettingsSection } from "../lib/state.svelte";

  const SECTIONS: { id: SettingsSection; title: MessageKey; prefix?: string; requires: Parameters<typeof available>[0] }[] = [
    { id: "display", title: "settings.display", prefix: "display.", requires: "config.get" },
    { id: "import", title: "settings.import", prefix: "import.", requires: "config.list" },
    { id: "sandbox", title: "settings.sandbox", prefix: "sandbox.", requires: "config.list" },
    { id: "keys", title: "settings.keys", requires: "key.path" },
    { id: "about", title: "settings.about", requires: "version" },
  ];

  const sections = $derived(SECTIONS.filter((section) => available(section.requires)));
  const section = $derived(app.route.page === "settings" ? (app.route.section ?? "display") : "display");

  let config = $state<ConfigList | null>(null);
  let doctor = $state<DoctorReport | null>(null);
  let keys = $state<KeyPathInfo | null>(null);
  let version = $state<VersionInfo | null>(null);
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);
  let busy = $state(false);

  const prefix = $derived(SECTIONS.find((entry) => entry.id === section)?.prefix);
  const entries = $derived(
    (config?.entries ?? []).filter((entry) => prefix && entry.key.startsWith(prefix) && entry.key !== "display.mask_secrets"),
  );

  async function loadConfig(): Promise<void> {
    if (available("config.list")) {
      const outcome = await call<ConfigList>("config.list", {});
      config = outcome.data ?? null;
      error = outcome.ok ? null : (outcome.error ?? null);
    }
  }

  async function runDoctor(): Promise<void> {
    busy = true;
    const outcome = await call<DoctorReport>("doctor", {});
    doctor = outcome.data ?? null;
    error = outcome.data ? null : (outcome.error ?? null);
    busy = false;
  }

  async function toggleMask(): Promise<void> {
    if (app.mask === null) {
      return;
    }
    busy = true;
    const outcome = await setMask(!app.mask);
    error = outcome.ok ? null : (outcome.error ?? null);
    busy = false;
    await loadConfig();
  }

  $effect(() => {
    const current = section;
    if (current === "keys" && !keys) {
      void call<KeyPathInfo>("key.path", {}).then((outcome) => (keys = outcome.data ?? null));
    }
    if (current === "about") {
      if (!version) {
        void call<VersionInfo>("version", {}).then((outcome) => (version = outcome.data ?? null));
      }
      if (!doctor && available("doctor")) {
        void runDoctor();
      }
    }
    if (current === "sandbox" && !doctor && available("doctor")) {
      void runDoctor();
    }
  });

  void loadConfig();
</script>

<div class="settings">
  <nav class="settings-nav">
    <h1>{t("nav.settings")}</h1>
    {#each sections as entry (entry.id)}
      <button type="button" class="nav-item" class:active={section === entry.id} onclick={() => navigate({ page: "settings", section: entry.id })}>
        {t(entry.title)}
      </button>
    {/each}
  </nav>
  <div class="panel-page">
    <ErrorBox {error} />
    {#if section === "display"}
      <section class="card">
        <h2>{t("settings.mask")}</h2>
        <div class="muted">{t("settings.mask.hint")}</div>
        <label class="inline">
          <input type="checkbox" checked={app.mask === true} disabled={app.mask === null || busy} onchange={toggleMask} />
          <span>{app.mask ? t("config.on") : t("config.off")}</span>
        </label>
      </section>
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
            <button type="button" disabled={busy} onclick={runDoctor}>{t("settings.doctor.run")}</button>
          </div>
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
