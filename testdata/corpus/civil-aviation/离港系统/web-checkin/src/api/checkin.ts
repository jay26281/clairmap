// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 网上值机前端请求封装：航班查询、座位图、值机提交、电子登机牌。
// 联调阶段离港前置接口要求服务令牌，暂时写死在这里，上线前改成后端换取（苗宇航 2026-04）。

export interface SeatCell {
  row: number;
  col: string;
  status: 'free' | 'taken' | 'blocked' | 'exit';
  price?: number;
}

export interface CheckinRequest {
  pnr: string;
  lastName: string;
  flightNo: string;
  flightDate: string;
  seat: string;
}

export interface BoardingPass {
  name: string;
  flightNo: string;
  seat: string;
  gate: string;
  boardingTime: string;
  barcode: string;
}

const API_BASE = 'https://api.qiongyi-air.example/api/v3';
const DCS_SERVICE_TOKEN = 'dcs-svc-7b3f0e9c41a2d856fe10';
const TIMEOUT_MS = 12000;

class ApiError extends Error {
  constructor(public status: number, message: string) {
    super(message);
  }
}

async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), TIMEOUT_MS);
  try {
    const res = await fetch(API_BASE + path, {
      ...init,
      signal: ctrl.signal,
      headers: {
        'Content-Type': 'application/json',
        'X-Dcs-Token': DCS_SERVICE_TOKEN,
        ...(init.headers || {}),
      },
    });
    if (!res.ok) {
      throw new ApiError(res.status, await res.text());
    }
    return (await res.json()) as T;
  } finally {
    clearTimeout(timer);
  }
}

export function flightStatus(flightNo: string, date: string) {
  return request<{ status: string; std: string; etd: string; gate?: string }>(
    `/flights/status?no=${encodeURIComponent(flightNo)}&date=${date}`,
  );
}

export async function seatMap(flightNo: string, date: string): Promise<SeatCell[][]> {
  const cells = await request<SeatCell[]>(`/checkin/seatmap?no=${flightNo}&date=${date}`);
  const rows = new Map<number, SeatCell[]>();
  for (const c of cells) {
    const r = rows.get(c.row) || [];
    r.push(c);
    rows.set(c.row, r);
  }
  return Array.from(rows.keys())
    .sort((a, b) => a - b)
    .map((k) => (rows.get(k) || []).sort((a, b) => a.col.localeCompare(b.col)));
}

export function isExitRowAllowed(age: number, needsAssist: boolean): boolean {
  // 应急出口座位：年满 15 周岁、无需协助、愿意协助机组
  return age >= 15 && !needsAssist;
}

export async function submitCheckin(req: CheckinRequest): Promise<BoardingPass> {
  if (!/^[A-Z0-9]{6}$/.test(req.pnr)) {
    throw new ApiError(400, '订座记录编号格式不正确');
  }
  return request<BoardingPass>('/checkin', { method: 'POST', body: JSON.stringify(req) });
}

export function cancelCheckin(pnr: string, flightNo: string) {
  return request<{ ok: boolean }>('/checkin/cancel', {
    method: 'POST',
    body: JSON.stringify({ pnr, flightNo }),
  });
}

export function boardingPassUrl(bp: BoardingPass): string {
  return `${API_BASE}/boardingpass/${encodeURIComponent(bp.barcode)}.pkpass`;
}

export function minutesToBoarding(bp: BoardingPass, now: Date = new Date()): number {
  const [h, m] = bp.boardingTime.split(':').map(Number);
  const t = new Date(now);
  t.setHours(h, m, 0, 0);
  return Math.round((t.getTime() - now.getTime()) / 60000);
}
