import { svelte } from "@sveltejs/vite-plugin-svelte";
import { normalizePath, type Plugin } from "vite";
import { defineConfig } from "vitest/config";

// 发布安全扫描排除了测试夹具。用构建器解析后的依赖路径核对，包括动态导入和 ?raw。
function releaseSourcesOnly(): Plugin {
  let testDirectory: string;
  return {
    name: "clairmap-release-sources-only",
    apply: "build",
    enforce: "pre",
    configResolved({ root }) {
      testDirectory = `${normalizePath(root).replace(/\/$/, "")}/src/test/`;
    },
    load(id) {
      const path = normalizePath(id.split(/[?#]/, 1)[0]!);
      if (/\.test\.[cm]?[jt]sx?$/.test(path) || path.startsWith(testDirectory)) {
        this.error("发布界面不能依赖测试文件。");
      }
    },
  };
}

// 产物是一组静态文件，由 Tauri 在编译期嵌进程序（tauri.conf.json 的 frontendDist）。
// 不内联任何资源、不注入内联脚本：页面的内容安全策略只允许本程序自带的文件（PRV-002）。
// `vite build --mode qa-mock` 只用于在开发机上走查问答界面：核心的 qa.* 还没开放时换成模拟数据源（lib/qa-source.ts）；
// `--mode pipeline-mock`、`--mode nav-mock` 同理，走查后台任务面板与资料导航（核心命令还没开放时的模拟来源）。
// 正常构建（`cargo xtask gui-ui`）里它们都为 false，模拟数据源被摇树去掉。
export default defineConfig(({ mode }) => ({
  // 组件测试在 Node 的轻量 DOM 里运行，直接创建节点，不解析静态 HTML。
  plugins: [releaseSourcesOnly(), svelte(mode === "test" ? { compilerOptions: { fragments: "tree" } } : {})],
  define: {
    __QA_MOCK__: JSON.stringify(mode === "qa-mock"),
    __PIPELINE_MOCK__: JSON.stringify(mode === "pipeline-mock"),
    __NAV_MOCK__: JSON.stringify(mode === "nav-mock"),
  },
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
    projects: [
      {
        extends: true,
        test: { name: "unit", include: ["src/**/*.test.ts"], exclude: ["src/**/*.component.test.ts"] },
      },
      {
        extends: true,
        resolve: { conditions: ["browser"] },
        test: {
          name: "component",
          include: ["src/**/*.component.test.ts"],
          environment: "./src/test/svelte-dom.ts",
          server: { deps: { inline: ["svelte"] } },
        },
      },
    ],
  },
}));
