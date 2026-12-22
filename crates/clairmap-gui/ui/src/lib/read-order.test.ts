// 读取的先后（BUG-14）：名单先、预览次、其余最后；等的期间页面关了就不再发。

import { describe, expect, it } from "vitest";

import { createReadOrder, LIST, PREVIEW, REST } from "./read-order";

/** 一个由测试放行的读取，记下它什么时候被真正发出。 */
function held(log: string[], name: string) {
  let release: () => void = () => {};
  const done = new Promise<string>((resolve) => {
    release = () => resolve(name);
  });
  return {
    task: () => {
      log.push(name);
      return done;
    },
    release: () => release(),
  };
}

async function flush(): Promise<void> {
  for (let index = 0; index < 10; index += 1) {
    await Promise.resolve();
  }
}

const now = () => Promise.resolve();

describe("读取的先后（BUG-14）", () => {
  it("plt_004_preview_is_sent_first_and_the_rest_wait_for_it：打开资料时预览先发，其余等它回来", async () => {
    const order = createReadOrder(now);
    const log: string[] = [];
    const preview = held(log, "preview");
    const mentions = held(log, "mention.list");
    const provenance = held(log, "doc.provenance");
    // 同一轮里先发起的是检视器的读取，阅读器后挂上
    const a = order.run(REST, () => true, mentions.task);
    const b = order.run(REST, () => true, provenance.task);
    const c = order.run(PREVIEW, () => true, preview.task);
    await flush();
    expect(log).toEqual(["preview"]);
    preview.release();
    await c;
    await flush();
    expect(log).toEqual(["preview", "mention.list", "doc.provenance"]);
    mentions.release();
    provenance.release();
    await Promise.all([a, b]);
    expect(order.pending()).toEqual([0, 0, 0]);
  });

  it("plt_004_list_before_last_document_on_return：回资料页先发名单，上次的文档等名单回来再读", async () => {
    const order = createReadOrder(now);
    const log: string[] = [];
    const list = held(log, "doc.list");
    const preview = held(log, "preview");
    const rest = held(log, "mention.list");
    const p = order.run(PREVIEW, () => true, preview.task);
    const r = order.run(REST, () => true, rest.task);
    const l = order.run(LIST, () => true, list.task);
    await flush();
    expect(log).toEqual(["doc.list"]);
    list.release();
    await l;
    await flush();
    expect(log).toEqual(["doc.list", "preview"]);
    preview.release();
    await p;
    await flush();
    expect(log).toEqual(["doc.list", "preview", "mention.list"]);
    rest.release();
    await r;
  });

  it("plt_004_waiting_reads_are_dropped_when_page_leaves：排在后面的读取，离开时不再发", async () => {
    const order = createReadOrder(now);
    const log: string[] = [];
    const list = held(log, "doc.list");
    const preview = held(log, "preview");
    let alive = true;
    const l = order.run(LIST, () => true, list.task);
    const p = order.run(PREVIEW, () => alive, preview.task);
    await flush();
    alive = false;
    list.release();
    await l;
    expect(await p).toBe(null);
    expect(log).toEqual(["doc.list"]);
    expect(order.pending()).toEqual([0, 0, 0]);
  });

  it("plt_004_failed_preview_still_releases_the_rest：预览失败也放行其余的读取", async () => {
    const order = createReadOrder(now);
    const log: string[] = [];
    const rest = held(log, "rest");
    const p = order.run(PREVIEW, () => true, () => Promise.reject(new Error("通道断了")));
    const r = order.run(REST, () => true, rest.task);
    await expect(p).rejects.toThrow();
    await flush();
    expect(log).toEqual(["rest"]);
    rest.release();
    await r;
  });
});
