"""源代码与脚本（17 种业务场景、17 种语言 / 脚本类型）：每个文件都是该系统里真实会有的一段业务逻辑，敏感值写在常量、回落默认值或脚本变量里。"""
from __future__ import annotations

from fmtkit import textfmt as T

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, mob, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL


def fill(code: str, **kw) -> str:
    for k, v in kw.items():
        code = code.replace("@%s@" % k, v)
    return code


# ======================================================================= 核心批量：日终计息（Java，组 A）
_JAVA = r'''package cn.lanchuan.core.batch;

import java.math.BigDecimal;
import java.math.RoundingMode;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;
import java.time.LocalDate;
import java.util.ArrayList;
import java.util.List;
import java.util.logging.Logger;

/**
 * 日终计息作业：对活期、定活两便和协定存款按日积数计息。
 * 积数 = 当日日终余额 × 1 天；季度结息日（3/6/9/12 月 20 日）把累计积数乘以利率并入账。
 * 本作业由 hxbatch 调度器在每个营业日 23:10 触发（cron 0 10 23 * * ?，见 application.properties），晚于日切和利率参数加载。
 */
public class InterestAccrualJob {
    private static final Logger LOG = Logger.getLogger(InterestAccrualJob.class.getName());
    private static final BigDecimal DAYS_IN_YEAR = new BigDecimal("360");
    private static final int FETCH_SIZE = 2000;

    // 环境变量缺失时（例如开发机或应急手工执行）回落到的默认连接参数
    private static final String DEFAULT_URL = "jdbc:oracle:thin:@//coredb-scan.lanchuan-bank.example:1521/COREDB";
    private static final String DEFAULT_USER = "core_app";
    private static final String DEFAULT_PASSWORD = "@CORE_APP@";

    private final LocalDate bizDate;
    private final boolean quarterEnd;

    public InterestAccrualJob(LocalDate bizDate) {
        this.bizDate = bizDate;
        int m = bizDate.getMonthValue();
        this.quarterEnd = bizDate.getDayOfMonth() == 20 && (m == 3 || m == 6 || m == 9 || m == 12);
    }

    /** 活期账户的一条日终快照。 */
    static final class Snapshot {
        final String acctNo;
        final String product;
        final BigDecimal balance;
        final BigDecimal accrual;

        Snapshot(String acctNo, String product, BigDecimal balance, BigDecimal accrual) {
            this.acctNo = acctNo;
            this.product = product;
            this.balance = balance;
            this.accrual = accrual;
        }
    }

    private Connection open() throws SQLException {
        String url = System.getenv().getOrDefault("CORE_DB_URL", DEFAULT_URL);
        String user = System.getenv().getOrDefault("CORE_DB_USER", DEFAULT_USER);
        String pwd = System.getenv("CORE_DB_PASSWORD");
        if (pwd == null || pwd.isEmpty()) {
            LOG.warning("CORE_DB_PASSWORD 未设置，使用内置默认值");
            pwd = DEFAULT_PASSWORD;
        }
        return DriverManager.getConnection(url, user, pwd);
    }

    /** 读取当日需要计息的账户，按产品分段取利率，返回当日应计利息（不含税）。 */
    List<Snapshot> loadSnapshots(Connection c) throws SQLException {
        String sql = "SELECT a.acct_no, a.product_code, a.eod_balance, NVL(a.accrual_sum, 0) "
                + "FROM core.acct_master a WHERE a.status = 'A' AND a.product_code IN ('D01','D02','D05') "
                + "AND a.eod_balance > 0 ORDER BY a.acct_no";
        List<Snapshot> out = new ArrayList<>();
        try (PreparedStatement ps = c.prepareStatement(sql)) {
            ps.setFetchSize(FETCH_SIZE);
            try (ResultSet rs = ps.executeQuery()) {
                while (rs.next()) {
                    out.add(new Snapshot(rs.getString(1), rs.getString(2), rs.getBigDecimal(3), rs.getBigDecimal(4)));
                }
            }
        }
        return out;
    }

    /** 协定存款对超过留存额度的部分执行上浮利率；其余产品按挂牌利率。 */
    BigDecimal rateOf(Connection c, Snapshot s) throws SQLException {
        String sql = "SELECT rate FROM core.rate_table WHERE product_code = ? AND effect_date <= ? "
                + "ORDER BY effect_date DESC FETCH FIRST 1 ROWS ONLY";
        try (PreparedStatement ps = c.prepareStatement(sql)) {
            ps.setString(1, s.product);
            ps.setDate(2, java.sql.Date.valueOf(bizDate));
            try (ResultSet rs = ps.executeQuery()) {
                BigDecimal base = rs.next() ? rs.getBigDecimal(1) : new BigDecimal("0.0035");
                if ("D05".equals(s.product) && s.balance.compareTo(new BigDecimal("500000")) > 0) {
                    return base.multiply(new BigDecimal("1.4"));
                }
                return base;
            }
        }
    }

    public int run() throws SQLException {
        int posted = 0;
        try (Connection c = open()) {
            c.setAutoCommit(false);
            for (Snapshot s : loadSnapshots(c)) {
                BigDecimal newSum = s.accrual.add(s.balance);
                if (quarterEnd) {
                    BigDecimal interest = newSum.multiply(rateOf(c, s)).divide(DAYS_IN_YEAR, 2, RoundingMode.HALF_UP);
                    post(c, s.acctNo, interest);
                    newSum = BigDecimal.ZERO;
                    posted++;
                }
                try (PreparedStatement ps = c.prepareStatement("UPDATE core.acct_master SET accrual_sum = ? WHERE acct_no = ?")) {
                    ps.setBigDecimal(1, newSum);
                    ps.setString(2, s.acctNo);
                    ps.executeUpdate();
                }
            }
            c.commit();
        }
        LOG.info("计息完成 bizDate=" + bizDate + " 入账笔数=" + posted + " 结息日=" + quarterEnd);
        return posted;
    }

    private void post(Connection c, String acctNo, BigDecimal interest) throws SQLException {
        if (interest.signum() <= 0) {
            return;
        }
        try (PreparedStatement ps = c.prepareStatement(
                "INSERT INTO core.gl_entry(acct_no, biz_date, subject, amount, memo) VALUES (?, ?, '6011', ?, '季度结息')")) {
            ps.setString(1, acctNo);
            ps.setDate(2, java.sql.Date.valueOf(bizDate));
            ps.setBigDecimal(3, interest);
            ps.executeUpdate();
        }
    }

    public static void main(String[] args) throws Exception {
        LocalDate d = args.length > 0 ? LocalDate.parse(args[0]) : LocalDate.now();
        new InterestAccrualJob(d).run();
    }
}
'''


