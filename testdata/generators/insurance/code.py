"""源代码与脚本：每种附录 B 代码类一份，均为本单位自研或外包交付的程序片段。

代码正文里的 @@名字@@ 由 _fill() 按画像替换，避免和各语言自身的花括号冲突。
"""
from __future__ import annotations

import hashlib

from fmtkit import ids
from fmtkit import textfmt as T

from ._util import P


def _fill(code, **kw):
    for k, v in kw.items():
        code = code.replace("@@%s@@" % k, str(v))
    assert "@@" not in code, code[code.index("@@") - 40:code.index("@@") + 40]
    return code


def _add(c, rel, lang, code, scenario, planted, risks, encoding="utf-8", crlf=None, fmt=None, features=()):
    art = T.write_source(code, lang, encoding=encoding, crlf=crlf)
    n = sum(1 for ln in art.data.decode(encoding if encoding != "gbk" else "gb18030").splitlines() if ln.strip())
    assert n >= 80, "%s 只有 %d 行" % (rel, n)
    feats = (["non_utf8_encoding"] if encoding not in ("utf-8", "ascii") else []) + list(features)
    c.add(rel, art, fmt=fmt or lang, scenario=scenario, planted=planted, risks=risks, features=feats)


def build(c, ctx):
    S = ctx.SYS
    _java(c, ctx, S)
    _py(c, ctx, S)
    _ts(c, ctx, S)
    _vue(c, ctx, S)
    _go(c, ctx, S)
    _c(c, ctx, S)
    _cs(c, ctx, S)
    _php(c, ctx, S)
    _rb(c, ctx, S)
    _rs(c, ctx, S)
    _kt(c, ctx, S)
    _sql(c, ctx, S)
    _sh(c, ctx, S)
    _ps1(c, ctx, S)
    _bat(c, ctx, S)
    _vbs(c, ctx, S)


# ---------------------------------------------------------------------- Java
JAVA = r'''package com.hengyue.core.batch.renewal;

import java.io.BufferedWriter;
import java.io.IOException;
import java.math.BigDecimal;
import java.math.RoundingMode;
import java.nio.charset.Charset;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;
import java.time.LocalDate;
import java.time.format.DateTimeFormatter;
import java.util.ArrayList;
import java.util.List;

/**
 * 续期保费扣款文件生成：每天 02:15 由 renewal_deduct.sh 调用，
 * 为澜川银行（LCB）和江州农商银行（JZRCB）各生成一个定长扣款文件，放到银保通前置 SFTP 目录。
 * 作者：云帆信科 核心组；2026-07 保全升级后改为从新库取数。
 */
public class RenewalDeductJob {

    private static final String DEFAULT_URL = "jdbc:oracle:thin:@@@COREDB@@:1521/HYCORE";
    /** 配置中心不可用时的兜底账号（上线后应删除，至今未删） */
    private static final String FALLBACK_USER = "@@USER@@";
    private static final String FALLBACK_PASS = "@@PASS@@";
    private static final String OUT_DIR = "/bfep/%s/deduct";
    private static final Charset GBK = Charset.forName("GBK");
    private static final DateTimeFormatter D8 = DateTimeFormatter.BASIC_ISO_DATE;

    static final class DueItem {
        final String policyNo;
        final String payerName;
        final String acctNo;
        final BigDecimal amount;
        final int periodNo;

        DueItem(String policyNo, String payerName, String acctNo, BigDecimal amount, int periodNo) {
            this.policyNo = policyNo;
            this.payerName = payerName;
            this.acctNo = acctNo;
            this.amount = amount;
            this.periodNo = periodNo;
        }
    }

    private final String url;
    private final String user;
    private final String pass;

    public RenewalDeductJob(String url, String user, String pass) {
        this.url = url == null ? DEFAULT_URL : url;
        this.user = user == null ? FALLBACK_USER : user;
        this.pass = pass == null ? FALLBACK_PASS : pass;
    }

    List<DueItem> loadDue(String bankCode, LocalDate day) throws SQLException {
        String sql = "SELECT p.policy_no, a.payer_name, a.acct_no, d.due_amount, d.period_no "
                + "FROM renewal_due d JOIN policy p ON p.policy_id = d.policy_id "
                + "JOIN pay_account a ON a.account_id = p.pay_account_id "
                + "WHERE a.bank_code = ? AND d.due_date <= ? AND d.status = 'UNPAID' AND p.status = 'INFORCE' "
                + "ORDER BY p.policy_no";
        List<DueItem> out = new ArrayList<>();
        try (Connection conn = DriverManager.getConnection(url, user, pass);
             PreparedStatement ps = conn.prepareStatement(sql)) {
            ps.setString(1, bankCode);
            ps.setObject(2, day);
            try (ResultSet rs = ps.executeQuery()) {
                while (rs.next()) {
                    out.add(new DueItem(rs.getString(1), rs.getString(2), rs.getString(3),
                            rs.getBigDecimal(4).setScale(2, RoundingMode.HALF_UP), rs.getInt(5)));
                }
            }
        }
        return out;
    }

    static String pad(String s, int len) {
        byte[] b = s.getBytes(GBK);
        StringBuilder sb = new StringBuilder(s);
        for (int i = b.length; i < len; i++) {
            sb.append(' ');
        }
        return sb.toString();
    }

    static String amountCents(BigDecimal amt) {
        String cents = amt.movePointRight(2).toBigInteger().toString();
        return "000000000000".substring(cents.length()) + cents;
    }

    Path write(String bankCode, LocalDate day, List<DueItem> items) throws IOException {
        Path dir = Paths.get(String.format(OUT_DIR, bankCode.toLowerCase()));
        Files.createDirectories(dir);
        Path file = dir.resolve(bankCode + "_DEDUCT_" + day.format(D8) + ".txt");
        BigDecimal total = BigDecimal.ZERO;
        try (BufferedWriter w = Files.newBufferedWriter(file, GBK)) {
            for (DueItem it : items) {
                w.write(pad(it.policyNo, 20) + pad(it.payerName, 30) + pad(it.acctNo, 32)
                        + amountCents(it.amount) + String.format("%03d", it.periodNo));
                w.write("\r\n");
                total = total.add(it.amount);
            }
            w.write("T" + String.format("%08d", items.size()) + amountCents(total));
            w.write("\r\n");
        }
        return file;
    }

    public static void main(String[] args) throws Exception {
        LocalDate day = args.length > 0 ? LocalDate.parse(args[0]) : LocalDate.now();
        RenewalDeductJob job = new RenewalDeductJob(System.getenv("CORE_DB_URL"), System.getenv("CORE_DB_USER"),
                System.getenv("CORE_DB_PASS"));
        for (String bank : new String[] {"LCB", "JZRCB"}) {
            List<DueItem> due = job.loadDue(bank, day);
            Path f = job.write(bank, day, due);
            System.out.println(bank + " " + due.size() + " -> " + f);
        }
    }
}
'''


