// 列表行上的发现标识（gui.md 第 6.4、6.7 节，D186）：`finding marks` 一次至多 500 个资料或实体，给最高严重度与按严重度的计数。
// 行先显示，标识异步取到再补上（核心的读取可能要几秒）；取不到时不显示标识，不报错。

import { available, call, withProject } from "./state.svelte";
import { SEVERITIES, type Severity } from "./findings";
import { label } from "./i18n";

export interface FindingMark {
  id: string;
  highest?: Severity;
  by_severity: { code: Severity; count: number }[];
}

export const MARKS_PER_CALL = 500;

/** 悬停的说明：各严重度的条数，从高到低，只列有的。 */
export function markTitle(mark: FindingMark): string {
  return SEVERITIES.flatMap((severity) => {
    const count = mark.by_severity.find((entry) => entry.code === severity)?.count ?? 0;
    return count > 0 ? [`${label("finding.severity", severity)} ${count}`] : [];
  }).join(" · ");
}

/** 一个页面的标识缓存：`load` 补取还没有的 ID，`of` 取一个 ID 的标识（没有发现或还没取到时为 undefined）。 */
export class FindingMarks {
  marks = $state<Record<string, FindingMark | null>>({});

  private readonly kind: "doc" | "entity";

  constructor(kind: "doc" | "entity") {
    this.kind = kind;
  }

  get enabled(): boolean {
    return available("finding.marks");
  }

  of(id: string): FindingMark | undefined {
    const mark = this.marks[id];
    return mark?.highest ? mark : undefined;
  }

  async load(ids: readonly string[]): Promise<void> {
    if (!this.enabled) {
      return;
    }
    const wanted = [...new Set(ids)].filter((id) => this.marks[id] === undefined);
    for (let start = 0; start < wanted.length; start += MARKS_PER_CALL) {
      const chunk = wanted.slice(start, start + MARKS_PER_CALL);
      for (const id of chunk) {
        this.marks[id] = null;
      }
      const outcome = await call<{ items: FindingMark[] }>("finding.marks", withProject({ [this.kind]: chunk }));
      for (const item of outcome.data?.items ?? []) {
        this.marks[item.id] = item;
      }
    }
  }

  /** 处置或重算之后：清掉缓存，下次 `load` 重取。 */
  clear(): void {
    this.marks = {};
  }
}
