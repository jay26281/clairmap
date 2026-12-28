// 项目库没打开好时的一句话：页面区与后台任务面板共用。
import type { ProjectOpening } from "./state.svelte";

const FAILED = {
  gone: "opening.gone",
  newer: "opening.newer",
  backup: "opening.backup",
  damaged: "opening.damaged",
  error: "opening.failed",
} as const;

export function openingKey(opening: Pick<ProjectOpening, "phase" | "reason">) {
  switch (opening.phase) {
    case "checking":
      return "opening.checking" as const;
    case "upgrading":
      return "opening.upgrading" as const;
    case "waiting":
      return "opening.waiting" as const;
    case "failed":
      return FAILED[opening.reason ?? "error"];
  }
}
