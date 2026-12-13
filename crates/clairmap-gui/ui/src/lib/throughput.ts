// 高吞吐模式（D178，gui.md 第 6.14 节“性能分区”）：设置值与本进程的实际状态。
//
// - 设置值来自 `config.list` 里的 `performance.high_throughput`；核心还没有这个键时整个开关不出现，分区里写“待核心更新”。
// - 打开经 `config.set`：确认框只在 Rust 一侧弹，文本由核心给（固定），前端传来的 `yes` 一律丢掉；关闭经 `config.unset`，不需要确认。
// - 本进程的实际状态：`doctor` 的 `HIGH_THROUGHPUT_ON`，或状态类命令带回的同一个代码。进程运行期间不会变（下一个进程才生效）。

import type { ConfigListEntry } from "./commands";

export const HIGH_THROUGHPUT_KEY = "performance.high_throughput";
/** 本进程实际关闭了内存保护（doctor 的发现与状态类命令的提示用同一个代码）。 */
export const HIGH_THROUGHPUT_ON = "HIGH_THROUGHPUT_ON";
/** 环境变量 `CLAIRMAP_PERFORMANCE_HIGH_THROUGHPUT` 存在但不生效。 */
export const HIGH_THROUGHPUT_ENV = "HIGH_THROUGHPUT_ENV";

export interface ThroughputSetting {
  /** 设置值：全局配置文件里写的。 */
  configured: boolean;
  /** 来源（全局文件或缺省）。 */
  source?: string;
}

/** 配置清单里的这个键；核心还没有时为 null。 */
export function throughputSetting(entries: readonly ConfigListEntry[] | undefined): ThroughputSetting | null {
  const entry = entries?.find((item) => item.key === HIGH_THROUGHPUT_KEY);
  if (!entry) {
    return null;
  }
  return { configured: entry.value === true || entry.value === "true", ...(entry.source ? { source: entry.source } : {}) };
}

/** 从自检的发现里读本进程的实际状态：有 HIGH_THROUGHPUT_ON 就是开着；自检跑过而没有它就是关着。 */
export function activeFromFindings(findings: readonly { code: string }[] | undefined): boolean | null {
  if (!findings) {
    return null;
  }
  return findings.some((finding) => finding.code === HIGH_THROUGHPUT_ON);
}

/** 设置值与本进程的实际状态不一致：要重启界面才生效。实际状态未知时不下结论。 */
export function needsRestart(setting: ThroughputSetting | null, active: boolean | null): boolean {
  return setting !== null && active !== null && setting.configured !== active;
}
