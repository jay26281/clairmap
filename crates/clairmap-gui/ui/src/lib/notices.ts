// 核心提示的呈现（gui.md 7.4、第 13.12 节）：核心按 `cli.command-advice` 给出代码、中文说明与参数（command-api.md 第 4 节的代码表），
// 界面按代码配中文按钮；同类的只留最新一条，图谱这类过一会儿自己消失。认不出的代码照写核心的 message。
// 普通文字提示（如主密钥的位置与备份建议）照原文显示、不自动消失。

import type { CommandAdvice, Outcome } from "./ipc";
import { t } from "./i18n";

/** 提示条上可以做的事。 */
export type NoticeAction =
  /** 接着整理图谱（extract run；`stale` 时连过期资料一起重抽）。 */
  | { kind: "extract"; stale: boolean }
  /** 补建图谱（extract run --all）。 */
  | { kind: "backfill" }
  /** 去设置 → 模型；`config` 是要看的那一套。 */
  | { kind: "models"; config?: string }
  /** 测试一套模型配置（`quick` 只测连通）。 */
  | { kind: "test"; config?: string; quick: boolean }
  /** 重试抽取失败的资料。 */
  | { kind: "retry_failed" }
  /** 在后台任务面板里看图谱段的失败项（原因与重试）。 */
  | { kind: "graph_failures" };

/** 动作作用在当前项目上：整理图谱、补建、重试失败、去看失败；模型设置与测试是全局的。 */
export function projectScoped(action: NoticeAction): boolean {
  return action.kind === "extract" || action.kind === "backfill" || action.kind === "retry_failed" || action.kind === "graph_failures";
}

export interface PresentedNotice {
  /** 归类键：同键的提示只保留最新一条。 */
  key?: string;
  text: string;
  sticky: boolean;
  action?: NoticeAction;
}

function text(advice: CommandAdvice, key: string): string | undefined {
  const value = advice.params?.[key];
  return typeof value === "string" ? value : undefined;
}

/** 把核心的一条结构化提示换成界面的写法。 */
export function presentAdvice(advice: CommandAdvice): PresentedNotice {
  const config = text(advice, "config");
  switch (advice.code) {
    case "MODEL_DICTIONARY_UPGRADE_STOPPED": {
      const count = advice.params?.stopped;
      const message = typeof count === "number"
        ? t("notice.dictionaryUpgradeStopped", { count })
        : t("notice.dictionaryUpgraded");
      return { key: advice.code, text: message, sticky: false };
    }
    case "graph.projection_updated":
      return { key: "graph", text: advice.message, sticky: false };
    case "graph.republish_stale":
      return { key: "graph", text: advice.message, sticky: false, action: { kind: "extract", stale: false } };
    case "graph.retry_projection":
      return { key: "graph", text: advice.message, sticky: false, action: { kind: "extract", stale: false } };
    case "graph.backfill":
      return { key: "graph", text: advice.message, sticky: true, action: { kind: "backfill" } };
    case "graph.projection_failed":
      // 核心的说明末尾教的是命令行（pipeline failures …）；界面换成按钮
      return { key: "graph", text: advice.message.replace(/。?[，,]?\s*可用 pipeline failures[^。]*。?$/, "。"), sticky: true, action: { kind: "graph_failures" } };
    case "llm.test_needed":
      return { key: `llm.test:${config ?? ""}`, text: advice.message, sticky: true, action: { kind: "test", config, quick: false } };
    case "llm.test_quick":
      return { key: `llm.test:${config ?? ""}`, text: advice.message, sticky: true, action: { kind: "test", config, quick: true } };
    case "llm.set_tier":
    case "llm.list_configs":
    case "llm.provide_key":
    case "llm.configure_self_hosted":
      return { key: advice.code, text: advice.message, sticky: true, action: { kind: "models", config } };
    case "entity.split_reassigned_id": {
      const project = text(advice, "project");
      const requested = text(advice, "requested_entity_id");
      const scope = project ? ` --project ${project}` : "";
      const find = t("notice.entity_split.find");
      const recover = requested
        ? t("notice.entity_split.recover", { command: `clairmap entity show ${requested}${scope}` })
        : find;
      return {
        key: `entity.split:${project ?? ""}:${requested ?? ""}`,
        text: advice.message
          .replace(/请按 entity show 的提示选|请到实体清单里按名称找；找不到，用 entity show 看这个编号怎么找回/, () => recover)
          .replace("请到实体清单里按名称找", () => find)
          .replace(/(clairmap entity split [^。]+? --mention <提及 ID>)(?=（)/, (command) => command + scope),
        sticky: true,
      };
    }
    case "extract.retry_failed":
      return { key: "extract", text: advice.message, sticky: false, action: { kind: "retry_failed" } };
    case "extract.continue":
      return { key: "extract", text: advice.message, sticky: false, action: { kind: "extract", stale: false } };
    default:
      return { key: advice.code, text: advice.message, sticky: true };
  }
}

