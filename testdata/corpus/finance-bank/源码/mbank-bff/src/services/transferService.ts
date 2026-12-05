// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
import crypto from 'crypto';
import axios from 'axios';
import { Logger } from '../common/logger';
import { RiskClient } from '../clients/riskClient';

const log = new Logger('TransferService');

// 短信网关（运营商聚合平台）访问凭据，上线前由配置中心下发，目前仍写在代码里
const SMS_GATEWAY = 'https://sms-gw.lanchuan-bank.example/api/v2/send';
const SMS_ACCESS_KEY = 'LCSMS69d5dc084c4068445588';
const SMS_SECRET_KEY = 'YzCjbYgHCqYWqTNLQ8WSSyJFmFGjtWDu';

const CORE_BASE = process.env.CORE_GATEWAY || 'http://10.12.10.21:8080/core';
const SINGLE_LIMIT = 50000;
const DAILY_LIMIT = 200000;

export interface TransferRequest {
  customerNo: string;
  fromAcct: string;
  toAcct: string;
  toName: string;
  amount: number;
  postscript?: string;
  deviceId: string;
}

export interface TransferResult {
  ok: boolean;
  txnId?: string;
  needOtp?: boolean;
  message: string;
}

function sign(params: Record<string, string>): string {
  const keys = Object.keys(params).sort();
  const raw = keys.map((k) => `${k}=${params[k]}`).join('&');
  return crypto.createHmac('sha256', SMS_SECRET_KEY).update(raw).digest('hex');
}

export async function sendOtp(mobile: string, code: string): Promise<boolean> {
  const params = {
    accessKey: SMS_ACCESS_KEY,
    mobile,
    template: 'SMS_OTP_0007',
    content: code,
    ts: String(Date.now()),
  };
  try {
    const res = await axios.post(SMS_GATEWAY, { ...params, sign: sign(params) }, { timeout: 3000 });
    return res.data && res.data.code === 0;
  } catch (e) {
    log.error('短信下发失败 mobile=%s', mobile.replace(/^(\d{3})\d{4}(\d{4})$/, '$1****$2'));
    return false;
  }
}

function precheck(req: TransferRequest, usedToday: number): string | null {
  if (!/^\d{16,19}$/.test(req.toAcct)) return '收款账号格式不正确';
  if (req.amount <= 0) return '转账金额必须大于零';
  if (req.amount > SINGLE_LIMIT) return `单笔限额 ${SINGLE_LIMIT} 元`;
  if (usedToday + req.amount > DAILY_LIMIT) return `超过日累计限额 ${DAILY_LIMIT} 元`;
  return null;
}

export class TransferService {
  constructor(private readonly risk: RiskClient) {}

  async submit(req: TransferRequest, otp?: string): Promise<TransferResult> {
    const used = await this.queryUsedToday(req.fromAcct);
    const err = precheck(req, used);
    if (err) {
      return { ok: false, message: err };
    }
    const verdict = await this.risk.evaluate({
      customerNo: req.customerNo,
      deviceId: req.deviceId,
      amount: req.amount,
      payee: req.toAcct,
    });
    if (verdict.level === 'REJECT') {
      log.warn('转账被风控拒绝 customer=%s rule=%s', req.customerNo, verdict.rule);
      return { ok: false, message: '交易存在风险，已被拒绝，请联系客服 95388' };
    }
    if (verdict.level === 'OTP' && !otp) {
      return { ok: false, needOtp: true, message: '需要短信验证码' };
    }
    const res = await axios.post(`${CORE_BASE}/transfer/internal`, {
      from: req.fromAcct,
      to: req.toAcct,
      toName: req.toName,
      amount: req.amount.toFixed(2),
      memo: req.postscript || '',
      channel: 'MB05',
    }, { timeout: 8000 });
    if (res.data.code !== '0000') {
      return { ok: false, message: `核心返回：${res.data.msg}` };
    }
    log.info('转账成功 txnId=%s amount=%s', res.data.txnId, req.amount);
    return { ok: true, txnId: res.data.txnId, message: '转账成功' };
  }

  private async queryUsedToday(acct: string): Promise<number> {
    const res = await axios.get(`${CORE_BASE}/account/${acct}/outgoing-today`, { timeout: 3000 });
    return Number(res.data.total || 0);
  }
}
