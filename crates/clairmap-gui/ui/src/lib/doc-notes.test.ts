// 一份资料下的几条随手记：默认选哪一条、重读之后跟着哪一条、来源与时间成对（试用反馈 #356、#365、#369）。
// REQ: NTE-003
import { describe, expect, it } from "vitest";

import { defaultNote, noteAfterReload, noteChoices, sourceTime } from "./doc-notes";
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

  it("重读：选着的那条还在就不换，又多了几条也不换；它没了就请用户重新点，不落到另一条上", () => {
    expect(noteAfterReload(undefined, choices, { batch: "b2" })).toBe("night");
    expect(noteAfterReload("night", choices, {})).toBe("night");
    expect(noteAfterReload("night", noteChoices([early]), { batch: "b2" })).toBeNull();
    expect(noteAfterReload(null, choices, { batch: "b2" })).toBe("night");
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
