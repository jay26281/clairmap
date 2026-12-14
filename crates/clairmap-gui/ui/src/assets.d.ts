// 样式表作为模块导入（由构建工具处理）。
declare module "*.css";

/** 构建时常量：`vite build --mode qa-mock` 时为 true（只用于开发机上走查问答界面，见 vite.config.ts）。 */
declare const __QA_MOCK__: boolean;

/** 构建时常量：`vite build --mode nav-mock` 时为 true（只用于开发机上走查资料导航与分类，见 vite.config.ts）。 */
declare const __NAV_MOCK__: boolean;
/** 构建时常量：`vite build --mode pipeline-mock` 时为 true（只用于开发机上走查后台任务面板，见 vite.config.ts）。 */
declare const __PIPELINE_MOCK__: boolean;
