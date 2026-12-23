<script lang="ts">
  // 资料页按批次筛选时的读法反馈（D201）：数量、提醒与整批改回的命令行，都由核心给；还有没读完的就定时再取。
  import { t } from "../i18n";
  import type { ImportReport, ReadAsSummary } from "../commands";
  import { available, call, callBackground, withProject } from "../state.svelte";
  import SafeText from "./SafeText.svelte";

  let { batch }: { batch: string } = $props();

  const REFRESH_MS = 5000;
  /** 等口令、已暂缓的要等人处理：数量一直没变就越查越慢。 */
  const REFRESH_MAX_MS = 60_000;
  let summary = $state<ReadAsSummary | null>(null);

  $effect(() => {
    const id = batch;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let wait = REFRESH_MS;
    let before = "";
    summary = null;
    if (!available("batch.show")) {
      return;
    }
    const load = async (read: typeof call): Promise<void> => {
      const outcome = await read<ImportReport>("batch.show", withProject({ batch: id, limit: 1 }));
      if (!alive) {
        return;
      }
      if (outcome.data) {
        summary = outcome.data.read_as ?? null;
      }
      if (summary && (summary.pending > 0 || (summary.archives_pending ?? 0) > 0)) {
        const now = JSON.stringify(summary);
        wait = now === before ? Math.min(wait * 2, REFRESH_MAX_MS) : REFRESH_MS;
        before = now;
        timer = setTimeout(() => void load(callBackground), wait);
      }
    };
    void load(call);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  });

  const counts = $derived.by(() => {
    if (!summary?.requested) {
      return "";
    }
    const parts: [Parameters<typeof t>[0], number][] = [
      ["batch.read.done", summary.requested === "table" ? summary.parsed_as_table : 0],
      ["batch.read.registered", summary.registered],
      ["batch.read.unchanged", summary.unchanged],
      ["batch.read.pending", summary.pending],
      ["batch.read.failed", summary.failed],
      ["batch.read.inapplicable", summary.inapplicable],
      ["batch.read.replaced", summary.replaced ?? 0],
    ];
    return parts
      .filter(([, count]) => count > 0)
      .map(([key, count]) => t(key, { count }))
      .join("，");
  });
  const nothing = $derived(
    summary?.requested === "table" && summary.registered + summary.unchanged + summary.conflicts + (summary.registered_entities ?? 0) === 0,
  );
  const reminders = $derived.by(() => {
    if (!summary) {
      return [];
    }
    const parts: [Parameters<typeof t>[0], number][] = [
      ["batch.read.conflicts", summary.conflicts],
      ["batch.read.registered_entities", summary.registered_entities ?? 0],
      ["batch.read.previous_failed", summary.previous_failed ?? 0],
      ["batch.read.first_column", summary.first_column_only ?? 0],
      ["batch.read.over_limit", summary.over_limit ?? 0],
      ["batch.read.over_limit.possible", summary.over_limit_possible ?? 0],
      ["batch.read.over_limit.holding", summary.over_limit_holding ?? 0],
      ["batch.read.archive", summary.archive_txt_not_inherited ?? 0],
      ["batch.read.archive.pending", summary.archives_pending ?? 0],
      ["batch.read.existing", summary.existing_other_reading],
    ];
    return parts.filter(([, count]) => count > 0).map(([key, count]) => t(key, { count }));
  });
</script>

{#if summary}
  <div class="box notice" role="status">
    {#if nothing}
      <p>{t("batch.read.none")}</p>
    {:else if counts}
      <p>{counts}</p>
    {/if}
    {#each reminders as text}
      <p>{text}</p>
    {/each}
    {#if summary.undo_command && summary.registered > 0}
      <p class="hint">{t("batch.read.undo")}</p>
      <code><SafeText value={summary.undo_command} /></code>
    {:else if summary.undo_unavailable && summary.registered > 0}
      <p class="hint">{t(summary.undo_unavailable === "hidden" ? "batch.read.undo.hidden" : "batch.read.undo.path")}</p>
    {/if}
  </div>
{/if}
