<script lang="ts">
  // 检索（gui.md 第 6.6 节，G3；SCH-001，command-api.md 第 16 章）：大输入框 + 按文档分组的结果。
  // 核心的 search text 是连续字面匹配（ASCII 大小写不敏感，标点与空格有意义，不作语法），只给命中、不给总数；
  // 结果按文档分组，每条带上下文片段（命中处高亮）与定位，点开在阅读器里定位到那一块并查找检索词。
  // 遮挡模式下核心不给片段，照它的输出省略（ADR-0046：检索不做 --reveal、不做点击查看明文）。
  // 索引没建好或落后时给出状态与“补建索引”（search index-run）。跨项目开关只在核心的 search.text 有 all_projects 参数时出现（PRJ-010）。
  import { indexPercent } from "../lib/pipeline";
  import { currentStatus, pipelineSource } from "../lib/pipeline-state.svelte";
  import { untrack } from "svelte";

  import type { DocDetail, IndexRun, IndexStatus, ProjectDetail, SearchHit, SearchProject, SearchText } from "../lib/commands";
  import ErrorBox from "../lib/components/ErrorBox.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import SafeText from "../lib/components/SafeText.svelte";
  import { label, t } from "../lib/i18n";
  import { DOCUMENT_TYPE } from "../lib/registry";
  import { excerptParts, lineBreaks } from "../lib/search";
  import { crossProjectHint, inReadingOrder, maskState, resultMasked, sameKey, type SearchKey, type SearchOutcome, type SearchRequest, SearchSession } from "../lib/search-session";
  import {
    app,
    available,
    call,
    callPage,
    hasArg,
    navigate,
    projectArchived,
    projectLabelById,
    replaceRoute,
    setInspectorOpen,
    switchProject,
    withProject,
  } from "../lib/state.svelte";

  type Failure = { code: string; message: string; hint?: string } | null;

  const LIMIT_STEP = 50;
  const LIMIT_MAX = 200;

  const route = $derived(app.route.page === "search" ? app.route : null);
  const crossAvailable = $derived(hasArg("search.text", "all_projects"));
  // 只查一份文档（试用反馈 46 号）：核心 search.text 有 doc 参数时才带；从阅读器“用检索查整份资料”跳来时路由里有 doc。
  const docAvailable = $derived(hasArg("search.text", "doc"));

  let input = $state(untrack(() => (app.route.page === "search" ? (app.route.query ?? "") : "")));
  let allProjects = $state(untrack(() => (app.route.page === "search" ? (app.route.allProjects ?? false) : false)));
  let scopeDoc = $state<string | null>(untrack(() => (app.route.page === "search" ? (app.route.doc ?? null) : null)));
  let limit = $state(LIMIT_STEP);
  let result = $state<SearchText | null>(null);
  let searched = $state("");
  let error = $state<Failure>(null);
  let loading = $state(false);

  let index = $state<IndexStatus | null>(null);
  let indexBusy = $state(false);
  let indexError = $state<Failure>(null);
  let indexNote = $state("");

  /** 文档名：按（项目、文档）取一次 doc.show（不带正文）。 */
  let names = $state<Record<string, string>>({});
  /** 取文件名时结果的遮挡状态（还没有结果时为 null）。 */
  let namesMasked: boolean | null = null;
  let inputEl = $state<HTMLInputElement | null>(null);

  interface Group {
    key: string;
    project: string;
    document: string;
    hits: SearchHit[];
  }

  const groups = $derived.by((): Group[] => {
    const out = new Map<string, Group>();
    for (const hit of inReadingOrder(result?.hits ?? [])) {
      const key = `${hit.project_id}/${hit.document_id}`;
      let group = out.get(key);
      if (!group) {
        group = { key, project: hit.project_id, document: hit.document_id, hits: [] };
        out.set(key, group);
      }
      group.hits.push(hit);
    }
    return [...out.values()];
  });

  /** 没有完整检索到的项目（索引未建、落后、预算用尽等）。 */
  // 单项目时，索引本身的缺口（未建、补建中、落后、格式旧）已在顶上的索引框里说了，这里只留预算等其余原因。
  const gaps = $derived<SearchProject[]>(
    (result?.projects ?? []).filter(
      (project) =>
        (project.state !== "searched" || project.budget) &&
        !(indexAttention && result?.scope === "project" && project.project_id === app.currentId && project.state !== "budget" && !project.budget),
    ),
  );
  // 一个项目都没真正检索（索引未建等）时不说“没有找到”：缺口提示已经说明了原因。
  const searchedAny = $derived((result?.projects ?? []).length === 0 || (result?.projects ?? []).some((project) => project.state !== "unbuilt" && project.state !== "incompatible"));
  const masked = $derived((result?.projects ?? []).some((project) => project.masked));
  const noIr = $derived((result?.projects ?? []).some((project) => project.no_effective_ir === true));
  // 后台流水线（D176）：有数据来源时，索引由后台自动建完，这里只显示进度；“补建”“重建”“重试失败的”降为“更多”里的诊断入口。
  const pipelineOn = pipelineSource() !== null;
  const indexProgress = $derived(pipelineOn ? indexPercent(currentStatus()) : null);
  const indexAttention = $derived(index !== null && (index.state !== "ready" || index.pending > 0 || index.failed > 0));

  /** 一次检索的条件：跨项目只在核心支持时算数；只查一份文档时不跨项目。 */
  function makeKey(query: string, cross: boolean, doc: string | null): SearchKey {
    const scoped = docAvailable ? doc : null;
    return { query, allProjects: scoped === null && crossAvailable && cross, doc: scoped };
  }

  /** 索引还没追平：有后台流水线时看后台的索引进度，没有时看索引状态。 */
  const behindNow = $derived(pipelineOn ? indexProgress !== null : indexAttention);

  // 请求控制（试用反馈 27 号）：一次回车只发一次、只认最后发出的那次、索引追平那一刻自动重查一次（lib/search-session.ts）。
  const session = new SearchSession({
    send: (request: SearchRequest): Promise<SearchOutcome> => {
      if (!request.refresh) {
        void refreshIndex();
      }
      const { query, allProjects: cross, doc } = request.key;
      const params = { query, limit: request.limit, ...(cross ? { all_projects: true } : {}), ...(doc ? { doc } : {}) };
      return call<SearchText>("search.text", cross ? params : withProject(params));
    },
    onLoading: (value) => {
      if (value) {
        indexUpdated = session.prompt;
      }
      loading = value;
    },
    onResult: (request, outcome) => {
      // 部分成功（PARTIAL）时既有结果也有错误：两样都显示。
      error = outcome.ok ? null : (outcome.error ?? null);
      if (outcome.data) {
        result = outcome.data;
        searched = request.key.query;
        // 结果的遮挡状态和取文件名时不同（遮挡刚打开或关掉）：文件名缓存作废，重取
        const masked = resultMasked(outcome.data);
        if (namesMasked !== null && masked !== namesMasked) {
          names = {};
        }
        namesMasked = masked;
        void loadNames(outcome.data.hits);
      }
    },
  });

  // 路由里带着检索词进来（命令框“在资料里检索”、从阅读器跳来或后退回来）：直接检索。
  // 回车时 submit 已经发了同一个检索、又把它写进路由，这里核对到是同一个就不再发（以前会再发一次，后回来的旧结果盖掉新结果）。
  $effect(() => {
    const wanted = route?.query ?? "";
    const cross = route?.allProjects ?? false;
    const doc = route?.doc ?? null;
    untrack(() => {
      const key = makeKey(wanted, cross, doc);
      if (wanted === "" || sameKey(session.key, key)) {
        return;
      }
      input = wanted;
      allProjects = cross;
      scopeDoc = doc;
      limit = LIMIT_STEP;
      void session.ensure(key, limit, behindNow);
    });
  });

  // 索引每一次从“没追平”变成“追平”：页面上有结果就提示“索引已更新，点这里重新检索”，不自己换结果
  // （UI-BATCH-2：用户正在看的那一条不会跳走；以前只在第一次追平时自动重查，之后再追平就停在旧结果上）。
  let indexUpdated = $state(false);
  let wasBehind = untrack(() => behindNow);
  $effect(() => {
    const now = behindNow;
    untrack(() => {
      if (wasBehind && !now) {
        indexUpdated = session.caughtUp();
      }
      wasBehind = now;
    });
  });

  /** 用原来的条件重新检索（点了提示，或遮挡变了）。 */
  function rerun(): void {
    void session.rerun();
  }

  // 遮挡状态（本机层 app.mask 与项目层 project.show 的 config 合成）一变，就重取当前结果并清掉文件名缓存
  // （UI-BATCH-2：关掉遮挡后组头文件名曾停在“******”）。本机层在设置里切换后当场重读；项目层只能在命令行改，
  // 窗口重新获得焦点、页面重新可见时取一次 project.show。
  let projectConfig = $state<{ key: string; value: unknown }[] | null>(null);
  async function loadProjectMask(): Promise<void> {
    if (!available("project.show")) {
      projectConfig = [];
      return;
    }
    const outcome = await call<ProjectDetail>("project.show", withProject({}));
    if (outcome.data) {
      projectConfig = outcome.data.config ?? [];
    }
  }
  $effect(() => {
    const state = maskState(app.mask, projectConfig);
    untrack(() => {
      // 项目层还没取到时不算数，免得一进页面就重取
      if (projectConfig === null) {
        return;
      }
      if (session.maskChanged(state)) {
        names = {};
        rerun();
      }
    });
  });

  // 只查的那份文档的名字
  $effect(() => {
    const doc = scopeDoc;
    const project = app.currentId;
    untrack(() => {
      if (doc && project && names[`${project}/${doc}`] === undefined) {
        void loadNames([{ project_id: project, document_id: doc } as SearchHit]);
      }
    });
  });

  async function loadIndex(): Promise<void> {
    if (available("search.index-status")) {
      const outcome = await call<IndexStatus>("search.index-status", withProject({}));
      index = outcome.data ?? null;
    }
  }

  /** 重新取索引状态（每次检索、页面重新获得焦点时）：命令行里补完索引后，横幅与上次补建的提示跟着更新。 */
  async function refreshIndex(): Promise<void> {
    if (indexBusy) {
      return;
    }
    const before = index;
    await loadIndex();
    if (before && index && (before.pending !== index.pending || before.failed !== index.failed || before.state !== index.state)) {
      indexNote = "";
    }
  }

  /** 按输入框与当前范围发一次检索（回车、显示更多、补建索引之后）。 */
  async function runSearch(fresh = true): Promise<void> {
    const query = input.trim();
    if (query === "") {
      return;
    }
    await session.run(makeKey(query, allProjects, scopeDoc), limit, behindNow, !fresh);
  }

  async function loadNames(hits: Pick<SearchHit, "project_id" | "document_id">[]): Promise<void> {
    const wanted = [...new Map(hits.map((hit) => [`${hit.project_id}/${hit.document_id}`, hit])).values()].filter(
      (hit) => names[`${hit.project_id}/${hit.document_id}`] === undefined,
    );
    let next = 0;
    const worker = async (): Promise<void> => {
      while (next < wanted.length) {
        const hit = wanted[next];
        next += 1;
        if (!hit) {
          continue;
        }
        const outcome = await callPage<DocDetail>("doc.show", { document: hit.document_id, project: hit.project_id });
        const doc = outcome.data?.document;
        names[`${hit.project_id}/${hit.document_id}`] = doc ? DOCUMENT_TYPE.name(doc) || t("docs.note.untitled") : hit.document_id;
      }
    };
    await Promise.all(Array.from({ length: 6 }, worker));
  }

  function submit(event?: SubmitEvent): void {
    event?.preventDefault();
    const query = input.trim();
    if (query === "") {
      return;
    }
    limit = LIMIT_STEP;
    // 先发（同步记下这次检索），再把检索写进路由（不进历史，从阅读器后退回来时还在）：路由的核对看到同一个检索就不再发。
    const key = makeKey(query, allProjects, scopeDoc);
    void runSearch();
    replaceRoute({ page: "search", query, ...(key.allProjects ? { allProjects: true } : {}), ...(key.doc ? { doc: key.doc } : {}) });
  }

  /** 去掉“只查这一份”，改查全项目。 */
  function clearScope(): void {
    scopeDoc = null;
    if (input.trim() !== "") {
      submit();
    } else {
      replaceRoute({ page: "search" });
    }
  }

  /** 没有单独的“检索”按钮（原型）：回车就查；输入法组字时的回车不算。 */
  function onInputKey(event: KeyboardEvent): void {
    if (event.key === "Enter" && !event.isComposing) {
      event.preventDefault();
      submit();
    }
  }

  /** “跨项目”是开关按钮（原型）：切换后已有检索词时立刻重查。 */
  function toggleCross(): void {
    allProjects = !allProjects;
    if (input.trim() !== "") {
      submit();
    }
  }

  function showMore(): void {
    limit = Math.min(limit + LIMIT_STEP, LIMIT_MAX);
    if (session.key !== null) {
      void session.run(session.key, limit, behindNow);
    }
  }

  async function runIndex(mode: "continue" | "retry_failed" | "rebuild"): Promise<void> {
    indexBusy = true;
    indexError = null;
    indexNote = "";
    const params = mode === "rebuild" ? { rebuild: true } : mode === "retry_failed" ? { retry_failed: true } : {};
    const outcome = await call<IndexRun>("search.index-run", withProject(params));
    indexBusy = false;
    if (outcome.data) {
      index = outcome.data.index;
      indexNote =
        outcome.data.remaining > 0
          ? t("search.index.run.partial", { indexed: outcome.data.indexed, remaining: outcome.data.remaining })
          : t("search.index.run.done", { indexed: outcome.data.indexed });
    }
    if (!outcome.ok) {
      indexError = outcome.error ?? null;
    }
    await loadIndex();
    if (session.key !== null) {
      await session.run(session.key, limit, behindNow, true);
    }
  }

  function locationText(hit: SearchHit): string {
    const parts: string[] = [];
    const locator = hit.locator;
    const location = hit.location;
    if (locator?.member) {
      parts.push(t("search.loc.member", { member: locator.member }));
    }
    if (locator?.sheet) {
      parts.push(t("search.loc.sheet", { sheet: locator.sheet }));
    }
    if (locator?.cell) {
      parts.push(t("search.loc.cell", { cell: locator.cell }));
    }
    if (locator?.slide) {
      parts.push(t("search.loc.slide", { slide: locator.slide }));
    }
    const page = locator?.page ?? (location.type === "block" ? location.page : null);
    if (page) {
      parts.push(t("search.loc.page", { page }));
    }
    const lineStart = locator?.line_start ?? (location.type === "block" ? location.line_start : null);
    const lineEnd = locator?.line_end ?? (location.type === "block" ? location.line_end : null);
    if (lineStart) {
      parts.push(
        lineEnd && lineEnd !== lineStart ? t("search.loc.lines", { start: lineStart, end: lineEnd }) : t("search.loc.line", { line: lineStart }),
      );
    }
    if (parts.length === 0 && location.type === "block") {
      parts.push(t("search.loc.block", { seq: location.block_seq + 1 }));
    }
    return parts.join(" · ");
  }

  /** 结果的项目标签（#129）：统一的称呼，当前项目标出来；不显示项目 ID。 */
  function projectName(id: string): string {
    const name = projectLabelById(id);
    return id === app.currentId ? t("search.project.current", { name }) : name;
  }

  async function open(hit: SearchHit): Promise<void> {
    if (hit.project_id !== app.currentId) {
      const switched = await switchProject(hit.project_id);
      if (!switched.ok) {
        error = switched.error ?? null;
        return;
      }
      // 等升级的时候又换到了别的项目：不再跳过去。
      if (app.currentId !== hit.project_id) {
        return;
      }
    }
    const at =
      hit.kind === "body" && hit.location.type === "block"
        ? { generation: hit.location.generation, seq: hit.location.block_seq, query: searched }
        : hit.kind === "note_text"
          ? { query: searched }
          : undefined;
    // 文件名与来源的命中：打开文档、展开检视器（出处在那里）。
    if (hit.kind === "file_name" || hit.kind === "source") {
      setInspectorOpen(true);
    }
    const note = hit.location.type === "note" ? hit.location.note_id : undefined;
    navigate({ page: "docs", filters: {}, doc: hit.document_id, ...(at ? { at } : {}), ...(note ? { note } : {}) });
  }

  void loadIndex();
  void loadProjectMask();
  $effect(() => {
    inputEl?.focus();
  });

  function onVisibility(): void {
    if (document.visibilityState === "visible") {
      void refreshIndex();
      void loadProjectMask();
    }
  }
