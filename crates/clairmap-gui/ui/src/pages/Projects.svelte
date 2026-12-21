<script lang="ts">
  // 管理项目（gui.md 第 6.2 节，PRJ-002、PRJ-004、PRJ-006）：全部项目的表格与行上的动作（设为当前、归档或恢复、删除），以及新建。
  // 删除是破坏性命令：确认框由 Rust 一侧弹出，文字来自核心（SEC-011），这里不另做确认。
  import { onMount } from "svelte";
  import type { ProjectSummary } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { label, t } from "../lib/i18n";
  import { app, available, call, projectTitle, refreshProjects, refreshStats, switchProject } from "../lib/state.svelte";

  let error = $state<{ code: string; message: string; hint?: string } | null>(null);

  /** 进入管理页时重读一次项目清单（#113）：命令行新建的项目也看得见；窗口的当前项目只在它已被删时才换。失败时清单照旧，给“重试”。 */
  let listError = $state<{ code: string; message: string; hint?: string } | null>(null);
  let listBusy = $state(false);
  async function reloadList(): Promise<void> {
    listBusy = true;
    const outcome = await refreshProjects();
    listError = outcome.ok ? null : (outcome.error ?? { code: "INTERNAL", message: t("error.ipc") });
    listBusy = false;
  }
  onMount(() => void reloadList());
  let busy = $state(false);
  let creating = $state(false);
  let companyName = $state("");
  let shortName = $state("");
  let projectName = $state("");

  async function act(name: "project.archive" | "project.unarchive" | "project.delete", project: ProjectSummary): Promise<void> {
    busy = true;
    const outcome = await call(name, { project: project.id });
    error = outcome.ok ? null : (outcome.error ?? null);
    await refreshProjects();
    await refreshStats();
    busy = false;
  }

  async function use(project: ProjectSummary): Promise<void> {
    busy = true;
    const outcome = await switchProject(project.id);
    error = outcome.ok ? null : (outcome.error ?? null);
    busy = false;
  }

  async function create(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    busy = true;
    const name = projectName.trim();
    const outcome = await call("project.create", {
      company_name: companyName.trim(),
      short_name: shortName.trim(),
      ...(name === "" ? {} : { project_name: name }),
    });
    error = outcome.ok ? null : (outcome.error ?? null);
    if (outcome.ok) {
      companyName = "";
      shortName = "";
      projectName = "";
      creating = false;
    }
    await refreshProjects();
    busy = false;
  }
</script>

<div class="panel-page">
  <div class="list-head">
    <h1>{t("projects.title")}</h1>
    {#if available("project.create")}
      <button type="button" class="primary" onclick={() => (creating = !creating)}>{t("projects.create.title")}</button>
    {/if}
  </div>
  <ErrorBox {error} />
  {#if listError}
    <ErrorBox error={listError} />
    <button type="button" class="sm" disabled={listBusy} onclick={() => void reloadList()}>{t("notice.retry")}</button>
  {/if}

  {#if creating}
    <section class="card">
      <form class="form" onsubmit={create}>
        <label>
          <span>{t("projects.company")}</span>
          <input type="text" bind:value={companyName} required maxlength="200" placeholder={t("projects.company.placeholder")} />
        </label>
        <label>
          <span>{t("projects.short")}</span>
          <input type="text" bind:value={shortName} required maxlength="100" placeholder={t("projects.short.placeholder")} />
        </label>
        <label>
          <span>{t("projects.name")}</span>
          <input type="text" bind:value={projectName} maxlength="200" placeholder={t("projects.name.placeholder")} />
        </label>
        <div class="row">
          <button type="submit" class="primary" disabled={busy}>{t("projects.create.submit")}</button>
          <button type="button" onclick={() => (creating = false)}>{t("projects.create.cancel")}</button>
        </div>
      </form>
    </section>
  {/if}

  <table class="grid">
    <thead>
      <tr>
        <th>{t("projects.short")}</th>
        <th>{t("projects.company")}</th>
        <th>{t("projects.name")}</th>
        <th>{t("projects.status")}</th>
        <th></th>
      </tr>
    </thead>
    <tbody>
      {#each app.projects as project (project.id)}
        <tr class:selected={project.id === app.currentId}>
          <td>
            <SafeText value={project.short_name ?? (project.company_name ? "" : projectTitle(project))} />
            {#if project.is_default}<span class="tag">{t("project.default")}</span>{/if}
          </td>
          <td><SafeText value={project.company_name ?? ""} /></td>
          <td><SafeText value={project.project_name ?? ""} /></td>
          <td>{label("project.status", project.status)}</td>
          <td class="actions">
            {#if project.id === app.currentId}
              <span class="tag ok">{t("projects.current")}</span>
            {:else}
              <button type="button" disabled={busy} onclick={() => use(project)}>{t("projects.use")}</button>
            {/if}
            {#if !project.is_default}
              {#if project.status === "archived" && available("project.unarchive")}
                <button type="button" disabled={busy} onclick={() => act("project.unarchive", project)}>{t("projects.unarchive")}</button>
              {:else if project.status === "active" && available("project.archive")}
                <button type="button" disabled={busy} onclick={() => act("project.archive", project)}>{t("projects.archive")}</button>
              {/if}
              {#if available("project.delete")}
                <button type="button" class="danger" disabled={busy} onclick={() => act("project.delete", project)}>{t("projects.delete")}</button>
              {/if}
            {/if}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>
