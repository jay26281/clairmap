<script lang="ts">
  // 项目列表、切换与新建（PRJ-002、PRJ-004）。
  import type { ProjectSummary } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { label, t } from "../lib/i18n";
  import { app, call, projectTitle, refreshProjects } from "../lib/state.svelte";

  let error = $state<{ code: string; message: string; hint?: string } | null>(null);
  let busy = $state(false);
  let companyName = $state("");
  let shortName = $state("");
  let projectName = $state("");

  async function use(project: ProjectSummary): Promise<void> {
    busy = true;
    const outcome = await call("project.use", { project: project.id });
    error = outcome.ok ? null : (outcome.error ?? null);
    await refreshProjects();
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
    }
    await refreshProjects();
    busy = false;
  }
</script>

<h1>{t("projects.title")}</h1>
<ErrorBox {error} />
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
        </td>
      </tr>
    {/each}
  </tbody>
</table>

<h2>{t("projects.create.title")}</h2>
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
  <div>
    <button type="submit" class="primary" disabled={busy}>{t("projects.create.submit")}</button>
  </div>
</form>
