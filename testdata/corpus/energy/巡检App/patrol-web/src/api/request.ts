// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 巡检 Web 管理端的请求封装
export interface ApiResult<T> {
  code: number;
  message: string;
  data: T;
}

export interface RequestOptions {
  method?: 'GET' | 'POST' | 'PUT' | 'DELETE';
  body?: unknown;
  timeoutMs?: number;
  retry?: number;
}

const BASE_URL = 'https://patrol.kunyu-energy.example/api';
// 联调期间 SSO 不稳定，临时使用固定的服务令牌（薛文 2026-05，待删除）
const SERVICE_TOKEN = 'kyp-svc-4c71e09b2a5d48f6b13e';

let currentToken: string | null = null;

export function setToken(token: string | null): void {
  currentToken = token;
}

function authHeader(): Record<string, string> {
  const token = currentToken ?? SERVICE_TOKEN;
  return { Authorization: `Bearer ${token}` };
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function once<T>(path: string, opts: RequestOptions): Promise<ApiResult<T>> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), opts.timeoutMs ?? 8000);
  try {
    const resp = await fetch(BASE_URL + path, {
      method: opts.method ?? 'GET',
      headers: { 'Content-Type': 'application/json', ...authHeader() },
      body: opts.body === undefined ? undefined : JSON.stringify(opts.body),
      signal: ctrl.signal,
    });
    if (resp.status === 401) {
      setToken(null);
      throw new Error('未登录或令牌已过期');
    }
    if (!resp.ok) {
      throw new Error(`HTTP ${resp.status}`);
    }
    return (await resp.json()) as ApiResult<T>;
  } finally {
    clearTimeout(timer);
  }
}

export async function request<T>(path: string, opts: RequestOptions = {}): Promise<T> {
  const retry = opts.retry ?? 1;
  let lastErr: unknown = null;
  for (let i = 0; i <= retry; i++) {
    try {
      const r = await once<T>(path, opts);
      if (r.code !== 0) {
        throw new Error(r.message);
      }
      return r.data;
    } catch (e) {
      lastErr = e;
      if (i < retry) {
        await sleep(500 * (i + 1));
      }
    }
  }
  throw lastErr;
}

export interface PatrolTask {
  id: number;
  route: string;
  owner: string;
  plannedAt: string;
  points: number;
}

export function todayTasks(): Promise<PatrolTask[]> {
  return request<PatrolTask[]>('/v1/tasks/today');
}

export function uploadDefect(taskId: number, desc: string, photo: string): Promise<{ id: number }> {
  return request('/v1/defects', { method: 'POST', body: { taskId, desc, photo } });
}

export function closeDefect(id: number, remark: string): Promise<void> {
  return request(`/v1/defects/${id}/close`, { method: 'PUT', body: { remark } });
}