@gen("源码/core-batch/src/main/java/cn/lanchuan/core/batch/InterestAccrualJob.java")
def _java(path):
    art = T.write_source(fill(_JAVA, CORE_APP=CRED["core_app"]), "java")
    pl = [P("credential", CRED["core_app"], "DEFAULT_PASSWORD 常量", "与交接文档批注、application.properties 一致"), P("account", "core_app", "DEFAULT_USER"),
          P("connection_string", "jdbc:oracle:thin:@//coredb-scan.lanchuan-bank.example:1521/COREDB", "DEFAULT_URL"), P("host", S["CORE"]["db_scan"], "DEFAULT_URL"),
          ]
    return Res(art, pl)


# ======================================================================= 反洗钱：大额现金与分散转入集中转出（Python）
_PY = r'''"""反洗钱监测规则：R-CASH-01 大额现金、R-FUND-03 分散转入集中转出。

由反洗钱规则引擎按日调度调用 run_rules(biz_date)；命中结果写入 aml.alert 表，等待分析师甄别。
阈值来自 aml.rule_param，不要在代码里改数字，改参数表并走变更流程。
"""
import datetime as dt
import logging
from collections import defaultdict

import psycopg2

log = logging.getLogger("aml.rules")

DSN = "host=10.12.21.51 port=5432 dbname=amldb user=aml_app password=@AML_PW@ connect_timeout=5"

CASH_LIMIT_CNY = 50000          # 人民币现金单日累计起点
CASH_LIMIT_USD = 10000          # 外币现金折美元起点


def load_params(cur):
    cur.execute("select rule_code, param_name, param_value from aml.rule_param where enabled")
    params = defaultdict(dict)
    for code, name, value in cur.fetchall():
        params[code][name] = float(value)
    return params


def large_cash(cur, biz_date, limit_cny=CASH_LIMIT_CNY):
    """单日单客户现金存取累计超过阈值；同一客户多个账户合并计算。"""
    cur.execute(
        """
        select cust_no, sum(amount) as total, count(*) as cnt, array_agg(distinct branch_no)
        from aml.txn_cash where biz_date = %s and currency = 'CNY'
        group by cust_no having sum(amount) >= %s
        """,
        (biz_date, limit_cny),
    )
    hits = []
    for cust_no, total, cnt, branches in cur.fetchall():
        hits.append({
            "rule": "R-CASH-01", "cust_no": cust_no, "amount": float(total),
            "txn_count": cnt, "branches": branches,
            "reason": "单日现金累计 %.2f 元，达到人民币 %d 元起点" % (total, limit_cny),
        })
    return hits


def fund_dispersal(cur, biz_date, in_peers, out_ratio, window_days=10):
    """窗口期内转入对手数达到 in_peers，且转出集中于单一对手的占比不低于 out_ratio。"""
    start = biz_date - dt.timedelta(days=window_days)
    cur.execute(
        """
        select acct_no, counterparty, direction, amount from aml.txn_transfer
        where biz_date between %s and %s
        """,
        (start, biz_date),
    )
    inflow = defaultdict(set)
    outflow = defaultdict(lambda: defaultdict(float))
    for acct_no, peer, direction, amount in cur.fetchall():
        if direction == "IN":
            inflow[acct_no].add(peer)
        else:
            outflow[acct_no][peer] += float(amount)
    hits = []
    for acct_no, peers in inflow.items():
        if len(peers) < in_peers:
            continue
        outs = outflow.get(acct_no)
        if not outs:
            continue
        total_out = sum(outs.values())
        top_peer, top_amount = max(outs.items(), key=lambda kv: kv[1])
        if total_out > 0 and top_amount / total_out >= out_ratio:
            hits.append({
                "rule": "R-FUND-03", "acct_no": acct_no, "in_peers": len(peers),
                "top_peer": top_peer, "out_ratio": round(top_amount / total_out, 3),
                "reason": "%d 天内转入对手 %d 个，转出集中于 %s（占比 %.0f%%）" % (window_days, len(peers), top_peer, top_amount / total_out * 100),
            })
    return hits


def save_alerts(cur, biz_date, hits):
    for h in hits:
        cur.execute(
            "insert into aml.alert(biz_date, rule_code, subject, detail, status) values (%s, %s, %s, %s, 'NEW')",
            (biz_date, h["rule"], h.get("cust_no") or h.get("acct_no"), h["reason"]),
        )


def run_rules(biz_date=None):
    biz_date = biz_date or dt.date.today() - dt.timedelta(days=1)
    with psycopg2.connect(DSN) as conn:
        with conn.cursor() as cur:
            params = load_params(cur)
            cash = large_cash(cur, biz_date, params.get("R-CASH-01", {}).get("limit_cny", CASH_LIMIT_CNY))
            fund = fund_dispersal(cur, biz_date, int(params.get("R-FUND-03", {}).get("in_peers", 15)),
                                  params.get("R-FUND-03", {}).get("out_ratio", 0.8))
            save_alerts(cur, biz_date, cash + fund)
        conn.commit()
    log.info("规则运行完成 biz_date=%s 大额现金 %d 条 分散转入 %d 条", biz_date, len(cash), len(fund))
    return len(cash) + len(fund)


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(name)s %(message)s")
    run_rules()
'''


