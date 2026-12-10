<script lang="ts">
  // 项目设置（gui.md 第 6.13 节）：当前项目的基本属性（PRJ-005，`project set`）与危险操作（PRJ-006：归档、恢复、删除）。
  // 原型的其余分区（项目层配置、口令本、资料分类、出机授权、成员、保留期、导出与导入）等对应命令，先不出现。
  // 存储与维护：`doc gc --dry-run` 只预览可回收多少项；物理回收还没有，不放执行按钮。
  // 删除是破坏性命令：确认框由 Rust 一侧弹出，文字来自核心（SEC-011），这里不另做确认。
  // 属性值来自用户输入，显示一律经 SafeText；输入框里的值是表单状态，不当 HTML。
  import { untrack } from "svelte";

  import type { DocGcResult, ProjectDetail, ProjectSetResult } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import { t, type MessageKey } from "../lib/i18n";
  import { gcSummary } from "../lib/lifecycle";
  import { changesOf, formOf, missingRequired, promotes, type ProjectForm, type TextField } from "../lib/project-form";
  import {
    app,
    available,
    call,
    navigate,
    pushNotice,
    refreshProjects,
    refreshStats,
    withProject,
    type ProjectSettingsSection,
  } from "../lib/state.svelte";

  type Failure = { code: string; message: string; hint?: string } | null;

  const SECTIONS: { id: ProjectSettingsSection; title: MessageKey; requires: Parameters<typeof available>[0] }[] = [
    { id: "basic", title: "psettings.basic", requires: "project.set" },
    { id: "storage", title: "psettings.storage", requires: "doc.gc" },
    { id: "danger", title: "psettings.danger", requires: "project.archive" },
  ];
  const sections = $derived(SECTIONS.filter((entry) => available(entry.requires)));
  const section = $derived(app.route.page === "project-settings" ? (app.route.section ?? "basic") : "basic");

  let detail = $state<ProjectDetail | null>(null);
  let form = $state<ProjectForm | null>(null);
  let error = $state<Failure>(null);
  let busy = $state(false);
  let gc = $state<DocGcResult | null>(null);
  let gcBusy = $state(false);

  /** 回收预览：只数，不回收；核心记一条审计（dry_run）。 */
  async function previewGc(): Promise<void> {
    gcBusy = true;
    const outcome = await call<DocGcResult>("doc.gc", withProject({ dry_run: true }));
    gcBusy = false;
    gc = outcome.data ?? null;
    error = outcome.ok ? null : (outcome.error ?? null);
  }

  async function load(): Promise<void> {
    const outcome = await call<ProjectDetail>("project.show", withProject({}));
    detail = outcome.data ?? null;
    form = detail ? formOf(detail) : null;
    error = outcome.ok ? null : (outcome.error ?? null);
  }
  untrack(() => void load());

  const changes = $derived(detail && form ? changesOf(detail, form) : null);
  const missing = $derived(detail && form ? missingRequired(detail, form) : []);
  const promoting = $derived(detail !== null && form !== null && promotes(detail, form));
  const archived = $derived(detail?.status === "archived");

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!detail || !changes || missing.length > 0) {
      return;
    }
    busy = true;
    const outcome = await call<ProjectSetResult>("project.set", { project: detail.id, ...changes });
    error = outcome.ok ? null : (outcome.error ?? null);
    if (outcome.data) {
      detail = outcome.data.project;
      form = formOf(outcome.data.project);
      const promoted = outcome.data.promoted;
      // 转正后核心把当前项目换成了新建的空默认项目：切回刚转正的这个，留在本页，表单里是刚保存的值
      // （界面这时记的当前项目还是旧值，不能拿它判断，转正了就切一次）
      if (promoted && available("project.use")) {
        await call("project.use", { project: outcome.data.project.id });
      }
      await refreshProjects();
      await refreshStats();
      pushNotice(promoted ? t("psettings.promoted") : t("psettings.saved"), { sticky: false });
    }
    busy = false;
  }

  function reset(): void {
    form = detail ? formOf(detail) : null;
  }

  async function act(name: "project.archive" | "project.unarchive" | "project.delete"): Promise<void> {
    if (!detail) {
      return;
    }
    busy = true;
    const title = detail.project_name ?? detail.short_name ?? detail.company_name ?? detail.id;
    const outcome = await call(name, { project: detail.id });
    error = outcome.ok ? null : (outcome.error ?? null);
    await refreshProjects();
    if (outcome.ok && name === "project.delete") {
      // 当前项目没了：回到概览（核心已把当前项目换成别的），并说一声删了哪个
      pushNotice(t("psettings.deleted", { name: title }));
      navigate({ page: "overview" });
    } else {
      await load();
    }
    await refreshStats();
    busy = false;
  }

  type Field = { id: TextField; label: MessageKey; placeholder?: MessageKey; help?: MessageKey; multiline?: boolean };
  const FIELDS: Field[] = [
    { id: "company_name", label: "projects.company", placeholder: "projects.company.placeholder" },
    { id: "short_name", label: "projects.short", placeholder: "projects.short.placeholder" },
    { id: "project_name", label: "projects.name", placeholder: "projects.name.placeholder" },
    { id: "english_name", label: "psettings.english" },
    { id: "uscc", label: "psettings.uscc", help: "psettings.uscc.help" },
    { id: "project_type", label: "psettings.type", placeholder: "psettings.type.placeholder" },
    { id: "period_start", label: "psettings.period.start", placeholder: "psettings.date.placeholder" },
    { id: "period_end", label: "psettings.period.end", placeholder: "psettings.date.placeholder" },
    { id: "authorization", label: "psettings.authorization", placeholder: "psettings.authorization.placeholder" },
    { id: "remark", label: "psettings.remark", multiline: true },
  ];
  const REQUIRED_IDS: readonly TextField[] = ["company_name", "short_name"];
