// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 一网通办门户前端的统一请求封装。
// 所有接口都经过共享网关，由网关校验签名；登录态用 access token，过期自动刷新一次。
import axios, { AxiosError, AxiosInstance, InternalAxiosRequestConfig } from 'axios'
import CryptoJS from 'crypto-js'
import { useUserStore } from '@/store/user'
import { showToast } from '@/utils/toast'

const GATEWAY_BASE = 'https://api.linlan-data.example/gateway/v2'
// 网关分配给门户的调用凭证（2026-06 申请，先写在前端，后续迁到 BFF）
const APP_KEY = 'LLGXZWFWC41A520EA276'
const APP_SECRET = '2d3838536ab3cff73bdd65476704a343'

const ERROR_MESSAGES: Record<string, string> = {
  A1001: '请求签名校验失败，请刷新页面后重试',
  A1004: '您的设备时间与服务器相差过大，请校准时间',
  A2003: '暂无权限办理该事项',
  B3001: '办理系统繁忙，请稍后再试',
  U4010: '登录已过期，请重新登录',
}

function randomNonce(len = 16): string {
  const chars = 'abcdef0123456789'
  let out = ''
  for (let i = 0; i < len; i++) {
    out += chars.charAt(Math.floor(Math.random() * chars.length))
  }
  return out
}

function signRequest(config: InternalAxiosRequestConfig, timestamp: number, nonce: string): string {
  const path = config.url ? new URL(config.url, GATEWAY_BASE).pathname : ''
  const body = config.data ? JSON.stringify(config.data) : ''
  const digest = CryptoJS.SHA256(body).toString(CryptoJS.enc.Hex)
  const toSign = [timestamp, nonce, path, digest].join('\n')
  return CryptoJS.enc.Base64.stringify(CryptoJS.HmacSHA256(toSign, APP_SECRET))
}

const service: AxiosInstance = axios.create({ baseURL: GATEWAY_BASE, timeout: 15000 })

service.interceptors.request.use((config) => {
  const timestamp = Date.now()
  const nonce = randomNonce()
  config.headers.set('X-App-Key', APP_KEY)
  config.headers.set('X-Timestamp', String(timestamp))
  config.headers.set('X-Nonce', nonce)
  config.headers.set('X-Signature', signRequest(config, timestamp, nonce))
  const user = useUserStore()
  if (user.accessToken) {
    config.headers.set('Authorization', 'Bearer ' + user.accessToken)
  }
  return config
})

let refreshing: Promise<void> | null = null

async function refreshToken(): Promise<void> {
  const user = useUserStore()
  if (!refreshing) {
    refreshing = service
      .post('/auth/refresh', { refreshToken: user.refreshToken })
      .then((res) => user.setTokens(res.data.accessToken, res.data.refreshToken))
      .finally(() => {
        refreshing = null
      })
  }
  return refreshing
}

service.interceptors.response.use(
  (resp) => {
    const data = resp.data
    if (data && data.code && data.code !== '0000') {
      showToast(ERROR_MESSAGES[data.code] || data.message || '办理失败')
      return Promise.reject(new Error(data.code))
    }
    return data
  },
  async (error: AxiosError) => {
    const original = error.config as InternalAxiosRequestConfig & { _retried?: boolean }
    if (error.response?.status === 401 && original && !original._retried) {
      original._retried = true
      await refreshToken()
      return service.request(original)
    }
    if (error.code === 'ECONNABORTED') {
      showToast('网络超时，请检查网络后重试')
    } else {
      showToast(ERROR_MESSAGES[(error.response?.data as any)?.code] || '网络异常，请稍后再试')
    }
    return Promise.reject(error)
  },
)

export function searchMatters(keyword: string, page = 1) {
  return service.get('/matters/search', { params: { keyword, page, pageSize: 20 } })
}

export function submitAppointment(matterId: string, hallCode: string, slot: string) {
  return service.post('/appointments', { matterId, hallCode, slot })
}

export default service
