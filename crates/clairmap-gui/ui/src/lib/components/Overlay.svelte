<script lang="ts">
  // 浮层的外框：遮罩、标题与关闭按钮；Esc 由外壳统一处理。`side` 为真时贴在右侧（活动中心），否则居中。
  import type { Snippet } from "svelte";

  import { t } from "../i18n";
  import { closeOverlay } from "../state.svelte";
  import Icon from "./Icon.svelte";

  let {
    title,
    side = false,
    wide = false,
    children,
  }: { title: string; side?: boolean; wide?: boolean; children: Snippet } = $props();
</script>

<div class="overlay-backdrop" role="presentation" onclick={(event) => { if (event.target === event.currentTarget) closeOverlay(); }}>
  <div class="overlay" class:side class:wide role="dialog" aria-modal="true" aria-label={title}>
    <div class="overlay-head">
      <h2>{title}</h2>
      <button type="button" class="icon-button" title={t("overlay.close")} onclick={closeOverlay}><Icon name="close" /></button>
    </div>
    <div class="overlay-body">{@render children()}</div>
  </div>
</div>
