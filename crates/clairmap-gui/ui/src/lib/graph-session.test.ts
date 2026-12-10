// REQ: GRF-005
import { describe, expect, it } from "vitest";

import { addSeed } from "./graph-view";
import { graphSession } from "./graph-session";

describe("graph session", () => {
  it("keeps the canvas for the same project and starts a new one for another", () => {
    const first = graphSession("p1");
    addSeed(first.view, { id: "e1", type: "ip", label: "10.0.0.1" });
    first.positions.set("e1", { x: 1, y: 2 });
    expect(graphSession("p1").view.nodes.has("e1")).toBe(true);
    expect(graphSession("p1").positions.get("e1")).toEqual({ x: 1, y: 2 });
    expect(graphSession("p2").view.nodes.size).toBe(0);
    expect(graphSession("p1").view.nodes.size).toBe(0);
  });
});