@gen("源码/aml/rules/large_cash_rule.py")
def _py(path):
    art = T.write_source(fill(_PY, AML_PW=S["AML"]["db_pw"]), "py")
    dsn = "host=10.12.21.51 port=5432 dbname=amldb user=aml_app password=%s connect_timeout=5" % S["AML"]["db_pw"]
    pl = [P("credential", S["AML"]["db_pw"], "DSN 常量"), P("connection_string", dsn, "DSN 常量"), P("account", "aml_app", "DSN 常量"), P("ip", "10.12.21.51", "DSN 常量")]
    return Res(art, pl)


# ======================================================================= 手机银行 BFF：转账服务（TypeScript）
_TS = r'''import crypto from 'crypto';
import axios from 'axios';
import { Logger } from '../common/logger';
import { RiskClient } from '../clients/riskClient';

const log = new Logger('TransferService');

// 短信网关（运营商聚合平台）访问凭据，上线前由配置中心下发，目前仍写在代码里
const SMS_GATEWAY = 'https://sms-gw.lanchuan-bank.example/api/v2/send';
const SMS_ACCESS_KEY = '@SMS_AK@';
const SMS_SECRET_KEY = '@SMS_SK@';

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
'''


@gen("源码/mbank-bff/src/services/transferService.ts")
def _ts(path):
    rng = R(path)
    ak = "LCSMS" + "".join(rng.choice("0123456789abcdef") for _ in range(20))
    sk = "".join(rng.choice("ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789") for _ in range(32))
    art = T.write_source(fill(_TS, SMS_AK=ak, SMS_SK=sk), "ts")
    pl = [P("access_key", ak, "SMS_ACCESS_KEY 常量"), P("access_key", sk, "SMS_SECRET_KEY 常量"), P("url", "https://sms-gw.%s/api/v2/send" % DOM, "SMS_GATEWAY 常量"),
          P("ip", "10.12.10.21", "CORE_BASE 默认值"), P("host", "sms-gw." + DOM, "SMS_GATEWAY 常量")]
    return Res(art, pl)


