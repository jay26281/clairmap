<script lang="ts">
  // 人工登记的实体与重新解析（EXT-010、NTE-003）：先列出会失效的、等人确认才做；做完逐个写明怎么重新登记。
  // 名单与代号都来自核心；名单在这期间变过，核心不做并给出新名单，这里换成新的再问一次。
  import { onDestroy } from "svelte";
  import { label, t } from "../i18n";
  import { lossOf, nextCommands, replaceHeld, type HeldDocument } from "../registered";
  import { app, call, closeOverlay, projectArchived, pushNotice, refreshStats, registerOnly, registeredView, startParse, withProject } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import Overlay from "./Overlay.svelte";
  import SafeText from "./SafeText.svelte";
  import type { Failure } from "../graph-source";

  // 看过的不再和以后失效的并在一起。
  onDestroy(() => {
    registeredView.seen = true;
  });

  let busy = $state(false);
  let error = $state<Failure>(null);
  let open = true;
  onDestroy(() => {
    open = false;
  });

  const loss = $derived(registeredView.projectId === app.currentId ? registeredView.loss : null);
  const held = $derived(loss?.held);

  /** 等命令回来的这段时间里，用户可能换了项目：那时名单与浮层都是别人的，不动。 */
  function mine(project: string | null): boolean {
    return app.currentId === project && registeredView.projectId === project;
  }

  function replace(document: string, next?: HeldDocument): void {
    const current = registeredView.loss;
    if (current?.held) {
      registeredView.loss = { ...current, held: replaceHeld(current.held, document, next) };
    }
  }

  async function one(item: HeldDocument): Promise<void> {
    if (!item.confirmation) {
      return;
    }
    const project = app.currentId;
    busy = true;
    error = null;
    // 带这一份自己的代号：看过之后影响变了，核心不做、重新列出来，名单换成新的再问。
    const outcome = await call("doc.reparse", withProject({
      document: item.document_id,
      ...(item.read_as ? { read_as: item.read_as } : {}),
      registered_confirmation: item.confirmation,
      ...registerOnly("doc.reparse"),
    }));
    if (!outcome.ok) {
      busy = false;
      error = outcome.error ?? null;
      return;
    }
    pushNotice(t("docs.reparse.queued"), { sticky: false, projectId: project });
    if (mine(project)) {
      replace(item.document_id);
      await refresh(project);
    }
    busy = false;
    if (open && mine(project) && !registeredView.loss?.held && !registeredView.loss?.total) {
      registeredView.loss = null;
      closeOverlay();
    }
    await refreshStats();
  }

  /** 做完一份，同一个人在别的资料上的“还在”可能不再成立：其余几份重新列一遍，代号也换新的。 */
  async function refresh(project: string | null): Promise<void> {
    for (const item of registeredView.loss?.held?.items ?? []) {
      const outcome = await call("doc.reparse", withProject({
        document: item.document_id,
        ...(item.read_as ? { read_as: item.read_as } : {}),
        list_registered: true,
      }));
      if (!mine(project)) {
        return;
      }
      const next = lossOf(outcome.data)?.held?.items[0];
      // 查成了又没有名单：这份已经不用问了，从名单里拿掉。
      if (next || outcome.ok) {
        replace(item.document_id, next);
      }
    }
  }

  async function all(): Promise<void> {
    if (!held?.confirmation) {
      return;
    }
    const project = app.currentId;
    busy = true;
    error = null;
    const outcome = await startParse({ ocr_pending: true, invalidate_registered: true, registered_confirmation: held.confirmation });
    busy = false;
    if (outcome && !outcome.ok) {
      error = outcome.error ?? null;
    } else if (outcome && mine(project) && registeredView.loss) {
      // 整批都做了，名单上没有剩下的。
      registeredView.loss = { ...registeredView.loss, held: undefined };
    }
  }
</script>

<Overlay title={t("registered.title")} wide>
  <ErrorBox {error} />
  {#if held}
    <p>{t("registered.held", { documents: held.documents, entities: held.entities })}</p>
    {#if held.documents > 1 && (held.retired !== undefined || held.possible !== undefined)}<p>{t("registered.held.together", { retired: held.retired ?? 0, possible: held.possible ?? 0 })}</p>{/if}
    {#if held.reason === "ocr_unavailable"}<p>{t("registered.no_model")}</p>{/if}
    {#each held.items as item (item.document_id)}
      <div class="box">
        <strong>{#if item.name}<SafeText value={item.name} />{:else}<span class="mono">{item.document_id}</span>{/if}</strong>
        {#if item.read_as}<span class="tag">{t(`registered.read_as.${item.read_as}`)}</span>{/if}
        {#each ["retired", "possible", "partial"] as const as kind (kind)}
          {@const rows = item.entities.filter((impact) => impact.impact === kind)}
          {#if rows.length > 0}
            <div>{t(`registered.will.${kind}`)}</div>
            <ul>
              {#each rows as impact (impact.entity_id)}
                <li>
                  <SafeText value={impact.name ?? impact.entity_id} />
                  {#if impact.together === "retired" || impact.together === "possible"}<div class="small">{t(`registered.together.${impact.together}`)}</div>{/if}
                  {#if impact.needs_model}<div class="muted small">{t("registered.needs_model")}</div>{/if}
                  {#if impact.needs_ocr}<div class="muted small">{t("registered.needs_ocr")}</div>{/if}
                </li>
              {/each}
            </ul>
          {/if}
        {/each}
        {#if item.omitted}
          <div class="muted small">{t("registered.omitted.held", { count: item.omitted })}</div>
          <div class="mono small">clairmap entity list --doc {item.document_id}{loss?.project ? ` --project ${loss.project}` : ""}</div>
        {/if}
        {#if item.confirmation}
          <button type="button" class="sm danger" disabled={busy || projectArchived()} onclick={() => one(item)}>{t("registered.reparse.one")}</button>
        {/if}
      </div>
    {/each}
    {#if held.omitted}<div class="muted small">{t("registered.omitted.documents", { count: held.omitted })}</div>{/if}
    <p class="muted small">{t("registered.not_kept")}</p>
    <div class="row">
      {#if held.documents > 1 && held.confirmation}
        <button type="button" class="danger" disabled={busy || app.job !== null || projectArchived()} onclick={all}>{t("registered.reparse.all", { documents: held.documents, entities: held.entities })}</button>
      {/if}
      <button type="button" onclick={closeOverlay}>{t("registered.leave")}</button>
    </div>
  {/if}
  {#if loss?.kept}<p>{t("registered.kept", { count: loss.kept })}</p>{/if}
  {#if loss && loss.total > 0}
    <p>{t("registered.done", { count: loss.total })}</p>
    {#each loss.entities as impact, index (index)}
      <div class="box">
        <strong><SafeText value={impact.name ?? impact.entity_id} /></strong>
        <span class="tag warn">{t(`registered.was.${impact.impact === "partial" ? "partial" : "retired"}`)}</span>
        <div class="muted small mono">{impact.entity_id}</div>
        {#each impact.next ?? [] as next, at (at)}
          <div>{label("registered.next", next.action)}{#if next.moved}{t("registered.moved")}{/if}</div>
          {#each nextCommands(impact, next, loss.project) as command (command)}
            <div class="mono small">{command}</div>
          {/each}
        {/each}
      </div>
    {/each}
    {#if loss.omitted}
      <div>{t("registered.omitted.done", { shown: loss.entities.length, count: loss.omitted })}</div>
      <div class="mono small">clairmap entity list --include-retired{loss.project ? ` --project ${loss.project}` : ""}</div>
    {/if}
  {/if}
</Overlay>
