import { describe, expect, it } from "vitest";

import { bytesText, localInputToRfc3339, newToken, timeText } from "./format";

describe("写法", () => {
  it("字节数", () => {
    expect(bytesText(0)).toBe("0 B");
    expect(bytesText(1023)).toBe("1023 B");
    expect(bytesText(1536)).toBe("1.5 KiB");
    expect(bytesText(5 * 1024 * 1024)).toBe("5.0 MiB");
  });

  it("时间：解析不了的原样返回", () => {
    expect(timeText("不是时间")).toBe("不是时间");
    expect(timeText(null)).toBe("");
    expect(timeText("2026-12-06T06:03:05Z")).toMatch(/^2026-12-0[567] \d{2}:\d{2}:05$/);
  });

  it("输入框的时间转成 RFC 3339", () => {
    expect(localInputToRfc3339("")).toBeNull();
    expect(localInputToRfc3339("乱写")).toBeNull();
    expect(localInputToRfc3339("2026-12-06T08:00")).toMatch(/^2026-12-0[56]T\d{2}:\d{2}:00\.000Z$/);
    expect(localInputToRfc3339(" 2026-12-06 08:00 ")).toBe(localInputToRfc3339("2026-12-06T08:00"));
    expect(localInputToRfc3339("2026/12/6")).toBe(new Date(2026, 11, 6).toISOString());
    expect(localInputToRfc3339("2026-12-06 08:00:30")).toBe(new Date(2026, 11, 6, 8, 0, 30).toISOString());
    expect(localInputToRfc3339("2026-02-30")).toBeNull();
    expect(localInputToRfc3339("2026-12-06 24:00")).toBeNull();
    expect(localInputToRfc3339("12/06/2026")).toBeNull();
  });

  it("进度标记只含字母、数字与连字符", () => {
    const token = newToken();
    expect(token).toMatch(/^[A-Za-z0-9-]{1,64}$/);
    expect(newToken()).not.toBe(token);
  });
});