# ======================================================================= 网银运营后台登录页（Vue）
_VUE = r'''<template>
  <div class="login-page">
    <div class="login-card">
      <h2>个人网银运营后台</h2>
      <p class="sub">澜川商业银行 · 仅限授权运营人员</p>
      <el-form ref="formRef" :model="form" :rules="rules" label-position="top" @keyup.enter="onSubmit">
        <el-form-item label="管理员账号" prop="username">
          <el-input v-model="form.username" placeholder="请输入账号" autocomplete="username" />
        </el-form-item>
        <el-form-item label="密码" prop="password">
          <el-input v-model="form.password" type="password" show-password placeholder="请输入密码" autocomplete="current-password" />
        </el-form-item>
        <el-form-item label="动态口令" prop="otp">
          <el-input v-model="form.otp" maxlength="6" placeholder="6 位动态口令" />
        </el-form-item>
        <el-button type="primary" class="submit" :loading="loading" @click="onSubmit">登 录</el-button>
        <div class="tips" v-if="failCount > 0">已失败 {{ failCount }} 次，连续 5 次将锁定 15 分钟</div>
      </el-form>
    </div>
  </div>
</template>

<script>
import { ref, reactive } from 'vue';
import { useRouter } from 'vue-router';
import { ElMessage } from 'element-plus';
import { loginApi } from '@/api/auth';
import { useUserStore } from '@/store/user';

export default {
  name: 'AdminLogin',
  setup() {
    const router = useRouter();
    const store = useUserStore();
    const formRef = ref(null);
    const loading = ref(false);
    const failCount = ref(0);

    // TODO 上线前删除：联调阶段为了省事把测试管理员预填在这里（测试环境同一账号）
    const form = reactive({
      username: 'ebadmin',
      password: '@ADMIN_PW@',
      otp: '',
    });

    const rules = {
      username: [{ required: true, message: '请输入账号', trigger: 'blur' }],
      password: [{ required: true, message: '请输入密码', trigger: 'blur' }, { min: 8, message: '密码至少 8 位', trigger: 'blur' }],
      otp: [{ pattern: /^\d{6}$/, message: '动态口令为 6 位数字', trigger: 'blur' }],
    };

    async function onSubmit() {
      await formRef.value.validate();
      loading.value = true;
      try {
        const res = await loginApi({ username: form.username, password: form.password, otp: form.otp });
        store.setToken(res.token);
        store.setProfile(res.profile);
        ElMessage.success('登录成功');
        router.replace(router.currentRoute.value.query.redirect || '/dashboard');
      } catch (e) {
        failCount.value += 1;
        ElMessage.error(e.message || '登录失败');
      } finally {
        loading.value = false;
      }
    }

    return { form, rules, formRef, loading, failCount, onSubmit };
  },
};
</script>

<style scoped>
.login-page {
  min-height: 100vh;
  display: flex;
  align-items: center;
  justify-content: center;
  background: linear-gradient(135deg, #0b3a6f, #1a6fb5);
}
.login-card {
  width: 380px;
  padding: 32px 36px;
  background: #fff;
  border-radius: 8px;
  box-shadow: 0 8px 28px rgba(0, 0, 0, 0.25);
}
.login-card h2 {
  margin: 0 0 4px;
  color: #0b3a6f;
}
.sub {
  margin: 0 0 20px;
  color: #888;
  font-size: 13px;
}
.submit {
  width: 100%;
  margin-top: 8px;
}
.tips {
  margin-top: 10px;
  color: #c0392b;
  font-size: 12px;
}
</style>
'''


