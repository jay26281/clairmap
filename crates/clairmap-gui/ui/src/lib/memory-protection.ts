// 数据库内存保护（D202，gui.md 第 6.14 节“性能分区”）：设置值与本进程的实际状态。
//
// - 设置值来自 `config.list` 里的 `performance.database_memory_protection`，核心还没有这个键时不出开关。
// - 本进程的实际状态与要不要重启来自 `doctor` 的 `database_memory_protection`。取不到就写不知道，不拿设置值代填。
// - 开和关都经 `config.set`。关回去时确认框只在 Rust 一侧弹，文字由核心给，前端传来的 `yes` 一律丢掉。

import type { ConfigListEntry, DoctorReport } from "./commands";
import type { MessageKey } from "./i18n";

export const MEMORY_PROTECTION_KEY = "performance.database_memory_protection";
/** 对应的环境变量存在但不生效（自检的发现项）。 */
export const MEMORY_PROTECTION_ENV = "HIGH_THROUGHPUT_ENV";
/** 配置文件读不出来，按开着保护运行（自检的发现项，也随命令带回）。 */
export const MEMORY_PROTECTION_UNREADABLE = "DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE";

export type ProtectionState = NonNullable<DoctorReport["database_memory_protection"]>;

/**
 * 设置值：开、关，或者三种不知道——
 * `loading` 还没取回来；`unsupported` 核心没有这个键；`unreadable` 配置文件读不出来；`failed` 因别的缘故没查到。
 */
export type ProtectionSetting = "on" | "off" | "loading" | "unsupported" | "unreadable" | "failed";

export function protectionSetting(
  config: { loaded: boolean; entries?: readonly ConfigListEntry[] | undefined },
  state: ProtectionState | null | undefined,
  checking = false,
): ProtectionSetting {
  if (!config.loaded) {
    return "loading";
  }
  if (!config.entries) {
    // 只有自检也读不出设置时才说是文件坏了。环境变量写错同样会让 config.list 失败，那时按原来的错误显示。
    // 自检还在路上时先不下结论。
    return state?.configured === null ? "unreadable" : checking ? "loading" : "failed";
  }
  const entry = config.entries.find((item) => item.key === MEMORY_PROTECTION_KEY);
  if (!entry) {
    return "unsupported";
  }
  return entry.value === true ? "on" : "off";
}

/** 设置和自检说的不是同一个设置值：两份回复之间改过，要再查一次。自检自己也不知道时不算。 */
export function outOfStep(setting: ProtectionSetting, state: ProtectionState | null | undefined): boolean {
  return (setting === "on" || setting === "off") && typeof state?.configured === "boolean" && state.configured !== (setting === "on");
}

/** 要不要提示重启：只听自检的，而且它说的得是同一个设置值。它说不知道时不自己推断。 */
export function needsRestart(setting: ProtectionSetting, state: ProtectionState | null | undefined): boolean {
  return (setting === "on" || setting === "off") && state?.configured === (setting === "on") && state.restart_required === true;
}

/** 本进程实际状态的说法。 */
export function activeText(state: ProtectionState | null | undefined, busy: boolean): MessageKey {
  if (state?.active === true) {
    return "mp.on";
  }
  if (state?.active === false) {
    return "mp.off";
  }
  return busy && !state ? "mp.checking" : "mp.unknown";
}

/**
 * 只认最后一次发出的查询：`refresh` 时已有一次在路上，就记下来，等它回来扔掉、再查一次。
 * 这样保存之前发出的回复盖不掉保存之后的结果，焦点来回切也不会同时跑好几个自检。
 */
export function latestOnly<T>(query: () => Promise<T>, apply: (value: T) => void, busy: (on: boolean) => void): () => Promise<void> {
  let running: Promise<void> | null = null;
  let again = false;
  const loop = async (): Promise<void> => {
    busy(true);
    try {
      do {
        again = false;
        const value = await query();
        if (!again) {
          apply(value);
        }
      } while (again);
    } finally {
      running = null;
      busy(false);
    }
  };
  return () => {
    if (running) {
      again = true;
    } else {
      running = loop();
    }
    return running;
  };
}
