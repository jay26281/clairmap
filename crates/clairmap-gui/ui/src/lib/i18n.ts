// 界面文案外置（NFR-007）：组件里不写死文字，一律经 t(键) 取；首发简体中文。

import { zhCN } from "./messages/zh-CN";

export type MessageKey = keyof typeof zhCN;

const messages: Record<MessageKey, string> = zhCN;

/** 取文案；`{名字}` 用 vars 里的值替换。 */
export function t(key: MessageKey, vars: Record<string, string | number> = {}): string {
  return messages[key].replace(/\{(\w+)\}/g, (whole, name: string) =>
    name in vars ? String(vars[name]) : whole,
  );
}

/** 按前缀加代码取文案（状态、原因、块类型这类由核心给出的代码）；没有对应文案时返回代码本身。 */
export function label(prefix: string, code: string | null | undefined): string {
  if (code == null || code === "") {
    return "";
  }
  const key = `${prefix}.${code}`;
  return key in messages ? messages[key as MessageKey] : code;
}
