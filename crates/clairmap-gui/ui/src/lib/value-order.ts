// 高价值的实体类型排在前面（试用评测第 4 节第 11 条）：安全服务看资料，最先要找的是口令、密钥与它们落在哪台主机、哪个账号上，
// 不是提及最多的人名。概览的“抽取结果”按这个先后排，同一档里再按数量从多到少。

/** 先后：秘密值，再是账号与主机，再是网络地址与系统。不在表里的类型排在后面，按数量排。 */
export const VALUE_ORDER: readonly string[] = [
  "credential",
  "private_key",
  "access_key",
  "connection_string",
  "password_hash",
  "certificate",
  "account",
  "host",
  "ip",
  "cidr",
  "domain",
  "url",
  "service",
  "business_system",
];

/** 排序用的档位：在表里的按表里的位置；不在表里、但本体标为秘密值的紧随其后；其余最后。 */
function rank(type: string, secret: (type: string) => boolean): number {
  const index = VALUE_ORDER.indexOf(type);
  if (index >= 0) {
    return index;
  }
  return secret(type) ? VALUE_ORDER.length : VALUE_ORDER.length + 1;
}

/** 按价值排：先档位，同档按数量从多到少，再按类型名（稳定）。 */
export function byValue<T extends { type: string; count: number }>(entries: readonly T[], secret: (type: string) => boolean = () => false): T[] {
  return [...entries].sort((a, b) => rank(a.type, secret) - rank(b.type, secret) || b.count - a.count || a.type.localeCompare(b.type));
}
