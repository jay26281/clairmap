import { describe, expect, it } from "vitest";

import { byValue } from "./value-order";

describe("概览按价值排实体类型", () => {
  it("口令与密钥排在人名前面，同档按数量", () => {
    const rows = [
      { type: "person", count: 2792 },
      { type: "phone", count: 900 },
      { type: "credential", count: 233 },
      { type: "host", count: 39 },
      { type: "account", count: 221 },
      { type: "ip", count: 356 },
      { type: "wifi", count: 3 },
    ];
    const secret = (type: string): boolean => type === "wifi";
    expect(byValue(rows, secret).map((row) => row.type)).toEqual(["credential", "account", "host", "ip", "wifi", "person", "phone"]);
  });
});
