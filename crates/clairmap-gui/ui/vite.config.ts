import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";

// 产物是一组静态文件，由 Tauri 在编译期嵌进程序（tauri.conf.json 的 frontendDist）。
// 不内联任何资源、不注入内联脚本：页面的内容安全策略只允许本程序自带的文件（PRV-002）。
// `vite build --mode qa-mock` 只用于在开发机上走查问答界面：核心的 qa.* 还没开放时换成模拟数据源（lib/qa-source.ts）；
// 正常构建（`cargo xtask gui-ui`）里 __QA_MOCK__ 为 false，模拟数据源被摇树去掉。
export default defineConfig(({ mode }) => ({
  plugins: [svelte()],
  define: { __QA_MOCK__: JSON.stringify(mode === "qa-mock") },
  base: "./",
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2022",
    assetsInlineLimit: 0,
    modulePreload: { polyfill: false },
    sourcemap: false,
  },
  test: {
    include: ["src/**/*.test.ts"],
    environment: "node",
  },
}));
