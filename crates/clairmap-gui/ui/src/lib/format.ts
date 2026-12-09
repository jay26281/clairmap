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
  if (value.trim() === "") {
    return null;
  }
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? null : date.toISOString();
}

/** 进度标记：前端自己生成的短标识，只含字母、数字与连字符。 */
export function newToken(): string {
  const random = new Uint32Array(2);
  crypto.getRandomValues(random);
  return `job-${Date.now().toString(36)}-${Array.from(random, (part) => part.toString(36)).join("")}`;
}
