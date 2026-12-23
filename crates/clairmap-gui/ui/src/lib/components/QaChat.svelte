<script lang="ts">
  // 一个对话（gui.md 第 6.18 节）：各轮的问题与“模型回答”框、查了什么、尾注；进行中的一轮逐段预览；底部输入框。
  // 问答页与问答面板共用；状态在 lib/qa-state.svelte.ts。
  // 回答、问题、查询条件都来自模型、用户或资料：一律经 SafeText 渲染（文本节点）；引用只是编号按钮，点开经 qa.cite 复查后才跳转。
  // QA4：流式的段到了就显示，整轮提交之后才能复制。
  import { onDestroy, tick, untrack } from "svelte";

  import type { LlmConfigList, LlmConfigView } from "../commands";
  import { label, t } from "../i18n";
  import { answerText, canCopy, citationNumbers, conditionsText, answerLabel, toolName, type QaAbout, type QaTurn } from "../qa";
  import { canRetryCurrent, expireCurrentRetry, goneKey, goToSource, invalidateCurrentRetry, loadEarlier, openCitation, qa, qaUsesMock, registerQaDisplay, stop } from "../qa-state.svelte";
  import { sendWithDisplayedTarget } from "../qa-send";
  import { confirmationExpired, confirmationKey, watchConfirmationDeadline } from "../notices";
  import { windowParts } from "../graph";
  import { available, call, callBackground, navigate, projectArchived, pushNotice } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import Icon from "./Icon.svelte";
  import SafeText from "./SafeText.svelte";

  let {
    compact = false,
    about = null,
    onClearAbout,
  }: {
    /** 面板里：窄一些，不显示起点问题。 */
    compact?: boolean;
    /** 面板打开时带上的“关于”（当前资料、实体或关系），可去掉。 */
    about?: { value: QaAbout; text: string } | null;
    onClearAbout?: () => void;
  } = $props();

  let draft = $state("");
  let config = $state("");
  let models = $state<LlmConfigList | null>(null);
  let loadingModels = $state(false);
  let paintingTarget = $state(false);
  let modelReadFailed = $state(false);
  let input = $state<HTMLTextAreaElement | null>(null);
  let shown = $state<Record<string, boolean>>({});
  let scroller = $state<HTMLDivElement | null>(null);

  /** 离底部不远（看着最新的内容）时才跟着滚：用户往上翻着看旧轮时不打扰。 */
  let stick = true;
  function onScroll(): void {
    if (scroller) {
      stick = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 160;
    }
  }

  // 点开引用、显示原文时：把原文框滚进视野（它可能在上面的旧轮里）。
  $effect(() => {
    const preview = qa.preview;
    if (preview) {
      void tick().then(() => scroller?.querySelector(".qa-preview")?.scrollIntoView({ block: "nearest" }));
    }
  });

  // 新的一轮、流式的阶段与陈述、换了对话：滚到最新的那里。
  $effect(() => {
    void qa.current;
    void qa.turns.length;
    void qa.live?.segments.length;
    void qa.live?.phase;
    const sending = qa.live !== null && qa.live.segments.length === 0;
    void tick().then(() => {
      if (scroller && (stick || sending)) {
        scroller.scrollTop = scroller.scrollHeight;
        stick = true;
      }
    });
  });

  const STARTERS = ["qa.starter.accounts", "qa.starter.hosts", "qa.starter.findings"] as const;

  const defaultChoice = "@default";
  const defaultModel = $derived(models?.configs.find((entry) => entry.is_default));
  const selectedConfig = $derived(config === defaultChoice
    ? defaultModel?.name : models?.configs.find((entry) => entry.config_id === config)?.name);
  type DisplayedModel = Pick<LlmConfigView, "name" | "kind" | "tier" | "base_url"> & { config_id: string };
  const mockModel: DisplayedModel = { name: "qa-mock", kind: "local", config_id: "qa-mock", base_url: "" };

  function displayedModel(inheritedConfigId?: string): DisplayedModel | undefined {
    if (loadingModels) return undefined;
    if (!available("llm.config-list") && qaUsesMock()) return mockModel;
    const id = config || inheritedConfigId;
    const entry = !id || config === defaultChoice ? defaultModel : models?.configs.find((item) => item.config_id === id);
    return entry?.config_id && entry.base_url
      ? { name: entry.name, kind: entry.kind, tier: entry.tier, config_id: entry.config_id, base_url: entry.base_url }
      : undefined;
  }

  const chosen = $derived(displayedModel());
  const small = $derived(chosen?.tier !== undefined && chosen.tier <= 1);

  const owner = Symbol();
  const requestFailure = $derived(qa.requestFailure?.owner === owner ? qa.requestFailure : null);
  const pendingRetry = $derived(requestFailure?.retry);
  const retryTarget = $derived(pendingRetry ? displayedModel(pendingRetry.request.inheritedConfigId) : undefined);
  let modelRead = 0;
  let refreshQueued = false;
  function composerOptions() {
    return { owner, about: about?.value, config: selectedConfig, selection: config };
  }

  const unmountDisplay = registerQaDisplay(owner, (inheritedConfigId) => {
    if (paintingTarget) return undefined;
    const target = displayedModel(inheritedConfigId);
    if (!target) return undefined;
    return {
      question: draft,
      ...composerOptions(),
      expectedModel: {
        config_id: target.config_id,
        base_url: target.base_url,
        use_default: config === defaultChoice || (!config && !inheritedConfigId),
      },
      refreshTarget: () => refreshModels("required"),
      clearDraft: () => { draft = ""; },
    };
  });

  function edited(change: "selection" | "draft" = "selection"): void {
    invalidateCurrentRetry(owner, change);
  }

  let targetRevision = 0;
  function waitForTargetPaint(): void {
    const revision = ++targetRevision;
    paintingTarget = true;
    // 取值函数会先看到新模型，等 DOM 的去向标记更新后才接受发送。
    void tick().then(() => {
      if (revision === targetRevision) paintingTarget = false;
    });
  }

  function modelSettings(list: LlmConfigList): string {
    // 配置按 ID 核对，显示名变化不影响上一次确认。
    const configs = list.configs.map(({ name: _name, ...entry }) => entry);
    configs.sort((a, b) => (a.config_id ?? "").localeCompare(b.config_id ?? ""));
    return confirmationKey(configs);
  }

  const modelReadTimeoutMs = 10_000;

  async function refreshModels(reason: "background" | "focus" | "user" | "required" = "background"): Promise<void> {
    if (!available("llm.config-list")) return;
    if (loadingModels) {
      if (reason === "required" || reason === "focus") refreshQueued = true;
      return;
    }
    const request = ++modelRead;
    loadingModels = true;
    let read = reason === "user" ? call : callBackground;
    for (;;) {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const timeout = new Promise<null>((resolve) => { timer = setTimeout(() => resolve(null), modelReadTimeoutMs); });
      const outcome = await Promise.race([read<LlmConfigList>("llm.config-list", {}).catch(() => null), timeout]);
      clearTimeout(timer);
      if (request !== modelRead) return;
      // 这次读取在新的核对请求前就开始了，略过旧回包，等补读核实去向再放行。
      if (refreshQueued) {
        refreshQueued = false;
        read = callBackground;
        continue;
      }
      const next = outcome?.ok ? outcome.data ?? null : null;
      if (!next || (models !== null && modelSettings(models) !== modelSettings(next))) {
        invalidateCurrentRetry(owner, "models");
      }
      waitForTargetPaint();
      models = next;
      modelReadFailed = next === null;
      loadingModels = false;
      return;
    }
  }

  function refreshOnFocus(): void { void refreshModels("focus"); }
  $effect(() => {
    if (!available("llm.config-list")) return;
    untrack(() => { void refreshModels(); });
    window.addEventListener("focus", refreshOnFocus);
    return () => window.removeEventListener("focus", refreshOnFocus);
  });
  $effect(() => {
    const pending = pendingRetry;
    if (!pending) return;
    return watchConfirmationDeadline(pending.expiresAt, () => {
      if (qa.requestFailure?.retry === pending) expireCurrentRetry(owner);
    });
  });
  $effect(() => {
    const pending = pendingRetry;
    if (!pending || loadingModels || !available("llm.config-list")) return;
    // 每次回包之后再等两秒，给核实过的去向留下可发送的时间。
    const timer = setTimeout(() => {
      if (!confirmationExpired(pending.expiresAt)) void refreshModels();
    }, 2000);
    return () => clearTimeout(timer);
  });

  let previousAbout = untrack(() => confirmationKey({ about: about?.value }));
  $effect(() => {
    const nextAbout = confirmationKey({ about: about?.value });
    if (previousAbout !== nextAbout) {
      edited();
      previousAbout = nextAbout;
    }
  });
  onDestroy(() => {
    unmountDisplay();
    modelRead += 1;
    invalidateCurrentRetry(owner, "scope");
  });

  // 被拒的题目只放回发出它的输入框。
  $effect(() => {
    if (qa.restore?.owner === owner) {
      draft = qa.restore.question;
      qa.restore = null;
    }
  });

  // 命令框“问模型：……”带来的题目：放进输入框，光标放到末尾，由用户回车发出。
  $effect(() => {
    if (qa.pendingQuestion !== null) {
      edited("draft");
      draft = qa.pendingQuestion;
      qa.pendingQuestion = null;
      void tick().then(() => {
        input?.focus();
        input?.setSelectionRange(draft.length, draft.length);
      });
    }
  });

  async function send(): Promise<void> {
    await sendWithDisplayedTarget(owner, { kind: "ask" });
  }

  async function regenerate(turn: QaTurn): Promise<void> {
    await sendWithDisplayedTarget(owner, { kind: "regenerate", turnId: turn.turn_id });
  }

  async function confirmRetry(): Promise<void> {
    await sendWithDisplayedTarget(owner, { kind: "confirm" });
  }

  function onKeydown(event: KeyboardEvent): void {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      void send();
    }
  }

  async function copy(turn: QaTurn): Promise<void> {
    try {
      await navigator.clipboard.writeText(answerText(turn, t("qa.generated")));
      pushNotice(t("qa.copied"), { sticky: false });
    } catch {
      pushNotice(t("qa.copy.failed"), { sticky: false });
    }
  }

  function statusText(turn: QaTurn): string {
    return turn.reason ? `${label("qa.status", turn.status)}：${label("qa.reason", turn.reason)}` : label("qa.status", turn.status);
  }

  function seconds(ms: number): string {
    return (ms / 1000).toFixed(1);
  }

  // 进行中的一轮：界面自己计时（核心的用时要到结束才有），每 0.5 秒刷新（试用评测第 4 节第 8 条）。
  let liveStart = $state(0);
  let now = $state(Date.now());
  let liveKey = "";
  $effect(() => {
    const live = qa.live;
    const key = live ? `${live.conversation_id}|${live.question}|${live.seq === 0 ? "new" : ""}` : "";
    if (!live) {
      liveKey = "";
      return;
    }
    if (liveKey === "" || (key !== liveKey && live.seq === 0)) {
      liveKey = key;
      liveStart = Date.now();
    }
    now = Date.now();
    const timer = setInterval(() => (now = Date.now()), 500);
    return () => clearInterval(timer);
  });
