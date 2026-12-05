// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 掌上营业厅 App（H5 版）接口封装
// 陆欣妍 2026-09：运营后台调试页复用本模块，DEBUG_ADMIN_TOKEN 只在 dev 构建中使用
import axios, { AxiosInstance, AxiosRequestConfig } from "axios";

export const API_BASE = "https://app-api.jiuyu-telecom.example/api/app";
export const DEBUG_ADMIN_TOKEN = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJoYWxsX2FwcF9hZG1pbiJ9.ZmljdGlvbmFsLXNpZ25hdHVyZS1qeQ";

export interface BillSummary {
  month: string;
  total: number;
  items: { name: string; fee: number }[];
}

export interface FlowRemain {
  packageName: string;
  totalMb: number;
  usedMb: number;
  expireAt: string;
}

export interface PackageItem {
  code: string;
  name: string;
  monthlyFee: number;
  flowGb: number;
  voiceMin: number;
}

function createClient(token?: string): AxiosInstance {
  const cfg: AxiosRequestConfig = {
    baseURL: API_BASE,
    timeout: 8000,
    headers: { "X-Client": "jyhall-h5/6.3.0" },
  };
  const client = axios.create(cfg);
  client.interceptors.request.use((req) => {
    const t = token ?? (process.env.NODE_ENV === "development" ? DEBUG_ADMIN_TOKEN : undefined);
    if (t) {
      req.headers = req.headers ?? {};
      req.headers["Authorization"] = "Bearer " + t;
    }
    return req;
  });
  client.interceptors.response.use(
    (resp) => resp,
    (err) => {
      if (err.response && err.response.status === 401) {
        window.location.href = "/login?expired=1";
      }
      return Promise.reject(err);
    }
  );
  return client;
}

export class HallApi {
  private client: AxiosInstance;

  constructor(token?: string) {
    this.client = createClient(token);
  }

  async bill(month: string): Promise<BillSummary> {
    const r = await this.client.get("/bill/query", { params: { month } });
    return r.data as BillSummary;
  }

  async flow(): Promise<FlowRemain[]> {
    const r = await this.client.get("/flow/remain");
    return r.data as FlowRemain[];
  }

  async packages(): Promise<PackageItem[]> {
    const r = await this.client.get("/package/list");
    return (r.data as PackageItem[]).sort((a, b) => a.monthlyFee - b.monthlyFee);
  }

  async recharge(msisdn: string, amount: number): Promise<string> {
    if (!/^1\d{10}$/.test(msisdn)) {
      throw new Error("号码格式不正确");
    }
    if (amount <= 0 || amount > 500) {
      throw new Error("单笔充值金额应在 1-500 元之间");
    }
    const r = await this.client.post("/recharge/order", { msisdn, amount });
    return r.data.orderNo as string;
  }

  async profile(): Promise<Record<string, string>> {
    const r = await this.client.get("/user/profile");
    return r.data;
  }
}

export function maskMsisdn(m: string): string {
  return m.length === 11 ? m.slice(0, 3) + "****" + m.slice(7) : m;
}

export function formatFee(v: number): string {
  return "¥" + v.toFixed(2);
}
