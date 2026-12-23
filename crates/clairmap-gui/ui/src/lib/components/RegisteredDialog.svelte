<script lang="ts">
  // 人工登记的实体与重新解析（EXT-010、NTE-003）：先列出会失效的、等人确认才做；做完逐个写明怎么重新登记。
  // 名单与代号都来自核心；名单在这期间变过，核心不做并给出新名单，这里换成新的再问一次。
  import { onDestroy } from "svelte";
  import { label, t } from "../i18n";
  import { nextCommands, type HeldDocument } from "../registered";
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

  const loss = $derived(registeredView.projectId === app.currentId ? registeredView.loss : null);
  const held = $derived(loss?.held);
  /** 只有一份时用整张名单的代号：看过之后又登记了别人，核心会重新列出来。 */
  const single = $derived(held?.documents === 1 && held.items.length === 1);

  async function one(item: HeldDocument): Promise<void> {
    busy = true;
    error = null;
    const outcome = await call("doc.reparse", withProject({
      document: item.document_id,
      ...(item.read_as ? { read_as: item.read_as } : {}),
      ...(single && held?.confirmation ? { registered_confirmation: held.confirmation } : { invalidate_registered: true }),
      ...registerOnly("doc.reparse"),
    }));
    busy = false;
    if (!outcome.ok) {
      error = outcome.error ?? null;
      return;
    }
    pushNotice(t("docs.reparse.queued"), { sticky: false });
    const left = held?.items.filter((entry) => entry.document_id !== item.document_id) ?? [];
    if (held && left.length > 0) {
      // 名单变了，整批的代号作废；其余的仍可逐份做。
      registeredView.loss = { ...loss!, held: { ...held, items: left, documents: held.documents - 1, confirmation: undefined } };
    } else {
      registeredView.loss = null;
      closeOverlay();
    }
    await refreshStats();
  }

  async function all(): Promise<void> {
    if (!held?.confirmation) {
      return;
    }
    busy = true;
    error = null;
    const outcome = await startParse({ ocr_pending: true, invalidate_registered: true, registered_confirmation: held.confirmation });
    busy = false;
    if (outcome && !outcome.ok) {
      error = outcome.error ?? null;
    }
  }
</script>

<Overlay title={t("registered.title")} wide>
  <ErrorBox {error} />
  {#if held}
    <p>{t("registered.held", { documents: held.documents, entities: held.entities })}</p>
    {#each held.items as item (item.document_id)}
      <div class="box">
        <strong>{#if item.name}<SafeText value={item.name} />{:else}<span class="mono">{item.document_id}</span>{/if}</strong>
        {#if item.read_as}<span class="tag">{t(`registered.read_as.${item.read_as}`)}</span>{/if}
        <ul>
          {#each item.entities as impact (impact.entity_id)}
            <li>
              <SafeText value={impact.name ?? impact.entity_id} /> · {t(`registered.will.${impact.impact}`)}
              {#if impact.needs_ocr}<div class="muted small">{t("registered.needs_ocr")}</div>{/if}
            </li>
          {/each}
        </ul>
        {#if item.omitted}<div class="muted small">{t("registered.omitted", { count: item.omitted })}</div>{/if}
        <button type="button" class="sm danger" disabled={busy || projectArchived()} onclick={() => one(item)}>{t("registered.reparse.one")}</button>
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
  {#if loss && loss.total > 0}
    <p>{t("registered.done", { count: loss.total })}</p>
    {#each loss.entities as impact, index (index)}
      <div class="box">
        <strong><SafeText value={impact.name ?? impact.entity_id} /></strong>
        <span class="tag warn">{t(`registered.was.${impact.impact}`)}</span>
        <div class="muted small mono">{impact.entity_id}</div>
        {#each impact.next ?? [] as next, at (at)}
          <div>{label("registered.next", next.action)}{#if next.moved}{t("registered.moved")}{/if}</div>
          {#each nextCommands(impact, next) as command (command)}
            <div class="mono small">{command}</div>
          {/each}
        {/each}
      </div>
    {/each}
    {#if loss.omitted}<div class="muted small">{t("registered.omitted", { count: loss.omitted })}</div>{/if}
  {/if}
</Overlay>
