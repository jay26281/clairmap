<script lang="ts">
  // 外壳：左侧导航、顶栏（当前项目、遮挡模式）、提示栏与页面区。文件拖进窗口的任何位置都进入“导入”页的待导入列表。
  import { onDestroy, onMount } from "svelte";

  import ErrorBox from "./lib/components/ErrorBox.svelte";
  import ProgressView from "./lib/components/ProgressView.svelte";
  import SafeText from "./lib/components/SafeText.svelte";
  import { t, type MessageKey } from "./lib/i18n";
  import { onDragDrop, onProgress } from "./lib/ipc";
  import {
    app,
    applyProgress,
    currentProject,
    dismissNotice,
    navigate,
    setMask,
    stage,
    start,
    projectTitle,
    type Route,
  } from "./lib/state.svelte";
  import Audit from "./pages/Audit.svelte";
  import DocView from "./pages/DocView.svelte";
  import Docs from "./pages/Docs.svelte";
  import Import from "./pages/Import.svelte";
  import Notes from "./pages/Notes.svelte";
  import Parse from "./pages/Parse.svelte";
  import Projects from "./pages/Projects.svelte";

  const NAV: { page: Exclude<Route["page"], "doc">; title: MessageKey }[] = [
    { page: "projects", title: "nav.projects" },
    { page: "import", title: "nav.import" },
    { page: "parse", title: "nav.parse" },
    { page: "docs", title: "nav.docs" },
    { page: "notes", title: "nav.notes" },
    { page: "audit", title: "nav.audit" },
  ];

  let dragging = $state(false);
  let maskError = $state<{ code: string; message: string; hint?: string } | null>(null);
  let maskBusy = $state(false);
  const unlisten: (() => void)[] = [];

  const project = $derived(currentProject());
  const activePage = $derived(app.route.page === "doc" ? "docs" : app.route.page);

  onMount(async () => {
    unlisten.push(await onProgress(applyProgress));
    unlisten.push(
      ...(await onDragDrop({
        enter: () => (dragging = true),
        leave: () => (dragging = false),
        drop: (paths) => {
          dragging = false;
          if (paths.length > 0) {
            stage(paths);
            navigate({ page: "import" });
          }
        },
      })),
    );
    await start();
  });

  onDestroy(() => {
    for (const stop of unlisten) {
      stop();
    }
  });

  async function toggleMask(): Promise<void> {
    if (app.mask === null || maskBusy) {
      return;
    }
    maskBusy = true;
    const outcome = await setMask(!app.mask);
    maskError = outcome.ok ? null : (outcome.error ?? null);
    maskBusy = false;
  }
</script>

{#if app.fatal}
  <main class="center">
    <div class="box error" role="alert"><SafeText value={app.fatal} mode="content" /></div>
  </main>
{:else if !app.ready}
  <main class="center"><div class="muted">{t("app.loading")}</div></main>
{:else}
  <div class="shell" class:dragging>
    <nav class="sidebar">
      <div class="brand">clairmap</div>
      {#each NAV as item}
        <button
          type="button"
          class="nav-item"
          class:active={activePage === item.page}
          onclick={() => navigate({ page: item.page })}
        >
          {t(item.title)}
        </button>
      {/each}
    </nav>
    <div class="main">
      <header class="topbar">
        <div class="current">
          <span class="muted">{t("top.project")}</span>
          {#if project}
            <strong><SafeText value={projectTitle(project)} /></strong>
            {#if project.project_name}<span><SafeText value={project.project_name} /></span>{/if}
            {#if project.is_default}<span class="tag">{t("project.default")}</span>{/if}
          {:else}
            <span class="muted">{t("top.none")}</span>
          {/if}
        </div>
        <label class="switch" title={t("top.mask.title")}>
          <input
            type="checkbox"
            checked={app.mask === true}
            disabled={app.mask === null || maskBusy}
            onchange={toggleMask}
          />
          {t("top.mask")}
        </label>
      </header>
      {#if maskError}<ErrorBox error={maskError} />{/if}
      {#each app.notices as notice (notice.id)}
        <div class="box notice">
          <div class="notice-text"><SafeText value={notice.text} mode="content" /></div>
          <button type="button" onclick={() => dismissNotice(notice.id)}>{t("notice.dismiss")}</button>
        </div>
      {/each}
      {#if app.job && app.route.page !== "parse" && app.route.page !== "import"}
        <ProgressView job={app.job} />
      {/if}
      <section class="page">
        {#if app.route.page === "projects"}
          <Projects />
        {:else if app.route.page === "import"}
          <Import />
        {:else if app.route.page === "parse"}
          <Parse />
        {:else if app.route.page === "docs"}
          {#key `${app.currentId}|${app.route.batch ?? ""}|${app.route.parent ?? ""}`}
            <Docs batch={app.route.batch} parent={app.route.parent} />
          {/key}
        {:else if app.route.page === "doc"}
          {#key app.route.id}
            <DocView id={app.route.id} back={app.route.back} />
          {/key}
        {:else if app.route.page === "notes"}
          <Notes />
        {:else if app.route.page === "audit"}
          {#key app.currentId}
            <Audit />
          {/key}
        {/if}
      </section>
    </div>
    {#if dragging}
      <div class="drop-overlay"><div>{t("import.drop.overlay")}</div></div>
    {/if}
  </div>
{/if}
