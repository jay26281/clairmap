<script lang="ts">
  // 命令失败时的说明：错误码、核心给出的说明与修复建议。
  import { label } from "../i18n";
  import SafeText from "./SafeText.svelte";

  let { error }: { error: { code: string; message: string; hint?: string } | null | undefined } = $props();
</script>

{#if error}
  <div class="box error" role="alert">
    <div><span class="tag">{label("code", error.code)}</span> <SafeText value={error.message} mode="content" /></div>
    {#if error.hint}<div class="hint"><SafeText value={error.hint} mode="content" /></div>{/if}
  </div>
{/if}
