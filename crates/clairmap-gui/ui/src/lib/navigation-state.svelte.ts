// 资料导航与分类的数据来源选择与分类表缓存（gui.md 第 6.4、6.17 节）。

import { app, availableAll, call, callBackground, withProject } from "./state.svelte";
import { coreSource, mockSource, NAVIGATION_COMMANDS, type ClassList, type NavigationSource } from "./navigation";

let mock: NavigationSource | null = null;
let core: NavigationSource | null = null;

/**
 * 导航与分类的数据来源：走查构建（--mode nav-mock）用模拟；否则核心提供 doc.facets、class.list、doc.classify 三条命令时用核心。
 * 都没有时为 null：导航栏、“设置分类…”与导入面板的类别、标签都不出现。
 */
export function navigationSource(): NavigationSource | null {
  if (__NAV_MOCK__) {
    mock ??= mockSource();
    return mock;
  }
  if (availableAll(NAVIGATION_COMMANDS)) {
    core ??= coreSource(
      (name, params) => call(name, params),
      withProject,
      (name, params) => callBackground(name, params),
    );
    return core;
  }
  return null;
}

const classCache = $state({ projectId: null as string | null, list: null as ClassList | null });

/** 当前项目的分类表（类别与敏感级别）；按项目缓存，取不到时为 null。 */
export async function classList(): Promise<ClassList | null> {
  const source = navigationSource();
  if (!source) {
    return null;
  }
  if (classCache.projectId === app.currentId && classCache.list) {
    return classCache.list;
  }
  const outcome = await source.classes();
  if (outcome.data) {
    classCache.projectId = app.currentId;
    classCache.list = outcome.data;
  }
  return outcome.data ?? null;
}

/** 以 `withProject` 补上项目的参数（数据来源的核心实现用）。 */
export const scope = withProject;
