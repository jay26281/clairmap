// 实体与关系（G4）的小工具：证据怎么换成阅读器的定位。

import type { GraphEvidence } from "./commands";
import type { DocTarget } from "./state.svelte";

/** 证据在阅读器里的定位：主区间在前、附加区间按原顺序在后。原证据不可核对或没有位置时没有入口（返回 null）。 */
export function evidenceTarget(item: GraphEvidence): DocTarget | null {
  if (item.unavailable || !item.block_id || !item.span) {
    return null;
  }
  return {
    query: "",
    evidence: {
      mention: item.mention_id,
      generation: item.evidence_generation,
      pieces: [{ block_id: item.block_id, span: item.span }, ...(item.parts ?? [])],
    },
  };
}