/** 只在核心复核了当前一方并明确给出出路时允许手动重试。 */
export function canConfirmCurrent(error: Outcome<unknown>["error"]): boolean {
  const advice = error?.advice;
  if (advice?.params?.can_confirm_current !== true) return false;
  return error?.code === "ENTITY_ID_SPLIT" || (error?.code === "CONFLICT"
    && advice.code === "entity.confirmation_rejected" && advice.params.confirmation_reason === "expired");
}

export function currentConfirmation(error: Outcome<unknown>["error"]): string | undefined {
  const credential = error?.advice?.params?.current_confirmation;
  return canConfirmCurrent(error) && typeof credential === "string" ? credential : undefined;
}

/** 核心从命令开始计量期限。以前端发出请求的时刻为起点，避免交付延迟延长期限。 */
export function confirmationDeadline(error: Outcome<unknown>["error"], sentAt: number): number | undefined {
  const offset = error?.advice?.params?.current_confirmation_deadline_ms;
  return typeof offset === "number" && Number.isSafeInteger(offset) && offset >= 0 ? sentAt + offset : undefined;
}

export function confirmationExpired(deadline: number): boolean {
  return performance.now() >= deadline;
}

/** 窗口休眠或计时器提前触发时，仍以单调时钟核对同一个期限。 */
export function watchConfirmationDeadline(deadline: number, expire: () => void): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  function check(): void {
    clearTimeout(timer);
    const remaining = deadline - performance.now();
    if (remaining <= 0) expire();
    else timer = setTimeout(check, Math.min(Math.ceil(remaining), 2_147_483_647));
  }
  window.addEventListener("focus", check);
  document.addEventListener("visibilitychange", check);
  check();
  return () => {
    clearTimeout(timer);
    window.removeEventListener("focus", check);
    document.removeEventListener("visibilitychange", check);
  };
}

type CommandFailure = NonNullable<Outcome<unknown>["error"]>;

/** 待确认项持有凭据，供显示的错误只保留可呈现的信息。 */
export function withoutConfirmationCredential(error: CommandFailure): CommandFailure {
  const advice = error.advice;
  if (!advice?.params || !("current_confirmation" in advice.params)) return error;
  const { current_confirmation: _credential, current_confirmation_deadline_ms: _deadline, ...params } = advice.params;
  return { ...error, advice: { ...advice, params } };
}

/** 确认失效后，用结构化编号说明拆分情况。 */
export function splitConfirmationSummary(error: CommandFailure, expired = false): CommandFailure {
  const advice = error.advice;
  const requested = advice && text(advice, "requested_entity_id");
  const current = advice && text(advice, "current_entity_id");
  const successors: unknown = advice?.params?.successor_entity_ids;
  const others = Array.isArray(successors)
    ? successors.filter((id): id is string => typeof id === "string" && id !== current) : [];
  let message = requested ? t("qa.split.requested", { id: requested }) : t("qa.split");
  if (current) message += t("qa.split.current", { id: current });
  if (others.length) message += t("qa.split.verified", { ids: others.join("、") });
  return { code: error.code, message, ...(expired ? { hint: t("qa.split.expired") } : {}) };
}

/** 比较确认前后的参数时，按字段名排序，避免把键顺序当成编辑。 */
export function confirmationKey(value: object): string {
  return JSON.stringify(value, (_, item: unknown) =>
    item !== null && typeof item === "object" && !Array.isArray(item)
      ? Object.fromEntries(Object.keys(item).sort().map((key) => [key, (item as Record<string, unknown>)[key]]))
      : item,
  );
}

/** 普通文字提示：照原文，不自动消失。 */
export function presentNotice(text: string): PresentedNotice {
  return { text, sticky: true };
}

/** 按钮上的字（文案键）。 */
export function actionLabel(action: NoticeAction): "notice.extract" | "notice.backfill" | "notice.models" | "llm.warn.go.test" | "notice.test.quick" | "notice.retry" | "graph.failed.open" {
  switch (action.kind) {
    case "extract":
      return "notice.extract";
    case "backfill":
      return "notice.backfill";
    case "models":
      return "notice.models";
    case "test":
      return action.quick ? "notice.test.quick" : "llm.warn.go.test";
    case "retry_failed":
      return "notice.retry";
    case "graph_failures":
      return "graph.failed.open";
  }
}