</script>

{#snippet modelTarget(model: DisplayedModel)}
  <span class="tag" class:warn={model.kind !== "local"} data-qa-model-id={model.config_id}>
    {t(model.kind === "local" ? "llm.kind.local" : "qa.egress")} · <SafeText value={model.name} />
  </span>
{/snippet}


{#snippet citations(turn: QaTurn | null, ids: string[], numbers: Map<string, number>)}
  {#each ids as id (id)}
    {@const gone = turn !== null && (qa.gone[goneKey(turn.turn_id, id)] || turn.citations.some((entry) => entry.citation_id === id && entry.state === "unavailable"))}
    <button
      type="button"
      class="qa-cite"
      class:gone
      class:on={turn !== null && qa.preview?.turn === turn.turn_id && qa.preview.citation === id}
      disabled={turn === null}
      title={turn === null ? t("qa.cite.wait") : gone ? t("qa.cite.gone") : t("qa.cite.open")}
      onclick={() => turn && openCitation(turn, id)}>{numbers.get(id)}</button
    >
  {/each}
{/snippet}

{#snippet answerBox(turn: QaTurn)}
  {@const segments = turn.answer?.segments ?? []}
  {@const numbers = citationNumbers(segments)}
  {@const verdict = turn.status === "completed" && turn.answer ? answerLabel(turn.answer) : null}
  <div class="qa-answer">
    <div class="qa-answer-head">
      <Icon name="spark" size={14} />
      <span>{t("qa.answer.title")}</span>
      <span class="muted">{t("qa.answer.caution")}</span>
      {#if verdict}<span class="spacer"></span><span class="tag warn">{label("qa.label", verdict.label)}</span>{/if}
    </div>
    {#if turn.status === "completed" && turn.answer}
      {#if turn.answer.kind === "insufficient"}
        <div class="box notice">{t("qa.insufficient")}</div>
      {/if}
      {#each segments as segment, index (index)}
        <p class="qa-seg"><SafeText value={segment.text} mode="content" />{@render citations(turn, segment.citation_ids, numbers)}</p>
      {/each}
      {#if verdict && verdict.gaps.length > 0}
        <div class="muted qa-gaps">{t("qa.gaps")}{verdict.gaps.map((gap) => label("qa.gap", gap)).join("、")}</div>
      {/if}
    {:else}
      <div class="box warn">{statusText(turn)}</div>
    {/if}
  </div>
{/snippet}

<div class="qa-chat" class:compact>
  <div class="qa-turns" bind:this={scroller} onscroll={onScroll}>
    {#if models?.configs.length === 0}
      <div class="empty center column">
        <div>{t("qa.no.model")}</div>
        <button type="button" onclick={() => navigate({ page: "settings", section: "models" })}>{t("qa.no.model.go")}</button>
      </div>
    {:else if qa.turns.length === 0 && !qa.live}
      <div class="qa-start">
        <div class="muted">{t("qa.start.hint")}</div>
        {#if !compact}
          {#each STARTERS as key (key)}
            <button type="button" class="qa-starter" onclick={() => { edited("draft"); draft = t(key); }}>{t(key)}</button>
          {/each}
        {/if}
      </div>
    {/if}
    {#if qa.turnsCursor}
      <button type="button" class="sm" onclick={loadEarlier}>{t("qa.earlier")}</button>
    {/if}

    {#each qa.turns as turn (turn.turn_id)}
      <div class="qa-turn">
        <div class="qa-question"><SafeText value={turn.question} mode="content" />{#if turn.retry_of}<span class="tag">{t("qa.retried")}</span>{/if}</div>
        {@render answerBox(turn)}
        {#if qa.preview && qa.preview.turn === turn.turn_id}
          {@const preview = qa.preview}
          {@const parts = windowParts(preview.window)}
          <div class="qa-preview">
            <div class="qa-preview-head">
              <span class="muted">{t("qa.cite.preview", { number: citationNumbers(turn.answer?.segments ?? []).get(preview.citation) ?? "" })}</span>
              {#if preview.source}<span class="ell qa-preview-source"><SafeText value={preview.source} /></span>{/if}
              <span class="spacer"></span>
              <button type="button" class="link" onclick={() => goToSource(preview.location, preview.citation)}>{t("qa.cite.reader")}</button>
              <button type="button" class="icon-button" title={t("qa.cite.close")} onclick={() => (qa.preview = null)}><Icon name="close" size={12} /></button>
            </div>
            {#if parts}
              <!-- 资料原文：经 SafeText 按文本节点显示，引用的区间包在 mark 里 -->
              <div class="qa-preview-text reading">
                {#if preview.window.excerpt.cut_before}…{/if}<SafeText value={parts.before} mode="content" />{#if parts.match !== ""}<mark class="find"><SafeText value={parts.match} mode="content" /></mark>{/if}<SafeText value={parts.after} mode="content" />{#if preview.window.excerpt.cut_after}…{/if}
              </div>
            {/if}
          </div>
        {/if}
        {#if turn.queries.length > 0}
          <details class="qa-queries" bind:open={shown[turn.turn_id]}>
            <summary>{t("qa.queries", { count: turn.queries.length })}</summary>
            {#each turn.queries as query, index (index)}
              <div class="qa-query">
                <span title={query.tool}>{toolName(query.tool)}</span>
                <SafeText value={conditionsText(query.conditions)} mode="content" />
                → {t(query.truncated ? "qa.query.count.more" : "qa.query.count", { count: query.result_count })}
              </div>
            {/each}
          </details>
        {/if}
        <div class="qa-foot muted">
          <SafeText value={turn.model.config_name} />
          {#if turn.model.destination !== "local"}<span class="tag warn">{t("qa.egress")}</span>{/if}
          {#if turn.egress_attempted}<span>{t("qa.egress.attempted")}</span>{/if}
          <!-- 还在进行（别的窗口或上次没收尾）的一轮，核心还没有用时：写“进行中”，不写 0.0 秒 -->
          <span>{turn.status === "running" && turn.elapsed_ms === 0 ? t("qa.running") : t("qa.elapsed", { seconds: seconds(turn.elapsed_ms) })}</span>
          <span class="spacer"></span>
          {#if canCopy(turn)}
            <button type="button" class="link" onclick={() => copy(turn)}>{t("qa.copy")}</button>
          {/if}
          {#if !qa.live && !projectArchived()}
            {@const target = displayedModel(turn.model.config_id)}
            <span class="row">
              <button type="button" class="link" disabled={!target || qa.busy || paintingTarget} onclick={() => regenerate(turn)}>{t("qa.retry")}</button>
              {#if target}{@render modelTarget(target)}{/if}
            </span>
          {/if}
        </div>
      </div>
    {/each}

    {#if qa.live && qa.live.conversation_id === qa.current}
      {@const live = qa.live}
      {@const numbers = citationNumbers(live.segments)}
      <div class="qa-turn live">
        <div class="qa-question"><SafeText value={live.question} mode="content" /></div>
        <div class="qa-answer">
          <div class="qa-answer-head">
            <span class="spin"><Icon name="loader" size={14} /></span>
            {#if live.reading}
              <span>{live.reading.percent === undefined ? t("qa.phase.reading") : t("qa.phase.reading.percent", { percent: live.reading.percent })}</span>
            {:else}
              <span>{live.phase ? label("qa.phase", live.phase) : t("qa.phase.start")}</span>
            {/if}
            {#if live.counts && live.counts.tool_attempts > 0}<span class="muted">{t("qa.live.tools", { count: live.counts.tool_attempts })}</span>{/if}
            <span class="muted">{t("qa.elapsed", { seconds: seconds(Math.max(0, now - liveStart)) })}</span>
          </div>
          {#if live.reading}
            <div class="muted small">{t("qa.phase.reading.why")}</div>
          {:else if live.phase === "waiting"}<div class="muted small">{t("qa.phase.waiting.why", { attempt: live.counts?.model_attempts ?? 1 })}</div>{/if}
          {#each live.segments as segment, index (index)}
            <p class="qa-seg"><SafeText value={segment.text} mode="content" />{@render citations(null, segment.citation_ids, numbers)}</p>
          {/each}
          {#if live.segments.length > 0}<div class="muted small">{t("qa.live.preview")}</div>{/if}
        </div>
      </div>
    {/if}
  </div>

  <div class="qa-composer">
    <ErrorBox error={qa.error} />
    <ErrorBox error={requestFailure?.error} />
    {#if canRetryCurrent({ ...composerOptions(), question: draft })}
      <div class="row">
        <button type="button" disabled={!retryTarget || qa.busy || projectArchived() || paintingTarget} onclick={confirmRetry}>{t("entity.split.use_current")}</button>
        {#if retryTarget}{@render modelTarget(retryTarget)}{/if}
      </div>
    {/if}
    {#if about}
      <div class="qa-about">
        <span class="muted">{t("qa.about")}</span>
        <span class="tag"><SafeText value={about.text} /></span>
        {#if onClearAbout}
          <button type="button" class="icon-button" title={t("qa.about.clear")} onclick={() => { edited(); onClearAbout?.(); }}><Icon name="close" size={12} /></button>
        {/if}
      </div>
    {/if}
    {#if small}<div class="muted small">{t("qa.small.model")}</div>{/if}
    <textarea
      bind:this={input}
      bind:value={draft}
      rows={compact ? 3 : 2}
      aria-label={t("qa.input")}
      placeholder={t("qa.input.placeholder")}
      disabled={projectArchived()}
      oninput={() => edited("draft")}
      onkeydown={onKeydown}
    ></textarea>
    <div class="row">
      {#if loadingModels}
        <span class="muted small">{t("qa.model.loading")}</span>
      {:else if modelReadFailed}
        <span class="muted small" role="status">{t("qa.model.read_failed")}</span>
        <button type="button" class="link" onclick={() => { void refreshModels("user"); }}>{t("qa.model.refresh")}</button>
      {/if}
      {#if models && models.configs.length > 0}
        <select bind:value={config} onchange={() => { waitForTargetPaint(); edited(); }} aria-label={t("qa.model")}>
          <option value="">{t("qa.model.inherit")}</option>
          {#if defaultModel}<option value={defaultChoice}>{t("qa.model.default")} · {defaultModel.name}</option>{/if}
          {#each models.configs as entry (entry.config_id ?? entry.name)}
            <option value={entry.config_id} disabled={!entry.config_id || !entry.base_url}>{entry.name}{entry.kind !== "local" ? ` · ${t("qa.egress")}` : ""}</option>
          {/each}
        </select>
      {/if}
      {#if chosen}{@render modelTarget(chosen)}{/if}
      <span class="spacer"></span>
      {#if qa.live}
        <button type="button" onclick={stop}><Icon name="pause" size={14} /> {t("qa.stop")}</button>
      {:else}
        <button type="button" class="primary" disabled={draft.trim() === "" || qa.busy || projectArchived() || !chosen || paintingTarget} onclick={() => send()}>{t("qa.send")}</button>
      {/if}
    </div>
  </div>
</div>