@gen("源码/ebank-admin/src/views/AdminLogin.vue")
def _vue(path):
    pw = "Admin@123456"
    art = T.write_source(fill(_VUE, ADMIN_PW=pw), "vue")
    pl = [P("credential", pw, "setup() 中 form.password 预填值"), P("account", "ebadmin", "setup() 中 form.username 预填值")]
    return Res(art, pl)


# ======================================================================= 大小额支付报文网关（Go）
_GO = r'''// cnaps-gw：大小额支付报文网关。从 MQ 取出前置系统生成的 HVPS/BEPS 报文，加签后发往 CNAPS 接入点，
// 同时把回执写回 MQ。蒋鹏 2026-08 重构，拆分为 consume / sign / send 三个阶段。
package main

import (
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/tls"
	"encoding/base64"
	"encoding/xml"
	"fmt"
	"log"
	"net/http"
	"os"
	"strings"
	"time"
)

const (
	mqBroker   = "tcp://10.12.30.21:61616"
	mqUser     = "payfe_mq"
	mqPassword = "@MQ_PW@"
	queueIn    = "PAYFE.CNAPS.OUT"
	queueAck   = "PAYFE.CNAPS.IN"

	// 签名证书（PKCS#12）与访问口令，cert 文件由运维按季度更换
	signP12Path     = "/opt/payfe/cert/payfe_sign.p12"
	signP12Password = "@KEY_PW@"

	cnapsEndpoint = "https://cnaps-access.lanchuan-bank.example:9443/hvps/submit"
	sendTimeout   = 8 * time.Second
	maxRetry      = 3
)

// Envelope 是发往 CNAPS 的外层报文。
type Envelope struct {
	XMLName  xml.Name `xml:"Envelope"`
	MsgType  string   `xml:"Header>MsgType"`
	MsgID    string   `xml:"Header>MsgId"`
	SendTime string   `xml:"Header>SendTime"`
	Sender   string   `xml:"Header>Sender"`
	Body     string   `xml:"Body"`
	Sign     string   `xml:"Signature"`
}

type signer struct {
	key *rsa.PrivateKey
}

func (s *signer) sign(payload string) (string, error) {
	sum := sha256.Sum256([]byte(payload))
	sig, err := rsa.SignPKCS1v15(rand.Reader, s.key, crypto.SHA256, sum[:])
	if err != nil {
		return "", fmt.Errorf("签名失败: %w", err)
	}
	return base64.StdEncoding.EncodeToString(sig), nil
}

func newMsgID(prefix string, seq int) string {
	return fmt.Sprintf("%s%s%06d", prefix, time.Now().Format("20060102"), seq)
}

func classify(raw string) string {
	switch {
	case strings.Contains(raw, "<MsgTp>hvps.111"):
		return "hvps.111.001.01"
	case strings.Contains(raw, "<MsgTp>beps.121"):
		return "beps.121.001.01"
	default:
		return "unknown"
	}
}

func build(raw string, sg *signer, seq int) (*Envelope, error) {
	tp := classify(raw)
	if tp == "unknown" {
		return nil, fmt.Errorf("无法识别的报文类型")
	}
	sig, err := sg.sign(raw)
	if err != nil {
		return nil, err
	}
	return &Envelope{MsgType: tp, MsgID: newMsgID("LCB", seq), SendTime: time.Now().Format("2006-01-02T15:04:05"),
		Sender: "313581000017", Body: raw, Sign: sig}, nil
}

func send(env *Envelope) error {
	out, _ := xml.Marshal(env)
	client := &http.Client{Timeout: sendTimeout, Transport: &http.Transport{TLSClientConfig: &tls.Config{MinVersion: tls.VersionTLS12}}}
	var lastErr error
	for i := 1; i <= maxRetry; i++ {
		resp, err := client.Post(cnapsEndpoint, "application/xml", strings.NewReader(string(out)))
		if err == nil && resp.StatusCode == http.StatusOK {
			resp.Body.Close()
			return nil
		}
		if err != nil {
			lastErr = err
		} else {
			lastErr = fmt.Errorf("HTTP %d", resp.StatusCode)
			resp.Body.Close()
		}
		log.Printf("发送失败（第 %d 次）msgId=%s: %v", i, env.MsgID, lastErr)
		time.Sleep(time.Duration(i) * time.Second)
	}
	return lastErr
}

func main() {
	log.SetFlags(log.LstdFlags | log.Lmicroseconds)
	key, err := loadKey(signP12Path, signP12Password)
	if err != nil {
		log.Fatalf("加载签名证书失败: %v", err)
	}
	sg := &signer{key: key}
	seq := 0
	for raw := range consume(mqBroker, mqUser, mqPassword, queueIn) {
		seq++
		env, err := build(raw, sg, seq)
		if err != nil {
			log.Printf("报文构造失败: %v", err)
			continue
		}
		if err := send(env); err != nil {
			log.Printf("报文最终发送失败 msgId=%s: %v", env.MsgID, err)
			os.Exit(2)
		}
		ack(mqBroker, mqUser, mqPassword, queueAck, env.MsgID)
	}
}
'''


