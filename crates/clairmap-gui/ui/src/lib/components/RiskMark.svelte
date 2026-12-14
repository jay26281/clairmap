<script lang="ts">
  // 行尾的发现标识：风险色的圆点表示最高严重度，悬停写各严重度的条数（finding marks，D186）。
  import { label } from "../i18n";
  import { markTitle, type FindingMark } from "../finding-marks.svelte";

  let { mark }: { mark: FindingMark | undefined } = $props();
</script>

{#if mark?.highest}
  <span class={`risk-dot risk-${mark.highest}`} title={markTitle(mark)} role="img" aria-label={`${label("finding.severity", mark.highest)} · ${markTitle(mark)}`}></span>
{/if}
