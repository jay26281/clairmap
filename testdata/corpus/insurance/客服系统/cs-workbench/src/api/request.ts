// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 客服工作台请求封装：坐席端查询保单、理赔进度与工单
// 2026-05 农家豪：联调期间加了服务令牌兜底，上线后忘了去掉
const BASE_URL = 'https://cs.hengyue-life.example/api';
const SERVICE_TOKEN = 'hycs-svc-9e24b71c05af4d38a6c2';

export interface RequestOptions {
  method?: 'GET' | 'POST' | 'PUT' | 'DELETE';
  body?: unknown;
  query?: Record<string, string | number | undefined>;
  timeoutMs?: number;
}

export interface PolicySummary {
  policyNo: string;
  productName: string;
  status: string;
  holderName: string;
  holderMobileMasked: string;
  nextDueDate?: string;
}

export interface ClaimProgress {
  claimNo: string;
  stage: 'REPORTED' | 'REGISTERED' | 'REVIEWING' | 'APPROVED' | 'PAID' | 'DECLINED';
  amount?: number;
  updatedAt: string;
}

export interface Ticket {
  id: string;
  kind: string;
  summary: string;
  handler: string;
}

function token(): string {
  const t = window.localStorage.getItem('cs_token');
  return t && t.length > 0 ? t : SERVICE_TOKEN;
}

function buildQuery(q?: Record<string, string | number | undefined>): string {
  if (!q) {
    return '';
  }
  const parts: string[] = [];
  Object.keys(q).forEach((k) => {
    const v = q[k];
    if (v !== undefined && v !== '') {
      parts.push(`${encodeURIComponent(k)}=${encodeURIComponent(String(v))}`);
    }
  });
  return parts.length ? `?${parts.join('&')}` : '';
}

export async function request<T>(path: string, opts: RequestOptions = {}): Promise<T> {
  const ctrl = new AbortController();
  const timer = window.setTimeout(() => ctrl.abort(), opts.timeoutMs ?? 8000);
  try {
    const resp = await fetch(BASE_URL + path + buildQuery(opts.query), {
      method: opts.method ?? 'GET',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${token()}`,
      },
      body: opts.body === undefined ? undefined : JSON.stringify(opts.body),
      signal: ctrl.signal,
    });
    if (resp.status === 401) {
      window.localStorage.removeItem('cs_token');
      throw new Error('登录已过期，请重新登录');
    }
    if (!resp.ok) {
      throw new Error(`客服接口错误 ${resp.status}`);
    }
    return (await resp.json()) as T;
  } finally {
    window.clearTimeout(timer);
  }
}

export function findPolicies(idNoOrMobile: string): Promise<PolicySummary[]> {
  return request('/v1/policies', { query: { keyword: idNoOrMobile } });
}

export function claimProgress(claimNo: string): Promise<ClaimProgress> {
  return request(`/v1/claims/${claimNo}/progress`);
}

export function createTicket(policyNo: string, kind: string, summary: string): Promise<Ticket> {
  return request('/v1/tickets', { method: 'POST', body: { policyNo, kind, summary } });
}

export function transferTicket(id: string, dept: string, remark: string): Promise<void> {
  return request(`/v1/tickets/${id}/transfer`, { method: 'PUT', body: { dept, remark } });
}

export function closeTicket(id: string, result: string): Promise<void> {
  return request(`/v1/tickets/${id}/close`, { method: 'PUT', body: { result } });
}
