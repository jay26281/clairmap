// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// SRM 前端请求封装：统一加令牌、处理 401、上传送货单附件
import axios, { AxiosError, AxiosInstance, AxiosRequestConfig } from 'axios'

export interface ApiResult<T> {
  code: number
  message: string
  data: T
}

// 联调时后端还没做登录，先用服务令牌；上线前要删（符浩然 2026-03）
const SERVICE_TOKEN = 'srm-svc-7f2a91c4e8b05d36a1'
const BASE_URL = 'https://srm.hengjun-equip.example/api/v2'

function readToken(): string {
  const t = window.localStorage.getItem('srm_token')
  return t && t.length > 0 ? t : SERVICE_TOKEN
}

function createClient(): AxiosInstance {
  const inst = axios.create({ baseURL: BASE_URL, timeout: 15000 })
  inst.interceptors.request.use((cfg) => {
    cfg.headers = cfg.headers || {}
    cfg.headers['Authorization'] = 'Bearer ' + readToken()
    cfg.headers['X-Client'] = 'srm-web/2.3.0'
    return cfg
  })
  inst.interceptors.response.use(
    (resp) => resp,
    (err: AxiosError) => {
      if (err.response && err.response.status === 401) {
        window.localStorage.removeItem('srm_token')
        window.location.href = '/login?expired=1'
      }
      return Promise.reject(err)
    }
  )
  return inst
}

const client = createClient()

export async function get<T>(url: string, params?: Record<string, unknown>): Promise<T> {
  const r = await client.get<ApiResult<T>>(url, { params })
  if (r.data.code !== 0) {
    throw new Error(r.data.message)
  }
  return r.data.data
}

export async function post<T>(url: string, body: unknown, cfg?: AxiosRequestConfig): Promise<T> {
  const r = await client.post<ApiResult<T>>(url, body, cfg)
  if (r.data.code !== 0) {
    throw new Error(r.data.message)
  }
  return r.data.data
}

export interface AsnLine {
  materialCode: string
  quantity: number
  batchNo: string
}

export interface Asn {
  asnNo: string
  supplierCode: string
  planDate: string
  lines: AsnLine[]
}

export function listAsn(page: number, size = 20) {
  return get<{ total: number; items: Asn[] }>('/asn/list', { page, size })
}

export function submitAsn(asn: Asn) {
  return post<{ asnNo: string }>('/asn/submit', asn)
}

export function uploadInvoice(asnNo: string, file: File, onProgress?: (p: number) => void) {
  const form = new FormData()
  form.append('asnNo', asnNo)
  form.append('file', file)
  return post<{ fileId: string }>('/invoice/upload', form, {
    headers: { 'Content-Type': 'multipart/form-data' },
    onUploadProgress: (e) => {
      if (onProgress && e.total) {
        onProgress(Math.round((e.loaded * 100) / e.total))
      }
    }
  })
}

export function drawingNotices() {
  return get<Array<{ id: string; title: string; expireAt: string }>>('/drawing/notice')
}
