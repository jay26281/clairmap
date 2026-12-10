// 数字、时间的写法。

const UNITS = ["B", "KiB", "MiB", "GiB", "TiB"] as const;

/** 字节数：1536 → 1.5 KiB。 */
export function bytesText(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit + 1 < UNITS.length) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${bytes} B` : `${value.toFixed(1)} ${UNITS[unit]}`;
}

function two(value: number): string {
  return String(value).padStart(2, "0");
}

/** RFC 3339 时间 → 本地时间 2026-12-06 14:03:05；解析不了的原样返回（由调用处按不可信文本显示）。 */
export function timeText(value: string | null | undefined): string {
  if (!value) {
    return "";
  }
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) {
    return value;
  }
  return (
    `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())} ` +
    `${two(date.getHours())}:${two(date.getMinutes())}:${two(date.getSeconds())}`
  );
}

/** datetime-local 输入框的值（本地时间）→ RFC 3339（UTC）；空值或无效值返回 null。 */
export function localInputToRfc3339(value: string): string | null {
  const text = value.trim();
  if (text === "") {
    return null;
  }
  // 手写的本地时间：日期必填，时分秒可省；日期可用 - 或 / 分隔，日期与时间之间可用空格或 T。
  const match = /^(\d{4})[-/](\d{1,2})[-/](\d{1,2})(?:[ T](\d{1,2}):(\d{2})(?::(\d{2}))?)?$/.exec(text);
  if (!match) {
    return null;
  }
  const [year, month, day, hour, minute, second] = match.slice(1).map((part) => (part === undefined ? 0 : Number(part)));
  const date = new Date(year ?? 0, (month ?? 1) - 1, day ?? 1, hour ?? 0, minute ?? 0, second ?? 0);
  // 2 月 30 日之类会被 Date 顺延，这里当作写错
  if (date.getFullYear() !== year || date.getMonth() !== (month ?? 1) - 1 || date.getDate() !== day || (hour ?? 0) > 23 || (minute ?? 0) > 59 || (second ?? 0) > 59) {
    return null;
  }
  return date.toISOString();
}

/** 进度标记：前端自己生成的短标识，只含字母、数字与连字符。 */
export function newToken(): string {
  const random = new Uint32Array(2);
  crypto.getRandomValues(random);
  return `job-${Date.now().toString(36)}-${Array.from(random, (part) => part.toString(36)).join("")}`;
}