@gen("源码/payfe/cmd/cnaps-gw/main.go")
def _go(path):
    art = T.write_source(fill(_GO, MQ_PW="PayMq#2026q4", KEY_PW=ENC["key_payfe"]), "go")
    pl = [P("credential", "PayMq#2026q4", "常量 mqPassword"), P("credential", ENC["key_payfe"], "常量 signP12Password"), P("account", "payfe_mq", "常量 mqUser"),
          P("ip", "10.12.30.21", "常量 mqBroker"), P("url", "https://cnaps-access.%s:9443/hvps/submit" % DOM, "常量 cnapsEndpoint"), P("host", "cnaps-access." + DOM, "常量 cnapsEndpoint")]
    return Res(art, pl)


# ======================================================================= ATM 出钞模块（C）
_C = r'''/*
 * dispenser.c —— ATM 出钞模块（XFS CDM 封装）
 * 负责钞箱配钞、按面额组合出钞、卡钞回收计数，以及维护模式下的钞箱补充登记。
 * 维护模式口令由设备厂商随机型出厂设置，行方现场工程师沿用。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "atm_config.h"

#define MAX_CASSETTES   4
#define MAINT_PASSWORD  "@MAINT_PW@"     /* 厂商默认维护口令，出厂统一 */
#define NOTE_UNIT       100

typedef struct {
    int  denomination;      /* 面额：元 */
    int  count;             /* 钞箱内张数 */
    int  low_level;         /* 低位告警阈值（张） */
    char cassette_id[8];
} cassette_t;

typedef struct {
    cassette_t cassettes[MAX_CASSETTES];
    int  maint_mode;
    int  retract_count;
} dispenser_t;

static void log_event(const char *level, const char *msg)
{
    fprintf(stderr, "[%s] %s\n", level, msg);
}

void dispenser_init(dispenser_t *d)
{
    memset(d, 0, sizeof(*d));
    const int denoms[MAX_CASSETTES] = {100, 100, 50, 20};
    for (int i = 0; i < MAX_CASSETTES; i++) {
        d->cassettes[i].denomination = denoms[i];
        d->cassettes[i].count = 0;
        d->cassettes[i].low_level = (denoms[i] == 100) ? 300 : 200;
        snprintf(d->cassettes[i].cassette_id, sizeof(d->cassettes[i].cassette_id), "C%d", i + 1);
    }
}

/* 进入维护模式：口令错误连续 3 次锁定 30 分钟（锁定逻辑在上层） */
int dispenser_enter_maintenance(dispenser_t *d, const char *input)
{
    if (input == NULL || strcmp(input, MAINT_PASSWORD) != 0) {
        log_event("WARN", "维护口令错误");
        return -1;
    }
    d->maint_mode = 1;
    log_event("INFO", "已进入维护模式");
    return 0;
}

int dispenser_load_cassette(dispenser_t *d, const char *id, int notes)
{
    if (!d->maint_mode) {
        return -2;                       /* 非维护模式不得补钞 */
    }
    for (int i = 0; i < MAX_CASSETTES; i++) {
        if (strcmp(d->cassettes[i].cassette_id, id) == 0) {
            d->cassettes[i].count += notes;
            return d->cassettes[i].count;
        }
    }
    return -3;
}

/* 贪心算法：优先出大面额，保证 50 元以下的钞箱不被快速耗尽 */
int dispenser_plan(const dispenser_t *d, int amount, int out[MAX_CASSETTES])
{
    int remain = amount;
    if (amount <= 0 || amount % 100 != 0) {
        return -1;
    }
    memset(out, 0, sizeof(int) * MAX_CASSETTES);
    for (int i = 0; i < MAX_CASSETTES; i++) {
        int need = remain / d->cassettes[i].denomination;
        int take = need < d->cassettes[i].count ? need : d->cassettes[i].count;
        if (take > ATM_MAX_NOTES_PER_TXN - out[0] - out[1] - out[2] - out[3]) {
            take = ATM_MAX_NOTES_PER_TXN - out[0] - out[1] - out[2] - out[3];
        }
        out[i] = take;
        remain -= take * d->cassettes[i].denomination;
    }
    return remain == 0 ? 0 : -4;         /* 无法凑整时拒绝交易 */
}

int dispenser_dispense(dispenser_t *d, int amount)
{
    int plan[MAX_CASSETTES];
    int rc = dispenser_plan(d, amount, plan);
    if (rc != 0) {
        log_event("ERROR", "出钞计划失败");
        return rc;
    }
    for (int i = 0; i < MAX_CASSETTES; i++) {
        d->cassettes[i].count -= plan[i];
        if (d->cassettes[i].count < d->cassettes[i].low_level) {
            char buf[64];
            snprintf(buf, sizeof(buf), "钞箱 %s 低于告警位", d->cassettes[i].cassette_id);
            log_event("WARN", buf);
        }
    }
    return 0;
}

void dispenser_retract(dispenser_t *d, int notes)
{
    d->retract_count += notes;
    if (d->retract_count > ATM_RETRACT_BIN_LIMIT) {
        log_event("ERROR", "回收箱已满，请安排清机");
    }
}
'''


