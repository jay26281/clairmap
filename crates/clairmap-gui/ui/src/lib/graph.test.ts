// REQ: GRF-001
import { describe, expect, it } from "vitest";

import type { GraphEvidence } from "./commands";
import { evidenceTarget } from "./graph";

const base: GraphEvidence = {
  mention_id: "men_1",
  document_id: "doc_1",
  block_id: "blk_a",
  span: { start: 3, end: 9 },
  parts: [{ block_id: "blk_b", span: { start: 0, end: 4 } }],
  role: "direct",
  source: "rule",
  evidence_generation: 2,
  retired: false,
  unavailable: false,
};

describe("evidenceTarget", () => {
  it("keeps the main span first, then the extra parts, with the evidence generation", () => {
    expect(evidenceTarget(base)).toEqual({
      query: "",
      evidence: {
        mention: "men_1",
        generation: 2,
        pieces: [
          { block_id: "blk_a", span: { start: 3, end: 9 } },
          { block_id: "blk_b", span: { start: 0, end: 4 } },
        ],
      },
    });
  });

  it("gives no entry for evidence that can no longer be checked or has no position", () => {
    expect(evidenceTarget({ ...base, unavailable: true })).toBeNull();
    expect(evidenceTarget({ ...base, block_id: undefined })).toBeNull();
    expect(evidenceTarget({ ...base, span: undefined })).toBeNull();
  });
});
