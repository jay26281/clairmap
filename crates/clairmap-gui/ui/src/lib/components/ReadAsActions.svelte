<script lang="ts">
  // 资料页“重新解析”旁的两个按钮（D201）：按表格重新解析、改回文本。能不能指定由核心说了算（doc.show 的 read_as.eligible），
  // 界面不看文件名，也不看内容像不像表格。
  import { t } from "../i18n";
  import type { DocDetail, ReadAs } from "../commands";
  import { available, call, hasArg, withProject } from "../state.svelte";
  import Icon from "./Icon.svelte";

  let { doc, disabled, onReparse }: { doc: string; disabled: boolean; onReparse: (readAs: ReadAs) => Promise<void> } = $props();

  let eligible = $state(false);
  $effect(() => {
    const id = doc;
    let alive = true;
    eligible = false;
    if (available("doc.show") && hasArg("doc.reparse", "read_as")) {
      void call<DocDetail>("doc.show", withProject({ document: id })).then((outcome) => {
        if (alive) {
          eligible = outcome.data?.read_as?.eligible === true;
        }
      });
    }
    return () => {
      alive = false;
    };
  });
</script>

{#if eligible}
  <button type="button" class="sm" {disabled} title={t("docs.reparse.table.hint")} onclick={() => onReparse("table")}><Icon name="parse" size={14} /> {t("docs.reparse.table")}</button>
  <button type="button" class="sm" {disabled} title={t("docs.reparse.text.hint")} onclick={() => onReparse("auto")}><Icon name="parse" size={14} /> {t("docs.reparse.text")}</button>
{/if}