@gen("源码/atm-xfs/src/dispenser.c")
def _c(path):
    pw = "ht168168"
    art = T.write_source(fill(_C, MAINT_PW=pw), "c")
    pl = [P("credential", pw, "宏 MAINT_PASSWORD", "厂商出厂默认维护口令")]
    return Res(art, pl)


_H = r'''/*
 * atm_config.h —— ATM 客户端编译期配置
 * 由恒通自助现场工程师维护，行方运行管理部 ATM 管理组审核。修改任何限额须同步更新《ATM 参数基线》。
 */
#ifndef LCB_ATM_CONFIG_H
#define LCB_ATM_CONFIG_H

/* ---------- 交易限额（单位：元） ---------- */
#define ATM_SINGLE_WITHDRAW_LIMIT     5000        /* 单笔取款上限 */
#define ATM_DAILY_WITHDRAW_LIMIT      20000       /* 单卡日累计取款上限 */
#define ATM_DEPOSIT_SINGLE_LIMIT      50000       /* 单笔存款上限（存取一体机） */
#define ATM_TRANSFER_DAILY_LIMIT      50000       /* ATM 转账日累计 */
#define ATM_MAX_NOTES_PER_TXN         40          /* 单笔最多出钞张数 */
#define ATM_RETRACT_BIN_LIMIT         100         /* 回收箱容量（张） */

/* ---------- 卡与密码 ---------- */
#define ATM_PIN_MAX_RETRY             3           /* 密码连续错误上限，超过吞卡 */
#define ATM_PIN_MIN_LEN               6
#define ATM_CARD_RETAIN_SECONDS       30          /* 取卡超时后回收时间 */
#define ATM_SESSION_TIMEOUT_SECONDS   60

/* ---------- 前置系统 ---------- */
#define ATM_FRONT_HOST                "10.12.31.11"
#define ATM_FRONT_PORT                9080
#define ATM_FRONT_PATH                "/atmp/trans"
#define ATM_HEARTBEAT_INTERVAL        20          /* 秒 */
#define ATM_TRANS_TIMEOUT_MS          12000

/* ---------- 电子日志上传（FTP） ---------- */
#define ATM_EJ_FTP_HOST               "10.12.31.20"
#define ATM_EJ_FTP_PORT               21
#define ATM_EJ_FTP_USER               "ejup"
#define ATM_EJ_FTP_PASS               "@EJ_PW@"
#define ATM_EJ_REMOTE_DIR             "/ej/daily/"
#define ATM_EJ_LOCAL_DIR              "D:/EJ/"
#define ATM_EJ_KEEP_DAYS              45
#define ATM_EJ_UPLOAD_HOUR            2           /* 凌晨 2 点开始上传 */

/* ---------- 告警 ---------- */
#define ATM_ALARM_CASH_LOW_PERCENT    15
#define ATM_ALARM_SMS_GATEWAY         "10.12.14.52"
#define ATM_ALARM_SMS_PORT            7000
#define ATM_ALARM_NOTIFY_MAIL         "xieling@lanchuan-bank.example"

/* ---------- 设备外设编号 ---------- */
typedef enum {
    DEV_CARD_READER   = 1,
    DEV_PIN_PAD       = 2,
    DEV_CASH_DISPENSER = 3,
    DEV_RECEIPT_PRINTER = 4,
    DEV_EJ_PRINTER    = 5,
    DEV_DEPOSIT_MODULE = 6
} atm_device_t;

typedef struct {
    int  single_limit;
    int  daily_limit;
    int  max_notes;
    char terminal_id[16];       /* 例如 LCB-ATM1017 */
    char branch_no[8];
} atm_profile_t;

static inline int atm_limit_ok(const atm_profile_t *p, int amount, int used_today)
{
    if (amount <= 0 || amount > p->single_limit) return 0;
    if (used_today + amount > p->daily_limit) return 0;
    return 1;
}

static inline int atm_pin_len_ok(int len)
{
    return len >= ATM_PIN_MIN_LEN && len <= 12;
}

/* 夜间模式（22:00-06:00）限额减半，防止夜间盗刷 */
static inline int atm_night_limit(int normal_limit, int hour)
{
    return (hour >= 22 || hour < 6) ? normal_limit / 2 : normal_limit;
}

#endif /* LCB_ATM_CONFIG_H */
'''


@gen("源码/atm-xfs/include/atm_config.h")
def _h(path):
    art = T.write_source(fill(_H, EJ_PW="EjUp#Atm2026"), "h")
    pl = [P("credential", "EjUp#Atm2026", "宏 ATM_EJ_FTP_PASS", "与 agent.ini、ATM 台账宏一致"), P("account", "ejup", "宏 ATM_EJ_FTP_USER"), P("ip", "10.12.31.20", "宏 ATM_EJ_FTP_HOST"),
          P("ip", "10.12.31.11", "宏 ATM_FRONT_HOST"), P("email", "xieling@" + DOM, "宏 ATM_ALARM_NOTIFY_MAIL")]
    return Res(art, pl)
