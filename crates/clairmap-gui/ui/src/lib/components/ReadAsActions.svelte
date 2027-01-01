<script lang="ts">
  // 资料页“重新解析”旁的两个按钮（D201）：按表格重新解析、改回文本。能不能指定由核心说了算（doc.show 的 read_as.eligible），
  // 界面不看文件名，也不看内容像不像表格。现在按什么读、有没有要提醒的也写在这里；还在排队或解析就定时再取。
  import { t } from "../i18n";
  import type { DocDetail, ReadAs } from "../commands";
  import { splitText } from "../pipeline";
  import { available, call, callBackground, hasArg, withProject } from "../state.svelte";
  import Icon from "./Icon.svelte";

  let { doc, disabled, onReparse }: { doc: string; disabled: boolean; onReparse: (readAs: ReadAs) => Promise<void> } = $props();

  const REFRESH_MS = 5000;
  let reading = $state<DocDetail["read_as"]>(null);
  let tableFallback = $state<string | null>(null);
  let round = $state(0);
  let shownFor = "";
  $effect(() => {
    const id = doc;
    void round;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    if (shownFor !== id) {
      shownFor = id;
      reading = null;
      tableFallback = null;
    }
    const load = async (read: typeof call): Promise<void> => {
      const outcome = await read<DocDetail>("doc.show", withProject({ document: id }));
      if (!alive) {
        return;
      }
      if (outcome.data) {
        reading = outcome.data.read_as ?? null;
        tableFallback = outcome.data.parse?.markdown_tables?.fallback ?? null;
      }
      if (reading?.waiting === "queued" || reading?.waiting === "running" || (reading?.applied && reading.over_limit?.certain === false)) {
        timer = setTimeout(() => void load(callBackground), REFRESH_MS);
      }
    };
    if (available("doc.show") && hasArg("doc.reparse", "read_as")) {
      void load(call);
    }
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  });

  async function choose(readAs: ReadAs): Promise<void> {
    await onReparse(readAs);
    round += 1;
  }

  const status = $derived.by(() => {
    const stuck = { failed: "docs.read.failed", unsupported: "docs.read.unsupported", blocked: "docs.read.blocked", held: "docs.read.held" } as const;
    if (reading?.waiting && reading.waiting in stuck) {
      return t(stuck[reading.waiting as keyof typeof stuck]);
    }
    if (reading?.reason === "table_by_file_name") {
      return t("docs.read.file_name");
    }
    if (reading?.waiting) {
      return t(reading.choice === "table" ? "docs.read.waiting.table" : "docs.read.waiting.auto");
    }
    return reading?.applied ? t("docs.read.table") : "";
  });
</script>

{#if reading?.eligible}
  <button type="button" class="sm" {disabled} title={t("docs.reparse.table.hint")} onclick={() => choose("table")}><Icon name="parse" size={14} /> {t("docs.reparse.table")}</button>
  <button type="button" class="sm" {disabled} title={t("docs.reparse.text.hint")} onclick={() => choose("auto")}><Icon name="parse" size={14} /> {t("docs.reparse.text")}</button>
{/if}
{#if status}
  <span class="tag" role="status">{status}</span>
{/if}
{#if reading?.applied && reading.table_content === "first_column_only"}
  <p class="hint">{t(reading.partial ? "docs.read.first_column.partial" : "docs.read.first_column")}</p>
{/if}
{#if reading?.over_limit}
  <p class="hint">{t(reading.over_limit.certain ? "docs.read.over_limit" : "docs.read.over_limit.possible")}{reading.over_limit.holds_others ? t("docs.read.over_limit.holding") : ""}{t("docs.read.over_limit.revert")}{splitText(reading.over_limit.split)}</p>
{/if}

{#if tableFallback === "table_has_links"}
  <p class="hint" role="status">{t("docs.read.table_has_links")}</p>
{:else if tableFallback === "table_needs_text_context"}
  <p class="hint" role="status">{t("docs.read.table_needs_text_context")}</p>
{/if}
