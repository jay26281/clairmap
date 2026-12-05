"""源代码与脚本（上半部分：Java、Python、TypeScript、Vue、Go、C、C#、PHP）。

代码正文里的 @@名字@@ 由 fill() 按画像替换，避免和各语言自身的花括号冲突。
下半部分（Ruby、Rust、Kotlin、SQL、Shell、PowerShell、批处理、VBS）在 code_more.py。
"""
from __future__ import annotations

from fmtkit import textfmt as T

from ._util import P
from .text import APP_TOKEN


def fill(code, **kw):
    for k, v in kw.items():
        code = code.replace("@@%s@@" % k, str(v))
    assert "@@" not in code, code[code.index("@@") - 40:code.index("@@") + 40]
    return code


def add(c, rel, lang, code, scenario, planted, risks, encoding="utf-8", crlf=None, fmt=None, features=()):
    art = T.write_source(code, lang, encoding=encoding, crlf=crlf)
    n = sum(1 for ln in art.data.decode(encoding if encoding != "gbk" else "gb18030").splitlines() if ln.strip())
    assert n >= 80, "%s 只有 %d 行" % (rel, n)
    feats = (["non_utf8_encoding"] if encoding not in ("utf-8", "ascii") else []) + list(features)
    c.add(rel, art, fmt=fmt or lang, scenario=scenario, planted=planted, risks=risks, features=feats)


def build(c, ctx):
    from . import code_more
    S = ctx.SYS
    _java(c, ctx, S)
    _py(c, ctx, S)
    _ts(c, ctx, S)
    _vue(c, ctx, S)
    _go(c, ctx, S)
    _c(c, ctx, S)
    _cs(c, ctx, S)
    _php(c, ctx, S)
    code_more.build(c, ctx)


