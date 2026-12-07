import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";

// 组件里用 TypeScript；运行时启用 runes 写法。
export default {
  preprocess: vitePreprocess(),
  compilerOptions: { runes: true },
};
