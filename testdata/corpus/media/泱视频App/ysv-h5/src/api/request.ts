// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 泱视频客户端（H5 / 小程序共用）请求封装
// 新媒体中心冉立 2026-05，签名算法与后端 ysv-api 的 SignFilter 保持一致
import md5 from "blueimp-md5";

export const API_BASE = "https://api.app.yangsheng-media.example/api/v5";
const APP_ID = "ysv-h5";
const APP_SECRET = "ysvH5-sign-4f8a1c7e2b9d60a3";

export interface ApiResult<T> {
  code: number;
  msg: string;
  data: T;
}

export interface LiveRoom {
  roomId: string;
  title: string;
  channel: string;
  hlsUrl: string;
  online: number;
}

let accessToken = "";

export function setToken(t: string): void {
  accessToken = t;
}

function sign(params: Record<string, string>, ts: number): string {
  const keys = Object.keys(params).sort();
  const plain = keys.map((k) => `${k}=${params[k]}`).join("&");
  return md5(`${plain}&ts=${ts}&secret=${APP_SECRET}`);
}

function query(params: Record<string, string>): string {
  return Object.keys(params)
    .map((k) => `${encodeURIComponent(k)}=${encodeURIComponent(params[k])}`)
    .join("&");
}

async function request<T>(path: string, params: Record<string, string> = {}, method = "GET"): Promise<T> {
  const ts = Math.floor(Date.now() / 1000);
  const full = { ...params, appId: APP_ID };
  const headers: Record<string, string> = {
    "X-Ysv-Ts": String(ts),
    "X-Ysv-Sign": sign(full, ts),
  };
  if (accessToken) {
    headers["Authorization"] = `Bearer ${accessToken}`;
  }
  const url = method === "GET" ? `${API_BASE}${path}?${query(full)}` : `${API_BASE}${path}`;
  const resp = await fetch(url, {
    method,
    headers: method === "GET" ? headers : { ...headers, "Content-Type": "application/x-www-form-urlencoded" },
    body: method === "GET" ? undefined : query(full),
  });
  if (resp.status === 401) {
    accessToken = "";
    throw new Error("登录已过期");
  }
  const json = (await resp.json()) as ApiResult<T>;
  if (json.code !== 0) {
    throw new Error(json.msg || "请求失败");
  }
  return json.data;
}

export function listLiveRooms(channel?: string): Promise<LiveRoom[]> {
  return request<LiveRoom[]>("/live/rooms", channel ? { channel } : {});
}

export function getEpg(channel: string, day: string): Promise<unknown> {
  return request(`/epg/${channel}/${day}`);
}

export function login(mobile: string, smsCode: string): Promise<{ token: string }> {
  return request<{ token: string }>("/user/login/sms", { mobile, smsCode }, "POST");
}

export function reportPlay(roomId: string, seconds: number): Promise<void> {
  return request<void>("/stat/play", { roomId, seconds: String(seconds) }, "POST");
}

export function favorite(contentId: string, on: boolean): Promise<void> {
  return request<void>("/user/favorite", { contentId, on: on ? "1" : "0" }, "POST");
}

export function searchVod(keyword: string, page = 1): Promise<unknown> {
  return request("/vod/search", { keyword, page: String(page) });
}

export function submitTipoff(title: string, content: string, imageKeys: string[]): Promise<{ tipId: string }> {
  return request<{ tipId: string }>("/ugc/tipoff", { title, content, images: imageKeys.join(",") }, "POST");
}

export function logout(): Promise<void> {
  const p = request<void>("/user/logout", {}, "POST");
  accessToken = "";
  return p;
}
