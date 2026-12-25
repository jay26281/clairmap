<script lang="ts">
  // 外壳（gui.md 第 3.2、4 节）：顶栏（后退前进、项目切换器、查找框、活动、状态、导入、设置）、左栏（由页面注册表生成）、
  // 页面区、浮层与提示条。导航、命令框与快捷键都只读注册表（lib/registry.ts），核心多一组能力时外壳不用改。
  // 文件拖进窗口的任何位置都打开导入面板（D131：先出面板，点“开始导入”才导入）；在页面上粘贴文字打开“记一条”并预填。
  import { onDestroy, onMount } from "svelte";

  import ActivityCenter from "./lib/components/ActivityCenter.svelte";
  import ClassifyDialog from "./lib/components/ClassifyDialog.svelte";
  import { overall, overallMessage } from "./lib/pipeline";
  import { allPaused, currentStatus, startRunner, watchPipeline } from "./lib/pipeline-state.svelte";
  import CommandPalette from "./lib/components/CommandPalette.svelte";
  import Icon from "./lib/components/Icon.svelte";
  import ImportPanel from "./lib/components/ImportPanel.svelte";
  import NoteDialog from "./lib/components/NoteDialog.svelte";
  import ProjectOpening from "./lib/components/ProjectOpening.svelte";
  import ProjectSwitcher from "./lib/components/ProjectSwitcher.svelte";
  import RegisteredDialog from "./lib/components/RegisteredDialog.svelte";
  import QaPanel from "./lib/components/QaPanel.svelte";
  import SafeText from "./lib/components/SafeText.svelte";
  import { label, t } from "./lib/i18n";
  import { onDragDrop, onProgress } from "./lib/ipc";
  import { qa, qaReady, toggleQaPanel } from "./lib/qa-state.svelte";
  import { actionForKey, NAV_GROUPS, navPages } from "./lib/registry";
  import {
    app,
    applyProgress,
    available,
    canGoBack,
    canGoForward,
    closeOverlay,
    currentProject,
    dismissNotice,
    goBack,
    goForward,
    navigate,
    pushNotice,
    throughput,
    openNote,
    openOverlay,
    pendingTotal,
    projectTitle,
    setSidebarCollapsed,
    stage,
    start,
  } from "./lib/state.svelte";
  import Analysis from "./pages/Analysis.svelte";
  import Audit from "./pages/Audit.svelte";
  import Docs from "./pages/Docs.svelte";
  import Overview from "./pages/Overview.svelte";
  import Pending from "./pages/Pending.svelte";
  import Projects from "./pages/Projects.svelte";
  import Qa from "./pages/Qa.svelte";
  import ProjectSettings from "./pages/ProjectSettings.svelte";
  import Entities from "./pages/Entities.svelte";
  import Graph from "./pages/Graph.svelte";
  import Findings from "./pages/Findings.svelte";
  import Search from "./pages/Search.svelte";
  import Settings from "./pages/Settings.svelte";

  let dragging = $state(false);
  let width = $state(1200);
  const unlisten: (() => void)[] = [];

  const project = $derived(currentProject());
  const pending = $derived(pendingTotal());
  // 窗口宽度的断点（第 4.3 节，D137）：960–1180 左栏收成图标。
  const narrow = $derived(width < 1180);
  const collapsed = $derived(app.sidebarCollapsed || narrow);
  const importVisible = $derived(available("import"));
  const settingsVisible = $derived(available("config.get"));
  const qaVisible = $derived(qaReady());
  // 项目库升级完才放出读项目的页面；项目管理与应用设置照常能用。
  const opening = $derived(app.opening !== null && app.route.page !== "projects" && app.route.page !== "settings");

  let htOpen = $state(false);
  // 后台流水线的状态：面板开着 2 秒、关着 5 秒刷新（没有数据来源时什么也不做）。
  const bgStatus = $derived(currentStatus());
  const bgTotal = $derived(bgStatus ? overall(bgStatus) : null);
  const bgMessage = $derived(bgTotal ? overallMessage(bgTotal, allPaused()) : null);
  onDestroy(watchPipeline());
  // 后台推进（gui.md 第 6.16 节）：有数据来源时持续推进当前项目，追平后空闲，写命令完成后唤醒。
  onDestroy(startRunner());

  onMount(async () => {
    unlisten.push(await onProgress(applyProgress));
    unlisten.push(
      ...(await onDragDrop({
        enter: () => (dragging = true),
        leave: () => (dragging = false),
        drop: (paths) => {
          dragging = false;
          if (paths.length === 0) {
            return;
          }
          if (importVisible) {
            // 落点不限：拖进窗口任意处都打开导入面板、预填路径（ING-015、D131）；路径由核心按导入规则校验。
            stage(paths);
          } else {
            // 不能导入时（核心不提供 import）说出来，不悄悄丢掉。
            pushNotice(t("import.drop.unavailable"));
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

  function editable(target: EventTarget | null): boolean {
    return (
      target instanceof HTMLInputElement ||
      target instanceof HTMLTextAreaElement ||
      (target instanceof HTMLElement && target.isContentEditable)
    );
  }

  function onKeydown(event: KeyboardEvent): void {
    if (!app.ready) {
      return;
    }
    if (event.key === "Escape" && app.overlay) {
      event.preventDefault();
      closeOverlay();
      return;
    }
    const action = actionForKey(event);
    if (!action) {
      return;
    }
    // 在输入框里只响应带 Ctrl 的快捷键（Alt+← 留给输入框自己）。
    if (editable(event.target) && !(event.ctrlKey || event.metaKey)) {
      return;
    }
    event.preventDefault();
    if (action.blocked?.()) {
      return;
    }
    void action.run();
  }

  function onPaste(event: ClipboardEvent): void {
    // 页面上（不在输入框里）粘贴文字：打开“记一条”并预填（第 6.11 节）。粘贴的文件路径在 WebView 里拿不到，用拖入或“导入…”。
    if (!app.ready || app.overlay || editable(event.target) || !available("note.add")) {
      return;
    }
    const text = event.clipboardData?.getData("text/plain") ?? "";
    if (text.trim() !== "") {
      event.preventDefault();
      openNote(text);
    }
  }

  function importClick(): void {
    if (project?.status === "archived") {
      navigate({ page: "projects" });
      return;
    }
    openOverlay("import");
  }
</script>

<svelte:window bind:innerWidth={width} onkeydown={onKeydown} onpaste={onPaste} />

{#if app.fatal}
  <main class="center">
    <div class="box error" role="alert"><SafeText value={app.fatal} mode="content" /></div>
  </main>
{:else if !app.ready}
  <main class="center"><div class="muted">{t("app.loading")}</div></main>
{:else}
  <div class="shell" class:collapsed class:dragging>
    <header class="topbar">
      <div class="history">
        <button type="button" class="icon-button" title={t("action.back")} disabled={!canGoBack()} onclick={goBack}>
          <Icon name="back" />
        </button>
        <button type="button" class="icon-button" title={t("action.forward")} disabled={!canGoForward()} onclick={goForward}>
          <Icon name="forward" />
        </button>
      </div>
      <button type="button" class="switcher-button" title={t("action.switch")} onclick={() => openOverlay("switcher")}>
        <Icon name={project?.is_default ? "inbox" : "building"} />
        {#if project}
          <strong class="ell"><SafeText value={projectTitle(project)} /></strong>
          {#if project.project_name}<span class="muted ell"><SafeText value={project.project_name} /></span>{/if}
          {#if project.is_default}<span class="tag">{t("project.default")}</span>{/if}
          {#if project.status === "archived"}<span class="tag warn">{label("project.status", project.status)}</span>{/if}
        {:else}
          <span class="muted">{t("top.none")}</span>
        {/if}
        <Icon name="down" />
      </button>
      <button type="button" class="search-box" onclick={() => openOverlay("palette")}>
        <Icon name="search" />
        <span class="search-text">{t("top.search")}</span>
        <kbd>Ctrl K</kbd>
      </button>
      <div class="top-actions">
        {#if throughput.active}
          <!-- 高吞吐模式（D178）：本进程实际关闭了数据库内存保护时持续显示，点开是说明与“去设置” -->
          <div class="ht-badge-wrap">
            <button type="button" class="ht-badge" aria-expanded={htOpen} onclick={() => (htOpen = !htOpen)}>{t("ht.badge")}</button>
            {#if htOpen}
              <div class="ht-pop" role="dialog" aria-label={t("ht.badge")}>
                <div>{t("ht.actual.on.long")}</div>
                <button type="button" class="link" onclick={() => { htOpen = false; navigate({ page: "settings", section: "performance" }); }}>{t("ht.go.settings")}</button>
              </div>
            {/if}
          </div>
        {/if}
        {#if app.job}
          {@const progress = app.job.progress}
          {@const total = progress ? Math.max(progress.files_seen, progress.completed) : 0}
          <button type="button" class="activity-pill" onclick={() => openOverlay("activity")} title={t("action.activity")}>
            <span class="spin"><Icon name="loader" size={14} /></span>
            <span>{label("progress", app.job.kind)}{#if progress} {progress.completed} / {total}{/if}</span>
            {#if progress && total > 0}<span class="mini-bar"><i style:width="{Math.round((progress.completed / total) * 100)}%"></i></span>{/if}
          </button>
        {:else if bgTotal && (bgTotal.active || bgTotal.failed > 0 || bgTotal.consent > 0)}
          <!-- 后台流水线的全局指示（gui.md 第 6.16 节）：有待办时显示总进度，有失败时带失败数；都追平后收成图标 -->
          <button type="button" class="activity-pill" class:failed={!bgTotal.active && bgTotal.consent === 0} onclick={() => openOverlay("activity")} title={t("action.activity")}>
            {#if bgTotal.active && !allPaused()}<span class="spin"><Icon name="loader" size={14} /></span>{:else if bgTotal.active}<Icon name="pause" size={14} />{/if}
            <span>{bgMessage ? t(bgMessage.key, bgMessage.vars) : ""}</span>
            {#if bgTotal.active && bgTotal.total > 0 && bgTotal.upkeep.length === 0}<span class="mini-bar"><i style:width="{Math.floor((bgTotal.done / bgTotal.total) * 100)}%"></i></span>{/if}
            {#if bgTotal.failed > 0}<span class="pill-failed">{t("pipeline.failed", { count: bgTotal.failed })}</span>{/if}
          </button>
        {:else}
          <button type="button" class="icon-button" onclick={() => openOverlay("activity")} title={t("action.activity")}>
            <Icon name="activity" />
          </button>
        {/if}
        {#if qaVisible && app.route.page !== "qa"}
          <button type="button" class="icon-button" class:on={qa.panel} title={t("action.qa")} onclick={() => toggleQaPanel()}>
            <Icon name="spark" />
          </button>
        {/if}
        {#if importVisible}
          <button type="button" class="primary" onclick={importClick} title={t("action.import")}>
            <Icon name="import" />
            {t("top.import")}
          </button>
        {/if}
        {#if settingsVisible}
          <button type="button" class="icon-button" title={t("nav.settings")} onclick={() => navigate({ page: "settings" })}>
            <Icon name="settings" />
          </button>
        {/if}
      </div>
    </header>

    <nav class="sidebar" aria-label={t("nav.label")}>
      {#each NAV_GROUPS as group}
        {@const pages = navPages(group)}
        {#if pages.length > 0}
          <div class="nav-group {group}">
            {#if !collapsed && (group === "work" || group === "analysis")}
              <div class="nav-group-title">{t(group === "work" ? "nav.group.work" : "nav.group.analysis")}</div>
            {/if}
            {#each pages as page (page.id)}
              <button
                type="button"
                class="nav-item"
                class:active={app.route.page === page.id}
                title={t(page.title)}
                onclick={() => navigate(page.route())}
              >
                <Icon name={page.icon} />
                {#if !collapsed}<span class="nav-text">{t(page.title)}</span>{/if}
                {#if page.id === "pending" && pending > 0}<span class="badge">{pending}</span>{/if}
              </button>
            {/each}
          </div>
        {/if}
      {/each}
      {#if !narrow}
        <button
          type="button"
          class="nav-item collapse-toggle"
          title={t("action.sidebar")}
          onclick={() => setSidebarCollapsed(!app.sidebarCollapsed)}
        >
          <Icon name={app.sidebarCollapsed ? "expand" : "sidebar"} />
          {#if !collapsed}<span class="nav-text">{t("nav.collapse")}</span>{/if}
        </button>
      {/if}
    </nav>

    <main class="workspace">
      {#if project?.status === "archived"}
        <div class="banner warn" role="status">
          {t("banner.archived")}
          <button type="button" onclick={() => navigate({ page: "projects" })}>{t("banner.archived.manage")}</button>
        </div>
      {/if}
      {#if opening}
        <ProjectOpening />
      {:else if app.route.page === "overview"}
        {#key app.currentId}<Overview />{/key}
      {:else if app.route.page === "docs"}
        {#key app.currentId}<Docs />{/key}
      {:else if app.route.page === "search"}
        <Search />
      {:else if app.route.page === "entities"}
        {#key app.currentId}<Entities />{/key}
      {:else if app.route.page === "graph"}
        {#key app.currentId}<Graph />{/key}
      {:else if app.route.page === "findings"}
        {#key app.currentId}<Findings />{/key}
      {:else if app.route.page === "analysis"}
        {#key app.currentId}<Analysis />{/key}
      {:else if app.route.page === "qa"}
        {#key app.currentId}<Qa />{/key}
      {:else if app.route.page === "pending"}
        {#key app.currentId}<Pending />{/key}
      {:else if app.route.page === "audit"}
        {#key app.currentId}<Audit />{/key}
      {:else if app.route.page === "project-settings"}
        {#key app.currentId}<ProjectSettings />{/key}
      {:else if app.route.page === "projects"}
        <Projects />
      {:else if app.route.page === "settings"}
        <Settings />
      {/if}
    </main>

    {#if qa.panel && qaVisible && app.opening === null && app.route.page !== "qa"}
      {#key app.currentId}<QaPanel />{/key}
    {/if}
    {#if app.overlay === "import"}<ImportPanel />{/if}
    {#if app.overlay === "note"}<NoteDialog />{/if}
    {#if app.overlay === "palette"}<CommandPalette />{/if}
    {#if app.overlay === "activity"}<ActivityCenter />{/if}
    {#if app.overlay === "switcher"}<ProjectSwitcher />{/if}
    {#if app.overlay === "classify"}<ClassifyDialog />{/if}
    {#if app.overlay === "registered"}<RegisteredDialog />{/if}

    <div class="toasts" aria-live="polite">
      {#each app.notices as notice (notice.id)}
        <div class="toast">
          <div class="notice-text"><SafeText value={notice.text} mode="content" /></div>
          {#if notice.action}
            {@const action = notice.action}
            <button
              type="button"
              class="link"
              onclick={() => {
                dismissNotice(notice.id);
                if ("route" in action) {
                  navigate(action.route);
                } else {
                  action.run();
                }
              }}>{action.label}</button>
          {/if}
          <button type="button" class="icon-button" title={t("notice.dismiss")} onclick={() => dismissNotice(notice.id)}>
            <Icon name="close" size={14} />
          </button>
        </div>
      {/each}
    </div>

    {#if dragging}
      <div class="drop-overlay"><div>{t("import.drop.overlay")}</div></div>
    {/if}
  </div>
{/if}
