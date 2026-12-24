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

type NoteFilters = { batch?: string; source?: string };

/** 这一条是不是从现在筛选的批次与来源记下的（两样都给时要同一条出处都对上）；没有这两样筛选时算是。 */
export function fitsFilters(choice: NoteChoice, filters: NoteFilters): boolean {
  const source = filters.source?.trim().toLowerCase();
  if (!filters.batch && !source) {
    return true;
  }
  return choice.origins.some(
    (origin) => (!filters.batch || origin.batch_id === filters.batch) && (!source || (origin.source ?? "").toLowerCase().includes(source)),
  );
}

/**
 * 替用户默认选哪一条：只有一条就是它；有几条时，要从批次或来源进来、并且恰好对得上一条才选。其余为 null，让用户自己点。
 */
export function defaultNote(choices: readonly NoteChoice[], filters: NoteFilters): string | null {
  if (choices.length <= 1) {
    return choices[0]?.note ?? null;
  }
  if (!filters.batch && !filters.source?.trim()) {
    return null;
  }
  const matched = choices.filter((choice) => fitsFilters(choice, filters));
  return matched.length === 1 ? matched[0]!.note : null;
}

/** 选着哪一条；`lost` 为真表示刚才选着的那条没了，要用户重新点。 */
export interface ChosenNote {
  note: string | null;
  lost: boolean;
}

/**
 * 重读之后跟着哪一条：刚才选着的那条还在就仍是它（又多了几条也不换，正在写的草稿不丢）；它没了就请用户重新点，
 * 之后再重读几次也不自动换到剩下的那条。第一次读到（`before` 为 undefined）或刚才本来就没选，按默认的规则。
 */
export function nextNote(before: ChosenNote | undefined, choices: readonly NoteChoice[], filters: NoteFilters): ChosenNote {
  if (before?.lost) {
    return before;
  }
  if (before?.note) {
    return choices.some((choice) => choice.note === before.note) ? before : { note: null, lost: true };
  }
  return { note: defaultNote(choices, filters), lost: false };
}

/** 另有几条正文相同的随手记：只数当前版本，与删除确认框同一个数法。看的是旧版本时它现在的正文已是别的，不数。 */
export function othersCount(choices: readonly NoteChoice[], note: string | null): number {
  const current = choices.filter((choice) => choice.current);
  return current.some((choice) => choice.note === note) ? current.length - 1 : 0;
}

/** 列表里另有一行来源与时间（显示到秒）都一样：要加编号才分得清。 */
export function needsId(choice: NoteChoice, choices: readonly NoteChoice[]): boolean {
  const text = (entry: NoteChoice): string => (entry.origin ? `${originSource(entry.origin)}\n${timeText(entry.origin.recorded_at)}` : "");
  return choices.some((other) => other !== choice && text(other) === text(choice));
}

/** 编号的末尾几位：开头是时间，挨着记的几条开头都一样。删除确认框里有完整编号，可以对。 */
export function shortId(note: string): string {
  return `…${note.slice(-8)}`;
}

/** 资料的来源与时间成对显示（#369）：来源取最早一条还在用的出处，时间也取它的；旧核心没给时用首次入库时间。 */
export function sourceTime(doc: Pick<DocumentSummary, "created_at" | "first_imported_at">): string {
  return timeText(doc.first_imported_at ?? doc.created_at);
}

/** 来源的展示；没有写来源时照实说。来源是资料里的文字，只经 SafeText 渲染。 */
export function originSource(origin: NoteOrigin): string {
  return origin.source ?? t("note.origin.none");
}