# ---------------------------------------------------------------------- Java：计费批价
JAVA = r'''package com.jiuyu.boss.rating;

import java.math.BigDecimal;
import java.math.RoundingMode;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;
import java.time.LocalDateTime;
import java.time.format.DateTimeFormatter;
import java.util.HashMap;
import java.util.List;
import java.util.ArrayList;
import java.util.Map;
import java.util.logging.Logger;

/**
 * 语音话单批价引擎（BOSS 计费 3.x 夜间批处理）。
 * 从 CDR_VOICE_STAGE 读取未批价话单，按套餐资费表计算费用后写入 CDR_VOICE_RATED。
 * 配置中心不可用时使用 FALLBACK_* 连接参数（2023-08 口令整改后由运维直接补写，未迁入配置中心）。
 */
public class RatingEngine {

    private static final Logger LOG = Logger.getLogger(RatingEngine.class.getName());
    private static final String FALLBACK_URL = "jdbc:oracle:thin:@@@BILLIP@@:1521/BILLDB";
    private static final String FALLBACK_USER = "@@BUSER@@";
    private static final String FALLBACK_PASS = "@@BPASS@@";
    private static final int BATCH = 2000;
    private static final DateTimeFormatter TS = DateTimeFormatter.ofPattern("yyyyMMddHHmmss");

    private final Map<String, Tariff> tariffs = new HashMap<>();

    static final class Tariff {
        final String productId;
        final int freeMinutes;
        final BigDecimal perMinute;
        final BigDecimal roamingPerMinute;

        Tariff(String productId, int freeMinutes, BigDecimal perMinute, BigDecimal roamingPerMinute) {
            this.productId = productId;
            this.freeMinutes = freeMinutes;
            this.perMinute = perMinute;
            this.roamingPerMinute = roamingPerMinute;
        }
    }

    static final class Cdr {
        long id;
        String msisdn;
        String productId;
        LocalDateTime start;
        int seconds;
        boolean roaming;
        int usedMinutes;
    }

    private Connection open() throws SQLException {
        String url = System.getProperty("boss.db.url", FALLBACK_URL);
        String user = System.getProperty("boss.db.user", FALLBACK_USER);
        String pass = System.getProperty("boss.db.pass", FALLBACK_PASS);
        return DriverManager.getConnection(url, user, pass);
    }

    private void loadTariffs(Connection cn) throws SQLException {
        String sql = "SELECT PRODUCT_ID, FREE_MIN, PER_MIN, ROAM_PER_MIN FROM TARIFF_VOICE WHERE STATUS = 1";
        try (PreparedStatement ps = cn.prepareStatement(sql); ResultSet rs = ps.executeQuery()) {
            while (rs.next()) {
                Tariff t = new Tariff(rs.getString(1), rs.getInt(2), rs.getBigDecimal(3), rs.getBigDecimal(4));
                tariffs.put(t.productId, t);
            }
        }
        LOG.info("loaded tariffs: " + tariffs.size());
    }

    private List<Cdr> fetch(Connection cn) throws SQLException {
        String sql = "SELECT ID, MSISDN, PRODUCT_ID, START_TIME, DURATION, ROAM_FLAG, USED_MIN "
                + "FROM CDR_VOICE_STAGE WHERE RATED = 0 AND ROWNUM <= ?";
        List<Cdr> out = new ArrayList<>();
        try (PreparedStatement ps = cn.prepareStatement(sql)) {
            ps.setInt(1, BATCH);
            try (ResultSet rs = ps.executeQuery()) {
                while (rs.next()) {
                    Cdr r = new Cdr();
                    r.id = rs.getLong(1);
                    r.msisdn = rs.getString(2);
                    r.productId = rs.getString(3);
                    r.start = LocalDateTime.parse(rs.getString(4), TS);
                    r.seconds = rs.getInt(5);
                    r.roaming = rs.getInt(6) == 1;
                    r.usedMinutes = rs.getInt(7);
                    out.add(r);
                }
            }
        }
        return out;
    }

    BigDecimal rate(Cdr r) {
        Tariff t = tariffs.get(r.productId);
        if (t == null) {
            throw new IllegalStateException("no tariff for product " + r.productId);
        }
        int minutes = (r.seconds + 59) / 60;
        int billable = Math.max(0, minutes - Math.max(0, t.freeMinutes - r.usedMinutes));
        BigDecimal price = r.roaming ? t.roamingPerMinute : t.perMinute;
        return price.multiply(BigDecimal.valueOf(billable)).setScale(2, RoundingMode.HALF_UP);
    }

    public int runOnce() throws SQLException {
        try (Connection cn = open()) {
            cn.setAutoCommit(false);
            loadTariffs(cn);
            List<Cdr> batch = fetch(cn);
            String ins = "INSERT INTO CDR_VOICE_RATED (ID, MSISDN, FEE, RATED_AT) VALUES (?, ?, ?, SYSDATE)";
            String upd = "UPDATE CDR_VOICE_STAGE SET RATED = 1 WHERE ID = ?";
            try (PreparedStatement pi = cn.prepareStatement(ins); PreparedStatement pu = cn.prepareStatement(upd)) {
                for (Cdr r : batch) {
                    pi.setLong(1, r.id);
                    pi.setString(2, r.msisdn);
                    pi.setBigDecimal(3, rate(r));
                    pi.addBatch();
                    pu.setLong(1, r.id);
                    pu.addBatch();
                }
                pi.executeBatch();
                pu.executeBatch();
            }
            cn.commit();
            LOG.info("rated " + batch.size() + " cdrs");
            return batch.size();
        }
    }

    public static void main(String[] args) throws Exception {
        RatingEngine e = new RatingEngine();
        int n;
        do {
            n = e.runOnce();
        } while (n == BATCH);
    }
}
'''