</script>

<div class="settings">
  <nav class="subnav" aria-label={t("nav.psettings")}>
    {#each sections as entry (entry.id)}
      <button type="button" class:on={section === entry.id} onclick={() => navigate({ page: "project-settings", section: entry.id })}>
        {t(entry.title)}
      </button>
    {/each}
  </nav>
  <div class="panel-page">
    <ErrorBox {error} />
    {#if !detail}
      <div class="muted">{t("app.loading")}</div>
    {:else if section === "basic" && form}
      <h2 class="section-h">{t("psettings.basic")}</h2>
      <div class="muted hint">{t("psettings.basic.hint")}</div>
      {#if archived}<div class="box notice">{t("psettings.archived")}</div>{/if}
      <form class="project-form" onsubmit={save}>
        <div class="form-grid">
        {#each FIELDS as field (field.id)}
          <!-- 默认项目可以不填名称（填了就转正），所以不标必填 -->
          {@const required = REQUIRED_IDS.includes(field.id) && !detail.is_default}
          <label class="form-label" for={`pf-${field.id}`}>{t(field.label)}{#if required} *{/if}</label>
          <div>
            {#if field.multiline}
              <textarea id={`pf-${field.id}`} rows="3" maxlength="2000" disabled={archived} bind:value={form[field.id]}></textarea>
            {:else}
              <input
                id={`pf-${field.id}`}
                type="text"
                maxlength="200"
                disabled={archived}
                class:invalid={missing.includes(field.id)}
                placeholder={field.placeholder ? t(field.placeholder) : undefined}
                bind:value={form[field.id]}
              />
            {/if}
            {#if field.help}<div class="form-help">{t(field.help)}</div>{/if}
          </div>
        {/each}
        <label class="form-label" for="pf-aliases">{t("psettings.aliases")}</label>
        <div>
          <input id="pf-aliases" type="text" disabled={archived} placeholder={t("psettings.list.placeholder")} bind:value={form.aliases} />
          <div class="form-help">{t("psettings.aliases.help")}</div>
        </div>
        <label class="form-label" for="pf-tags">{t("psettings.tags")}</label>
        <div>
          <input id="pf-tags" type="text" disabled={archived} placeholder={t("psettings.list.placeholder")} bind:value={form.tags} />
        </div>
        </div>
        <div class="stack form-actions">
          {#if detail.is_default}
            <div class="form-help">{promoting ? t("psettings.promote.now") : t("psettings.promote.hint")}</div>
          {/if}
          {#if missing.length > 0}<div class="form-help danger-text">{t("psettings.required")}</div>{/if}
          <!-- 表单很长：这一栏固定在可视区底部，窗口矮时也看得到保存 -->
          <div class="row">
            <button type="submit" class="primary" disabled={busy || archived || !changes || missing.length > 0}>{t("psettings.save")}</button>
            <button type="button" disabled={busy || !changes} onclick={reset}>{t("psettings.reset")}</button>
          </div>
        </div>
      </form>
    {:else if section === "storage"}
      <h2 class="section-h">{t("psettings.storage")}</h2>
      <div class="card">
        <div class="card-head">
          <h2>{t("gc.title")}</h2>
          <button type="button" disabled={gcBusy || archived} onclick={previewGc}>{t("gc.run")}</button>
        </div>
        <div class="muted">{t("gc.hint")}</div>
        {#if archived}<div class="muted">{t("psettings.archived")}</div>{/if}
        {#if gcBusy}<div class="muted">{t("app.loading")}</div>{/if}
        {#if gc}<div>{gcSummary(gc)}</div>{/if}
      </div>
    {:else if section === "danger"}
      <h2 class="section-h">{t("psettings.danger")}</h2>
      {#if detail.is_default}
        <div class="muted hint">{t("psettings.danger.default")}</div>
      {:else}
        <div class="card danger-row">
          <div class="grow">
            <b>{archived ? t("psettings.unarchive") : t("psettings.archive")}</b>
            <div class="muted">{archived ? t("psettings.unarchive.help") : t("psettings.archive.help")}</div>
          </div>
          {#if archived && available("project.unarchive")}
            <button type="button" disabled={busy} onclick={() => act("project.unarchive")}>{t("projects.unarchive")}</button>
          {:else if !archived}
            <button type="button" disabled={busy} onclick={() => act("project.archive")}>{t("projects.archive")}</button>
          {/if}
        </div>
        {#if available("project.delete")}
          <div class="card danger-row danger-card">
            <div class="grow">
              <b class="danger-text">{t("psettings.delete")}</b>
              <div class="muted">{t("psettings.delete.help")}</div>
            </div>
            <button type="button" class="danger" disabled={busy} onclick={() => act("project.delete")}>{t("projects.delete")}</button>
          </div>
        {/if}
      {/if}
    {/if}
  </div>
</div>
