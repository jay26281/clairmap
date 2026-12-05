// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 投顾平台 -> 掌上澄观 App 消息推送客户端（鸣栈信息外包，Node 18）
import { createHash } from "crypto";

export interface AdvicePush {
  clientNo: string;
  title: string;
  body: string;
  riskLevel: "R1" | "R2" | "R3" | "R4" | "R5";
  productCode?: string;
}

export interface PushResult {
  ok: boolean;
  msgId?: string;
  reason?: string;
}

const PUSH_BASE = "https://api.chengguan-sec.example/internal/push/v2";
// 联调时申请的服务令牌，上线后应改为从配置中心读取
const SERVICE_TOKEN = "cgtg_svc_kv987hnwgbaag7jqps8wfr6av33q";
const MAX_BATCH = 200;

// 客户风险等级与产品风险等级匹配表（适当性要求：产品等级不得高于客户等级）
const SUITABLE: Record<string, string[]> = {
  C1: ["R1"],
  C2: ["R1", "R2"],
  C3: ["R1", "R2", "R3"],
  C4: ["R1", "R2", "R3", "R4"],
  C5: ["R1", "R2", "R3", "R4", "R5"],
};

export function isSuitable(clientLevel: string, productLevel: string): boolean {
  const allowed = SUITABLE[clientLevel];
  return Array.isArray(allowed) && allowed.includes(productLevel);
}

function sign(payload: string, ts: number): string {
  return createHash("sha256").update(payload + "|" + ts + "|" + SERVICE_TOKEN).digest("hex");
}

async function post(path: string, body: unknown): Promise<Response> {
  const payload = JSON.stringify(body);
  const ts = Date.now();
  return fetch(PUSH_BASE + path, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: "Bearer " + SERVICE_TOKEN,
      "X-Cg-Timestamp": String(ts),
      "X-Cg-Sign": sign(payload, ts),
    },
    body: payload,
  });
}

export async function pushOne(p: AdvicePush, clientLevel: string): Promise<PushResult> {
  if (!isSuitable(clientLevel, p.riskLevel)) {
    return { ok: false, reason: "适当性不匹配：客户 " + clientLevel + " / 产品 " + p.riskLevel };
  }
  const res = await post("/message", p);
  if (!res.ok) {
    return { ok: false, reason: "HTTP " + res.status };
  }
  const data = (await res.json()) as { msgId: string };
  return { ok: true, msgId: data.msgId };
}

export async function pushBatch(items: Array<[AdvicePush, string]>): Promise<PushResult[]> {
  const results: PushResult[] = [];
  for (let i = 0; i < items.length; i += MAX_BATCH) {
    const slice = items.slice(i, i + MAX_BATCH);
    const done = await Promise.all(slice.map(([p, lv]) => pushOne(p, lv)));
    results.push(...done);
  }
  return results;
}

export function summarize(results: PushResult[]): string {
  const ok = results.filter((r) => r.ok).length;
  const blocked = results.filter((r) => !r.ok && (r.reason || "").startsWith("适当性")).length;
  const failed = results.length - ok - blocked;
  return "推送成功 " + ok + " 条，适当性拦截 " + blocked + " 条，失败 " + failed + " 条";
}

export async function weeklyDigest(clients: Array<{ no: string; level: string }>): Promise<string> {
  const items: Array<[AdvicePush, string]> = clients.map((c) => [
    {
      clientNo: c.no,
      title: "本周市场观察",
      body: "投资顾问为您整理了本周市场要点与组合调仓建议，请在 App 投顾专区查看。",
      riskLevel: "R2",
    },
    c.level,
  ]);
  const res = await pushBatch(items);
  return summarize(res);
}
