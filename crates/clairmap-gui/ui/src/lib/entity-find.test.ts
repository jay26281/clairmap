import { describe, expect, it } from "vitest";

import { coreSortKey, relatedOf } from "./entity-find";

describe("实体页的排序与关联", () => {
  it("排序换成核心的取值：值升序，其余降序", () => {
    expect(coreSortKey("value")).toBe("value_asc");
    expect(coreSortKey("evidence")).toBe("evidence_desc");
    expect(coreSortKey("confidence")).toBe("confidence_desc");
    expect(coreSortKey("degree")).toBe("degree_desc");
  });

  it("关联摘要：样例加上另外还有多少个", () => {
    const end = (id: string, type: string, label: string) => ({ id, type, label });
    expect(
      relatedOf({ hosts: [end("h1", "host", "coredb01"), end("h2", "ip", "10.0.0.1")], host_count: 5, accounts: [end("a1", "account", "sys")], account_count: 1 }),
    ).toEqual({ hosts: ["coredb01", "10.0.0.1"], moreHosts: 3, accounts: ["sys"], moreAccounts: 0 });
    expect(
      relatedOf({ hosts: [], host_count: 0, accounts: [end("a1", "account", "mro_app"), end("a2", "account", "mro_app"), end("a3", "account", "mro_app")], account_count: 5 }),
    ).toEqual({ hosts: [], moreHosts: 0, accounts: ["mro_app"], moreAccounts: 2 });
    expect(relatedOf({ hosts: [], host_count: 0, accounts: [], account_count: 0 })).toEqual({ hosts: [], moreHosts: 0, accounts: [], moreAccounts: 0 });
  });
});
