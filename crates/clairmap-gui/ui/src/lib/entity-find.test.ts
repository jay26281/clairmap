import { describe, expect, it } from "vitest";

import { accountText, coreSortKey, relatedOf } from "./entity-find";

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
    ).toEqual({ hosts: ["coredb01", "10.0.0.1"], moreHosts: 3, accounts: ["sys"], moreAccounts: 0, incomplete: false });
    // 同名账号在不同系统上是不同的账号：不去重，带上系统；规范值没带或作用域未定时照实列出
    const acct = (id: string, normalized?: string) => ({ id, type: "account", label: "mro_app", normalized });
    expect(
      relatedOf({ hosts: [], host_count: 0, accounts: [acct("a1", "mro_app@mro-db01"), acct("a2", "mro_app@10.0.0.2"), acct("a3", "?doc:d1#mro_app")], account_count: 5 }),
    ).toEqual({ hosts: [], moreHosts: 0, accounts: ["mro_app @ mro-db01", "mro_app @ 10.0.0.2", "mro_app"], moreAccounts: 2, incomplete: false });
    expect(relatedOf({ hosts: [], host_count: 0, accounts: [acct("a1"), acct("a2")], account_count: 2 }).accounts).toEqual(["mro_app", "mro_app"]);
    expect(relatedOf({ hosts: [], host_count: 0, accounts: [], account_count: 0 })).toEqual({ hosts: [], moreHosts: 0, accounts: [], moreAccounts: 0, incomplete: false });
  });

  it("ENT-012：太多没数完时标出来，不当成没有关联", () => {
    const related = relatedOf({ hosts: [], host_count: 0, accounts: [], account_count: 0, counts_incomplete: true });
    expect(related.incomplete).toBe(true);
  });

  it("账号带上系统：取规范值最后一个 @ 之后", () => {
    expect(accountText({ label: "dba@corp", normalized: "dba@corp@ad:corp.example" })).toBe("dba@corp @ ad:corp.example");
    expect(accountText({ label: "root", normalized: "root@" })).toBe("root");
    expect(accountText({ label: "root", normalized: null })).toBe("root");
  });
});
