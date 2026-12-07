<script lang="ts">
  // 来自资料的文本一律经这个组件显示（PRV-002）：片段都是文本节点，零宽字符、双向控制字符与控制字节画成可见的转义。
  import { t } from "../i18n";
  import { segments } from "../safe-text";
  import { currentRules } from "../state.svelte";

  let { value, mode = "name" }: { value: string | null | undefined; mode?: "name" | "content" } = $props();

  const parts = $derived(
    segments(value ?? "", mode === "content" ? currentRules().content : currentRules().names),
  );
</script>

{#each parts as part}{#if part.escaped}<span class="ctl" title={t("safe.control")}>{part.text}</span>{:else}{part.text}{/if}{/each}
