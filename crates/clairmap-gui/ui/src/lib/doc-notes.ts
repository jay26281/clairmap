// 一份资料下的几条随手记（gui.md 第 13.13 节；试用反馈 #356、#365）：正文一字不差的笔记是同一份资料，
// 编辑、删除与版本历史必须跟着用户要的那一条。这里只放不依赖界面状态的纯函数。
import type { DocDetail, DocumentSummary, NoteOrigin } from "./commands";
import { timeText } from "./format";
import { t } from "./i18n";

type DocNote = NonNullable<DocDetail["notes"]>[number];

/** 列给用户看的一条笔记：`origins` 是它在这份资料上各版本的出处，用来和批次、来源对。 */
export interface NoteChoice {
  note: string;
  current: boolean;
  origin?: NoteOrigin;
  origins: NoteOrigin[];
}

/** 同一条笔记在这份资料上可能有几个版本（改过去又改回来），合成一条，说明取当前版本的。先记下的在前。 */
export function noteChoices(notes: readonly DocNote[] | undefined): NoteChoice[] {
  const found = new Map<string, NoteChoice>();
  for (const entry of notes ?? []) {
    const choice = found.get(entry.note_id) ?? { note: entry.note_id, current: false, origins: [] };
    if (entry.origin) {
      choice.origins.push(entry.origin);
    }
    if (entry.state === "current") {
      choice.current = true;
    }
    if (entry.origin && (entry.state === "current" || !choice.origin)) {
      choice.origin = entry.origin;
    }
    found.set(entry.note_id, choice);
  }
  const at = (choice: NoteChoice): string => choice.origin?.recorded_at ?? "";
  return [...found.values()].sort((a, b) => (at(a) < at(b) ? -1 : at(a) > at(b) ? 1 : 0));
}

/**
 * 替用户默认选哪一条：只有一条就是它；有几条时，要从批次或来源进来、并且恰好对得上一条才选
 * （批次与来源都给了时，同一条出处要都对上，与 `doc list` 的筛选同一口径）。其余为 null，让用户自己点。
 */
export function defaultNote(choices: readonly NoteChoice[], filters: { batch?: string; source?: string }): string | null {
  if (choices.length <= 1) {
    return choices[0]?.note ?? null;
  }
  const source = filters.source?.trim().toLowerCase();
  if (!filters.batch && !source) {
    return null;
  }
  const fits = (origin: NoteOrigin): boolean =>
    (!filters.batch || origin.batch_id === filters.batch) && (!source || (origin.source ?? "").toLowerCase().includes(source));
  const matched = choices.filter((choice) => choice.origins.some(fits));
  return matched.length === 1 ? matched[0]!.note : null;
}

/**
 * 重读之后跟着哪一条：刚才选着的那条还在就仍是它（又多了几条也不换，正在写的草稿不丢）；它没了就为 null、让用户重新点，
 * 不自动换到另一条。第一次读到（`before` 为 undefined）或刚才本来就没选，按默认的规则。
 */
export function noteAfterReload(before: string | null | undefined, choices: readonly NoteChoice[], filters: { batch?: string; source?: string }): string | null {
  if (before) {
    return choices.some((choice) => choice.note === before) ? before : null;
  }
  return defaultNote(choices, filters);
}

/** 资料的来源与时间成对显示（#369）：来源取最早一条还在用的出处，时间也取它的；旧核心没给时用首次入库时间。 */
export function sourceTime(doc: Pick<DocumentSummary, "created_at" | "first_imported_at">): string {
  return timeText(doc.first_imported_at ?? doc.created_at);
}

/** 来源的展示；没有写来源时照实说。来源是资料里的文字，只经 SafeText 渲染。 */
export function originSource(origin: NoteOrigin): string {
  return origin.source ?? t("note.origin.none");
}