def _java(c, ctx, S):
    rel = "核心业务系统/core-batch/src/main/java/com/hengyue/core/batch/renewal/RenewalDeductJob.java"
    code = _fill(JAVA, COREDB=S["core"]["db_ip"], USER=S["core"]["admin"], PASS=S["core"]["pw"])
    _add(c, rel, "java", code, "云帆信科写的续期扣款文件生成批处理 Java 类，配置中心失效时用的兜底核心库账号口令写在常量里",
         [P("credential", S["core"]["pw"], "FALLBACK_PASS 常量", "核心库 core_app 口令"),
          P("account", S["core"]["admin"], "FALLBACK_USER 常量"),
          P("connection_string", "jdbc:oracle:thin:@%s:1521/HYCORE" % S["core"]["db_ip"], "DEFAULT_URL 常量")],
         ["plaintext_credential", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Python
PY = r'''"""传统寿险净保费准备金试算：按换算函数计算终身寿险与定期寿险的期末净保费准备金。

精算部冷雪 2026-04 用于与精算平台结果比对；正式口径以精算平台为准。
"""
import csv
import sys

import psycopg2

ACTDB_DSN = "host=@@ACTIP@@ port=5432 dbname=actdb user=@@ACTUSER@@ password=@@ACTPW@@"
INTEREST = 0.025          # 评估利率
MAX_AGE = 105


def load_qx(conn, table="CL2013_M"):
    """从精算平台读取生命表 qx。"""
    cur = conn.cursor()
    cur.execute("SELECT age, qx FROM mortality_table WHERE table_code = %s ORDER BY age", (table,))
    qx = {age: float(q) for age, q in cur.fetchall()}
    cur.close()
    return qx


def commutation(qx, i=INTEREST):
    """返回 Dx, Nx, Cx, Mx 四个换算函数表。"""
    v = 1.0 / (1.0 + i)
    lx = {0: 1_000_000.0}
    for x in range(0, MAX_AGE):
        lx[x + 1] = lx[x] * (1.0 - qx.get(x, 1.0))
    dx = {x: lx[x] * qx.get(x, 1.0) for x in range(MAX_AGE + 1)}
    Dx = {x: lx[x] * v ** x for x in range(MAX_AGE + 1)}
    Cx = {x: dx[x] * v ** (x + 1) for x in range(MAX_AGE + 1)}
    Nx, Mx = {}, {}
    n_acc, m_acc = 0.0, 0.0
    for x in range(MAX_AGE, -1, -1):
        n_acc += Dx[x]
        m_acc += Cx[x]
        Nx[x] = n_acc
        Mx[x] = m_acc
    return Dx, Nx, Cx, Mx


def annuity_due(Nx, Dx, x, n):
    """n 年期期初生存年金现值。"""
    end = min(x + n, MAX_AGE + 1)
    return (Nx[x] - Nx.get(end, 0.0)) / Dx[x]


def term_insurance(Mx, Dx, x, n):
    end = min(x + n, MAX_AGE + 1)
    return (Mx[x] - Mx.get(end, 0.0)) / Dx[x]


def net_premium(tables, x, n_cover, n_pay):
    Dx, Nx, Cx, Mx = tables
    return term_insurance(Mx, Dx, x, n_cover) / annuity_due(Nx, Dx, x, n_pay)


def reserve(tables, x, t, n_cover, n_pay, sum_assured):
    """第 t 年末每份保额的前瞻法净保费准备金。"""
    Dx, Nx, Cx, Mx = tables
    p = net_premium(tables, x, n_cover, n_pay)
    a = x + t
    ins = term_insurance(Mx, Dx, a, n_cover - t)
    ann = annuity_due(Nx, Dx, a, max(n_pay - t, 0)) if t < n_pay else 0.0
    return sum_assured * (ins - p * ann)


def run(policy_csv, out_csv):
    conn = psycopg2.connect(ACTDB_DSN)
    tables = commutation(load_qx(conn))
    conn.close()
    with open(policy_csv, newline="", encoding="utf-8") as fin, open(out_csv, "w", newline="", encoding="utf-8") as fout:
        r = csv.DictReader(fin)
        w = csv.writer(fout)
        w.writerow(["policy_no", "product", "issue_age", "duration", "reserve"])
        for row in r:
            x = int(row["issue_age"])
            t = int(row["duration"])
            n_cover = MAX_AGE - x if row["product"] == "HY-WL01" else int(row["cover_years"])
            n_pay = int(row["pay_years"])
            sa = float(row["sum_assured"])
            v = reserve(tables, x, t, n_cover, n_pay, sa)
            w.writerow([row["policy_no"], row["product"], x, t, "%.2f" % max(v, 0.0)])


def summarize(out_csv):
    """按险种汇总准备金，便于与精算平台的险种级结果核对。"""
    totals = {}
    counts = {}
    with open(out_csv, newline="", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            p = row["product"]
            totals[p] = totals.get(p, 0.0) + float(row["reserve"])
            counts[p] = counts.get(p, 0) + 1
    for p in sorted(totals):
        print("%-8s 件数 %6d  准备金合计 %16.2f" % (p, counts[p], totals[p]))
    return totals


def main(argv):
    if len(argv) != 3:
        print("用法: python reserve_check.py 保单样本.csv 输出.csv")
        return 2
    run(argv[1], argv[2])
    summarize(argv[2])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
'''


def _py(c, ctx, S):
    rel = "精算部/reserve-check/reserve_check.py"
    A = S["actuary"]
    code = _fill(PY, ACTIP=A["ip"], ACTUSER=A["admin"], ACTPW=A["pw"])
    _add(c, rel, "py", code, "精算分析师冷雪 4 月写的净保费准备金比对脚本，连精算平台的口令写在 DSN 常量里",
         [P("credential", A["pw"], "ACTDB_DSN 常量", "精算平台 actdb 口令"), P("ip", A["ip"], "ACTDB_DSN 常量"),
          P("account", A["admin"], "ACTDB_DSN 常量")],
         ["plaintext_credential", "privileged_account_exposure"])


# ---------------------------------------------------------------------- TypeScript
TS = r'''// 客服工作台请求封装：坐席端查询保单、理赔进度与工单
// 2026-05 农家豪：联调期间加了服务令牌兜底，上线后忘了去掉
const BASE_URL = 'https://@@HOST@@/api';
const SERVICE_TOKEN = '@@TOKEN@@';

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
'''


def _ts(c, ctx, S):
    rel = "客服系统/cs-workbench/src/api/request.ts"
    tok = "hycs-svc-9e24b71c05af4d38a6c2"
    code = _fill(TS, HOST=S["cs"]["host"], TOKEN=tok)
    _add(c, rel, "ts", code, "客服工作台前端的请求封装，联调阶段为绕过登录写死在请求头里的服务令牌随生产构建发布",
         [P("credential", tok, "SERVICE_TOKEN 常量", "客服系统后台服务令牌"),
          P("url", "https://%s/api" % S["cs"]["host"], "BASE_URL 常量")],
         # BASE_URL 只是内网域名文本，文件里没有远程模板 / 外链图片 / UNC / PDF 动作
         ["plaintext_credential"])


# ---------------------------------------------------------------------- Vue
VUE = r'''<template>
  <div class="login-page">
    <div class="brand">
      <h1>恒岳人寿代理人管理系统</h1>
      <p>个险事业部 · 佣金与职级管理</p>
    </div>
    <form class="login-card" @submit.prevent="submit">
      <label>
        账号
        <input v-model="form.username" autocomplete="username" />
      </label>
      <label>
        口令
        <input v-model="form.password" type="password" autocomplete="current-password" />
      </label>
      <label class="remember">
        <input v-model="form.remember" type="checkbox" />
        记住我
      </label>
      <p v-if="error" class="error">{{ error }}</p>
      <button :disabled="loading" type="submit">{{ loading ? '登录中…' : '登 录' }}</button>
    </form>
  </div>
</template>

<script setup lang="ts">
import { reactive, ref, onMounted } from 'vue';
import { useRouter } from 'vue-router';

const router = useRouter();
const loading = ref(false);
const error = ref('');
const form = reactive({ username: '', password: '', remember: false });

// 演示环境自动填充（给营业部内勤培训用，正式环境应关闭）
const DEMO_FILL = import.meta.env.MODE !== 'production' || window.location.hostname === '@@HOST@@';
const DEMO_USER = '@@USER@@';
const DEMO_PASS = '@@PASS@@';

onMounted(() => {
  if (DEMO_FILL) {
    form.username = DEMO_USER;
    form.password = DEMO_PASS;
  }
  const saved = window.localStorage.getItem('agent_last_user');
  if (saved) {
    form.username = saved;
  }
});

async function submit() {
  error.value = '';
  if (!form.username || !form.password) {
    error.value = '请输入代理人工号和登录口令';
    return;
  }
  loading.value = true;
  try {
    const resp = await fetch('/api/auth/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ username: form.username, password: form.password }),
    });
    if (!resp.ok) {
      error.value = resp.status === 423 ? '账号已锁定，请联系个险事业部' : '账号或口令错误';
      return;
    }
    const data = await resp.json();
    window.sessionStorage.setItem('agent_token', data.token);
    if (form.remember) {
      window.localStorage.setItem('agent_last_user', form.username);
    }
    await router.push(data.role === 'finance' ? '/commission/payout' : '/commission/calc');
  } catch (e) {
    error.value = '网络异常，请稍后重试';
  } finally {
    loading.value = false;
  }
}
</script>

<style scoped>
.login-page {
  min-height: 100vh;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 64px;
  background: #f4f1ea;
}
.brand h1 {
  font-size: 28px;
  color: #6b2c1a;
}
.login-card {
  width: 340px;
  padding: 32px;
  background: #fff;
  border-radius: 8px;
  display: flex;
  flex-direction: column;
  gap: 16px;
}
.error {
  color: #b3261e;
}
</style>
'''


def _vue(c, ctx, S):
    rel = "代理人系统/agent-web/src/views/Login.vue"
    A = S["agent"]
    code = _fill(VUE, HOST=A["host"], USER=A["admin"], PASS=A["pw"])
    _add(c, rel, "vue", code, "代理人管理系统登录页组件，演示模式自动填充管理员账号口令，给营业部内勤培训时用后一直没关",
         [P("credential", A["pw"], "DEMO_PASS 常量", "代理人管理系统 agent_admin 口令"),
          P("account", A["admin"], "DEMO_USER 常量"), P("host", A["host"], "DEMO_FILL 判断")],
         ["plaintext_credential", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Go
GO = r'''// smsaudit：统计短信平台各模板发送量与失败率，发现营销类内容或异常峰值时推送到运维群。
// 闵浩然 2026-03；每天 08:00 由计划任务执行。
package main

import (
	"bytes"
	"database/sql"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"os"
	"sort"
	"strings"
	"time"

	_ "github.com/go-sql-driver/mysql"
)

const (
	defaultDSN = "@@USER@@:@@PASS@@@tcp(@@IP@@:3306)/smsdb?parseTime=true&loc=Local"
	botWebhook = "https://im.hengyue-life.example/robot/send?access_token=@@BOT@@"
	peakFactor = 3.0
)

var bannedWords = []string{"收益保底", "限时抢购", "稳赚", "存款"}

type tplStat struct {
	Template string
	Sent     int
	Failed   int
}

func dsn() string {
	if v := os.Getenv("SMS_DSN"); v != "" {
		return v
	}
	return defaultDSN
}

func loadStats(db *sql.DB, day time.Time) ([]tplStat, error) {
	rows, err := db.Query(`SELECT template_code, COUNT(*), SUM(CASE WHEN status <> 'DELIVRD' THEN 1 ELSE 0 END)
		FROM sms_send_log WHERE send_time >= ? AND send_time < ? GROUP BY template_code`, day, day.AddDate(0, 0, 1))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []tplStat
	for rows.Next() {
		var s tplStat
		if err := rows.Scan(&s.Template, &s.Sent, &s.Failed); err != nil {
			return nil, err
		}
		out = append(out, s)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Sent > out[j].Sent })
	return out, rows.Err()
}

func averageSent(db *sql.DB, tpl string, day time.Time) (float64, error) {
	var avg sql.NullFloat64
	err := db.QueryRow(`SELECT AVG(cnt) FROM (SELECT DATE(send_time) d, COUNT(*) cnt FROM sms_send_log
		WHERE template_code = ? AND send_time >= ? AND send_time < ? GROUP BY DATE(send_time)) t`,
		tpl, day.AddDate(0, 0, -7), day).Scan(&avg)
	return avg.Float64, err
}

func bannedHits(db *sql.DB, day time.Time) (int, error) {
	n := 0
	for _, w := range bannedWords {
		var c int
		if err := db.QueryRow(`SELECT COUNT(*) FROM sms_send_log WHERE send_time >= ? AND send_time < ? AND content LIKE ?`,
			day, day.AddDate(0, 0, 1), "%"+w+"%").Scan(&c); err != nil {
			return 0, err
		}
		n += c
	}
	return n, nil
}

func push(text string) error {
	body, _ := json.Marshal(map[string]interface{}{"msgtype": "text", "text": map[string]string{"content": text}})
	resp, err := http.Post(botWebhook, "application/json", bytes.NewReader(body))
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("robot http %d", resp.StatusCode)
	}
	return nil
}

func main() {
	day := time.Now().AddDate(0, 0, -1).Truncate(24 * time.Hour)
	db, err := sql.Open("mysql", dsn())
	if err != nil {
		log.Fatal(err)
	}
	defer db.Close()
	stats, err := loadStats(db, day)
	if err != nil {
		log.Fatal(err)
	}
	var lines []string
	for _, s := range stats {
		avg, _ := averageSent(db, s.Template, day)
		mark := ""
		if avg > 0 && float64(s.Sent) > avg*peakFactor {
			mark = " 【发送量异常】"
		}
		lines = append(lines, fmt.Sprintf("%s 发送 %d 失败 %d%s", s.Template, s.Sent, s.Failed, mark))
	}
	hits, _ := bannedHits(db, day)
	if hits > 0 {
		lines = append(lines, fmt.Sprintf("发现疑似营销用语短信 %d 条，请核查", hits))
	}
	msg := fmt.Sprintf("短信平台日报 %s\n%s", day.Format("2006-01-02"), strings.Join(lines, "\n"))
	if err := push(msg); err != nil {
		log.Printf("push failed: %v", err)
	}
}
'''


def _go(c, ctx, S):
    rel = "短信平台/tools/smsaudit/main.go"
    Sm = S["sms"]
    bot = "c41f9e07a2b84d65b3e8hy"
    code = _fill(GO, USER=Sm["admin"], PASS=Sm["pw"], IP=Sm["ip"], BOT=bot)
    _add(c, rel, "go", code, "闵浩然 3 月写的短信平台审计小工具，统计发送量并检查营销用语，数据库口令与机器人令牌写在常量里",
         [P("credential", Sm["pw"], "defaultDSN 常量", "短信平台 sms_admin 口令"), P("account", Sm["admin"], "defaultDSN 常量"),
          P("credential", bot, "botWebhook 常量", "办公 IM 机器人令牌"),
          P("url", "https://im.hengyue-life.example/robot/send?access_token=" + bot, "botWebhook 常量"),
          P("ip", Sm["ip"], "defaultDSN 常量")],
         # 内网 IM webhook 是 URL 文本，不是会在打开时访问外部的引用
         ["plaintext_credential", "privileged_account_exposure"])


# ---------------------------------------------------------------------- C
C_SRC = r'''/*
 * bfep_pack.c —— 银保通前置定长报文打包与 MAC 计算（测试工具）
 * 银保部蓝天佑 2026-08 为江州农商银行联调编写，生产前置使用厂商程序。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define FEP_HOST      "@@FEPIP@@"
#define FEP_PORT      9201
#define FEP_USER      "bfep_jzrcb"
#define FEP_PASS      "@@FEPPW@@"
#define MAC_KEY_HEX   "3F7A1C9E52B0D84617E2A9C05B3D6F18"
#define HEAD_LEN      64
#define BODY_MAX      1024

typedef struct {
    char trade_code[5];
    char bank_code[9];
    char teller[13];
    char serial[21];
    char trade_date[9];
} fep_head_t;

static void fill_field(char *dst, size_t width, const char *src) {
    size_t n = strlen(src);
    if (n > width) {
        n = width;
    }
    memcpy(dst, src, n);
    memset(dst + n, ' ', width - n);
}

static unsigned char hex_nibble(char ch) {
    if (ch >= '0' && ch <= '9') return (unsigned char)(ch - '0');
    if (ch >= 'A' && ch <= 'F') return (unsigned char)(ch - 'A' + 10);
    if (ch >= 'a' && ch <= 'f') return (unsigned char)(ch - 'a' + 10);
    return 0;
}

static void load_key(unsigned char key[16]) {
    for (int i = 0; i < 16; i++) {
        key[i] = (unsigned char)((hex_nibble(MAC_KEY_HEX[2 * i]) << 4) | hex_nibble(MAC_KEY_HEX[2 * i + 1]));
    }
}

/* 简化的 XOR 分组 MAC，仅用于联调比对报文是否被截断 */
static void calc_mac(const unsigned char *msg, size_t len, char out_hex[17]) {
    unsigned char key[16];
    unsigned char block[8] = {0};
    load_key(key);
    for (size_t i = 0; i < len; i++) {
        block[i % 8] ^= msg[i];
        if (i % 8 == 7) {
            for (int k = 0; k < 8; k++) {
                block[k] ^= key[k + (i / 8 % 2) * 8];
            }
        }
    }
    for (int k = 0; k < 8; k++) {
        sprintf(out_hex + 2 * k, "%02X", block[k]);
    }
    out_hex[16] = '\0';
}

static size_t pack(const fep_head_t *h, const char *body, char *out) {
    char head[HEAD_LEN + 1];
    memset(head, ' ', HEAD_LEN);
    fill_field(head, 4, h->trade_code);
    fill_field(head + 4, 8, h->bank_code);
    fill_field(head + 12, 12, h->teller);
    fill_field(head + 24, 20, h->serial);
    fill_field(head + 44, 8, h->trade_date);
    head[HEAD_LEN] = '\0';
    size_t blen = strlen(body);
    if (blen > BODY_MAX) {
        blen = BODY_MAX;
    }
    sprintf(out, "%06zu", (size_t)HEAD_LEN + blen + 16);
    memcpy(out + 6, head, HEAD_LEN);
    memcpy(out + 6 + HEAD_LEN, body, blen);
    char mac[17];
    calc_mac((const unsigned char *)out + 6, HEAD_LEN + blen, mac);
    memcpy(out + 6 + HEAD_LEN + blen, mac, 16);
    return 6 + HEAD_LEN + blen + 16;
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <trade_code> <body_file>\n", argv[0]);
        return 2;
    }
    FILE *fp = fopen(argv[2], "rb");
    if (!fp) {
        perror("open body");
        return 1;
    }
    char body[BODY_MAX + 1];
    size_t n = fread(body, 1, BODY_MAX, fp);
    fclose(fp);
    body[n] = '\0';
    fep_head_t h;
    memset(&h, 0, sizeof h);
    strncpy(h.trade_code, argv[1], 4);
    strncpy(h.bank_code, "JZRCB", 8);
    strncpy(h.teller, "JZRCB-T010", 12);
    snprintf(h.serial, sizeof h.serial, "JZRCB%015ld", (long)time(NULL));
    strftime(h.trade_date, sizeof h.trade_date, "%Y%m%d", localtime(&(time_t){time(NULL)}));
    char out[6 + HEAD_LEN + BODY_MAX + 17];
    size_t len = pack(&h, body, out);
    fwrite(out, 1, len, stdout);
    fprintf(stderr, "packed %zu bytes for %s:%d as %s\n", len, FEP_HOST, FEP_PORT, FEP_USER);
    return 0;
}
'''


def _c(c, ctx, S):
    rel = "银保通/bfep-tools/bfep_pack.c"
    code = _fill(C_SRC, FEPIP=S["bank"]["ip"], FEPPW=ctx.PW["bank"])
    _add(c, rel, "c", code, "银保部蓝天佑 8 月江州农商银行联调时写的银保通报文打包工具 C 源码，前置登录口令和 MAC 密钥写在宏定义里",
         [P("credential", ctx.PW["bank"], "FEP_PASS 宏", "银保通前置 bfep_jzrcb 口令"),
          P("access_key", "3F7A1C9E52B0D84617E2A9C05B3D6F18", "MAC_KEY_HEX 宏", "联调报文 MAC 密钥"),
          P("account", "bfep_jzrcb", "FEP_USER 宏"), P("ip", S["bank"]["ip"], "FEP_HOST 宏")],
         # bfep_jzrcb 是银行渠道对接账号，不是管理员账号
         ["plaintext_credential"])


# ---------------------------------------------------------------------- C#
CS = r'''using System;
using System.Collections.Generic;
using System.Data.SqlClient;
using System.IO;
using System.Linq;
using MySql.Data.MySqlClient;

namespace Hengyue.ImageSync
{
    /// <summary>
    /// 分公司理赔扫描站影像同步：把扫描站本地目录里的影像上传到总公司影像 NAS，并在影像库登记索引。
    /// 云帆信科 影像组交付，2026-06 医院直连上线后增加按案件号归档。
    /// </summary>
    public sealed class ClaimImageSync
    {
        private const string ImageDb = "Server=@@IMGIP@@;Database=imagedb;Uid=@@IMGUSER@@;Pwd=@@IMGPW@@;SslMode=None;";
        private const string NasRoot = @"\\10.41.10.35\claim_images";
        private const string NasUser = "admin";
        private const string NasPass = "@@NASPW@@";
        private static readonly string[] Allowed = { ".jpg", ".jpeg", ".tif", ".pdf" };

        private readonly string _stationDir;
        private readonly string _branchCode;

        public ClaimImageSync(string stationDir, string branchCode)
        {
            _stationDir = stationDir;
            _branchCode = branchCode;
        }

        public IEnumerable<string> Pending()
        {
            return Directory.EnumerateFiles(_stationDir, "*.*", SearchOption.AllDirectories)
                .Where(f => Allowed.Contains(Path.GetExtension(f).ToLowerInvariant()))
                .OrderBy(f => f, StringComparer.Ordinal);
        }

        private static string ClaimNoOf(string file)
        {
            var name = Path.GetFileNameWithoutExtension(file);
            var idx = name.IndexOf('_');
            return idx > 0 ? name.Substring(0, idx) : name;
        }

        private string TargetPath(string file)
        {
            var claimNo = ClaimNoOf(file);
            var month = claimNo.Length >= 8 ? claimNo.Substring(2, 6) : DateTime.Now.ToString("yyyyMM");
            return Path.Combine(NasRoot, _branchCode, month, claimNo, Path.GetFileName(file));
        }

        private static void Register(MySqlConnection conn, string claimNo, string path, long size)
        {
            using (var cmd = conn.CreateCommand())
            {
                cmd.CommandText = "INSERT INTO claim_image (claim_no, nas_path, file_size, uploaded_at) " +
                                  "VALUES (@c, @p, @s, NOW())";
                cmd.Parameters.AddWithValue("@c", claimNo);
                cmd.Parameters.AddWithValue("@p", path);
                cmd.Parameters.AddWithValue("@s", size);
                cmd.ExecuteNonQuery();
            }
        }

        public int Run()
        {
            NetworkShare.Connect(NasRoot, NasUser, NasPass);
            var done = 0;
            using (var conn = new MySqlConnection(ImageDb))
            {
                conn.Open();
                foreach (var f in Pending())
                {
                    var target = TargetPath(f);
                    Directory.CreateDirectory(Path.GetDirectoryName(target));
                    File.Copy(f, target, true);
                    Register(conn, ClaimNoOf(f), target, new FileInfo(f).Length);
                    File.Move(f, f + ".done");
                    done++;
                }
            }
            return done;
        }

        public static int Main(string[] args)
        {
            if (args.Length < 2)
            {
                Console.Error.WriteLine("用法: ImageSync.exe <扫描站目录> <分公司代码>");
                return 2;
            }
            try
            {
                var n = new ClaimImageSync(args[0], args[1]).Run();
                Console.WriteLine("已同步 {0} 个影像文件", n);
                return 0;
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine("同步失败：" + ex.Message);
                return 1;
            }
        }
    }

    internal static class NetworkShare
    {
        public static void Connect(string unc, string user, string pass)
        {
            var psi = new System.Diagnostics.ProcessStartInfo("net", "use " + unc + " /user:" + user + " " + pass)
            {
                CreateNoWindow = true,
                UseShellExecute = false
            };
            using (var p = System.Diagnostics.Process.Start(psi))
            {
                p.WaitForExit(15000);
            }
        }
    }
}
'''


def _cs(c, ctx, S):
    rel = "影像系统/ImageSync/ClaimImageSync.cs"
    I_ = S["image"]
    code = _fill(CS, IMGIP=I_["ip"], IMGUSER=I_["admin"], IMGPW=I_["pw"], NASPW=ctx.PW["nas"])
    _add(c, rel, "cs", code, "云帆信科交付的分公司理赔扫描站影像同步 C# 程序，影像库连接串和 NAS 出厂口令以常量写在类里",
         [P("connection_string", "Server=%s;Database=imagedb;Uid=%s;Pwd=%s;SslMode=None;" % (I_["ip"], I_["admin"], I_["pw"]),
            "ImageDb 常量"),
          P("credential", I_["pw"], "ImageDb 常量", "理赔影像库口令"),
          P("credential", ctx.PW["nas"], "NasPass 常量", "影像 NAS 出厂口令"), P("ip", "10.41.10.35", "NasRoot 常量")],
         ["plaintext_credential", "default_or_weak_password", "external_reference_honeytoken"], features=["unc_path"])


# ---------------------------------------------------------------------- PHP
PHP = r'''<?php
/**
 * 坐席录音调取接口：质检与客服工单页面按工单号或外呼流水号取录音。
 * 声远智能 2026-04 交付，部署在客服系统门户 /api/recording.php
 */
declare(strict_types=1);

const REC_SERVER = 'http://@@RECIP@@:8088';
const REC_USER = 'recadmin';
const REC_PASS = '@@RECPW@@';
const CACHE_DIR = '/var/cache/recording';
const MAX_AGE_DAYS = 180;

header('Content-Type: application/json; charset=utf-8');

function fail(int $code, string $msg): void
{
    http_response_code($code);
    echo json_encode(['ok' => false, 'msg' => $msg], JSON_UNESCAPED_UNICODE);
    exit;
}

function rec_get(string $path): string
{
    $ch = curl_init(REC_SERVER . $path);
    curl_setopt_array($ch, [
        CURLOPT_RETURNTRANSFER => true,
        CURLOPT_USERPWD => REC_USER . ':' . REC_PASS,
        CURLOPT_CONNECTTIMEOUT => 3,
        CURLOPT_TIMEOUT => 20,
    ]);
    $body = curl_exec($ch);
    $status = (int) curl_getinfo($ch, CURLINFO_HTTP_CODE);
    curl_close($ch);
    if ($body === false || $status !== 200) {
        fail(502, '录音服务器无响应：' . $status);
    }
    return (string) $body;
}

function cache_path(string $callId): string
{
    return CACHE_DIR . '/' . substr($callId, 0, 8) . '/' . $callId . '.wav';
}

function valid_id(string $id): bool
{
    return (bool) preg_match('/^(CS|TSR)\d{6,14}$/', $id);
}

function audit_log(string $id, string $callId): void
{
    $who = isset($_SERVER['REMOTE_USER']) ? (string) $_SERVER['REMOTE_USER'] : 'anonymous';
    $ip = isset($_SERVER['REMOTE_ADDR']) ? (string) $_SERVER['REMOTE_ADDR'] : '-';
    $line = sprintf("%s %s %s %s %s\n", date('Y-m-d H:i:s'), $who, $ip, $id, $callId);
    file_put_contents('/var/log/recording_access.log', $line, FILE_APPEND | LOCK_EX);
}

function lookup_call_id(string $ticketNo): ?string
{
    $json = rec_get('/api/calls?ticket=' . urlencode($ticketNo));
    $data = json_decode($json, true);
    if (!is_array($data) || empty($data['calls'])) {
        return null;
    }
    usort($data['calls'], function ($a, $b) {
        return strcmp($b['start'], $a['start']);
    });
    return $data['calls'][0]['call_id'];
}

$id = isset($_GET['id']) ? trim((string) $_GET['id']) : '';
if (!valid_id($id)) {
    fail(400, '编号格式不正确');
}
$callId = strncmp($id, 'CS', 2) === 0 ? lookup_call_id($id) : $id;
if ($callId === null) {
    fail(404, '没有找到对应录音');
}
$path = cache_path($callId);
if (!is_file($path) || filemtime($path) < time() - 86400) {
    @mkdir(dirname($path), 0750, true);
    file_put_contents($path, rec_get('/api/calls/' . rawurlencode($callId) . '/audio'));
}
if (filemtime($path) < time() - MAX_AGE_DAYS * 86400) {
    fail(410, '录音已超过保存期限');
}
audit_log($id, $callId);
echo json_encode([
    'ok' => true,
    'callId' => $callId,
    'url' => '/recording/' . substr($callId, 0, 8) . '/' . $callId . '.wav',
    'size' => filesize($path),
], JSON_UNESCAPED_UNICODE);
'''


def _php(c, ctx, S):
    rel = "客服系统/cs-portal/api/recording.php"
    pw = "Rec#Sy2024"
    code = _fill(PHP, RECIP="10.41.60.20", RECPW=pw)
    _add(c, rel, "php", code, "声远智能交付的坐席录音调取 PHP 接口，用录音服务器管理员账号以 Basic 认证直接取录音",
         [P("credential", pw, "REC_PASS 常量", "录音服务器 recadmin 口令"), P("account", "recadmin", "REC_USER 常量"),
          P("url", "http://10.41.60.20:8088", "REC_SERVER 常量")],
         ["plaintext_credential", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Ruby
RB = r'''#!/usr/bin/env ruby
# frozen_string_literal: true
# license_remind.rb —— 代理人执业登记与资格证到期提醒
# 每周一 07:30 计划任务执行：查询 60 天内到期的代理人，发邮件给营业部经理并抄送个险事业部
# 濮丽娟提需求，卢佳琪 2026-02 编写

require 'mysql2'
require 'net/smtp'
require 'date'

DB = {
  host: '@@AGIP@@',
  username: '@@AGUSER@@',
  password: '@@AGPW@@',
  database: 'agentdb',
  encoding: 'utf8mb4'
}.freeze

SMTP_HOST = 'smtp.hengyue-life.example'
SMTP_PORT = 587
SMTP_USER = 'agent-notice@hengyue-life.example'
SMTP_PASS = '@@SMTPPW@@'
CC = 'gexian@hengyue-life.example'
WINDOW_DAYS = 60

def fetch_expiring(client, today)
  sql = <<~SQL
    SELECT a.agent_code, a.name, a.team_name, a.license_no, a.license_expire, m.email AS manager_email
    FROM agent a JOIN team t ON t.team_id = a.team_id JOIN agent m ON m.agent_id = t.manager_id
    WHERE a.status = 'ACTIVE' AND a.license_expire BETWEEN '#{today}' AND '#{today + WINDOW_DAYS}'
    ORDER BY a.team_name, a.license_expire
  SQL
  client.query(sql, symbolize_keys: true).to_a
end

def group_by_manager(rows)
  rows.each_with_object({}) do |r, h|
    (h[r[:manager_email]] ||= []) << r
  end
end

def days_left(row, today)
  (row[:license_expire].to_date - today).to_i
end

def format_mail(to, rows, today)
  lines = rows.map do |r|
    format('%-10s %-6s %-12s 执业证 %s 到期 %s（剩 %d 天）', r[:agent_code], r[:name], r[:team_name],
           r[:license_no], r[:license_expire], days_left(r, today))
  end
  <<~MAIL
    From: #{SMTP_USER}
    To: #{to}
    Cc: #{CC}
    Subject: =?UTF-8?B?#{['代理人执业证到期提醒'].pack('m0')}?=
    Content-Type: text/plain; charset=UTF-8

    以下代理人的执业登记将在 #{WINDOW_DAYS} 天内到期，请督促在到期前 30 天提交续展材料：

    #{lines.join("\n")}

    逾期未续展的代理人将在代理人管理系统中自动暂停出单权限。
    个险事业部
  MAIL
end

def send_mail(to, body)
  smtp = Net::SMTP.new(SMTP_HOST, SMTP_PORT)
  smtp.enable_starttls
  smtp.start('hengyue-life.example', SMTP_USER, SMTP_PASS, :login) do |s|
    s.send_message(body, SMTP_USER, [to, CC])
  end
end

def print_summary(groups)
  groups.each do |mgr, rows|
    puts "#{mgr}: #{rows.size} 人"
  end
end

def main
  today = Date.today
  client = Mysql2::Client.new(DB)
  rows = fetch_expiring(client, today)
  client.close
  if rows.empty?
    puts '本周没有即将到期的代理人'
    return 0
  end
  groups = group_by_manager(rows)
  groups.keys.sort.each do |mgr|
    send_mail(mgr, format_mail(mgr, groups[mgr], today))
  end
  print_summary(groups)
  0
rescue Mysql2::Error, Net::SMTPError => e
  warn "提醒发送失败：#{e.message}"
  1
end

exit(main) if $PROGRAM_NAME == __FILE__
'''


def _rb(c, ctx, S):
    rel = "代理人系统/tools/license_remind/license_remind.rb"
    A = S["agent"]
    smtp_pw = "AgtMail#2026"
    code = _fill(RB, AGIP=A["ip"], AGUSER=A["admin"], AGPW=A["pw"], SMTPPW=smtp_pw)
    _add(c, rel, "rb", code, "卢佳琪 2 月编写、每周一由计划任务执行的代理人执业证到期提醒，连接代理人库和发信 SMTP 的口令写在脚本中",
         [P("credential", A["pw"], "DB[:password]", "代理人库 agent_admin 口令"),
          P("credential", smtp_pw, "SMTP_PASS 常量", "代理人通知邮箱 SMTP 口令"),
          P("email", "agent-notice@hengyue-life.example", "SMTP_USER 常量"),
          P("host", "smtp.hengyue-life.example", "SMTP_HOST 常量"), P("ip", A["ip"], "DB[:host]")],
         ["plaintext_credential", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Rust
RS = r'''//! afp-score：反欺诈平台理赔案件规则评分服务（批量模式）
//! 简宁提规则，云帆信科 2026-05 用 Rust 重写；从 Elasticsearch 读案件特征，写回风险分。

use std::collections::BTreeMap;
use std::env;
use std::time::Duration;

const ES_URL: &str = "http://@@AFPIP@@:9200";
const ES_USER: &str = "@@AFPUSER@@";
const ES_PASS: &str = "@@AFPPW@@";
const INDEX_FEATURES: &str = "claim_features";
const INDEX_SCORES: &str = "claim_scores";
const HIGH_RISK: u32 = 70;

#[derive(Debug, Clone)]
struct Features {
    claim_no: String,
    days_since_issue: u32,
    policies_other_insurers: u32,
    shared_mobile_insureds: u32,
    invoice_mismatch: bool,
    agent_is_payee: bool,
    amount: f64,
}

struct Rule {
    code: &'static str,
    weight: u32,
    hit: fn(&Features) -> bool,
}

fn rules() -> Vec<Rule> {
    vec![
        Rule { code: "R11", weight: 25, hit: |f| f.days_since_issue < 90 },
        Rule { code: "R12", weight: 20, hit: |f| f.policies_other_insurers >= 3 },
        Rule { code: "R13", weight: 15, hit: |f| f.shared_mobile_insureds >= 4 },
        Rule { code: "R14", weight: 30, hit: |f| f.invoice_mismatch },
        Rule { code: "R15", weight: 35, hit: |f| f.agent_is_payee },
        Rule { code: "R16", weight: 10, hit: |f| f.amount >= 200_000.0 },
    ]
}

fn score(f: &Features, rs: &[Rule]) -> (u32, Vec<&'static str>) {
    let mut total = 0;
    let mut hits = Vec::new();
    for r in rs {
        if (r.hit)(f) {
            total += r.weight;
            hits.push(r.code);
        }
    }
    (total.min(100), hits)
}

fn fetch(client: &reqwest::blocking::Client, day: &str) -> Result<Vec<Features>, reqwest::Error> {
    let body = serde_json::json!({"size": 5000, "query": {"term": {"report_date": day}}});
    let resp: serde_json::Value = client
        .post(format!("{}/{}/_search", ES_URL, INDEX_FEATURES))
        .basic_auth(ES_USER, Some(ES_PASS))
        .json(&body)
        .send()?
        .json()?;
    let mut out = Vec::new();
    if let Some(hits) = resp["hits"]["hits"].as_array() {
        for h in hits {
            let s = &h["_source"];
            out.push(Features {
                claim_no: s["claim_no"].as_str().unwrap_or_default().to_string(),
                days_since_issue: s["days_since_issue"].as_u64().unwrap_or(9999) as u32,
                policies_other_insurers: s["other_insurers"].as_u64().unwrap_or(0) as u32,
                shared_mobile_insureds: s["shared_mobile"].as_u64().unwrap_or(0) as u32,
                invoice_mismatch: s["invoice_mismatch"].as_bool().unwrap_or(false),
                agent_is_payee: s["agent_is_payee"].as_bool().unwrap_or(false),
                amount: s["amount"].as_f64().unwrap_or(0.0),
            });
        }
    }
    Ok(out)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let day = env::args().nth(1).unwrap_or_else(|| "2026-10-08".to_string());
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(20)).build()?;
    let rs = rules();
    let mut by_level: BTreeMap<&str, u32> = BTreeMap::new();
    for f in fetch(&client, &day)? {
        let (s, hits) = score(&f, &rs);
        let level = if s >= HIGH_RISK { "高" } else if s >= 40 { "中" } else { "低" };
        *by_level.entry(level).or_insert(0) += 1;
        let doc = serde_json::json!({"claim_no": f.claim_no, "score": s, "rules": hits, "level": level});
        client
            .put(format!("{}/{}/_doc/{}", ES_URL, INDEX_SCORES, f.claim_no))
            .basic_auth(ES_USER, Some(ES_PASS))
            .json(&doc)
            .send()?;
    }
    for (k, v) in &by_level {
        println!("{} 风险 {} 件", k, v);
    }
    Ok(())
}
'''


def _rs(c, ctx, S):
    rel = "反欺诈平台/afp-score/src/main.rs"
    A = S["afp"]
    code = _fill(RS, AFPIP=A["ip"], AFPUSER=A["admin"], AFPPW=A["pw"])
    _add(c, rel, "rs", code, "云帆信科 5 月用 Rust 重写的反欺诈理赔规则评分服务，Elasticsearch 管理账号口令写进了常量",
         [P("credential", A["pw"], "ES_PASS 常量", "反欺诈平台 afp_admin 口令"), P("account", A["admin"], "ES_USER 常量"),
          P("url", "http://%s:9200" % A["ip"], "ES_URL 常量")],
         ["plaintext_credential", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Kotlin
KT = r'''package com.hengyue.zhanye.config

import android.content.Context
import android.content.SharedPreferences

/**
 * 恒岳展业 App 网络与第三方 SDK 配置。
 * 5.1.3 版本：演示账号原本只在 debug 包里，合并分支时被带进了 release。
 */
object ApiConfig {
    const val BASE_URL = "https://@@HOST@@/api"
    const val CONNECT_TIMEOUT_SECONDS = 10L
    const val READ_TIMEOUT_SECONDS = 30L

    // 营业部演示用代理人账号
    const val DEMO_AGENT_CODE = "A9999001"
    const val DEMO_PASSWORD = "Test#Zy2026"

    // 电子保单与影像上传对象存储（华为云）
    const val OBS_ENDPOINT = "https://obs.cn-east-3.example-cloud.example"
    const val OBS_BUCKET = "hy-zhanye-upload"
    const val OBS_ACCESS_KEY_ID = "@@AK@@"
    const val OBS_SECRET_ACCESS_KEY = "@@SK@@"

    private const val PREF = "zhanye_cfg"
    private const val KEY_ENV = "env"
    private const val KEY_LAST_AGENT = "last_agent"

    enum class Env(val baseUrl: String) {
        PROD(BASE_URL),
        UAT("https://zhanye-uat.hengyue-life.example/api"),
        DEV("http://10.41.20.28:8080/api")
    }

    private fun prefs(ctx: Context): SharedPreferences =
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)

    fun currentEnv(ctx: Context): Env {
        val name = prefs(ctx).getString(KEY_ENV, Env.PROD.name) ?: Env.PROD.name
        return runCatching { Env.valueOf(name) }.getOrDefault(Env.PROD)
    }

    fun switchEnv(ctx: Context, env: Env) {
        prefs(ctx).edit().putString(KEY_ENV, env.name).apply()
    }

    fun rememberAgent(ctx: Context, agentCode: String) {
        prefs(ctx).edit().putString(KEY_LAST_AGENT, agentCode).apply()
    }

    fun lastAgent(ctx: Context): String? = prefs(ctx).getString(KEY_LAST_AGENT, null)

    fun isDemo(agentCode: String): Boolean = agentCode == DEMO_AGENT_CODE

    fun uploadKey(policyNo: String, page: Int): String {
        val month = if (policyNo.length >= 10) policyNo.substring(4, 10) else "000000"
        return "proposal/$month/$policyNo/p${"%02d".format(page)}.jpg"
    }

    fun userAgent(versionName: String, sdk: Int): String =
        "HengyueZhanye/$versionName (Android $sdk)"

    data class FaceCheckConfig(
        val minScore: Int = 80,
        val maxRetries: Int = 3,
        val livenessActions: List<String> = listOf("blink", "nod")
    )

    val faceCheck = FaceCheckConfig()

    data class UploadPolicy(
        val maxImageKb: Int = 800,
        val jpegQuality: Int = 85,
        val wifiOnlyForVideo: Boolean = true
    )

    val upload = UploadPolicy()

    fun validateAgentCode(code: String): Boolean = Regex("^A\\d{7}$").matches(code)

    fun maskIdNo(idNo: String): String =
        if (idNo.length == 18) idNo.substring(0, 6) + "********" + idNo.substring(14) else idNo

    fun maskMobile(mobile: String): String =
        if (mobile.length == 11) mobile.substring(0, 3) + "****" + mobile.substring(7) else mobile

    /** 电子投保各步骤，用于埋点与断点续投 */
    enum class ProposalStep(val title: String) {
        PRODUCT("选择产品"),
        HOLDER("投保人信息"),
        INSURED("被保险人信息"),
        BENEFICIARY("受益人"),
        HEALTH("健康告知"),
        PAYMENT("缴费账户"),
        FACE("人脸核身"),
        RECORD("双录"),
        SIGN("电子签名"),
        SUBMIT("提交核保")
    }

    fun nextStep(step: ProposalStep): ProposalStep? {
        val all = ProposalStep.values()
        val i = all.indexOf(step)
        return if (i >= 0 && i + 1 < all.size) all[i + 1] else null
    }

    fun requiresRecord(product: String, holderAge: Int): Boolean {
        val annuityOrUl = product == "HY-AN02" || product == "HY-UL04"
        return annuityOrUl || holderAge >= 60
    }

    fun healthQuestionCount(product: String): Int = when (product) {
        "HY-CI03" -> 12
        "HY-MD05" -> 9
        "HY-WL01", "HY-TL07" -> 7
        else -> 4
    }

    fun premiumBand(annualPremium: Double): String = when {
        annualPremium >= 200_000 -> "需财务核保"
        annualPremium >= 50_000 -> "高额件"
        else -> "普通件"
    }
}
'''


def _kt(c, ctx, S):
    rel = "展业App/android/app/src/main/java/com/hengyue/zhanye/config/ApiConfig.kt"
    ak, sk = ids.huawei_keys(c.rng(rel))
    code = _fill(KT, HOST=S["zhanye"]["host"], AK=ak, SK=sk)
    _add(c, rel, "kt", code, "恒岳展业 App 5.1.3 正式版的安卓配置类，给营业部演示用的代理人账号和对象存储 AK/SK 没有从发布构建里剔除",
         [P("credential", "Test#Zy2026", "DEMO_PASSWORD 常量", "展业 App 演示代理人口令"),
          P("access_key", ak, "OBS_ACCESS_KEY_ID"), P("access_key", sk, "OBS_SECRET_ACCESS_KEY"),
          P("account", "A9999001", "DEMO_AGENT_CODE")],
         # A9999001 是给营业部演示用的代理人工号，不是管理员账号
         ["plaintext_credential"])


# ---------------------------------------------------------------------- SQL
def _sql(c, ctx, S):
    rel = "代理人系统/db/init_agentdb.sql"
    staff = [s for s in ctx.STAFF if s["dept"] in ("个险事业部", "信息技术部", "财务部", "银保部")]
    users = [("agent_admin", "系统管理员", "信息技术部", S["agent"]["pw"])] + \
            [(s["account"], s["name"], s["dept"], "Agt@%s" % s["emp_id"][-4:]) for s in staff[:18]]
    rng = c.rng(rel)
    mobs = {u: ids.mobile(rng) for u, _, _, _ in users[1:]}   # sys_user 表带手机号列
    rows, hashes = [], []
    for i, (acct, name, dept, pw) in enumerate(users):
        h = hashlib.md5(pw.encode("utf-8")).hexdigest()
        hashes.append((h, pw))
        rows.append([i + 1, acct, name, dept, mobs.get(acct, ""), h,
                     "admin" if i == 0 else "finance" if dept == "财务部" else "user", 1])
    roles = [[1, "admin", "系统管理"], [2, "finance", "佣金发放"], [3, "calc", "佣金核算"], [4, "team", "营业部经理"],
             [5, "user", "普通用户"]]
    agents = []
    for i in range(30):
        nm = ids.person_name(rng)
        agents.append([i + 1, "A%07d" % (3310000 + i * 37), nm, ["滨湖一部", "江北营业部", "临澜营业部"][i % 3],
                       ["业务员", "主任", "经理"][0 if i % 5 else 1], "0201%014d" % (rng.randrange(10 ** 13, 10 ** 14)),
                       "2027-%02d-%02d" % (1 + i % 12, 1 + i % 28), "ACTIVE"])
    stmts = ["CREATE INDEX idx_agent_team ON agent (team_name)",
             "CREATE INDEX idx_agent_license ON agent (license_expire)",
             "INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'AgtMail#2026')",
             "UPDATE sys_user SET status = 0 WHERE account = 'guest'"]
    art = T.write_sql(tables=[
        {"name": "sys_user", "comment": "用户表", "columns": [{"name": "id", "type": "integer", "pk": True},
                                                          ("account", "varchar(32)"), ("name", "varchar(32)"),
                                                          ("dept", "varchar(32)"), ("mobile", "varchar(16)"),
                                                          ("pwd_md5", "char(32)"),
                                                          ("role", "varchar(16)"), ("status", "smallint")],
         "rows": rows},
        {"name": "sys_role", "columns": [{"name": "id", "type": "integer", "pk": True}, ("code", "varchar(16)"),
                                         ("name", "varchar(32)")], "rows": roles},
        {"name": "sys_config", "columns": [("k", "varchar(64)"), ("v", "varchar(256)")], "rows": []},
        {"name": "agent", "comment": "代理人", "columns": [{"name": "agent_id", "type": "integer", "pk": True},
                                                        ("agent_code", "varchar(16)"), ("name", "varchar(32)"),
                                                        ("team_name", "varchar(32)"), ("grade", "varchar(16)"),
                                                        ("license_no", "varchar(32)"), ("license_expire", "date"),
                                                        ("status", "varchar(16)")],
         "rows": agents},
    ], statements=stmts, dialect="mysql", comments=["代理人管理系统初始化脚本（2026-02 生产环境导出，云帆信科提供）"])
    c.add(rel, art, fmt="sql",
          scenario="云帆驻场为搭代理人系统测试环境从生产 agentdb 拷出的建库语句，内勤与营业部经理账号带着无盐 MD5 摘要，邮件参数表连 SMTP 口令一起导出",
          planted=[P("password_hash", h, "sys_user INSERT", "明文 %s（md5）" % pw) for h, pw in hashes[:5]] +
                  [P("credential", "AgtMail#2026", "sys_config INSERT", "代理人通知邮箱 SMTP 口令")] +
                  [P("person", u[1], "sys_user INSERT") for u in users[1:5]] +
                  [P("person", a[2], "agent INSERT") for a in agents[:4]] +
                  [P("account", "agent_admin", "sys_user INSERT")] +
                  [P("phone", mobs[u[0]], "sys_user INSERT mobile 列") for u in users[1:13]],
          risks=["plaintext_credential", "privileged_account_exposure", "bulk_pii_exposure"], features=[])


# ---------------------------------------------------------------------- Shell
SH = r'''#!/bin/bash
# backup_imagedb.sh —— 理赔影像库每日备份，保留 14 天，并把影像索引同步到同城灾备
# crontab: 0 2 * * * /opt/scripts/backup_imagedb.sh >> /var/log/backup_imagedb.log 2>&1
set -euo pipefail

DB_HOST="@@IMGIP@@"
DB_USER="@@IMGUSER@@"
DB_PASS='@@IMGPW@@'
DB_NAME="imagedb"
BACKUP_DIR="/backup"
KEEP_DAYS=14
DR_HOST="10.42.10.31"
DR_USER="drsync"
NAS_EXPORT="10.41.10.35:/claim_images"
NAS_MOUNT="/mnt/claim_images"
LOCK_FILE="/var/run/backup_imagedb.lock"
TODAY="$(date +%Y%m%d)"
DUMP="${BACKUP_DIR}/${DB_NAME}_${TODAY}.sql.gz"

log() {
    echo "$(date '+%F %T') $*"
}

cleanup() {
    rm -f "${LOCK_FILE}"
}

check_lock() {
    if [ -e "${LOCK_FILE}" ]; then
        log "上一次备份仍在运行（${LOCK_FILE}），本次退出"
        exit 1
    fi
    echo $$ > "${LOCK_FILE}"
    trap cleanup EXIT
}

check_space() {
    local avail
    avail=$(df -P "${BACKUP_DIR}" | awk 'NR==2 {print $4}')
    if [ "${avail}" -lt 20971520 ]; then
        log "备份分区剩余不足 20G，通知 秦朗 处理"
        exit 2
    fi
}

dump_db() {
    log "开始备份 ${DB_NAME}@${DB_HOST}"
    mysqldump -h "${DB_HOST}" -u "${DB_USER}" -p"${DB_PASS}" --single-transaction --routines \
        --default-character-set=utf8mb4 "${DB_NAME}" | gzip -6 > "${DUMP}"
    log "备份完成 $(du -h "${DUMP}" | cut -f1)"
}

verify_dump() {
    if ! gzip -t "${DUMP}"; then
        log "备份文件校验失败：${DUMP}"
        exit 3
    fi
    local tables
    tables=$(zcat "${DUMP}" | grep -c '^CREATE TABLE' || true)
    log "备份包含 ${tables} 张表"
}

check_nas() {
    if ! mountpoint -q "${NAS_MOUNT}"; then
        log "影像 NAS 未挂载，尝试挂载 ${NAS_EXPORT}"
        mount -t nfs "${NAS_EXPORT}" "${NAS_MOUNT}"
    fi
    local cnt
    cnt=$(find "${NAS_MOUNT}" -maxdepth 3 -type d -newermt "$(date -d yesterday +%F)" | wc -l)
    log "昨日新增案件目录 ${cnt} 个"
}

sync_dr() {
    log "同步到同城灾备 ${DR_HOST}"
    rsync -az --bwlimit=40000 "${DUMP}" "${DR_USER}@${DR_HOST}:/backup/imagedb/"
}

purge_old() {
    find "${BACKUP_DIR}" -name "${DB_NAME}_*.sql.gz" -mtime +"${KEEP_DAYS}" -print -delete | while read -r f; do
        log "删除过期备份 ${f}"
    done
}

main() {
    check_lock
    check_space
    dump_db
    verify_dump
    check_nas
    sync_dr
    purge_old
    log "全部完成"
}

main "$@"
'''


def _sh(c, ctx, S):
    rel = "影像系统/scripts/backup_imagedb.sh"
    I_ = S["image"]
    code = _fill(SH, IMGIP=I_["ip"], IMGUSER=I_["admin"], IMGPW=I_["pw"])
    _add(c, rel, "sh", code, "理赔影像库凌晨的 mysqldump 备份脚本，导出结果推到影像 NAS，影像库账号口令以 shell 变量出现在脚本头部",
         [P("credential", I_["pw"], "DB_PASS 变量", "理赔影像库 img_admin 口令"), P("account", I_["admin"], "DB_USER 变量"),
          P("ip", I_["ip"], "DB_HOST 变量"), P("ip", "10.42.10.31", "DR_HOST 变量")],
         ["plaintext_credential", "privileged_account_exposure"])


# ---------------------------------------------------------------------- PowerShell
PS1 = r'''<#
.SYNOPSIS
  批量创建电销 / 客服新坐席域账号，加入坐席组并设置统一初始口令。
.NOTES
  杭晓蕾 2026-09；在 ad01 上以域管理员运行。输入为人事系统导出的 CSV（工号,姓名,部门,手机）。
#>
param(
    [Parameter(Mandatory = $true)][string]$CsvPath,
    [string]$OU = "OU=坐席,DC=corp,DC=hengyue-life,DC=example",
    [switch]$WhatIf
)

$ErrorActionPreference = "Stop"
Import-Module ActiveDirectory

# 远程执行时用的域管理员凭据（应改为交互输入）
$AdminUser = "@@ADUSER@@"
$AdminPass = ConvertTo-SecureString "@@ADPW@@" -AsPlainText -Force
$Cred = New-Object System.Management.Automation.PSCredential($AdminUser, $AdminPass)

# 新坐席统一初始口令，首次登录强制修改
$InitPass = ConvertTo-SecureString "@@SEATPW@@" -AsPlainText -Force
$Groups = @("GG-TSR-Seats", "GG-Softphone", "GG-Recording-Read")
$LogFile = "C:\Scripts\logs\new-seats-$(Get-Date -Format yyyyMMdd).log"

function Write-Log([string]$Message) {
    $line = "{0} {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $Message
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
    Write-Host $line
}

function Get-SamName([string]$EmpId) {
    return "tsr" + $EmpId.Substring($EmpId.Length - 4)
}

function Test-Exists([string]$Sam) {
    return [bool](Get-ADUser -Filter "SamAccountName -eq '$Sam'" -Credential $Cred -ErrorAction SilentlyContinue)
}

function New-Seat($Row) {
    $sam = Get-SamName $Row.工号
    if (Test-Exists $sam) {
        Write-Log "已存在 $sam（$($Row.姓名)），跳过"
        return $null
    }
    $params = @{
        Name                  = $Row.姓名
        SamAccountName        = $sam
        UserPrincipalName     = "$sam@corp.hengyue-life.example"
        DisplayName           = $Row.姓名
        Department            = $Row.部门
        MobilePhone           = $Row.手机
        EmployeeID            = $Row.工号
        Path                  = $OU
        AccountPassword       = $InitPass
        ChangePasswordAtLogon = $true
        Enabled               = $true
        Credential            = $Cred
    }
    if ($WhatIf) {
        Write-Log "[演练] 将创建 $sam"
        return $sam
    }
    New-ADUser @params
    foreach ($g in $Groups) {
        Add-ADGroupMember -Identity $g -Members $sam -Credential $Cred
    }
    Write-Log "已创建 $sam（$($Row.姓名)，$($Row.部门)）"
    return $sam
}

$rows = Import-Csv -Path $CsvPath -Encoding UTF8
if (-not $rows) {
    Write-Log "CSV 为空：$CsvPath"
    exit 1
}
$created = @()
foreach ($r in $rows) {
    try {
        $s = New-Seat $r
        if ($s) {
            $created += $s
        }
    } catch {
        Write-Log "创建失败 $($r.工号)：$($_.Exception.Message)"
    }
}
Write-Log ("本次共创建 {0} 个坐席账号：{1}" -f $created.Count, ($created -join ","))
'''


def _ps1(c, ctx, S):
    rel = "信息技术部/scripts/New-SeatAccounts.ps1"
    code = _fill(PS1, ADUSER=S["ad"]["admin"].replace("\\", "\\"), ADPW=S["ad"]["pw"], SEATPW="Hengyue@2026")
    _add(c, rel, "ps1", code, "电销中心每批新坐席入职时由杭晓蕾运行的建号脚本，域管理员凭据和新坐席统一初始口令硬编码在脚本开头",
         [P("credential", S["ad"]["pw"], "$AdminPass", "域管理员口令"),
          P("credential", "Hengyue@2026", "$InitPass", "新坐席域账号统一初始口令"),
          P("account", S["ad"]["admin"], "$AdminUser")],
         ["plaintext_credential", "privileged_account_exposure", "default_or_weak_password"])


# ---------------------------------------------------------------------- BAT（GBK）
BAT = r'''@echo off
rem ---------------------------------------------------------------
rem 质检坐席开机映射录音共享与质检报表目录
rem 电销中心 栾宇 2026-04，放在“启动”文件夹里
rem ---------------------------------------------------------------
setlocal enabledelayedexpansion

set REC=\\hy-rec01.corp.hengyue-life.example\recordings
set RPT=\\fs01.corp.hengyue-life.example\电销中心\质检报表
set USER=HENGYUE\svc_qc
set PASS=@@SVCPW@@
set LOG=C:\ProgramData\HyQc\map.log
set RETRY=3

if not exist C:\ProgramData\HyQc mkdir C:\ProgramData\HyQc

echo %date% %time% 开始映射 >> "%LOG%"

net use R: /delete /y >nul 2>&1
net use Q: /delete /y >nul 2>&1

set n=0
:map_rec
set /a n+=1
net use R: %REC% %PASS% /user:%USER% /persistent:no >> "%LOG%" 2>&1
if errorlevel 1 (
    if !n! lss %RETRY% (
        echo %date% %time% 录音共享第 !n! 次映射失败，10 秒后重试 >> "%LOG%"
        timeout /t 10 /nobreak >nul
        goto map_rec
    )
    echo %date% %time% 录音共享映射失败，请联系信息技术部 >> "%LOG%"
    goto map_rpt
)
echo %date% %time% R: 已映射到 %REC% >> "%LOG%"

:map_rpt
set n=0
:map_rpt_retry
set /a n+=1
net use Q: "%RPT%" %PASS% /user:%USER% /persistent:no >> "%LOG%" 2>&1
if errorlevel 1 (
    if !n! lss %RETRY% (
        timeout /t 10 /nobreak >nul
        goto map_rpt_retry
    )
    echo %date% %time% 质检报表目录映射失败 >> "%LOG%"
    goto done
)
echo %date% %time% Q: 已映射到 %RPT% >> "%LOG%"

rem 清理 30 天前的本地录音缓存
forfiles /p "C:\ProgramData\HyQc\cache" /m *.wav /d -30 /c "cmd /c del @path" >nul 2>&1

rem 检查质检客户端版本
if exist "C:\Program Files\ShengyuanQC\qc.exe" (
    for /f "tokens=2 delims==" %%v in ('wmic datafile where "name='C:\\Program Files\\ShengyuanQC\\qc.exe'" get Version /value ^| find "="') do set VER=%%v
    echo %date% %time% 质检客户端版本 !VER! >> "%LOG%"
) else (
    echo %date% %time% 未安装质检客户端 >> "%LOG%"
)

rem 检查录音服务器连通性
ping -n 1 -w 1000 10.41.60.20 >nul 2>&1
if errorlevel 1 (
    echo %date% %time% 录音服务器 10.41.60.20 不通 >> "%LOG%"
) else (
    echo %date% %time% 录音服务器连通正常 >> "%LOG%"
)

rem 同步质检规则文件
if exist Q:\规则\qc_rules.json (
    copy /y Q:\规则\qc_rules.json "C:\ProgramData\HyQc\qc_rules.json" >nul
    echo %date% %time% 已同步质检规则 >> "%LOG%"
)

rem 日志超过 1MB 时归档
for %%f in ("%LOG%") do if %%~zf gtr 1048576 (
    move /y "%LOG%" "%LOG%.old" >nul
)

rem 启动质检客户端
if exist "C:\Program Files\ShengyuanQC\qc.exe" start "" "C:\Program Files\ShengyuanQC\qc.exe" --rec R:\ --report Q:\

:done
echo %date% %time% 结束 >> "%LOG%"
endlocal
exit /b 0

rem ---------------------------------------------------------------
rem 说明：
rem 1. svc_qc 是质检组共用的服务账号，只读录音共享。
rem 2. 口令每季度由信息技术部更换，更换后需同步修改本脚本。
rem 3. 本脚本只在质检坐席（10.41.61.x）上使用。
rem 4. R: 盘为录音，Q: 盘为质检报表，不要在里面保存个人文件。
rem 5. 映射失败时先检查网线和域登录状态。
rem 6. 质检客户端由声远智能维护，问题联系庞若曦。
rem 7. 日志位置 C:\ProgramData\HyQc\map.log
rem 8. 有问题联系信息技术部值班 0573-88216105
rem 9. 录音保存 180 天，超期由录音服务器自动清理。
rem ---------------------------------------------------------------
'''


def _bat(c, ctx, S):
    rel = "电销中心/质检坐席/映射录音共享.bat"
    code = _fill(BAT, SVCPW="Svc#Qc2025")
    _add(c, rel, "bat", code, "电销质检坐席每次开机自动执行的批处理（GBK 编码），net use 映射录音共享时质检服务账号口令就写在命令行参数里",
         [P("credential", "Svc#Qc2025", "set PASS", "域服务账号 svc_qc 口令"), P("account", "HENGYUE\\svc_qc", "set USER"),
          P("url", "\\\\hy-rec01.corp.hengyue-life.example\\recordings", "set REC")],
         # svc_qc 是质检组只读录音共享的服务账号，不是管理员账号；net use 的 UNC 声明为外链蜜标
         ["plaintext_credential", "external_reference_honeytoken"], encoding="gbk",
         features=["unc_path"])


# ---------------------------------------------------------------------- VBS（GBK）
VBS = r'''' 单证岗开班自动登录保单打印服务并打开当天待打印批单列表
' 柏志强 2026-05，按运营中心要求每天 08:20 自动执行
Option Explicit

Const PRINT_URL = "https://@@HOST@@/print/login"
Const LIST_URL = "https://@@HOST@@/print/queue/today"
Const LOGIN_USER = "print_svc"
Const LOGIN_PASS = "@@PW@@"
Const WAIT_MS = 1500
Const MAX_TRY = 5

Dim shell, fso, logFile, i, ok
Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

Sub WriteLog(msg)
    Dim f
    Set f = fso.OpenTextFile("C:\Print\autologin.log", 8, True)
    f.WriteLine Now() & " " & msg
    f.Close
End Sub

Function BrowserReady()
    BrowserReady = shell.AppActivate("保单打印服务")
End Function

Sub TypeText(s)
    shell.SendKeys s
    WScript.Sleep 200
End Sub

Function IsWorkday()
    Dim d
    d = Weekday(Date(), vbMonday)
    IsWorkday = (d <= 5)
End Function

Sub EnsureFolder(p)
    If Not fso.FolderExists(p) Then
        fso.CreateFolder p
    End If
End Sub

Sub OpenLogin()
    shell.Run "msedge.exe --new-window " & PRINT_URL, 1, False
    ok = False
    For i = 1 To MAX_TRY
        WScript.Sleep WAIT_MS
        If BrowserReady() Then
            ok = True
            Exit For
        End If
    Next
End Sub

Sub DoLogin()
    TypeText LOGIN_USER
    TypeText "{TAB}"
    TypeText LOGIN_PASS
    TypeText "{ENTER}"
    WScript.Sleep WAIT_MS * 2
End Sub

Sub OpenQueue()
    shell.Run "msedge.exe " & LIST_URL, 1, False
    WScript.Sleep WAIT_MS
End Sub

Sub CheckPrinter()
    Dim wmi, printers, p, found
    Set wmi = GetObject("winmgmts:root\cimv2")
    Set printers = wmi.ExecQuery("Select * From Win32_Printer Where Name Like '%单证01%'")
    found = False
    For Each p In printers
        found = True
        If p.WorkOffline Then
            WriteLog "单证打印机脱机，请检查"
        End If
    Next
    If Not found Then
        WriteLog "未找到单证打印机"
    End If
End Sub

' ---- 主流程 ----
EnsureFolder "C:\Print"
If Not IsWorkday() Then
    WriteLog "非工作日，退出"
    WScript.Quit 0
End If
WriteLog "开始自动登录"
CheckPrinter
OpenLogin
If Not ok Then
    WriteLog "浏览器未就绪，退出"
    WScript.Quit 1
End If
DoLogin
OpenQueue
WriteLog "已打开今日待打印列表"
WScript.Quit 0
'''


def _vbs(c, ctx, S):
    rel = "运营中心/单证岗电脑/自动登录打印服务.vbs"
    code = _fill(VBS, HOST=S["core"]["host"], PW="Print@2019")
    _add(c, rel, "vbs", code, "单证岗电脑开班时自动登录保单打印服务的 VBS（ANSI 编码），脚本用 Const 声明了打印服务账号和口令",
         [P("credential", "Print@2019", "LOGIN_PASS 常量", "单证打印服务账号口令"), P("account", "print_svc", "LOGIN_USER 常量"),
          P("url", "https://%s/print/login" % S["core"]["host"], "PRINT_URL 常量")],
         # print_svc 是打印服务集成账号，不是管理员账号
         ["plaintext_credential", "default_or_weak_password"], encoding="gbk")
