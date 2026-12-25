// 点击只留最后一次、补细节一条接一条（发现页的读取次序）。
// REQ: PLT-001
import { describe, expect, it } from "vitest";

import { latestOnly, oneByOne } from "./click-reads";

function gate(): { done: Promise<void>; open: () => void } {
  let open = (): void => {};
  const done = new Promise<void>((resolve) => (open = resolve));
  return { done, open };
}

describe("latestOnly", () => {
  it("上一条没回来时只记最后一次，中间的不执行", async () => {
    const reads = latestOnly();
    const first = gate();
    const ran: number[] = [];
    const read = (id: number, wait?: Promise<void>) => async (): Promise<number> => {
      ran.push(id);
      await wait;
      return id;
    };
    const results = [reads.run(read(1, first.done)), reads.run(read(2)), reads.run(read(3))];
    expect(await results[1]).toBeNull();
    first.open();
    expect(await Promise.all(results)).toEqual([1, null, 3]);
    expect(ran).toEqual([1, 3]);
    expect(await reads.run(read(4))).toBe(4);
  });

  it("丢掉等着的；前一条出错也放行后一条", async () => {
    const reads = latestOnly();
    const first = gate();
    const failing = reads.run(async () => {
      await first.done;
      throw new Error("坏了");
    });
    const dropped = reads.run(() => Promise.resolve("丢掉"));
    reads.drop();
    expect(await dropped).toBeNull();
    const after = reads.run(() => Promise.resolve("后来的"));
    first.open();
    await expect(failing).rejects.toThrow("坏了");
    expect(await after).toBe("后来的");
  });
});

describe("oneByOne", () => {
  it("同一时刻只做一条；清掉没开始的，之后放进来的照做", async () => {
    const seen: string[] = [];
    const gates = new Map(["a", "b", "c"].map((id) => [id, gate()]));
    const queue = oneByOne<string>(async (id) => {
      seen.push(id);
      await gates.get(id)?.done;
    });
    queue.push(["a", "b"]);
    expect(seen).toEqual(["a"]);
    queue.clear();
    queue.push(["c"]);
    expect(seen).toEqual(["a"]);
    gates.get("a")?.open();
    await new Promise((resolve) => setTimeout(resolve));
    expect(seen).toEqual(["a", "c"]);
  });
});
