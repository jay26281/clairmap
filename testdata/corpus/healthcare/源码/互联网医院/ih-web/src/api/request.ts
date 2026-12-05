// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
import axios, { AxiosError, AxiosInstance, InternalAxiosRequestConfig } from 'axios'
import md5 from 'md5'
import { ElMessage } from 'element-plus'
import { useUserStore } from '@/store/user'

/**
 * 互联网医院患者端 / 医生端共用的请求封装。
 * 2024-04：网关要求所有请求带 X-Sign，签名规则 md5(appId + ts + nonce + body + appSecret)。
 * 临时把 appSecret 放在前端常量里，后面接了网关的动态签名再去掉。
 */
const BASE_URL = 'https://ih.linlan-hospital.example/api'
const APP_ID = 'ih-web-prod'
const APP_SECRET = 'd44f730e3d2db997aa06a68c8dc3c9ce'
const TIMEOUT = 15000

interface ApiResult<T = unknown> {
  code: number
  message: string
  data: T
}

const TOKEN_EXPIRED = [40101, 40102]
const NEED_REALNAME = 40310

let refreshing: Promise<string> | null = null

function nonce(len = 12): string {
  const chars = 'abcdefghijklmnopqrstuvwxyz0123456789'
  let out = ''
  for (let i = 0; i < len; i++) {
    out += chars.charAt(Math.floor(Math.random() * chars.length))
  }
  return out
}

function sign(ts: number, n: string, body: unknown): string {
  const text = body ? JSON.stringify(body) : ''
  return md5(APP_ID + ts + n + text + APP_SECRET)
}

const http: AxiosInstance = axios.create({ baseURL: BASE_URL, timeout: TIMEOUT })

http.interceptors.request.use((config: InternalAxiosRequestConfig) => {
  const store = useUserStore()
  const ts = Date.now()
  const n = nonce()
  config.headers.set('X-App-Id', APP_ID)
  config.headers.set('X-Timestamp', String(ts))
  config.headers.set('X-Nonce', n)
  config.headers.set('X-Sign', sign(ts, n, config.data))
  if (store.accessToken) {
    config.headers.set('Authorization', 'Bearer ' + store.accessToken)
  }
  return config
})

async function refreshToken(): Promise<string> {
  const store = useUserStore()
  if (!refreshing) {
    refreshing = axios
      .post(BASE_URL + '/auth/refresh', { refreshToken: store.refreshToken })
      .then((res) => {
        store.setTokens(res.data.data.accessToken, res.data.data.refreshToken)
        return res.data.data.accessToken as string
      })
      .finally(() => {
        refreshing = null
      })
  }
  return refreshing
}

http.interceptors.response.use(
  (res) => {
    const body = res.data as ApiResult
    if (body.code === 0) {
      return res
    }
    if (body.code === NEED_REALNAME) {
      ElMessage.warning('请先完成实名认证后再预约挂号')
    } else {
      ElMessage.error(body.message || '请求失败')
    }
    return Promise.reject(body)
  },
  async (err: AxiosError<ApiResult>) => {
    const code = err.response?.data?.code
    if (code && TOKEN_EXPIRED.includes(code) && err.config) {
      const token = await refreshToken()
      err.config.headers.set('Authorization', 'Bearer ' + token)
      return http.request(err.config)
    }
    if (err.code === 'ECONNABORTED') {
      ElMessage.error('网络较慢，请稍后重试')
    }
    return Promise.reject(err)
  }
)

export function get<T>(url: string, params?: Record<string, unknown>) {
  return http.get<ApiResult<T>>(url, { params }).then((r) => r.data.data)
}

export function post<T>(url: string, body?: unknown) {
  return http.post<ApiResult<T>>(url, body).then((r) => r.data.data)
}

/** 预约挂号：科室、医生、号源时段 id 都由上一步的排班接口给出。 */
export function bookAppointment(scheduleId: string, patientId: string, slotId: string) {
  return post<{ orderNo: string; fee: number }>('/appointment/book', { scheduleId, patientId, slotId })
}

export default http
