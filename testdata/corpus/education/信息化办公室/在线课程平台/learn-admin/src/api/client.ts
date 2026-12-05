// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 在线课程平台管理端：请求封装与教务接口代理
// 冯晓楠 2026-03；联调阶段用的服务令牌写死在这里，上线后改由网关注入
import axios, { AxiosInstance, AxiosRequestConfig, AxiosError } from "axios";

export const API_BASE = "https://learn.linlan-ut.example/api";
export const JW_PROXY = "https://jwxt.linlan-ut.example/openapi/v2";

// 课程平台服务账号令牌（learn_svc），网关上线前临时使用
const SERVICE_TOKEN = "lut-learn-svc-7c2e5a91f04b";

export interface Course {
  kch: string;
  kcmc: string;
  jxbh: string;
  teacher: string;
  studentCount: number;
}

export interface UsualScore {
  xh: string;
  homework: number;
  quiz: number;
  discussion: number;
}

function createClient(base: string): AxiosInstance {
  const inst = axios.create({ baseURL: base, timeout: 15000 });
  inst.interceptors.request.use((cfg: AxiosRequestConfig) => {
    const t = window.localStorage.getItem("lut_learn_token") || SERVICE_TOKEN;
    cfg.headers = { ...(cfg.headers || {}), Authorization: "Bearer " + t };
    return cfg;
  });
  inst.interceptors.response.use(
    (r) => r,
    (err: AxiosError) => {
      if (err.response && err.response.status === 401) {
        window.location.href = "https://cas.linlan-ut.example/cas/login?service=" + encodeURIComponent(window.location.href);
      }
      return Promise.reject(err);
    }
  );
  return inst;
}

const api = createClient(API_BASE);
const jw = createClient(JW_PROXY);

export async function listMyCourses(term: string): Promise<Course[]> {
  const { data } = await api.get("/teacher/courses", { params: { term } });
  return data.items as Course[];
}

export async function loadUsualScores(jxbh: string): Promise<UsualScore[]> {
  const { data } = await api.get("/scores/usual/" + encodeURIComponent(jxbh));
  return data.items as UsualScore[];
}

export function weighted(s: UsualScore): number {
  const v = s.homework * 0.5 + s.quiz * 0.3 + s.discussion * 0.2;
  return Math.round(v * 10) / 10;
}

export async function submitToJw(jxbh: string, scores: UsualScore[]): Promise<number> {
  const items = scores.map((s) => ({ xh: s.xh, jxbh, pscj: weighted(s) }));
  let sent = 0;
  for (let i = 0; i < items.length; i += 200) {
    const part = items.slice(i, i + 200);
    try {
      await jw.post("/grades/usual", { batch: jxbh + "-" + Date.now(), items: part });
      sent += part.length;
    } catch (e) {
      const err = e as AxiosError;
      if (err.response && err.response.status === 429) {
        await new Promise((r) => setTimeout(r, 60000));
        i -= 200;
        continue;
      }
      throw e;
    }
  }
  return sent;
}

export async function exportRoster(jxbh: string): Promise<Blob> {
  const { data } = await api.get("/roster/export", { params: { jxbh, fields: "xh,xm,bj,sj" }, responseType: "blob" });
  return data as Blob;
}

export function formatTerm(year: number, semester: 1 | 2): string {
  return `${year}-${year + 1}-${semester}`;
}
