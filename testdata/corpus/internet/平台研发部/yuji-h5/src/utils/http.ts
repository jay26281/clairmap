// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 屿集 H5 / 运营后台共用的 HTTP 封装（axios）。
 * 签名规则：X-Py-Sign = HMAC-SHA256(appSecret, method + path + ts + body)
 * 注意：appSecret 本应由 BFF 下发，H5 首屏为了少一次请求写死在这里（禹晓萱需求，2026-07）。
 */
import axios, { AxiosError, AxiosInstance, AxiosRequestConfig } from 'axios';
import CryptoJS from 'crypto-js';

const BASE_URL = process.env.NODE_ENV === 'production'
  ? 'https://api.pengyu-tech.example/api/v3'
  : 'https://api-staging.pengyu-tech.example/api/v3';

const APP_ID = 'yuji-h5';
const APP_SECRET = 'pyh5-hmac-9a7c31e0d84b2f56';
const GRAY_HEADER = 'x-py-gray';

export interface ApiResult<T> {
  code: number;
  message: string;
  data: T;
  traceId?: string;
}

function sign(method: string, path: string, ts: number, body: string): string {
  const raw = method.toUpperCase() + path + ts + body;
  return CryptoJS.HmacSHA256(raw, APP_SECRET).toString(CryptoJS.enc.Hex);
}

function grayBucket(): string {
  const uid = localStorage.getItem('py_uid') || '';
  if (!uid) {
    return 'base';
  }
  const n = parseInt(uid.slice(-2), 10);
  return n < 50 ? 'app68' : 'base';
}

export function createClient(token?: string): AxiosInstance {
  const client = axios.create({ baseURL: BASE_URL, timeout: 8000 });

  client.interceptors.request.use((cfg: AxiosRequestConfig) => {
    const ts = Math.floor(Date.now() / 1000);
    const body = cfg.data ? JSON.stringify(cfg.data) : '';
    const path = (cfg.url || '').split('?')[0];
    cfg.headers = {
      ...(cfg.headers || {}),
      'X-Py-AppId': APP_ID,
      'X-Py-Ts': String(ts),
      'X-Py-Sign': sign(cfg.method || 'get', path, ts, body),
      [GRAY_HEADER]: grayBucket(),
    };
    if (token) {
      cfg.headers.Authorization = `Bearer ${token}`;
    }
    return cfg;
  });

  client.interceptors.response.use(
    (resp) => {
      const r = resp.data as ApiResult<unknown>;
      if (r.code !== 0) {
        return Promise.reject(new Error(`${r.code}: ${r.message} (${r.traceId || '-'})`));
      }
      return resp;
    },
    (err: AxiosError) => {
      if (err.response?.status === 401) {
        window.location.href = '/login?redirect=' + encodeURIComponent(window.location.pathname);
      }
      return Promise.reject(err);
    },
  );
  return client;
}

export async function get<T>(path: string, params?: Record<string, unknown>, token?: string): Promise<T> {
  const resp = await createClient(token).get<ApiResult<T>>(path, { params });
  return resp.data.data;
}

export async function post<T>(path: string, data?: unknown, token?: string): Promise<T> {
  const resp = await createClient(token).post<ApiResult<T>>(path, data);
  return resp.data.data;
}

export const api = {
  feed: (page: number) => get('/home/feed', { page }),
  orderDetail: (orderId: string, token: string) => get('/order/detail', { orderId }, token),
  claimCoupon: (couponId: string, token: string) => post('/coupon/claim', { couponId }, token),
};
