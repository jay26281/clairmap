// 一份资料下的几条随手记：默认选哪一条、重读之后跟着哪一条、来源与时间成对（试用反馈 #356、#365、#369）。
// REQ: NTE-003
import { describe, expect, it } from "vitest";

import { defaultNote, fitsFilters, needsId, nextNote, noteChoices, othersCount, sourceTime } from "./doc-notes";
import { timeText } from "./format";

type Notes = NonNullable<Parameters<typeof noteChoices>[0]>;

function entry(note: string, batch: string, source: string | undefined, at: string, state: "current" | "superseded" = "current"): Notes[number] {
  return {
    note_id: note,
    version_id: `${note}-${batch}`,
    state,
    origin: { batch_id: batch, ...(source ? { source } : {}), recorded_at: at, version: 1, versions: 1 },
  };
}
const night = entry("night", "b2", "夜班交接", "2026-12-20T14:00:00.000Z");
const early = entry("early", "b1", "早班交接", "2026-12-20T00:00:00.000Z");
const third = entry("third", "b3", undefined, "2026-12-20T15:00:00.000Z");

describe("默认选哪一条随手记", () => {
  const choices = noteChoices([night, early, third]);

  it("先记下的在前，不看编号次序", () => {
    expect(choices.map((choice) => choice.note)).toEqual(["early", "night", "third"]);
  });

  it("只有一条就是它，没有就没有", () => {
    expect(defaultNote(noteChoices([night]), {})).toBe("night");
    expect(defaultNote(noteChoices([night]), { batch: "别的" })).toBe("night");
    expect(defaultNote(noteChoices(undefined), { batch: "b2" })).toBeNull();
  });

  it("有几条时恰好对上一条才选；来源按片段、不分大小写；两样都给时要同一条出处都对上", () => {
    expect(defaultNote(choices, { batch: "b2" })).toBe("night");
    expect(defaultNote(choices, { source: "早班" })).toBe("early");
    expect(defaultNote(noteChoices([entry("a", "b1", "Shift A", "1"), third]), { source: " shift a " })).toBe("a");
    expect(defaultNote(choices, { batch: "b1", source: "夜班" })).toBeNull();
    expect(defaultNote(choices, { source: "交接" })).toBeNull();
    expect(defaultNote(choices, {})).toBeNull();
  });

  it("改过去又改回来的一条不列两次，说明取当前版本的，旧版本的批次也对得上", () => {
    const back = noteChoices([entry("night", "b2", "夜班交接", "1", "superseded"), entry("night", "b4", "夜班交接", "4"), early]);
    expect(back).toHaveLength(2);
    expect(back.find((choice) => choice.note === "night")).toMatchObject({ current: true, origin: { batch_id: "b4" } });
    expect(defaultNote(back, { batch: "b2" })).toBe("night");
  });

  it("旧版本的出处已撤下：照样列出，但不会被默认选中", () => {
    const gone = noteChoices([{ note_id: "early", version_id: "v", state: "superseded" }, night, third]);
    expect(gone.find((choice) => choice.note === "early")).toEqual({ note: "early", current: false, origins: [] });
    expect(defaultNote(gone, { batch: "b1" })).toBeNull();
  });

  it("重读：选着的那条还在就不换，又多了几条也不换；它没了就请用户重新点，再重读几次也不落到剩下的那条上", () => {
    const first = nextNote(undefined, choices, { batch: "b2" });
    expect(first).toEqual({ note: "night", lost: false });
    expect(nextNote(first, choices, {})).toEqual(first);
    const left = noteChoices([early]);
    const lost = nextNote(first, left, { batch: "b2" });
    expect(lost).toEqual({ note: null, lost: true });
    expect(nextNote(lost, left, { batch: "b2" })).toEqual(lost);
    expect(nextNote({ note: null, lost: false }, choices, { batch: "b2" }).note).toBe("night");
  });

  it("只剩一条而批次或来源对不上：看得出来，好写明这一条是从哪里来的", () => {
    const [only] = noteChoices([early]);
    expect(fitsFilters(only!, { batch: "b2" })).toBe(false);
    expect(fitsFilters(only!, { source: "夜班" })).toBe(false);
    expect(fitsFilters(only!, { batch: "b1", source: "早班" })).toBe(true);
    expect(fitsFilters(only!, {})).toBe(true);
  });

  it("“另有几条”只数当前版本、不数自己；看的是旧版本时不数", () => {
    const back = noteChoices([night, early, entry("moved", "b9", "午班", "5", "superseded")]);
    expect(othersCount(back, "night")).toBe(1);
    expect(othersCount(back, "moved")).toBe(0);
    expect(othersCount(back, null)).toBe(0);
  });

  it("来源与时间（到秒）都一样的两行要加编号", () => {
    const twins = noteChoices([
      entry("a", "b1", "交接", "2026-12-20T14:00:00.100Z"),
      entry("b", "b2", "交接", "2026-12-20T14:00:00.900Z"),
      entry("c", "b3", "交接", "2026-12-20T14:00:01.000Z"),
    ]);
    expect(twins.map((choice) => needsId(choice, twins))).toEqual([true, true, false]);
  });
});

describe("来源与时间成对（#369）", () => {
  it("时间取首次来源那条出处的；旧核心没给时用首次入库时间", () => {
    const created_at = "2026-12-20T00:00:00.000Z";
    const first_imported_at = "2026-12-20T14:00:00.000Z";
    expect(sourceTime({ created_at, first_imported_at })).toBe(timeText(first_imported_at));
    expect(sourceTime({ created_at })).toBe(timeText(created_at));
  });

  it("阅读器顶部也按它显示", async () => {
    const name = "node:fs";
    const fs = (await import(/* @vite-ignore */ name)) as { readFileSync(path: URL, encoding: "utf8"): string };
    const source = fs.readFileSync(new URL("../pages/DocView.svelte", import.meta.url), "utf8");
    expect(source).toContain("sourceTime(detail.document)");
    expect(source).not.toContain("timeText(detail.document.created_at)");
  });
});

it("检索的命中不把笔记编号写进路由：它只是同正文几条里的代表（#356）", async () => {
  const name = "node:fs";
  const fs = (await import(/* @vite-ignore */ name)) as { readFileSync(path: URL, encoding: "utf8"): string };
  const source = fs.readFileSync(new URL("../pages/Search.svelte", import.meta.url), "utf8");
  expect(source).toMatch(/navigate\(\{ page: "docs", filters: \{\}, doc: hit\.document_id/);
  expect(source).not.toContain("note_id");
});
