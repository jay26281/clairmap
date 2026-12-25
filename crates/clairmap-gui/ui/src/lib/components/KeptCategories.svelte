<script lang="ts">
  // 资料页按批次筛选时：这一批导入时指定了类别，而有资料已有人工类别、保留了原来的（ING-017）。写明几份、现在是什么、是哪几份，
  // 手动归的与以前导入时指定的分开改；先点一次看清份数，再点一次才改，只改没改的那几份。内容都由核心给。
  import { t } from "../i18n";
  import type { CategoryReceipt, ImportReport, KeptSource } from "../commands";
  import { classList } from "../navigation-state.svelte";
  import { currentStatus } from "../pipeline-state.svelte";
  import { available, call, classifyTarget, hasArg, projectArchived, pushNotice, withProject } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import SafeText from "./SafeText.svelte";
  import type { Failure } from "../graph-source";

  let { batch }: { batch: string } = $props();

  let receipt = $state<CategoryReceipt | null>(null);
  let names = $state<Record<string, string>>({});
  let asking = $state<KeptSource | null>(null);
  let busy = $state(false);
  let error = $state<Failure>(null);
  void classList().then((list) => (names = Object.fromEntries((list?.categories ?? []).map((entry) => [entry.id, entry.name]))));

  // 子文件解析完才登记：解析段的状态变了就再取一次。
  const parsing = $derived(currentStatus()?.segments.find((row) => row.segment === "parse")?.state);
  const runnable = $derived(available("doc.classify") && hasArg("doc.classify", "only_kept") && !projectArchived());
  const more = $derived(receipt ? receipt.kept - receipt.documents.length : 0);

  $effect(() => {
    void parsing;
    void classifyTarget.done;
    const id = batch;
    let alive = true;
    if (!available("batch.show")) {
      return;
    }
    void call<ImportReport>("batch.show", withProject({ batch: id, limit: 1 })).then((outcome) => {
      if (alive && outcome.data) {
        receipt = outcome.data.category ?? null;
      }
    });
    return () => {
      alive = false;
    };
  });

  const name = (id: string): string => names[id] ?? id;
  const from = (source: KeptSource): string => t(source === "import" ? "batch.category.from.import" : "batch.category.from.manual");

  async function change(source: KeptSource): Promise<void> {
    if (!receipt || busy) {
      return;
    }
    busy = true;
    const outcome = await call<{ category_changed: number }>(
      "doc.classify",
      withProject({ batch, category: receipt.requested, only_kept: source, apply: true }),
    );
    busy = false;
    asking = null;
    error = outcome.ok ? null : (outcome.error ?? null);
    if (outcome.data) {
      pushNotice(t("classify.done", { count: outcome.data.category_changed }));
      classifyTarget.done += 1;
    }
  }
</script>

{#if receipt}
  <div class="box notice" role="status">
    {#if receipt.kept > 0}
      <p>{t("batch.category.kept", { count: receipt.kept })}<SafeText value={name(receipt.requested)} />{t("batch.category.now")}</p>
      <ul>
        {#each receipt.groups as group (`${group.source}:${group.category}`)}
          <li><SafeText value={name(group.category)} />{t("batch.category.group", { count: group.count, from: from(group.source) })}</li>
        {/each}
      </ul>
      <details>
        <summary>{t("batch.category.which")}</summary>
        {#each receipt.documents as item (item.document_id)}
          <div class="row"><SafeText value={item.file_name ?? item.document_id} /><span class="muted small"><SafeText value={name(item.category)} />{item.member ? t("batch.category.member") : ""}</span></div>
        {/each}
        {#if more > 0}<div class="muted small">{t("unpublished.more", { count: more })}</div>{/if}
      </details>
      {#if runnable}
        {#each receipt.commands as command (command.source)}
          <div class="row">
            {#if asking === command.source}
              <button type="button" class="primary" disabled={busy} onclick={() => change(command.source)}>{t("batch.category.confirm", { count: command.count })}</button>
              <button type="button" disabled={busy} onclick={() => (asking = null)}>{t("batch.category.cancel")}</button>
            {:else}
              <button type="button" disabled={busy} onclick={() => (asking = command.source)}>{t("batch.category.change", { from: from(command.source), count: command.count })}</button>
            {/if}
          </div>
        {/each}
      {/if}
    {/if}
    {#if receipt.not_registered}<p>{t("batch.category.reminded", { count: receipt.not_registered })}</p>{/if}
    {#if receipt.members_unclassified}<p>{t("batch.category.members", { count: receipt.members_unclassified })}</p>{/if}
    <ErrorBox {error} />
  </div>
{/if}