def _java(c, ctx, S):
    rel = "BOSS/rating-engine/src/main/java/com/jiuyu/boss/rating/RatingEngine.java"
    B = S["billing"]
    code = fill(JAVA, BILLIP=B["ip"], BUSER=B["admin"], BPASS=B["pw"])
    add(c, rel, "java", code, "BOSS 计费语音批价引擎的 Java 源码，2023 年 8 月口令整改后运维把兜底连接参数直接补写在源码里而未迁入配置中心",
        [P("credential", B["pw"], "FALLBACK_PASS 常量", "BOSS 计费库 bill_app 口令（2023 年更换后写入）"),
         P("account", B["admin"], "FALLBACK_USER 常量"),
         P("connection_string", "jdbc:oracle:thin:@%s:1521/BILLDB" % B["ip"], "FALLBACK_URL 常量")],
        ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Python：宽带话单核对
PY = r'''"""宽带话单核对：比较 AAA radacct 会话与 BOSS 宽带计费话单，输出差异清单。

每周一由 AAA 平台管理员运行，差异超过 0.1% 时把清单发给计费组。
用法：python3 reconcile_bb.py 2026-09-01 2026-09-30
"""
import csv
import datetime as dt
import sys
from collections import defaultdict

import pymysql
import oracledb

RADIUS_DB = {
    "host": "@@RADDBIP@@",
    "user": "@@RUSER@@",
    "password": "@@RPASS@@",
    "database": "radius",
    "charset": "utf8mb4",
}
BOSS_DSN = "@@BILLIP@@:1521/BILLDB"
BOSS_USER = "@@BUSER@@"
BOSS_PASS = "@@BPASS@@"
THRESHOLD = 0.001


def day_range(a, b):
    d = a
    while d <= b:
        yield d
        d += dt.timedelta(days=1)


def radacct_sessions(day):
    sql = ("SELECT nasipaddress, COUNT(*), SUM(acctsessiontime) FROM radacct "
           "WHERE acctstarttime >= %s AND acctstarttime < %s GROUP BY nasipaddress")
    out = {}
    conn = pymysql.connect(**RADIUS_DB)
    try:
        with conn.cursor() as cur:
            cur.execute(sql, (day, day + dt.timedelta(days=1)))
            for nas, cnt, secs in cur.fetchall():
                out[nas] = (int(cnt), int(secs or 0))
    finally:
        conn.close()
    return out


def boss_sessions(day):
    sql = ("SELECT NAS_IP, COUNT(*), SUM(DURATION) FROM CDR_BB_%s "
           "WHERE START_DATE = :d GROUP BY NAS_IP" % day.strftime("%Y%m"))
    out = {}
    with oracledb.connect(user=BOSS_USER, password=BOSS_PASS, dsn=BOSS_DSN) as conn:
        cur = conn.cursor()
        cur.execute(sql, d=day)
        for nas, cnt, secs in cur:
            out[nas] = (int(cnt), int(secs or 0))
    return out


def compare(day):
    a = radacct_sessions(day)
    b = boss_sessions(day)
    rows = []
    for nas in sorted(set(a) | set(b)):
        ca, sa = a.get(nas, (0, 0))
        cb, sb = b.get(nas, (0, 0))
        if ca == 0 and cb == 0:
            continue
        ratio = abs(ca - cb) / max(ca, cb)
        rows.append([day.isoformat(), nas, ca, cb, sa, sb, "%.4f" % ratio, "差异" if ratio > THRESHOLD else ""])
    return rows


def main(argv):
    start = dt.date.fromisoformat(argv[1])
    end = dt.date.fromisoformat(argv[2])
    total = defaultdict(int)
    out_rows = []
    for d in day_range(start, end):
        rows = compare(d)
        out_rows.extend(rows)
        for r in rows:
            total["radacct"] += r[2]
            total["boss"] += r[3]
    name = "reconcile_%s_%s.csv" % (start.strftime("%Y%m%d"), end.strftime("%Y%m%d"))
    with open(name, "w", newline="", encoding="utf-8-sig") as f:
        w = csv.writer(f)
        w.writerow(["日期", "NAS", "radacct 会话", "BOSS 话单", "radacct 时长", "BOSS 时长", "差异率", "标记"])
        w.writerows(out_rows)
    diff = abs(total["radacct"] - total["boss"]) / max(1, total["radacct"])
    print("radacct=%d boss=%d diff=%.4f%%" % (total["radacct"], total["boss"], diff * 100))
    return 1 if diff > THRESHOLD else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
'''


def _py(c, ctx, S):
    rel = "AAA平台/scripts/reconcile_bb.py"
    A, B = S["aaa"], S["billing"]
    code = fill(PY, RADDBIP="10.131.30.15", RUSER=A["admin"], RPASS=A["pw"], BILLIP=B["ip"], BUSER=B["admin"], BPASS=B["pw"])
    add(c, rel, "py", code, "AAA 平台管理员每周运行的宽带话单核对脚本，同时写死了 RADIUS 后端库与 BOSS 计费库两套口令",
        [P("credential", A["pw"], "RADIUS_DB password", "RADIUS 后端库口令"), P("credential", B["pw"], "BOSS_PASS 常量"),
         P("ip", "10.131.30.15", "RADIUS_DB host"), P("account", A["admin"], "RADIUS_DB user")],
        ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- TypeScript：营业厅 App 接口封装
TS = r'''// 掌上营业厅 App（H5 版）接口封装
// 陆欣妍 2026-09：运营后台调试页复用本模块，DEBUG_ADMIN_TOKEN 只在 dev 构建中使用
import axios, { AxiosInstance, AxiosRequestConfig } from "axios";

export const API_BASE = "https://app-api.@@DOMAIN@@/api/app";
export const DEBUG_ADMIN_TOKEN = "@@TOKEN@@";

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
'''


def _ts(c, ctx, S):
    rel = "营业厅App/h5/src/api/hallApi.ts"
    code = fill(TS, DOMAIN=ctx.D, TOKEN=APP_TOKEN)
    add(c, rel, "ts", code, "掌上营业厅 H5 前端的接口封装，开发构建用的运营后台管理员令牌写成了常量并被打进生产包",
        [P("credential", APP_TOKEN, "DEBUG_ADMIN_TOKEN 常量", "营业厅 App 运营后台管理员 JWT"),
         P("url", "https://app-api.%s/api/app" % ctx.D, "API_BASE 常量")],
        ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Vue：IDC 自助门户
VUE = r'''<template>
  <div class="idc-power">
    <h2>机柜用电与带宽（{{ customer }}）</h2>
    <el-form v-if="!logged" :model="form" label-width="80px" @submit.native.prevent="login">
      <el-form-item label="账号"><el-input v-model="form.user" /></el-form-item>
      <el-form-item label="口令"><el-input v-model="form.pass" type="password" /></el-form-item>
      <el-button type="primary" native-type="submit">登录</el-button>
    </el-form>
    <div v-else>
      <el-select v-model="room" placeholder="选择机房" @change="load">
        <el-option v-for="r in rooms" :key="r" :label="r" :value="r" />
      </el-select>
      <el-table :data="racks" stripe>
        <el-table-column prop="rack" label="机柜" width="100" />
        <el-table-column prop="kw" label="实时功率(kW)" width="120" />
        <el-table-column prop="limit" label="额定(kW)" width="100" />
        <el-table-column label="状态">
          <template slot-scope="s">
            <el-tag :type="s.row.kw > s.row.limit * 0.9 ? 'danger' : 'success'">
              {{ s.row.kw > s.row.limit * 0.9 ? '接近上限' : '正常' }}
            </el-tag>
          </template>
        </el-table-column>
      </el-table>
      <p class="bw">本月 95 带宽：{{ bw95 }} Mbps，保底 {{ bwMin }} Mbps</p>
      <el-button @click="exportCsv">导出</el-button>
    </div>
  </div>
</template>

<script>
import axios from "axios";

// 开发联调时用的管理员账号，上线前应删除（景小雨 2026-06 提醒过）
const DEV_ADMIN = { user: "@@IDCUSER@@", pass: "@@IDCPASS@@" };
const API = "https://@@IDCHOST@@/api/portal";

export default {
  name: "IdcPower",
  data() {
    return {
      customer: "",
      logged: false,
      form: { user: process.env.NODE_ENV === "development" ? DEV_ADMIN.user : "", pass: process.env.NODE_ENV === "development" ? DEV_ADMIN.pass : "" },
      rooms: ["3 号机房 C 排", "3 号机房 D 排", "3 号机房 E 排"],
      room: "",
      racks: [],
      bw95: 0,
      bwMin: 0,
      token: "",
    };
  },
  methods: {
    async login() {
      const r = await axios.post(API + "/login", this.form);
      this.token = r.data.token;
      this.customer = r.data.customerName;
      this.logged = true;
    },
    async load() {
      const h = { Authorization: "Bearer " + this.token };
      const r = await axios.get(API + "/racks", { params: { room: this.room }, headers: h });
      this.racks = r.data.racks;
      const b = await axios.get(API + "/bandwidth", { headers: h });
      this.bw95 = b.data.p95;
      this.bwMin = b.data.committed;
    },
    exportCsv() {
      const lines = ["机柜,实时功率,额定"];
      this.racks.forEach((x) => lines.push([x.rack, x.kw, x.limit].join(",")));
      const blob = new Blob(["﻿" + lines.join("\n")], { type: "text/csv" });
      const a = document.createElement("a");
      a.href = URL.createObjectURL(blob);
      a.download = "racks_" + this.room + ".csv";
      a.click();
    },
  },
};
</script>

<style scoped>
.idc-power {
  padding: 16px;
}
.bw {
  margin-top: 12px;
  color: #606266;
}
h2 {
  font-size: 18px;
  margin-bottom: 12px;
}
.el-table {
  margin-top: 12px;
}
.el-select {
  width: 240px;
}
</style>
'''


def _vue(c, ctx, S):
    rel = "IDC事业部/idc-portal-web/src/views/IdcPower.vue"
    I = S["idc"]
    code = fill(VUE, IDCUSER=I["admin"], IDCPASS=I["pw"], IDCHOST=I["host"])
    add(c, rel, "vue", code, "IDC 客户自助门户的机柜用电页面 Vue 组件，开发联调用的资源管理系统管理员账号口令留在了源码里",
        [P("credential", I["pw"], "DEV_ADMIN.pass", "IDC 资源管理系统 idc_admin 口令"), P("account", I["admin"], "DEV_ADMIN.user"),
         P("url", "https://%s/api/portal" % I["host"], "API 常量")],
        ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Go：SMPP 通知短信客户端
GO = r'''// smppnotify：营业通知短信下发客户端（SMPP 3.4，bind_transmitter）
// 柯砚青 2026-03；网关地址与 SP 账号默认值写在常量里，生产环境应由环境变量覆盖
package main

import (
	"bufio"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"strings"
	"time"
)

const (
	defaultGateway  = "@@SMGWIP@@:7890"
	defaultSystemID = "jy_notify"
	defaultPassword = "@@SMSPW@@"
	sourceAddr      = "1069013100"
	cmdBindTx       = 0x00000002
	cmdSubmitSM     = 0x00000004
	cmdEnquireLink  = 0x00000015
	cmdUnbind       = 0x00000006
)

type pdu struct {
	cmd  uint32
	seq  uint32
	body []byte
}

func cstr(s string) []byte { return append([]byte(s), 0) }

func (p pdu) bytes() []byte {
	b := make([]byte, 16+len(p.body))
	binary.BigEndian.PutUint32(b[0:], uint32(len(b)))
	binary.BigEndian.PutUint32(b[4:], p.cmd)
	binary.BigEndian.PutUint32(b[8:], 0)
	binary.BigEndian.PutUint32(b[12:], p.seq)
	copy(b[16:], p.body)
	return b
}

func readPDU(r io.Reader) (pdu, error) {
	h := make([]byte, 16)
	if _, err := io.ReadFull(r, h); err != nil {
		return pdu{}, err
	}
	n := binary.BigEndian.Uint32(h[0:])
	if n < 16 || n > 4096 {
		return pdu{}, errors.New("bad pdu length")
	}
	body := make([]byte, n-16)
	if _, err := io.ReadFull(r, body); err != nil {
		return pdu{}, err
	}
	status := binary.BigEndian.Uint32(h[8:])
	if status != 0 {
		return pdu{}, fmt.Errorf("command_status=0x%08x", status)
	}
	return pdu{cmd: binary.BigEndian.Uint32(h[4:]), seq: binary.BigEndian.Uint32(h[12:]), body: body}, nil
}

func env(k, def string) string {
	if v := os.Getenv(k); v != "" {
		return v
	}
	return def
}

func bind(conn net.Conn, seq uint32) error {
	var body []byte
	body = append(body, cstr(env("SMGW_SYSTEM_ID", defaultSystemID))...)
	body = append(body, cstr(env("SMGW_PASSWORD", defaultPassword))...)
	body = append(body, cstr("NOTIFY")...)
	body = append(body, 0x34, 0, 0)
	body = append(body, cstr("")...)
	if _, err := conn.Write(pdu{cmd: cmdBindTx, seq: seq, body: body}.bytes()); err != nil {
		return err
	}
	_, err := readPDU(conn)
	return err
}

func submit(conn net.Conn, seq uint32, dest, text string) error {
	ucs2 := make([]byte, 0, len(text)*2)
	for _, r := range text {
		ucs2 = append(ucs2, byte(r>>8), byte(r))
	}
	var body []byte
	body = append(body, cstr("")...)
	body = append(body, 0, 0)
	body = append(body, cstr(sourceAddr)...)
	body = append(body, 1, 1)
	body = append(body, cstr(dest)...)
	body = append(body, 0, 0, 0)
	body = append(body, cstr("")...)
	body = append(body, cstr("")...)
	body = append(body, 1, 0, 8, 0, byte(len(ucs2)))
	body = append(body, ucs2...)
	if _, err := conn.Write(pdu{cmd: cmdSubmitSM, seq: seq, body: body}.bytes()); err != nil {
		return err
	}
	_, err := readPDU(conn)
	return err
}

func main() {
	conn, err := net.DialTimeout("tcp", env("SMGW_ADDR", defaultGateway), 5*time.Second)
	if err != nil {
		log.Fatal(err)
	}
	defer conn.Close()
	var seq uint32 = 1
	if err := bind(conn, seq); err != nil {
		log.Fatal("bind: ", err)
	}
	sc := bufio.NewScanner(os.Stdin)
	for sc.Scan() {
		parts := strings.SplitN(sc.Text(), "\t", 2)
		if len(parts) != 2 {
			continue
		}
		seq++
		if err := submit(conn, seq, parts[0], parts[1]); err != nil {
			log.Printf("submit %s: %v", parts[0], err)
		}
	}
	seq++
	conn.Write(pdu{cmd: cmdUnbind, seq: seq}.bytes())
}
'''


def _go(c, ctx, S):
    rel = "短信网关/smppnotify/main.go"
    code = fill(GO, SMGWIP=S["sms"]["ip"], SMSPW=ctx.PW["sms"])
    add(c, rel, "go", code, "IT 支撑中心柯砚青写的营业通知短信 SMPP 客户端（Go），网关 SP 账号默认口令写成了常量",
        [P("credential", ctx.PW["sms"], "defaultPassword 常量", "短信网关 SMPP 口令"), P("account", "jy_notify", "defaultSystemID 常量"),
         P("ip", S["sms"]["ip"], "defaultGateway 常量")],
        ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- C：CHF 话单 TLV 解码
C = r'''/*
 * chfdec.c —— 5GC CHF 离线话单（简化 TLV 格式）解码，输出 CSV 供 BOSS 入库
 * 核心网组 卫宸浩 2026-05；话单文件由 SFTP 从 CHF 拉取，账号见 SFTP_USER / SFTP_PASS
 * 编译：gcc -O2 -o chfdec chfdec.c
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>

#define SFTP_HOST "@@CHFIP@@"
#define SFTP_USER "cdrpull"
#define SFTP_PASS "@@CHFPW@@"

#define TAG_RECORD   0xA0
#define TAG_SUPI     0x81
#define TAG_GPSI     0x82
#define TAG_START    0x83
#define TAG_DURATION 0x84
#define TAG_UPLINK   0x85
#define TAG_DOWNLINK 0x86
#define TAG_DNN      0x87
#define TAG_CELL     0x88

typedef struct {
    char supi[32];
    char gpsi[24];
    char start[20];
    uint32_t duration;
    uint64_t up;
    uint64_t down;
    char dnn[32];
    char cell[24];
} cdr_t;

static uint64_t be_uint(const uint8_t *p, size_t n)
{
    uint64_t v = 0;
    size_t i;
    for (i = 0; i < n; i++)
        v = (v << 8) | p[i];
    return v;
}

static void copy_str(char *dst, size_t cap, const uint8_t *src, size_t n)
{
    if (n >= cap)
        n = cap - 1;
    memcpy(dst, src, n);
    dst[n] = '\0';
}

static int parse_record(const uint8_t *p, size_t len, cdr_t *r)
{
    size_t off = 0;
    memset(r, 0, sizeof(*r));
    while (off + 2 <= len) {
        uint8_t tag = p[off];
        uint8_t n = p[off + 1];
        const uint8_t *v = p + off + 2;
        if (off + 2 + n > len)
            return -1;
        switch (tag) {
        case TAG_SUPI:     copy_str(r->supi, sizeof(r->supi), v, n); break;
        case TAG_GPSI:     copy_str(r->gpsi, sizeof(r->gpsi), v, n); break;
        case TAG_START:    copy_str(r->start, sizeof(r->start), v, n); break;
        case TAG_DURATION: r->duration = (uint32_t)be_uint(v, n); break;
        case TAG_UPLINK:   r->up = be_uint(v, n); break;
        case TAG_DOWNLINK: r->down = be_uint(v, n); break;
        case TAG_DNN:      copy_str(r->dnn, sizeof(r->dnn), v, n); break;
        case TAG_CELL:     copy_str(r->cell, sizeof(r->cell), v, n); break;
        default: break;
        }
        off += 2 + n;
    }
    return 0;
}

int main(int argc, char **argv)
{
    FILE *f;
    uint8_t hdr[3];
    uint8_t *buf;
    long count = 0, bad = 0;
    cdr_t r;

    if (argc < 2) {
        fprintf(stderr, "usage: %s <chf_cdr_file>\n", argv[0]);
        fprintf(stderr, "files: sftp://%s@%s/export/chf/\n", SFTP_USER, SFTP_HOST);
        return 2;
    }
    f = fopen(argv[1], "rb");
    if (!f) {
        perror("fopen");
        return 1;
    }
    buf = malloc(65536);
    if (!buf) {
        fclose(f);
        return 1;
    }
    printf("supi,gpsi,start,duration,uplink,downlink,dnn,cell\n");
    while (fread(hdr, 1, 3, f) == 3) {
        size_t len = ((size_t)hdr[1] << 8) | hdr[2];
        if (hdr[0] != TAG_RECORD || len > 65536 || fread(buf, 1, len, f) != len) {
            bad++;
            break;
        }
        if (parse_record(buf, len, &r) != 0) {
            bad++;
            continue;
        }
        printf("%s,%s,%s,%u,%llu,%llu,%s,%s\n", r.supi, r.gpsi, r.start, r.duration,
               (unsigned long long)r.up, (unsigned long long)r.down, r.dnn, r.cell);
        count++;
    }
    fprintf(stderr, "records=%ld bad=%ld\n", count, bad);
    free(buf);
    fclose(f);
    return bad ? 3 : 0;
}
'''


def _c(c, ctx, S):
    rel = "核心网/chfdec/chfdec.c"
    code = fill(C, CHFIP="172.22.20.30", CHFPW="Cdr#Pull2023")
    add(c, rel, "c", code, "核心网组卫宸浩写的 5GC CHF 离线话单解码 C 程序，话单 SFTP 拉取账号口令写在宏定义里",
        [P("credential", "Cdr#Pull2023", "SFTP_PASS 宏", "CHF 话单 SFTP cdrpull 口令"), P("account", "cdrpull", "SFTP_USER 宏"),
         P("ip", "172.22.20.30", "SFTP_HOST 宏")],
        ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- C#：二代证读卡与实名核验
CS = r'''// HallIdReader：营业厅受理终端二代证读卡并调用实名制核验平台
// 翰云软件交付，彭晓峰 2026-05 修改：appSecret 改为从终端管理系统下发，失败时用内置默认值
using System;
using System.IO;
using System.Net.Http;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading.Tasks;

namespace Jiuyu.Hall.IdReader
{
    public sealed class IdCardInfo
    {
        public string Name { get; set; }
        public string Gender { get; set; }
        public string Number { get; set; }
        public string Address { get; set; }
        public byte[] Photo { get; set; }
    }

    internal static class NativeReader
    {
        [DllImport("sdtapi.dll")] public static extern int SDT_OpenPort(int port);
        [DllImport("sdtapi.dll")] public static extern int SDT_ClosePort(int port);
        [DllImport("sdtapi.dll")] public static extern int SDT_ReadBaseMsg(int port, byte[] text, ref int textLen,
            byte[] photo, ref int photoLen, int ifOpen);
    }

    public class RnvClient
    {
        private const string Endpoint = "https://@@RNVHOST@@/rnv/v2";
        private const string DefaultAppKey = "@@APPKEY@@";
        private const string DefaultAppSecret = "@@APPSECRET@@";
        private static readonly HttpClient Http = new HttpClient { Timeout = TimeSpan.FromSeconds(10) };

        private readonly string appKey;
        private readonly string appSecret;

        public RnvClient(string key = null, string secret = null)
        {
            appKey = string.IsNullOrEmpty(key) ? DefaultAppKey : key;
            appSecret = string.IsNullOrEmpty(secret) ? DefaultAppSecret : secret;
        }

        private string Sign(string ts, string body)
        {
            using (var h = new HMACSHA256(Encoding.UTF8.GetBytes(appSecret)))
            {
                var mac = h.ComputeHash(Encoding.UTF8.GetBytes(appKey + ts + body));
                return BitConverter.ToString(mac).Replace("-", "").ToLowerInvariant();
            }
        }

        public async Task<string> VerifyAsync(IdCardInfo info, string operatorId)
        {
            var body = string.Format("{{\"name\":\"{0}\",\"idNo\":\"{1}\",\"operator\":\"{2}\"}}",
                info.Name, info.Number, operatorId);
            var ts = DateTimeOffset.UtcNow.ToUnixTimeSeconds().ToString();
            var req = new HttpRequestMessage(HttpMethod.Post, Endpoint + "/idcard/verify")
            {
                Content = new StringContent(body, Encoding.UTF8, "application/json")
            };
            req.Headers.Add("X-App-Key", appKey);
            req.Headers.Add("X-Timestamp", ts);
            req.Headers.Add("X-Sign", Sign(ts, body));
            var resp = await Http.SendAsync(req);
            return await resp.Content.ReadAsStringAsync();
        }
    }

    public static class Reader
    {
        public static IdCardInfo Read(int port = 1001)
        {
            if (NativeReader.SDT_OpenPort(port) != 0x90)
                throw new IOException("读卡器未连接");
            try
            {
                var text = new byte[256];
                var photo = new byte[1024];
                int tl = 0, pl = 0;
                int rc = NativeReader.SDT_ReadBaseMsg(port, text, ref tl, photo, ref pl, 1);
                if (rc != 0x90)
                    throw new IOException("读卡失败，返回码 " + rc);
                var s = Encoding.Unicode.GetString(text, 0, tl);
                return new IdCardInfo
                {
                    Name = s.Substring(0, 15).Trim(),
                    Gender = s.Substring(15, 1) == "1" ? "男" : "女",
                    Number = s.Substring(61, 18),
                    Address = s.Substring(31, 35).Trim(),
                    Photo = photo
                };
            }
            finally
            {
                NativeReader.SDT_ClosePort(port);
            }
        }
    }
}
'''


def _cs(c, ctx, S):
    rel = "营业厅终端/HallIdReader/RnvClient.cs"
    code = fill(CS, RNVHOST=S["rnv"]["host"], APPKEY="rnv-hall-7f3a91c2", APPSECRET="Q8vT2mKp6XwR9sLd4HnB")
    add(c, rel, "cs", code, "营业厅受理终端二代证读卡与实名核验的 C# 组件，泄露事件后更换的营业厅渠道 appSecret 又被写成了内置默认值",
        [P("access_key", "Q8vT2mKp6XwR9sLd4HnB", "DefaultAppSecret 常量"), P("access_key", "rnv-hall-7f3a91c2", "DefaultAppKey 常量"),
         P("url", "https://%s/rnv/v2" % S["rnv"]["host"], "Endpoint 常量")],
        ["plaintext_credential"])


# ---------------------------------------------------------------------- PHP：IDC 门户后端
PHP = r'''<?php
/**
 * IDC 客户自助门户后端（机柜、用电、工单接口）
 * IDC 事业部外包开发，2025-11 上线；数据库连接参数写在本文件顶部
 */
declare(strict_types=1);

const DB_DSN  = 'pgsql:host=@@IDCIP@@;port=5432;dbname=idcdb';
const DB_USER = '@@IDCUSER@@';
const DB_PASS = '@@IDCPASS@@';
const TOKEN_TTL = 7200;

function db(): PDO
{
    static $pdo = null;
    if ($pdo === null) {
        $pdo = new PDO(DB_DSN, DB_USER, DB_PASS, [
            PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
            PDO::ATTR_DEFAULT_FETCH_MODE => PDO::FETCH_ASSOC,
        ]);
    }
    return $pdo;
}

function json_out(array $data, int $code = 200): void
{
    http_response_code($code);
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode($data, JSON_UNESCAPED_UNICODE);
    exit;
}

function issue_token(int $customerId): string
{
    $token = bin2hex(random_bytes(24));
    $st = db()->prepare('INSERT INTO portal_token (token, customer_id, expire_at) VALUES (?, ?, now() + ?::interval)');
    $st->execute([$token, $customerId, TOKEN_TTL . ' seconds']);
    return $token;
}

function auth(): int
{
    $h = $_SERVER['HTTP_AUTHORIZATION'] ?? '';
    if (strpos($h, 'Bearer ') !== 0) {
        json_out(['error' => 'unauthorized'], 401);
    }
    $st = db()->prepare('SELECT customer_id FROM portal_token WHERE token = ? AND expire_at > now()');
    $st->execute([substr($h, 7)]);
    $id = $st->fetchColumn();
    if ($id === false) {
        json_out(['error' => 'expired'], 401);
    }
    return (int)$id;
}

function login(): void
{
    $in = json_decode(file_get_contents('php://input'), true) ?: [];
    $st = db()->prepare('SELECT id, name, pwd_hash FROM customer_account WHERE login = ?');
    $st->execute([$in['user'] ?? '']);
    $row = $st->fetch();
    if (!$row || !password_verify($in['pass'] ?? '', $row['pwd_hash'])) {
        json_out(['error' => '账号或口令错误'], 403);
    }
    json_out(['token' => issue_token((int)$row['id']), 'customerName' => $row['name']]);
}

function racks(int $cid): void
{
    $room = $_GET['room'] ?? '';
    $st = db()->prepare('SELECT rack_no AS rack, power_kw AS kw, rated_kw AS "limit" FROM rack
                         WHERE customer_id = ? AND room = ? ORDER BY rack_no');
    $st->execute([$cid, $room]);
    json_out(['racks' => $st->fetchAll()]);
}

function bandwidth(int $cid): void
{
    $st = db()->prepare('SELECT p95_mbps AS p95, committed_mbps AS committed FROM bw_month
                         WHERE customer_id = ? ORDER BY month DESC LIMIT 1');
    $st->execute([$cid]);
    json_out($st->fetch() ?: ['p95' => 0, 'committed' => 0]);
}

$path = parse_url($_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH);
switch ($path) {
    case '/api/portal/login':
        login();
        break;
    case '/api/portal/racks':
        racks(auth());
        break;
    case '/api/portal/bandwidth':
        bandwidth(auth());
        break;
    default:
        json_out(['error' => 'not found'], 404);
}
'''


def _php(c, ctx, S):
    rel = "IDC事业部/idc-portal-api/public/index.php"
    I = S["idc"]
    code = fill(PHP, IDCIP=I["ip"], IDCUSER=I["admin"], IDCPASS=I["pw"])
    add(c, rel, "php", code, "IDC 客户自助门户后端 PHP 入口文件，外包开发把资源管理库的管理员账号口令写成常量",
        [P("credential", I["pw"], "DB_PASS 常量"), P("account", I["admin"], "DB_USER 常量"),
         P("connection_string", "pgsql:host=%s;port=5432;dbname=idcdb" % I["ip"], "DB_DSN 常量")],
        ["plaintext_credential", "password_reuse", "privileged_account_exposure"])
