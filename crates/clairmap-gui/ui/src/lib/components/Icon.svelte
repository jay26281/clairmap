<script lang="ts">
  // 图标：只画内置的几何路径（lib/icons.ts），装饰性，读屏器忽略；含义由旁边的文字或按钮的 title 给出。
  import { ICONS, type IconName } from "../icons";

  let { name, size = 16 }: { name: IconName; size?: number } = $props();
</script>

<svg
  class="icon"
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.8"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#each ICONS[name] as d}<path {d} />{/each}
</svg>
