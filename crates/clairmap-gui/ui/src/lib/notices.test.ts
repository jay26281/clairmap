import { describe, expect, it } from "vitest";

import { presentNotice } from "./notices";

describe("core notices", () => {
  it("graph projection notices lose the command line and become one transient notice with an action", () => {
    const pending = presentNotice("图谱投影：本次发布 0，失败 0，待处理 未确定。图谱未完整；运行 clairmap extract run 继续处理，规则换版用 --stale。");
    expect(pending).toEqual({
      key: "graph-projection",
      text: "图谱投影：本次发布 0，失败 0，待处理 未确定。图谱未完整。",
      sticky: false,
      action: "extract",
    });
    expect(pending.text).not.toContain("clairmap");
    const failed = presentNotice("图谱投影没有完成；已提交的提及保留。稍后运行 clairmap extract run 重试；首次回填用 --all。");
    expect(failed.text).toBe("图谱投影没有完成；已提交的提及保留。");
    expect(failed.action).toBe("extract");
    const done = presentNotice("图谱投影：本次发布 3，失败 0，待处理 0。");
    expect(done).toEqual({ key: "graph-projection", text: "图谱投影：本次发布 3，失败 0，待处理 0。", sticky: false, action: undefined });
  });

  it("unknown notices stay as they are and stay until dismissed", () => {
    expect(presentNotice("主密钥在 X，请备份。")).toEqual({ text: "主密钥在 X，请备份。", sticky: true });
  });
});
