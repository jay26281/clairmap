import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";

// 产物是一组静态文件，由 Tauri 在编译期嵌进程序（tauri.conf.json 的 frontendDist）。
// 不内联任何资源、不注入内联脚本：页面的内容安全策略只允许本程序自带的文件（PRV-002）。
export default defineConfig({
  plugins: [svelte()],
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
});