</script>

<svelte:window
  onfocus={() => {
    void refreshIndex();
    void loadProjectMask();
  }}
/>
<svelte:document onvisibilitychange={onVisibility} />

<div class="panel-page search-page">
  <form class="search-form" onsubmit={submit}>
    <label class="search-field">
      <Icon name="search" />
      <input
        bind:this={inputEl}
        type="search"
        class="search-input"
        bind:value={input}
        maxlength={256}
        placeholder={t("search.placeholder")}
        aria-label={t("search.title")}
        onkeydown={onInputKey}
      />
    </label>
    {#if crossAvailable && !(docAvailable && scopeDoc)}
      <button type="button" class:on={allProjects} aria-pressed={allProjects} title={t("search.all.projects")} onclick={toggleCross}>
        {t("search.cross")}
      </button>
    {/if}
  </form>
  <div class="search-hint">{t("search.syntax")}</div>
  {#if docAvailable && scopeDoc}
    <div class="search-scope row">
      <span class="tag">{t("search.scope.doc")}<SafeText value={names[`${app.currentId}/${scopeDoc}`] ?? t("app.loading")} /></span>
      <button type="button" class="link" onclick={clearScope}>{t("search.scope.clear")}</button>
    </div>
  {/if}

  {#if pipelineOn}
    {#if indexProgress !== null}
      <div class="banner-box search-index">
        <div>{t("search.index.progress", { percent: indexProgress })}</div>
        <div class="muted small">{t("search.index.background")}</div>
      </div>
    {/if}
    {#if indexAttention && index && available("search.index-run")}
      {@const incompatible = index.state === "incompatible"}
      {@const failedTargets = index.failed}
      <!-- 诊断入口（D176）：平时不用，后台会自动建完 -->
      <details class="search-index-more">
        <summary>{t("search.index.more")}</summary>
        <div class="row">
          <button type="button" disabled={indexBusy} onclick={() => runIndex(incompatible ? "rebuild" : "continue")}>{t(incompatible ? "search.index.rebuild" : "search.index.run")}</button>
          {#if failedTargets > 0}
            <button type="button" disabled={indexBusy} onclick={() => runIndex("retry_failed")}>{t("search.index.retry")}</button>
          {/if}
          {#if indexBusy}<span class="muted">{t("search.index.running")}</span>{/if}
        </div>
      </details>
    {/if}
  {:else}
    {#if indexAttention && index}
      <div class="banner-box search-index">
        <div>
          {#if index.state !== "ready" || index.pending > 0}{label("search.index.state", index.state)}{/if}{#if index.pending > 0}{t("search.index.pending", { count: index.pending })}{/if}{#if index.failed > 0}{t("search.index.failed", { count: index.failed })}{/if}
        </div>
        {#if available("search.index-run")}
          <div class="row">
            {#if index.state === "incompatible"}
              <button type="button" disabled={indexBusy} onclick={() => runIndex("rebuild")}>{t("search.index.rebuild")}</button>
            {:else}
              {#if index.state !== "ready" || index.pending > 0}
                <button type="button" disabled={indexBusy} onclick={() => runIndex("continue")}>{t("search.index.run")}</button>
              {/if}
              {#if index.failed > 0}
                <button type="button" disabled={indexBusy} onclick={() => runIndex("retry_failed")}>{t("search.index.retry")}</button>
              {/if}
            {/if}
            {#if indexBusy}<span class="muted">{t("search.index.running")}</span>{/if}
          </div>
          {#if projectArchived()}<div class="muted">{t("search.index.archived")}</div>{/if}
        {/if}
      </div>
    {/if}
  {/if}
  {#if indexNote}<div class="muted">{indexNote}</div>{/if}
  <ErrorBox error={indexError} />
  <ErrorBox {error} />

  {#if loading && !result}
    <div class="muted">{t("search.loading")}</div>
  {/if}

  {#if result}
    {#if indexUpdated}
      <div class="box search-index-updated">
        {t("search.index.updated")}
        <button type="button" class="link" disabled={loading} onclick={rerun}>{t("search.index.updated.rerun")}</button>
      </div>
    {/if}
    {#each gaps as gap (gap.project_id)}
      <div class="box warn">
        {#if result.scope !== "project"}<span class="tag"><SafeText value={projectName(gap.project_id)} /></span>{/if}
        {label("search.gap", gap.state)}
        {#if gap.budget && gap.state !== "budget"}{t("search.gap.budget")}{/if}
      </div>
    {/each}
    {#if masked}<div class="box">{t("search.masked")}</div>{/if}
    {#if crossProjectHint(result, app.currentId)}<div class="muted">{t("search.cross.hint")}</div>{/if}
    {#if noIr}<div class="muted">{t("search.no.ir")}</div>{/if}

    <div class="search-summary muted">
      {#if result.hits.length === 0 && searchedAny}
        {t("search.empty")}
      {:else}
        {t("search.count", { hits: result.hits.length, docs: groups.length })}
        {#if result.more}{t("search.more.exists")}{/if}
      {/if}
      {#if result.truncated}{t("search.truncated")}{/if}
      {#if result.not_visited_projects > 0}{t("search.not.visited", { count: result.not_visited_projects })}{/if}
    </div>

    {#each groups as group (group.key)}
      <section class="card search-group">
        <div class="card-head">
          <h2 class="search-doc">
            <Icon name="file" />
            <SafeText value={names[group.key] ?? t("app.loading")} />
          </h2>
          {#if result.scope !== "project"}<span class="tag"><SafeText value={projectName(group.project)} /></span>{/if}
          <span class="muted">{t("search.group.hits", { count: group.hits.length })}</span>
        </div>
        {#each group.hits as hit, position (position)}
          {@const parts = excerptParts(hit)}
          <button type="button" class="search-hit" onclick={() => open(hit)}>
            <span class="search-hit-meta muted">
              <span class="tag">{label("search.kind", hit.kind)}</span>
              {#if hit.field !== "text" && hit.field !== "note_text" && hit.field !== "file_name"}<span>{label("search.field", hit.field)}</span>{/if}
              <span>{locationText(hit)}</span>
              {#if hit.hidden === "revision"}<span class="tag warn-tag">{t("search.hit.revision")}</span>{:else if hit.hidden}<span class="tag warn-tag">{label("hidden", hit.hidden)}</span>{/if}
            </span>
            {#if parts}
              <span class="search-excerpt reading">
                {#if hit.context?.before}<span class="search-context"><SafeText value={lineBreaks(hit.context.before)} mode="content" /></span>{/if}{#if hit.excerpt?.cut_before}…{/if}<SafeText value={parts.before} mode="content" />{#if parts.match !== ""}<mark class="find"><SafeText value={parts.match} mode="content" /></mark>{/if}<SafeText value={parts.after} mode="content" />{#if hit.excerpt?.cut_after}…{/if}{#if hit.context?.after}<span class="search-context"><SafeText value={lineBreaks(hit.context.after)} mode="content" /></span>{/if}
              </span>
            {:else if hit.masked}
              <span class="muted">{t("search.hit.masked")}</span>
            {/if}
          </button>
        {/each}
      </section>
    {/each}

    {#if result.more && limit < LIMIT_MAX}
      <button type="button" disabled={loading} onclick={showMore}>{t("search.more")}</button>
    {:else if result.more}
      <div class="muted">{t("search.more.cap", { limit: LIMIT_MAX })}</div>
    {/if}
  {:else if !loading && searched === ""}
    <div class="empty">{t("search.start")}</div>
  {/if}
</div>
