<script lang="ts">
  // 项目切换器（gui.md 第 6.2 节，PRJ-004）：搜索、全部项目（按公司分组）、“新建项目…”“管理项目…”。
  // 切换项目时清空当前位置与浮层，回到概览；活动中心里别的项目的任务继续跑。
  import { onMount } from "svelte";
  import type { ProjectSummary } from "../commands";
  import { label, t } from "../i18n";
  import { app, navigate, projectTitle, refreshProjects, switchProject } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import Overlay from "./Overlay.svelte";
  import SafeText from "./SafeText.svelte";

  let query = $state("");
  let busy = $state(false);
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);

  /** 打开时重读一次项目清单（#113）：命令行新建的项目也看得见；窗口的当前项目只在它已被删时才换。失败时清单照旧，给“重试”。 */
  let listError = $state<{ code: string; message: string; hint?: string } | null>(null);
  let listBusy = $state(false);
  async function reloadList(): Promise<void> {
    listBusy = true;
    const outcome = await refreshProjects();
    listError = outcome.ok ? null : (outcome.error ?? { code: "INTERNAL", message: t("error.ipc") });
    listBusy = false;
  }
  onMount(() => void reloadList());

  function haystack(project: ProjectSummary): string {
    return [project.short_name, project.company_name, project.project_name, project.is_default ? t("project.default.name") : ""]
      .filter(Boolean)
      .join(" ")
      .toLowerCase();
  }

  const groups = $derived.by(() => {
    const needle = query.trim().toLowerCase();
    const matched = app.projects.filter((project) => needle === "" || haystack(project).includes(needle));
    const byCompany = new Map<string, ProjectSummary[]>();
    for (const project of matched) {
      const key = project.company_name ?? (project.is_default ? t("project.default.name") : "");
      byCompany.set(key, [...(byCompany.get(key) ?? []), project]);
    }
    return [...byCompany.entries()];
  });

  async function use(project: ProjectSummary): Promise<void> {
    if (project.id === app.currentId) {
      navigate({ page: "overview" });
      return;
    }
    busy = true;
    const outcome = await switchProject(project.id);
    error = outcome.ok ? null : (outcome.error ?? null);
    busy = false;
  }
</script>

<Overlay title={t("switcher.title")}>
  <input type="search" class="wide-input" bind:value={query} placeholder={t("switcher.search")} />
  <ErrorBox {error} />
  {#if listError}
    <ErrorBox error={listError} />
    <button type="button" class="sm" disabled={listBusy} onclick={() => void reloadList()}>{t("notice.retry")}</button>
  {/if}
  <div class="pick-list">
    {#each groups as [company, projects] (company)}
      <div class="pick-group"><SafeText value={company} /></div>
      {#each projects as project (project.id)}
        <button type="button" class="pick-item" class:active={project.id === app.currentId} disabled={busy} onclick={() => use(project)}>
          <strong><SafeText value={projectTitle(project)} /></strong>
          {#if project.project_name}<span class="muted"><SafeText value={project.project_name} /></span>{/if}
          {#if project.is_default}<span class="tag">{t("project.default")}</span>{/if}
          {#if project.status !== "active"}<span class="tag">{label("project.status", project.status)}</span>{/if}
        </button>
      {/each}
    {:else}
      <div class="muted">{t("switcher.empty")}</div>
    {/each}
  </div>
  <div class="row end">
    <button type="button" onclick={() => navigate({ page: "projects" })}>{t("switcher.manage")}</button>
  </div>
</Overlay>
