// 项目库没打开好时的一句话：页面区与后台任务面板共用。
import type { ProjectOpening } from "./state.svelte";

export function openingKey(opening: Pick<ProjectOpening, "phase" | "reason">) {
  switch (opening.phase) {
    case "checking":
      return "opening.checking" as const;
    case "upgrading":
      return "opening.upgrading" as const;
    case "waiting":
      return "opening.waiting" as const;
    case "failed":
      return opening.reason === "gone" ? ("opening.gone" as const) : opening.reason === "newer" ? ("opening.newer" as const) : ("opening.failed" as const);
  }
}
