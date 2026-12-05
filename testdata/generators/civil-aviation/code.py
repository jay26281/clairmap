"""源代码与脚本：16 种语言各一份，均为穹翼航空自研或厂家交付的程序片段。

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
JAVA = r'''package com.qiongyi.pss.sync;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.time.LocalDate;
import java.util.ArrayList;
import java.util.Base64;
import java.util.List;
import java.util.logging.Logger;

/**
 * 从订座系统拉取次日航班的 PNR 变更，推送给地服保障系统做旅客数预估。
 * 每 15 分钟执行一次；配置中心不可用时使用下面的兜底账号（云衡航信联调时留下）。
 */
public class PnrSyncJob {

    private static final Logger LOG = Logger.getLogger(PnrSyncJob.class.getName());

    private static final String PSS_BASE = "https://@@PSSHOST@@/ndc/v1";
    private static final String FALLBACK_USER = "@@USER@@";
    private static final String FALLBACK_PASS = "@@PASS@@";
    private static final String GSS_ENDPOINT = "http://@@GSSIP@@:8090/gss/api/paxforecast";
    private static final int PAGE_SIZE = 200;

    static final class PnrChange {
        String recordLocator;
        String flightNo;
        String segment;
        int paxCount;
        String action;

        String toJson() {
            return "{\"pnr\":\"" + recordLocator + "\",\"flight\":\"" + flightNo + "\",\"seg\":\"" + segment
                    + "\",\"pax\":" + paxCount + ",\"action\":\"" + action + "\"}";
        }
    }

    private final String user;
    private final String pass;

    public PnrSyncJob(String user, String pass) {
        this.user = user == null ? FALLBACK_USER : user;
        this.pass = pass == null ? FALLBACK_PASS : pass;
    }

    private String authHeader() {
        String raw = user + ":" + pass;
        return "Basic " + Base64.getEncoder().encodeToString(raw.getBytes(StandardCharsets.UTF_8));
    }

    List<PnrChange> fetchChanges(LocalDate date, int page) throws IOException {
        URL url = new URL(PSS_BASE + "/pnr/changes?date=" + date + "&page=" + page + "&size=" + PAGE_SIZE);
        HttpURLConnection conn = (HttpURLConnection) url.openConnection();
        conn.setRequestProperty("Authorization", authHeader());
        conn.setConnectTimeout(5000);
        conn.setReadTimeout(15000);
        List<PnrChange> out = new ArrayList<>();
        try (BufferedReader br = new BufferedReader(new InputStreamReader(conn.getInputStream(), StandardCharsets.UTF_8))) {
            String line;
            while ((line = br.readLine()) != null) {
                String[] f = line.split("\\|");
                if (f.length < 5) {
                    continue;
                }
                PnrChange ch = new PnrChange();
                ch.recordLocator = f[0];
                ch.flightNo = f[1];
                ch.segment = f[2];
                ch.paxCount = Integer.parseInt(f[3]);
                ch.action = f[4];
                out.add(ch);
            }
        } finally {
            conn.disconnect();
        }
        return out;
    }

    void pushForecast(List<PnrChange> changes) throws IOException {
        StringBuilder sb = new StringBuilder("[");
        for (int i = 0; i < changes.size(); i++) {
            if (i > 0) {
                sb.append(',');
            }
            sb.append(changes.get(i).toJson());
        }
        sb.append(']');
        HttpURLConnection conn = (HttpURLConnection) new URL(GSS_ENDPOINT).openConnection();
        conn.setRequestMethod("POST");
        conn.setDoOutput(true);
        conn.setRequestProperty("Content-Type", "application/json; charset=utf-8");
        try (OutputStream os = conn.getOutputStream()) {
            os.write(sb.toString().getBytes(StandardCharsets.UTF_8));
        }
        int code = conn.getResponseCode();
        if (code != 200) {
            LOG.warning("地服保障系统返回 " + code);
        }
        conn.disconnect();
    }

    public int run(LocalDate date) throws IOException {
        int total = 0;
        for (int page = 1; page < 50; page++) {
            List<PnrChange> batch = fetchChanges(date, page);
            if (batch.isEmpty()) {
                break;
            }
            pushForecast(batch);
            total += batch.size();
        }
        LOG.info("同步 " + date + " PNR 变更 " + total + " 条");
        return total;
    }

    public static void main(String[] args) throws IOException {
        new PnrSyncJob(System.getenv("PSS_USER"), System.getenv("PSS_PASS")).run(LocalDate.now().plusDays(1));
    }
}
'''


def _java(c, ctx, S):
    rel = "订座系统/pss-sync/src/main/java/com/qiongyi/pss/sync/PnrSyncJob.java"
    code = _fill(JAVA, PSSHOST=S["pss"]["host"], USER=S["pss"]["admin"], PASS=S["pss"]["pw"], GSSIP=S["gss"]["ip"])
    _add(c, rel, "java", code, "订座系统向地服保障系统同步次日 PNR 变更的 Java 定时任务，厂家联调时写的兜底账号口令一直留在常量里",
         [P("credential", S["pss"]["pw"], "FALLBACK_PASS 常量", "订座接口 pss_app 口令"),
          P("account", S["pss"]["admin"], "FALLBACK_USER 常量"),
          P("url", "https://%s/ndc/v1" % S["pss"]["host"], "PSS_BASE 常量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Python
PY = r'''"""QAR 超限事件检测：从译码库读取逐秒参数，按公司飞行品质监控标准判定超限并写回事件表。

每天 06:00 由译码服务器计划任务执行，处理前一日落地航班。解晴 2026-06 改写。
"""
import datetime as dt
import statistics

import pyodbc

DB_SERVER = "@@QARIP@@"
DB_NAME = "FOQA"
DB_USER = "@@QARUSER@@"
# 计划任务账号没有权限读凭据管理器，先写在这里
DB_PASS = "@@QARPASS@@"

LIMITS = {
    "VRTG_LANDING": 1.8,      # 着陆垂直过载 g
    "PITCH_LANDING": 10.0,    # 着陆俯仰角 度
    "ROLL_LOW": 33.0,         # 低空坡度 度
    "GS_DEV_1000": 1.0,       # 1000 ft 以下下滑道偏差 dot
}


def connect():
    cs = ("DRIVER={ODBC Driver 17 for SQL Server};SERVER=%s;DATABASE=%s;UID=%s;PWD=%s"
          % (DB_SERVER, DB_NAME, DB_USER, DB_PASS))
    return pyodbc.connect(cs, timeout=10)


def flights_of(cur, day):
    cur.execute("SELECT flight_id, tail, flight_no FROM flights WHERE landing_utc >= ? AND landing_utc < ?",
                day, day + dt.timedelta(days=1))
    return cur.fetchall()


def samples(cur, flight_id, params):
    cols = ", ".join(params)
    cur.execute("SELECT t, alt_radio, %s FROM samples WHERE flight_id = ? ORDER BY t" % cols, flight_id)
    return cur.fetchall()


def touchdown_index(rows):
    for i in range(1, len(rows)):
        if rows[i - 1].alt_radio > 5 and rows[i].alt_radio <= 0:
            return i
    return None


def check_landing(rows):
    events = []
    td = touchdown_index(rows)
    if td is None:
        return events
    window = rows[max(0, td - 2): td + 3]
    peak_g = max(r.vrtg for r in window)
    if peak_g > LIMITS["VRTG_LANDING"]:
        events.append(("着陆垂直过载大", peak_g))
    peak_pitch = max(r.pitch for r in window)
    if peak_pitch > LIMITS["PITCH_LANDING"]:
        events.append(("着陆俯仰角大", peak_pitch))
    return events


def check_approach(rows):
    events = []
    low = [r for r in rows if 50 < r.alt_radio < 1000]
    if not low:
        return events
    worst = max(abs(r.gs_dev) for r in low)
    if worst > LIMITS["GS_DEV_1000"]:
        events.append(("下滑道偏差大", worst))
    rolls = [abs(r.roll) for r in rows if r.alt_radio < 500]
    if rolls and max(rolls) > LIMITS["ROLL_LOW"]:
        events.append(("坡度大", max(rolls)))
    return events


def severity(name, value):
    limit = {"着陆垂直过载大": LIMITS["VRTG_LANDING"], "着陆俯仰角大": LIMITS["PITCH_LANDING"],
             "下滑道偏差大": LIMITS["GS_DEV_1000"], "坡度大": LIMITS["ROLL_LOW"]}[name]
    ratio = value / limit
    if ratio > 1.2:
        return "严重"
    if ratio > 1.08:
        return "中度"
    return "轻度"


def save(cur, flight_id, events):
    for name, value in events:
        cur.execute("INSERT INTO exceedance(flight_id, event, peak, level, created) VALUES (?, ?, ?, ?, GETDATE())",
                    flight_id, name, round(value, 3), severity(name, value))


def main():
    day = dt.date.today() - dt.timedelta(days=1)
    conn = connect()
    cur = conn.cursor()
    count, peaks = 0, []
    for fid, tail, fno in flights_of(cur, day):
        rows = samples(cur, fid, ["vrtg", "pitch", "roll", "gs_dev"])
        events = check_landing(rows) + check_approach(rows)
        if events:
            save(cur, fid, events)
            count += len(events)
            peaks += [v for n, v in events if n == "着陆垂直过载大"]
            print("%s %s %s" % (tail, fno, ", ".join(n for n, _ in events)))
    conn.commit()
    if peaks:
        print("着陆过载均值 %.3f g" % statistics.mean(peaks))
    print("%s 共写入超限事件 %d 条" % (day, count))


if __name__ == "__main__":
    main()
'''


def _py(c, ctx, S):
    rel = "飞行品质/qar-tools/qar_exceed_check.py"
    q = S["qar"]
    code = _fill(PY, QARIP=q["ip"], QARUSER=q["admin"], QARPASS=q["pw"])
    _add(c, rel, "py", code, "飞行品质监控工程师解晴 6 月改写的 QAR 超限检测脚本，计划任务读不到凭据管理器，就把译码库口令写进了常量",
         [P("credential", q["pw"], "DB_PASS 常量", "QAR 译码库 qaradmin 口令"), P("account", q["admin"], "DB_USER 常量"),
          P("ip", q["ip"], "DB_SERVER 常量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- TypeScript
TS = r'''// 网上值机前端请求封装：航班查询、座位图、值机提交、电子登机牌。
// 联调阶段离港前置接口要求服务令牌，暂时写死在这里，上线前改成后端换取（苗宇航 2026-04）。

export interface SeatCell {
  row: number;
  col: string;
  status: 'free' | 'taken' | 'blocked' | 'exit';
  price?: number;
}

export interface CheckinRequest {
  pnr: string;
  lastName: string;
  flightNo: string;
  flightDate: string;
  seat: string;
}

export interface BoardingPass {
  name: string;
  flightNo: string;
  seat: string;
  gate: string;
  boardingTime: string;
  barcode: string;
}

const API_BASE = 'https://@@APIHOST@@/api/v3';
const DCS_SERVICE_TOKEN = '@@TOKEN@@';
const TIMEOUT_MS = 12000;

class ApiError extends Error {
  constructor(public status: number, message: string) {
    super(message);
  }
}

async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), TIMEOUT_MS);
  try {
    const res = await fetch(API_BASE + path, {
      ...init,
      signal: ctrl.signal,
      headers: {
        'Content-Type': 'application/json',
        'X-Dcs-Token': DCS_SERVICE_TOKEN,
        ...(init.headers || {}),
      },
    });
    if (!res.ok) {
      throw new ApiError(res.status, await res.text());
    }
    return (await res.json()) as T;
  } finally {
    clearTimeout(timer);
  }
}

export function flightStatus(flightNo: string, date: string) {
  return request<{ status: string; std: string; etd: string; gate?: string }>(
    `/flights/status?no=${encodeURIComponent(flightNo)}&date=${date}`,
  );
}

export async function seatMap(flightNo: string, date: string): Promise<SeatCell[][]> {
  const cells = await request<SeatCell[]>(`/checkin/seatmap?no=${flightNo}&date=${date}`);
  const rows = new Map<number, SeatCell[]>();
  for (const c of cells) {
    const r = rows.get(c.row) || [];
    r.push(c);
    rows.set(c.row, r);
  }
  return Array.from(rows.keys())
    .sort((a, b) => a - b)
    .map((k) => (rows.get(k) || []).sort((a, b) => a.col.localeCompare(b.col)));
}

export function isExitRowAllowed(age: number, needsAssist: boolean): boolean {
  // 应急出口座位：年满 15 周岁、无需协助、愿意协助机组
  return age >= 15 && !needsAssist;
}

export async function submitCheckin(req: CheckinRequest): Promise<BoardingPass> {
  if (!/^[A-Z0-9]{6}$/.test(req.pnr)) {
    throw new ApiError(400, '订座记录编号格式不正确');
  }
  return request<BoardingPass>('/checkin', { method: 'POST', body: JSON.stringify(req) });
}

export function cancelCheckin(pnr: string, flightNo: string) {
  return request<{ ok: boolean }>('/checkin/cancel', {
    method: 'POST',
    body: JSON.stringify({ pnr, flightNo }),
  });
}

export function boardingPassUrl(bp: BoardingPass): string {
  return `${API_BASE}/boardingpass/${encodeURIComponent(bp.barcode)}.pkpass`;
}

export function minutesToBoarding(bp: BoardingPass, now: Date = new Date()): number {
  const [h, m] = bp.boardingTime.split(':').map(Number);
  const t = new Date(now);
  t.setHours(h, m, 0, 0);
  return Math.round((t.getTime() - now.getTime()) / 60000);
}
'''


def _ts(c, ctx, S):
    rel = "离港系统/web-checkin/src/api/checkin.ts"
    tok = "dcs-svc-7b3f0e9c41a2d856fe10"
    code = _fill(TS, APIHOST=S["web"]["host"], TOKEN=tok)
    _add(c, rel, "ts", code, ("网上值机 H5 选座和取登机牌要调离港前置的接口，前端请求封装里联调时写死的服务令牌"
         "没删干净，随打包后的 JS 发到了官网"),
         [P("credential", tok, "DCS_SERVICE_TOKEN 常量", "离港前置接口服务令牌"),
          P("url", "https://%s/api/v3" % S["web"]["host"], "API_BASE 常量")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- Vue
VUE = r'''<template>
  <div class="login-page">
    <div class="login-card">
      <h2>穹翼航空行李查询管理后台</h2>
      <p class="sub">不正常行李登记、查找、派送与理赔</p>
      <el-form ref="formRef" :model="form" :rules="rules" label-width="72px" @submit.prevent>
        <el-form-item label="账号" prop="username">
          <el-input v-model="form.username" autocomplete="username" placeholder="工号或系统账号" />
        </el-form-item>
        <el-form-item label="口令" prop="password">
          <el-input v-model="form.password" type="password" show-password autocomplete="current-password" />
        </el-form-item>
        <el-form-item label="站点">
          <el-select v-model="form.station" placeholder="选择站点">
            <el-option v-for="s in stations" :key="s.code" :label="s.name" :value="s.code" />
          </el-select>
        </el-form-item>
        <el-form-item>
          <el-checkbox v-model="form.remember">记住账号</el-checkbox>
        </el-form-item>
        <el-button type="primary" :loading="loading" class="submit" @click="onSubmit">登录</el-button>
        <p v-if="error" class="error">{{ error }}</p>
      </el-form>
      <p class="hint">首次登录请联系地面服务部行李查询组，值班电话 0573-6630815</p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue';
import { useRouter } from 'vue-router';
import axios from 'axios';

const router = useRouter();
const formRef = ref();
const loading = ref(false);
const error = ref('');

const stations = [
  @@STATIONS@@
];

const form = reactive({
  username: '',
  password: '',
  station: 'LZY',
  remember: true,
});

const rules = {
  username: [{ required: true, message: '请输入账号', trigger: 'blur' }],
  password: [{ required: true, message: '请输入口令', trigger: 'blur' }],
};

onMounted(() => {
  const saved = localStorage.getItem('bag.username');
  if (saved) {
    form.username = saved;
  }
  // 给外站培训演示用：开发模式自动填好管理员账号
  if (import.meta.env.DEV) {
    form.username = '@@USER@@';
    form.password = '@@PASS@@';
  }
});

async function onSubmit() {
  error.value = '';
  const ok = await formRef.value?.validate().catch(() => false);
  if (!ok) {
    return;
  }
  loading.value = true;
  try {
    const { data } = await axios.post('http://@@BAGIP@@:8080/admin/api/login', {
      username: form.username,
      password: form.password,
      station: form.station,
    });
    sessionStorage.setItem('bag.token', data.token);
    if (form.remember) {
      localStorage.setItem('bag.username', form.username);
    }
    router.push('/mishandled');
  } catch (e: any) {
    error.value = e?.response?.data?.message || '登录失败，请稍后重试';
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
  background: linear-gradient(160deg, #0b3d6e, #1d6fb8);
}
.login-card {
  width: 420px;
  padding: 32px 36px;
  background: #fff;
  border-radius: 8px;
}
.sub {
  color: #6b7785;
  margin-bottom: 20px;
}
.submit {
  width: 100%;
}
.error {
  color: #d03050;
}
.hint {
  margin-top: 18px;
  font-size: 12px;
  color: #8a94a3;
}
</style>
'''


def _vue(c, ctx, S):
    rel = "行李查询/bag-admin-ui/src/views/Login.vue"
    b = S["bag"]
    st = ",\n  ".join("{ code: '%s', name: '%s' }" % (k, v) for k, v in ctx.AIRPORTS[:6])
    code = _fill(VUE, STATIONS=st, USER=b["admin"], PASS=b["pw"], BAGIP=b["ip"])
    _add(c, rel, "vue", code, "暑运前要给苍梧、汀州等外站的行李查询员远程培训少收行李登记，前端开发在登录页加了一段开发环境自动带出"
         "bag_admin 口令的代码，打生产包时忘了关",
         [P("credential", b["pw"], "onMounted 开发模式自动填充", "行李查询后台 bag_admin 口令"),
          P("account", b["admin"], "onMounted 开发模式自动填充"),
          P("url", "http://%s:8080/admin/api/login" % b["ip"], "onSubmit 登录接口")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Go
GO = r'''// oooi-relay：从 ACARS 网关订阅 OOOI（出港/起飞/落地/进港）下行报，换算成航班实际时刻，
// 推送到运控系统并在延误超过 30 分钟时发到运控值班群机器人。翟海川 2026-07。
package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"log"
	"net"
	"net/http"
	"strings"
	"time"
)

const (
	gatewayAddr  = "@@ACARSIP@@:5020"
	gatewayUser  = "@@ACARSUSER@@"
	gatewayPass  = "@@ACARSPASS@@"
	socEndpoint  = "https://@@SOCHOST@@/api/flight/actual"
	robotWebhook = "https://im.qiongyi-air.example/robot/send?access_token=@@ROBOT@@"
)

type OOOI struct {
	Tail   string    `json:"tail"`
	Flight string    `json:"flight"`
	Event  string    `json:"event"`
	At     time.Time `json:"at"`
	Sched  time.Time `json:"sched"`
}

func login(conn net.Conn) error {
	w := bufio.NewWriter(conn)
	fmt.Fprintf(w, "LOGIN %s %s\r\n", gatewayUser, gatewayPass)
	fmt.Fprintf(w, "SUBSCRIBE LABEL QA QB QC QD\r\n")
	return w.Flush()
}

// 报文示例：QA .BQ306 QY1207 OUT 0712 SCH 0650
func parse(line string, day time.Time) (*OOOI, bool) {
	f := strings.Fields(line)
	if len(f) < 7 || !strings.HasPrefix(f[0], "Q") {
		return nil, false
	}
	at, err1 := time.ParseInLocation("1504", f[4], time.Local)
	sch, err2 := time.ParseInLocation("1504", f[6], time.Local)
	if err1 != nil || err2 != nil {
		return nil, false
	}
	base := time.Date(day.Year(), day.Month(), day.Day(), 0, 0, 0, 0, time.Local)
	tail := "B-" + strings.TrimPrefix(strings.TrimPrefix(f[1], "."), "B")
	return &OOOI{
		Tail:   tail,
		Flight: f[2],
		Event:  f[3],
		At:     base.Add(time.Duration(at.Hour())*time.Hour + time.Duration(at.Minute())*time.Minute),
		Sched:  base.Add(time.Duration(sch.Hour())*time.Hour + time.Duration(sch.Minute())*time.Minute),
	}, true
}

func post(url string, v interface{}) error {
	b, _ := json.Marshal(v)
	resp, err := http.Post(url, "application/json", bytes.NewReader(b))
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode >= 300 {
		return fmt.Errorf("status %d", resp.StatusCode)
	}
	return nil
}

func notifyDelay(o *OOOI) {
	mins := int(o.At.Sub(o.Sched).Minutes())
	if o.Event != "OUT" || mins < 30 {
		return
	}
	msg := map[string]interface{}{
		"msgtype": "text",
		"text": map[string]string{
			"content": fmt.Sprintf("%s %s 推出晚于计划 %d 分钟（计划 %s，实际 %s）",
				o.Flight, o.Tail, mins, o.Sched.Format("15:04"), o.At.Format("15:04")),
		},
	}
	if err := post(robotWebhook, msg); err != nil {
		log.Printf("群机器人推送失败: %v", err)
	}
}

func main() {
	for {
		conn, err := net.DialTimeout("tcp", gatewayAddr, 10*time.Second)
		if err != nil {
			log.Printf("连接网关失败: %v，30 秒后重试", err)
			time.Sleep(30 * time.Second)
			continue
		}
		if err := login(conn); err != nil {
			conn.Close()
			continue
		}
		sc := bufio.NewScanner(conn)
		for sc.Scan() {
			o, ok := parse(sc.Text(), time.Now())
			if !ok {
				continue
			}
			if err := post(socEndpoint, o); err != nil {
				log.Printf("推送运控失败 %s %s: %v", o.Flight, o.Event, err)
			}
			notifyDelay(o)
		}
		conn.Close()
		log.Printf("网关连接断开，重连")
	}
}
'''


def _go(c, ctx, S):
    rel = "ACARS网关/oooi-relay/main.go"
    a = S["acars"]
    robot = "6c1e0b9f3d7a4c28b5e2f40a91d7c3e8"
    code = _fill(GO, ACARSIP=a["ip"], ACARSUSER=a["admin"], ACARSPASS=a["pw"], SOCHOST=S["soc"]["host"], ROBOT=robot)
    _add(c, rel, "go", code, "运行监控席翟海川 7 月写的 OOOI 报文转发程序，网关登录口令和值班群机器人令牌都写在常量里",
         [P("credential", a["pw"], "gatewayPass 常量", "ACARS 网关 acarsop 口令"), P("account", a["admin"], "gatewayUser 常量"),
          P("credential", robot, "robotWebhook access_token", "运控值班群机器人令牌"),
          P("url", "https://im.qiongyi-air.example/robot/send?access_token=" + robot, "robotWebhook 常量"),
          P("ip", a["ip"], "gatewayAddr 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- C
CC = r'''/*
 * kmaint：自助值机机现场维护命令行工具（CUSS 终端，Linux 嵌入式）
 * 功能：查看打印机状态、清卡纸计数、重新下发前置机地址、导出当日值机流水。
 * 厂家维护账号编译进程序，现场不需要输入（云衡航信交付，2024-11）。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <sys/socket.h>
#include <arpa/inet.h>

#define KM_VERSION      "2.6.3"
#define FRONTEND_IP     "@@DCSIP@@"
#define FRONTEND_PORT   7001
#define MAINT_USER      "kioskmaint"
#define MAINT_PASS      "@@KPASS@@"
#define LOG_DIR         "/var/log/cuss"
#define MAX_LINE        512

typedef struct {
    char kiosk_id[16];
    int  bp_paper_left;
    int  bag_tag_left;
    int  jam_count;
} kiosk_state;

static int connect_frontend(void)
{
    struct sockaddr_in sa;
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0)
        return -1;
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons(FRONTEND_PORT);
    inet_pton(AF_INET, FRONTEND_IP, &sa.sin_addr);
    if (connect(fd, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        close(fd);
        return -1;
    }
    return fd;
}

static int maint_login(int fd)
{
    char buf[MAX_LINE];
    snprintf(buf, sizeof(buf), "MAINT LOGIN %s %s\n", MAINT_USER, MAINT_PASS);
    if (write(fd, buf, strlen(buf)) < 0)
        return -1;
    ssize_t n = read(fd, buf, sizeof(buf) - 1);
    if (n <= 0)
        return -1;
    buf[n] = '\0';
    return strncmp(buf, "OK", 2) == 0 ? 0 : -1;
}

static void read_state(kiosk_state *st)
{
    FILE *fp = fopen("/etc/cuss/kiosk.state", "r");
    memset(st, 0, sizeof(*st));
    if (!fp) {
        strcpy(st->kiosk_id, "UNKNOWN");
        return;
    }
    if (fscanf(fp, "%15s %d %d %d", st->kiosk_id, &st->bp_paper_left, &st->bag_tag_left, &st->jam_count) != 4)
        strcpy(st->kiosk_id, "UNKNOWN");
    fclose(fp);
}

static void print_status(const kiosk_state *st)
{
    printf("自助值机机 %s\n", st->kiosk_id);
    printf("  登机牌纸余量  %d 张%s\n", st->bp_paper_left, st->bp_paper_left < 200 ? "（请补纸）" : "");
    printf("  行李牌余量    %d 张%s\n", st->bag_tag_left, st->bag_tag_left < 100 ? "（请补充）" : "");
    printf("  卡纸次数      %d\n", st->jam_count);
}

static int export_today(int fd)
{
    char buf[MAX_LINE], path[256];
    time_t now = time(NULL);
    struct tm *tm = localtime(&now);
    snprintf(path, sizeof(path), "%s/checkin_%04d%02d%02d.csv", LOG_DIR,
             tm->tm_year + 1900, tm->tm_mon + 1, tm->tm_mday);
    FILE *out = fopen(path, "w");
    if (!out)
        return -1;
    snprintf(buf, sizeof(buf), "EXPORT CHECKIN TODAY\n");
    if (write(fd, buf, strlen(buf)) < 0) {
        fclose(out);
        return -1;
    }
    ssize_t n;
    while ((n = read(fd, buf, sizeof(buf))) > 0)
        fwrite(buf, 1, (size_t)n, out);
    fclose(out);
    printf("已导出 %s\n", path);
    return 0;
}

int main(int argc, char **argv)
{
    kiosk_state st;
    if (argc < 2) {
        fprintf(stderr, "kmaint %s\n用法: kmaint status|reset-jam|export\n", KM_VERSION);
        return 1;
    }
    read_state(&st);
    if (strcmp(argv[1], "status") == 0) {
        print_status(&st);
        return 0;
    }
    int fd = connect_frontend();
    if (fd < 0 || maint_login(fd) != 0) {
        fprintf(stderr, "无法登录离港前置机 %s\n", FRONTEND_IP);
        return 2;
    }
    if (strcmp(argv[1], "reset-jam") == 0) {
        const char *cmd = "MAINT RESET JAM\n";
        if (write(fd, cmd, strlen(cmd)) < 0)
            return 3;
        printf("卡纸计数已清零\n");
    } else if (strcmp(argv[1], "export") == 0) {
        export_today(fd);
    }
    close(fd);
    return 0;
}
'''


def _c(c, ctx, S):
    rel = "自助值机/kiosk-maint/kmaint.c"
    code = _fill(CC, DCSIP=S["dcs"]["ip"], KPASS=ctx.PW["kiosk"])
    _add(c, rel, "c", code, "云衡航信交付的自助值机机现场维护工具 C 源码，维护账号的出厂默认口令编译进了宏定义",
         [P("credential", ctx.PW["kiosk"], "MAINT_PASS 宏", "自助值机机维护账号出厂默认口令"),
          P("account", "kioskmaint", "MAINT_USER 宏"), P("ip", S["dcs"]["ip"], "FRONTEND_IP 宏")],
         ["default_or_weak_password", "plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- C#
CS = r'''using System;
using System.Collections.Generic;
using System.Data;
using System.Data.SqlClient;
using Oracle.ManagedDataAccess.Client;

namespace Qiongyi.Parts.CostSync
{
    /// <summary>
    /// 把航材管理系统当月领料出库按机号、工卡号汇总，写入财务成本中间库，月底由财务部冷佳核对。
    /// </summary>
    public static class PartsCostSync
    {
        private const string PartsDb =
            "Data Source=@@PARTSIP@@:1521/PARTSDB;User Id=@@PUSER@@;Password=@@PPASS@@;";
        private const string FinanceDb =
            "Server=10.101.10.60;Database=CostStage;User Id=fin_sync;Password=Fin#Sync2025;";

        private sealed class IssueLine
        {
            public string Tail;
            public string WorkCard;
            public string PartNo;
            public int Qty;
            public decimal UnitCost;
            public decimal Amount => Qty * UnitCost;
        }

        private static List<IssueLine> LoadIssues(DateTime month)
        {
            var list = new List<IssueLine>();
            using (var conn = new OracleConnection(PartsDb))
            {
                conn.Open();
                var cmd = conn.CreateCommand();
                cmd.CommandText =
                    "SELECT tail_no, workcard_no, part_no, qty, unit_cost FROM parts_issue " +
                    "WHERE issue_date >= :d1 AND issue_date < :d2 AND status = 'POSTED'";
                cmd.Parameters.Add(new OracleParameter("d1", month));
                cmd.Parameters.Add(new OracleParameter("d2", month.AddMonths(1)));
                using (var r = cmd.ExecuteReader())
                {
                    while (r.Read())
                    {
                        list.Add(new IssueLine
                        {
                            Tail = r.GetString(0),
                            WorkCard = r.IsDBNull(1) ? "" : r.GetString(1),
                            PartNo = r.GetString(2),
                            Qty = r.GetInt32(3),
                            UnitCost = r.GetDecimal(4)
                        });
                    }
                }
            }
            return list;
        }

        private static Dictionary<string, decimal> ByTail(IEnumerable<IssueLine> lines)
        {
            var sum = new Dictionary<string, decimal>(StringComparer.Ordinal);
            foreach (var l in lines)
            {
                sum.TryGetValue(l.Tail, out var v);
                sum[l.Tail] = v + l.Amount;
            }
            return sum;
        }

        private static void WriteStage(DateTime month, IEnumerable<IssueLine> lines)
        {
            using (var conn = new SqlConnection(FinanceDb))
            {
                conn.Open();
                using (var tx = conn.BeginTransaction())
                {
                    var del = new SqlCommand("DELETE FROM parts_cost WHERE period = @p", conn, tx);
                    del.Parameters.AddWithValue("@p", month.ToString("yyyyMM"));
                    del.ExecuteNonQuery();
                    foreach (var l in lines)
                    {
                        var ins = new SqlCommand(
                            "INSERT INTO parts_cost(period, tail_no, workcard_no, part_no, qty, amount) " +
                            "VALUES (@p, @t, @w, @n, @q, @a)", conn, tx);
                        ins.Parameters.AddWithValue("@p", month.ToString("yyyyMM"));
                        ins.Parameters.AddWithValue("@t", l.Tail);
                        ins.Parameters.AddWithValue("@w", l.WorkCard);
                        ins.Parameters.AddWithValue("@n", l.PartNo);
                        ins.Parameters.AddWithValue("@q", l.Qty);
                        ins.Parameters.AddWithValue("@a", l.Amount);
                        ins.ExecuteNonQuery();
                    }
                    tx.Commit();
                }
            }
        }

        public static int Main(string[] args)
        {
            var month = args.Length > 0
                ? DateTime.ParseExact(args[0], "yyyyMM", null)
                : new DateTime(DateTime.Today.Year, DateTime.Today.Month, 1).AddMonths(-1);
            var lines = LoadIssues(month);
            WriteStage(month, lines);
            foreach (var kv in ByTail(lines))
            {
                Console.WriteLine("{0}\t{1:N2}", kv.Key, kv.Value);
            }
            Console.WriteLine("{0:yyyy-MM} 共同步领料 {1} 行", month, lines.Count);
            return 0;
        }
    }
}
'''


def _cs(c, ctx, S):
    rel = "航材管理/PartsCostSync/PartsCostSync.cs"
    p = S["parts"]
    code = _fill(CS, PARTSIP=p["ip"], PUSER=p["admin"], PPASS=p["pw"])
    cs1 = "Data Source=%s:1521/PARTSDB;User Id=%s;Password=%s;" % (p["ip"], p["admin"], p["pw"])
    cs2 = "Server=10.101.10.60;Database=CostStage;User Id=fin_sync;Password=Fin#Sync2025;"
    _add(c, rel, "cs", code, "航材每领一件周转件都要把成本推给财务，舒雅找人写的 PartsCostSync 定时程序在类里硬编码了航材库和"
         "财务中间库两条连接串",
         [P("connection_string", cs1, "PartsDb 常量"), P("connection_string", cs2, "FinanceDb 常量"),
          P("credential", p["pw"], "PartsDb 连接串", "航材库 parts_admin 口令"),
          P("credential", "Fin#Sync2025", "FinanceDb 连接串", "财务成本中间库口令")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- PHP
PHP = r'''<?php
/**
 * 常旅客积分合作方网关：酒店、租车、信用卡合作方通过本接口查询会员等级、累积与扣减积分。
 * 部署在 DMZ 的 ffp-gw01 上，直连常旅客库（谭博文 2026-03）。
 */

declare(strict_types=1);

const FFP_DSN  = 'mysql:host=@@FFPIP@@;port=3306;dbname=ffpdb;charset=utf8mb4';
const FFP_USER = '@@FFPUSER@@';
const FFP_PASS = '@@FFPPASS@@';

// 合作方 appId => 签名密钥
const PARTNERS = [
    'hotel-lzy01' => 'p1-5b0c8e2d7f',
    'car-rent02'  => 'p2-9a4e1c6b3d',
    'card-bank03' => 'p3-2f7d9b0e5c',
];

function db(): PDO
{
    static $pdo = null;
    if ($pdo === null) {
        $pdo = new PDO(FFP_DSN, FFP_USER, FFP_PASS, [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
    }
    return $pdo;
}

function reply(int $code, array $body): void
{
    http_response_code($code);
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode($body, JSON_UNESCAPED_UNICODE);
    exit;
}

function verify(array $req): string
{
    $app = $req['appId'] ?? '';
    if (!isset(PARTNERS[$app])) {
        reply(401, ['error' => '未知合作方']);
    }
    $ts = (int)($req['ts'] ?? 0);
    if (abs(time() - $ts) > 300) {
        reply(401, ['error' => '时间戳过期']);
    }
    $expect = hash_hmac('sha256', $app . '|' . $ts . '|' . ($req['cardNo'] ?? ''), PARTNERS[$app]);
    if (!hash_equals($expect, (string)($req['sign'] ?? ''))) {
        reply(401, ['error' => '签名错误']);
    }
    return $app;
}

function member(string $cardNo): array
{
    $st = db()->prepare('SELECT card_no, name, tier, points, mobile FROM member WHERE card_no = ?');
    $st->execute([$cardNo]);
    $row = $st->fetch(PDO::FETCH_ASSOC);
    if (!$row) {
        reply(404, ['error' => '会员不存在']);
    }
    return $row;
}

function maskMobile(string $m): string
{
    return strlen($m) === 11 ? substr($m, 0, 3) . '****' . substr($m, 7) : $m;
}

$req = json_decode(file_get_contents('php://input') ?: '{}', true) ?: [];
$app = verify($req);
$action = $req['action'] ?? 'query';
$m = member((string)$req['cardNo']);

switch ($action) {
    case 'query':
        reply(200, ['cardNo' => $m['card_no'], 'tier' => $m['tier'], 'points' => (int)$m['points'],
                    'mobile' => maskMobile($m['mobile'])]);
        break;
    case 'accrue':
        $pts = max(0, (int)($req['points'] ?? 0));
        if ($pts > 20000) {
            reply(400, ['error' => '单笔累积超过上限']);
        }
        db()->prepare('UPDATE member SET points = points + ? WHERE card_no = ?')->execute([$pts, $m['card_no']]);
        db()->prepare('INSERT INTO points_log(card_no, partner, delta, created) VALUES (?, ?, ?, NOW())')
            ->execute([$m['card_no'], $app, $pts]);
        reply(200, ['ok' => true, 'points' => (int)$m['points'] + $pts]);
        break;
    case 'redeem':
        $pts = max(0, (int)($req['points'] ?? 0));
        if ($pts > (int)$m['points']) {
            reply(409, ['error' => '积分不足']);
        }
        db()->prepare('UPDATE member SET points = points - ? WHERE card_no = ?')->execute([$pts, $m['card_no']]);
        db()->prepare('INSERT INTO points_log(card_no, partner, delta, created) VALUES (?, ?, ?, NOW())')
            ->execute([$m['card_no'], $app, -$pts]);
        reply(200, ['ok' => true, 'points' => (int)$m['points'] - $pts]);
        break;
    default:
        reply(400, ['error' => '不支持的操作']);
}
'''


def _php(c, ctx, S):
    rel = "常旅客/partner-gateway/points.php"
    f = S["ffp"]
    code = _fill(PHP, FFPIP=f["ip"], FFPUSER=f["admin"], FFPPASS=f["pw"])
    _add(c, rel, "php", code, "常旅客积分合作方网关的 PHP 接口，部署在 DMZ 却直连常旅客库，库口令和三家合作方签名密钥都是常量",
         [P("credential", f["pw"], "FFP_PASS 常量", "常旅客库 ffp_admin 口令"), P("account", f["admin"], "FFP_USER 常量"),
          P("credential", "p1-5b0c8e2d7f", "PARTNERS 数组", "酒店合作方签名密钥"),
          P("ip", f["ip"], "FFP_DSN 常量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Ruby
RB = r'''#!/usr/bin/env ruby
# 机组资质到期提醒：每周一 07:00 从排班系统读取飞行员执照、体检合格证、复训与航线检查到期日，
# 60 天内到期的发邮件给飞行部和排班组。楚怡提需求，信息技术部康小雨 2026-04 编写。
require 'net/smtp'
require 'date'
require 'pg'

CREW_DB = {
  host: '@@CREWIP@@', port: 5432, dbname: 'crewdb',
  user: '@@CREWUSER@@', password: '@@CREWPASS@@'
}.freeze

SMTP_HOST = 'smtp.qiongyi-air.example'
SMTP_USER = 'crew-notify@qiongyi-air.example'
SMTP_PASS = 'Notify#Crew2026'
RECIPIENTS = %w[@@TO1@@ @@TO2@@].freeze

ITEMS = {
  'licence_expiry'  => '执照',
  'medical_expiry'  => '体检合格证',
  'recurrent_due'   => '定期复训',
  'line_check_due'  => '航线检查',
  'english_due'     => '英语等级'
}.freeze

def fetch_rows(conn)
  cols = ITEMS.keys.join(', ')
  conn.exec("SELECT staff_no, name, rank, base, #{cols} FROM crew_qualification WHERE active").to_a
end

def due_items(row, today, horizon)
  ITEMS.each_with_object([]) do |(col, label), acc|
    next if row[col].nil? || row[col].empty?
    d = Date.parse(row[col])
    left = (d - today).to_i
    acc << [label, d, left] if left <= horizon
  end
end

def build_report(rows, today)
  lines = []
  rows.each do |r|
    due_items(r, today, 60).sort_by { |_, _, left| left }.each do |label, d, left|
      flag = left.negative? ? '已过期' : (left <= 14 ? '紧急' : '')
      lines << format('%-8s %-6s %-6s %-4s %-10s %s 剩 %d 天 %s',
                      r['staff_no'], r['name'], r['rank'], r['base'], label, d.iso8601, left, flag)
    end
  end
  lines
end

def format_mail(lines, today)
  body = []
  body << "From: 机组资质提醒 <#{SMTP_USER}>"
  body << "To: #{RECIPIENTS.join(', ')}"
  body << "Subject: =?UTF-8?B?#{["机组资质到期提醒 #{today}"].pack('m0')}?="
  body << 'Content-Type: text/plain; charset=UTF-8'
  body << ''
  body << "以下 #{lines.size} 项资质将在 60 天内到期，请排班组提前安排复训与检查："
  body << ''
  body.concat(lines)
  body << ''
  body << '本邮件由排班系统资质模块自动发送。'
  body.join("\r\n")
end

def send_mail(text)
  smtp = Net::SMTP.new(SMTP_HOST, 587)
  smtp.enable_starttls_auto
  smtp.start('qiongyi-air.example', SMTP_USER, SMTP_PASS, :login) do |s|
    s.send_message(text, SMTP_USER, RECIPIENTS)
  end
end

def main
  today = Date.today
  conn = PG.connect(CREW_DB)
  rows = fetch_rows(conn)
  conn.close
  lines = build_report(rows, today)
  if lines.empty?
    puts "#{today} 无 60 天内到期资质"
    return
  end
  puts lines
  send_mail(format_mail(lines, today))
  puts "已发送 #{lines.size} 条提醒"
rescue PG::Error => e
  warn "排班库连接失败：#{e.message}"
  exit 2
end

main if $PROGRAM_NAME == __FILE__
'''


def _rb(c, ctx, S):
    rel = "飞行部/crew-tools/qualification_expiry.rb"
    cr = S["crew"]
    code = _fill(RB, CREWIP=cr["ip"], CREWUSER=cr["admin"], CREWPASS=cr["pw"],
                 TO1=ctx.person("楚怡")["email"], TO2=ctx.person("杭建国")["email"])
    _add(c, rel, "rb", code, "信息技术部康小雨按飞行部需求写的机组资质到期提醒脚本，排班库管理员口令和发信账号口令都写在脚本里",
         [P("credential", cr["pw"], "CREW_DB password", "排班库 crew_admin 口令"),
          P("credential", "Notify#Crew2026", "SMTP_PASS 常量", "资质提醒发信账号口令"),
          P("email", ctx.person("楚怡")["email"], "RECIPIENTS"), P("ip", cr["ip"], "CREW_DB host")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Rust
RS = r'''//! wanwatch：监测机场接入路由器到托管方离港主机专线和备用 VPN 的状态，
//! 主线中断超过 60 秒时在运控大屏告警并短信通知离港值班。
//! 路由器只开了读写团体名，只读那条被机场网管收回了，所以这里只能用 rw（霍明 2026-05）。

use std::net::UdpSocket;
use std::thread::sleep;
use std::time::{Duration, Instant};

const ROUTER: &str = "@@RTRIP@@:161";
const COMMUNITY: &str = "@@RW@@";
const IF_PRIMARY: u32 = 3;   // Gi0/0/1 到托管方专线
const IF_BACKUP: u32 = 5;    // Tunnel10 备用 VPN
const ALERT_URL: &str = "https://@@SOCHOST@@/api/alerts";
const SMS_TO: &str = "@@SMSTO@@";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Link {
    Up,
    Down,
    Unknown,
}

fn encode_len(n: usize, out: &mut Vec<u8>) {
    if n < 0x80 {
        out.push(n as u8);
    } else {
        out.push(0x81);
        out.push(n as u8);
    }
}

fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    encode_len(body.len(), &mut v);
    v.extend_from_slice(body);
    v
}

fn oper_status_oid(ifindex: u32) -> Vec<u8> {
    // 1.3.6.1.2.1.2.2.1.8.<ifindex>
    let mut oid = vec![0x2b, 6, 1, 2, 1, 2, 2, 1, 8];
    oid.push(ifindex as u8);
    oid
}

fn get_request(req_id: u8, ifindex: u32) -> Vec<u8> {
    let varbind = tlv(0x30, &[tlv(0x06, &oper_status_oid(ifindex)), vec![0x05, 0x00]].concat());
    let pdu = tlv(0xa0, &[tlv(0x02, &[req_id]), tlv(0x02, &[0]), tlv(0x02, &[0]), tlv(0x30, &varbind)].concat());
    tlv(0x30, &[tlv(0x02, &[1]), tlv(0x04, COMMUNITY.as_bytes()), pdu].concat())
}

fn poll(sock: &UdpSocket, req_id: u8, ifindex: u32) -> Link {
    if sock.send_to(&get_request(req_id, ifindex), ROUTER).is_err() {
        return Link::Unknown;
    }
    let mut buf = [0u8; 512];
    match sock.recv_from(&mut buf) {
        Ok((n, _)) if n > 2 => match buf[n - 1] {
            1 => Link::Up,
            2 => Link::Down,
            _ => Link::Unknown,
        },
        _ => Link::Unknown,
    }
}

fn alert(msg: &str) {
    // 实际由运控系统转短信，这里只打印请求体
    println!("POST {} {{\"level\":\"major\",\"msg\":\"{}\",\"sms\":\"{}\"}}", ALERT_URL, msg, SMS_TO);
}

fn main() {
    let sock = UdpSocket::bind("0.0.0.0:0").expect("bind");
    sock.set_read_timeout(Some(Duration::from_secs(2))).ok();
    let mut down_since: Option<Instant> = None;
    let mut alerted = false;
    let mut req: u8 = 1;
    loop {
        let primary = poll(&sock, req, IF_PRIMARY);
        let backup = poll(&sock, req.wrapping_add(1), IF_BACKUP);
        req = req.wrapping_add(2);
        match primary {
            Link::Up => {
                if alerted {
                    alert("离港专线已恢复");
                }
                down_since = None;
                alerted = false;
            }
            _ => {
                let since = *down_since.get_or_insert_with(Instant::now);
                if !alerted && since.elapsed() > Duration::from_secs(60) {
                    let b = if backup == Link::Up { "备用 VPN 正常" } else { "备用 VPN 也不可用" };
                    alert(&format!("机场到托管方离港专线中断超过 60 秒，{}", b));
                    alerted = true;
                }
            }
        }
        sleep(Duration::from_secs(10));
    }
}
'''


def _rs(c, ctx, S):
    rel = "信息技术部/wanwatch/src/main.rs"
    code = _fill(RS, RTRIP=ctx.DEVICES["apt_rtr"]["ip"], RW=ctx.PW["snmp_rw"], SOCHOST=S["soc"]["host"],
                 SMSTO=ctx.person("窦立伟")["mobile"])
    _add(c, rel, "rs", code, ("离港主机专线 5 月断过两次没人发现，霍明用 Rust 写了个每分钟轮询接入路由器接口计数的小程序，"
         "路由器上只配了读写团体名，就把它写成了常量"),
         [P("credential", ctx.PW["snmp_rw"], "COMMUNITY 常量", "机场接入路由器 SNMP 读写团体名"),
          P("ip", ctx.DEVICES["apt_rtr"]["ip"], "ROUTER 常量"), P("phone", ctx.person("窦立伟")["mobile"], "SMS_TO 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Kotlin
KT = r'''package com.qiongyi.efb.config

import android.content.Context
import android.os.Build
import java.io.File

/**
 * 电子飞行包（EFB）安卓端全局配置。
 * 6.2.0 版本为了给新飞行员做地面培训，把演示账号和资料同步用的对象存储密钥一起打进了正式包。
 */
object EfbConfig {

    const val API_BASE = "https://efb.qiongyi-air.example/api/v2"
    const val CHART_CDN = "https://charts.qiongyi-air.example/jeppesen-style/"

    // 地面培训演示账号（只应出现在 debug 包）
    const val DEMO_USER = "efb_demo"
    const val DEMO_PASS = "EfbDemo#2026"

    // 航图与手册增量同步（OSS）
    const val OSS_ENDPOINT = "https://oss-cn-qiongyi.example.com"
    const val OSS_BUCKET = "qy-efb-docs"
    const val OSS_ACCESS_KEY_ID = "@@AK@@"
    const val OSS_ACCESS_KEY_SECRET = "@@SK@@"

    val FLEETS = listOf("NX320", "WX350")
    const val SYNC_INTERVAL_MIN = 30
    const val MAX_OFFLINE_DAYS = 28

    data class DocSet(val code: String, val title: String, val fleet: String, val mandatory: Boolean)

    val DOC_SETS = listOf(
        DocSet("FCOM", "飞行机组操作手册", "NX320", true),
        DocSet("FCOM", "飞行机组操作手册", "WX350", true),
        DocSet("QRH", "快速检查单", "NX320", true),
        DocSet("QRH", "快速检查单", "WX350", true),
        DocSet("MEL", "最低设备清单", "NX320", true),
        DocSet("OM-A", "运行手册 A 部", "ALL", true),
        DocSet("NOTAM", "航行通告", "ALL", false),
        DocSet("WX", "航路天气", "ALL", false)
    )

    fun docsFor(fleet: String): List<DocSet> =
        DOC_SETS.filter { it.fleet == fleet || it.fleet == "ALL" }.sortedBy { it.code }

    fun deviceTag(): String = "${Build.MANUFACTURER}-${Build.MODEL}".replace(' ', '_')

    fun cacheDir(ctx: Context): File {
        val dir = File(ctx.filesDir, "efb-cache")
        if (!dir.exists()) {
            dir.mkdirs()
        }
        return dir
    }

    fun isStale(lastSyncMillis: Long, nowMillis: Long = System.currentTimeMillis()): Boolean {
        val days = (nowMillis - lastSyncMillis) / 86_400_000L
        return days >= MAX_OFFLINE_DAYS
    }

    fun missingMandatory(fleet: String, cached: Set<String>): List<String> =
        docsFor(fleet).filter { it.mandatory && !cached.contains(it.code) }.map { "${it.code} ${it.title}" }

    fun objectKey(doc: DocSet, revision: Int): String =
        "${doc.fleet.lowercase()}/${doc.code.lowercase()}/rev$revision.pdf"

    fun signedUrl(doc: DocSet, revision: Int, expiresAt: Long): String {
        val key = objectKey(doc, revision)
        val sig = (OSS_ACCESS_KEY_SECRET + key + expiresAt).hashCode().toUInt().toString(16)
        return "$OSS_ENDPOINT/$OSS_BUCKET/$key?OSSAccessKeyId=$OSS_ACCESS_KEY_ID&Expires=$expiresAt&Signature=$sig"
    }

    fun summary(fleet: String, cached: Set<String>, lastSync: Long): String {
        val miss = missingMandatory(fleet, cached)
        val stale = if (isStale(lastSync)) "资料超过 $MAX_OFFLINE_DAYS 天未同步" else "资料在有效期内"
        return if (miss.isEmpty()) "$fleet：$stale" else "$fleet：缺少 ${miss.joinToString("、")}；$stale"
    }

    data class Revision(val code: String, val fleet: String, val local: Int, val remote: Int)

    fun pending(revs: List<Revision>): List<Revision> =
        revs.filter { it.remote > it.local }.sortedWith(compareBy({ it.fleet }, { it.code }))

    fun downloadPlan(revs: List<Revision>, expiresAt: Long): List<String> {
        val out = mutableListOf<String>()
        for (r in pending(revs)) {
            val doc = DOC_SETS.firstOrNull { it.code == r.code && (it.fleet == r.fleet || it.fleet == "ALL") }
                ?: continue
            for (rev in (r.local + 1)..r.remote) {
                out.add(signedUrl(doc, rev, expiresAt))
            }
        }
        return out
    }

    fun canDispatch(fleet: String, cached: Set<String>, lastSync: Long): Boolean {
        // 航前检查：必备资料齐全且未过期才允许电子放行签收
        if (missingMandatory(fleet, cached).isNotEmpty()) {
            return false
        }
        return !isStale(lastSync)
    }
}
'''


def _kt(c, ctx, S):
    rel = "飞行部/efb-android/app/src/main/java/com/qiongyi/efb/config/EfbConfig.kt"
    ak, sk = ids.aliyun_keys(c.rng(rel))
    code = _fill(KT, AK=ak, SK=sk)
    _add(c, rel, "kt", code, "EFB 安卓端 6.2.0 给飞行员推航图和手册更新，地面教员演示用的账号和拉取航图包的对象存储密钥写在配置"
         "单例里，随正式版发到了全部 312 台平板",
         [P("credential", "EfbDemo#2026", "DEMO_PASS 常量", "EFB 演示账号口令"), P("account", "efb_demo", "DEMO_USER 常量"),
          P("access_key", ak, "OSS_ACCESS_KEY_ID 常量"), P("access_key", sk, "OSS_ACCESS_KEY_SECRET 常量"),
          P("url", "https://efb.qiongyi-air.example/api/v2", "API_BASE 常量")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- SQL
def _sql(c, ctx, S):
    rel = "常旅客/ffp-db/init/02_seed_staff_and_partners.sql"
    rng = c.rng(rel)
    ops = [("ffp_ops", "Ffp@2025qy", "md5"), ("tanbw", "Tbw#Ffp0312", "sha256"), ("ffp_audit", "Audit#Ffp24", "sha256"),
           ("partner_hotel", "Hotel@Lzy01", "md5")]
    rows_user, plants = [], []
    for k, (u, pw, alg) in enumerate(ops):
        h = hashlib.md5(pw.encode()).hexdigest() if alg == "md5" else hashlib.sha256(pw.encode()).hexdigest()
        rows_user.append("    (%d, '%s', '%s', '%s', %d, '2026-03-%02d 10:00:00')" % (k + 1, u, h, alg, 1 if k < 2 else 2, 10 + k))
        plants.append(P("password_hash", h, "ffp_operator 第 %d 行" % (k + 1), "明文 %s（%s）" % (pw, alg)))
    tiers = [("CARD", "普卡", 0), ("SILVER", "银卡", 40000), ("GOLD", "金卡", 80000), ("PLAT", "白金卡", 160000)]
    members = []
    for k in range(24):
        n = ids.person_name(rng)
        mob = ids.mobile(rng)
        card = "QY%09d" % (310000000 + k * 4127)
        t = tiers[k % 4]
        members.append("    ('%s', '%s', '%s', '%s', %d, '2025-%02d-%02d')" % (card, n, mob, t[0], t[2] + rng.randrange(30000),
                                                                           1 + k % 12, 1 + k % 28))
        if k < 6:
            plants += [P("person", n, "member 种子数据"), P("phone", mob, "member 种子数据")]
    lines = [
        "-- 常旅客库初始化：运营账号、会员等级、合作方与测试会员种子数据",
        "-- 生产库 %s / ffpdb，谭博文 2026-03 从测试环境导出后未清理测试会员" % S["ffp"]["ip"],
        "SET NAMES utf8mb4;",
        "",
        "CREATE TABLE IF NOT EXISTS ffp_operator (",
        "    id INT PRIMARY KEY,",
        "    login VARCHAR(32) NOT NULL UNIQUE,",
        "    pwd_hash VARCHAR(64) NOT NULL,",
        "    hash_alg VARCHAR(10) NOT NULL,",
        "    role_id INT NOT NULL,",
        "    created DATETIME NOT NULL",
        ");",
        "",
        "CREATE TABLE IF NOT EXISTS tier (",
        "    code VARCHAR(8) PRIMARY KEY,",
        "    name VARCHAR(16) NOT NULL,",
        "    threshold INT NOT NULL",
        ");",
        "",
        "CREATE TABLE IF NOT EXISTS member (",
        "    card_no VARCHAR(12) PRIMARY KEY,",
        "    name VARCHAR(32) NOT NULL,",
        "    mobile VARCHAR(16),",
        "    tier VARCHAR(8) NOT NULL,",
        "    points INT NOT NULL DEFAULT 0,",
        "    enrolled DATE",
        ");",
        "",
        "CREATE TABLE IF NOT EXISTS partner (",
        "    app_id VARCHAR(16) PRIMARY KEY,",
        "    name VARCHAR(64) NOT NULL,",
        "    sign_key VARCHAR(32) NOT NULL,",
        "    rate DECIMAL(6,3) NOT NULL",
        ");",
        "",
        "CREATE TABLE IF NOT EXISTS points_log (",
        "    id BIGINT AUTO_INCREMENT PRIMARY KEY,",
        "    card_no VARCHAR(12) NOT NULL,",
        "    partner VARCHAR(16),",
        "    delta INT NOT NULL,",
        "    created DATETIME NOT NULL,",
        "    INDEX idx_card (card_no)",
        ");",
        "",
        "INSERT INTO ffp_operator (id, login, pwd_hash, hash_alg, role_id, created) VALUES",
        ",\n".join(rows_user) + ";",
        "",
        "INSERT INTO tier (code, name, threshold) VALUES",
        ",\n".join("    ('%s', '%s', %d)" % t for t in tiers) + ";",
        "",
        "INSERT INTO partner (app_id, name, sign_key, rate) VALUES",
        "    ('hotel-lzy01', '澜州临港酒店（虚构）', 'p1-5b0c8e2d7f', 0.500),",
        "    ('car-rent02', '云栖租车（虚构）', 'p2-9a4e1c6b3d', 0.300),",
        "    ('card-bank03', '联名信用卡（虚构）', 'p3-2f7d9b0e5c', 0.080);",
        "",
        "INSERT INTO member (card_no, name, mobile, tier, points, enrolled) VALUES",
        ",\n".join(members) + ";",
        "",
        "-- 等级重算：按近 12 个月定级积分",
        "UPDATE member m",
        "   SET tier = (SELECT code FROM tier t WHERE t.threshold <= m.points ORDER BY t.threshold DESC LIMIT 1);",
        "",
        "-- 运营账号授权",
        "GRANT SELECT, UPDATE ON ffpdb.member TO 'ffp_ops'@'10.101.20.%';",
        "GRANT SELECT ON ffpdb.points_log TO 'ffp_audit'@'10.101.20.%';",
        "",
        "-- 合作方核对视图",
        "CREATE OR REPLACE VIEW v_partner_monthly AS",
        "SELECT partner, DATE_FORMAT(created, '%Y-%m') AS month, SUM(delta) AS points, COUNT(*) AS cnt",
        "  FROM points_log",
        " GROUP BY partner, DATE_FORMAT(created, '%Y-%m');",
    ]
    code = "\n".join(lines) + "\n"
    plants += [P("credential", "p2-9a4e1c6b3d", "partner 种子数据", "租车合作方签名密钥"), P("ip", S["ffp"]["ip"], "文件头注释")]
    _add(c, rel, "sql", code, "常旅客库初始化脚本，从测试环境导出时带上了运营账号口令散列（部分仍是无盐 MD5）和测试会员真实格式数据",
         plants, ["bulk_pii_exposure", "plaintext_credential"])


# ---------------------------------------------------------------------- Shell
SH = r'''#!/bin/bash
# 机务维修系统数据库每日导出备份，放在 mro-db01:/opt/scripts，由 oracle 用户 crontab 02:30 调用。
# C 检期间翼维要求每天保留工卡快照，保留天数从 7 天临时改成 21 天（谭博文 2026-08-03）。
set -u

ORACLE_SID=MROPRD
export ORACLE_SID
export ORACLE_HOME=/u01/app/oracle/product/19.0.0/dbhome_1
export PATH=$ORACLE_HOME/bin:$PATH

DB_USER="@@MROUSER@@"
DB_PASS="@@MROPASS@@"
DUMP_DIR=/u01/dump
BACKUP_DIR=/backup/mro
KEEP_DAYS=21
OFFSITE="backup@10.101.10.37:/data/offsite/mro/"
SSH_KEY=/home/oracle/.ssh/id_backup
TODAY=$(date +%Y%m%d)
LOG=/var/log/mro_backup_${TODAY}.log

log() {
    echo "$(date '+%F %T') $*" | tee -a "$LOG"
}

check_space() {
    local avail
    avail=$(df -P "$BACKUP_DIR" | awk 'NR==2 {print $4}')
    if [ "$avail" -lt 20971520 ]; then
        log "备份盘剩余不足 20G，先清理"
        return 1
    fi
    return 0
}

cleanup() {
    log "清理 ${KEEP_DAYS} 天前的备份"
    find "$BACKUP_DIR" -name 'mro_*.dmp.gz' -mtime +"$KEEP_DAYS" -print -delete >> "$LOG" 2>&1
}

export_db() {
    local base="mro_${TODAY}"
    log "开始导出 ${ORACLE_SID}"
    expdp "${DB_USER}/${DB_PASS}" directory=DUMP dumpfile="${base}_%U.dmp" logfile="${base}.log" \
        schemas=MRO parallel=2 compression=METADATA_ONLY >> "$LOG" 2>&1
    local rc=$?
    if [ $rc -ne 0 ]; then
        log "expdp 返回 $rc"
        return $rc
    fi
    for f in "$DUMP_DIR"/${base}_*.dmp; do
        [ -e "$f" ] || continue
        gzip -c "$f" > "$BACKUP_DIR/$(basename "$f").gz" && rm -f "$f"
    done
    log "导出完成"
}

snapshot_workcards() {
    # C 检期间额外导出 B-Q306 工卡与非例行卡快照，给翼维核对
    sqlplus -s "${DB_USER}/${DB_PASS}" <<'EOF' > "$BACKUP_DIR/bq306_cards_${TODAY}.csv"
set pagesize 0 feedback off heading off colsep ','
select card_no, zone, status, close_date from workcard where tail_no = 'B-Q306' and pkg = 'C2-2026';
select nrc_no, finding, status from nrc where tail_no = 'B-Q306' and pkg = 'C2-2026';
exit
EOF
    log "B-Q306 工卡快照 $(wc -l < "$BACKUP_DIR/bq306_cards_${TODAY}.csv") 行"
}

offsite_copy() {
    if [ "$(date +%u)" -eq 7 ]; then
        log "周日同步异地"
        scp -i "$SSH_KEY" "$BACKUP_DIR"/mro_${TODAY}_*.dmp.gz "$OFFSITE" >> "$LOG" 2>&1 || log "异地同步失败"
    fi
}

log "==== 机务库备份开始 ===="
check_space || cleanup
export_db || { log "导出失败，退出"; exit 1; }
snapshot_workcards
cleanup
offsite_copy

count=0
for f in "$BACKUP_DIR"/mro_*.dmp.gz; do
    [ -e "$f" ] || continue
    count=$((count + 1))
done
log "当前保留 ${count} 个备份分片"
log "==== 结束 ===="
exit 0
'''


def _sh(c, ctx, S):
    rel = "机务维修/mro-db01/opt/scripts/mro_backup.sh"
    m = S["mro"]
    code = _fill(SH, MROUSER=m["admin"], MROPASS=m["pw"])
    _add(c, rel, "sh", code, "机务维修系统数据库每日备份脚本，C 检期间临时加了工卡快照导出，数据库口令写在变量里",
         [P("credential", m["pw"], "DB_PASS 变量", "机务维修系统数据库口令"), P("account", m["admin"], "DB_USER 变量"),
          P("ip", "10.101.10.37", "OFFSITE 变量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- PowerShell
PS1 = r'''<#
  新入职飞行员批量开户：域账号、EFB 组、邮箱、排班系统账号。
  输入：飞行部下发的 new_pilots.csv（工号,姓名,拼音账号,机型,基地）
  樊静怡 2026-09 维护；域管理员口令临时写在脚本里，计划任务跑完后要删掉。
#>
param(
    [string]$CsvPath = "\\fs01.corp.qiongyi-air.example\人力资源\新员工\2026-09\new_pilots.csv",
    [switch]$WhatIf
)

$ErrorActionPreference = 'Stop'
Import-Module ActiveDirectory

$DomainAdmin = 'QIONGYI\Administrator'
$DomainPass  = '@@ADPASS@@'
$InitialPass = 'Qiongyi2026'
$OuPilots    = 'OU=Pilots,OU=飞行部,DC=corp,DC=qiongyi-air,DC=example'
$CrewApi     = 'https://@@CREWHOST@@/api/accounts'
$LogFile     = "C:\Scripts\logs\new_pilots_$(Get-Date -Format yyyyMMdd).log"

function Write-Log([string]$msg) {
    $line = "{0} {1}" -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $msg
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
    Write-Host $line
}

$cred = New-Object System.Management.Automation.PSCredential(
    $DomainAdmin, (ConvertTo-SecureString $DomainPass -AsPlainText -Force))
$init = ConvertTo-SecureString $InitialPass -AsPlainText -Force

$rows = Import-Csv -Path $CsvPath -Encoding UTF8
Write-Log "读取新飞行员 $($rows.Count) 人"

foreach ($r in $rows) {
    $sam = $r.拼音账号.ToLower()
    if (Get-ADUser -Filter "SamAccountName -eq '$sam'" -Credential $cred -ErrorAction SilentlyContinue) {
        Write-Log "已存在 $sam，跳过"
        continue
    }
    $upn = "$sam@corp.qiongyi-air.example"
    $params = @{
        Name                  = $r.姓名
        SamAccountName        = $sam
        UserPrincipalName     = $upn
        EmployeeID            = $r.工号
        Department            = '飞行部'
        Title                 = "$($r.机型) 副驾驶"
        Office                = $r.基地
        Path                  = $OuPilots
        AccountPassword       = $init
        Enabled               = $true
        ChangePasswordAtLogon = $false
        Credential            = $cred
    }
    if ($WhatIf) {
        Write-Log "[模拟] 新建 $sam $($r.姓名)"
        continue
    }
    New-ADUser @params
    Add-ADGroupMember -Identity 'G-Crew-EFB' -Members $sam -Credential $cred
    if ($r.机型 -eq 'WX350') {
        Add-ADGroupMember -Identity 'G-Crew-WX350' -Members $sam -Credential $cred
    } else {
        Add-ADGroupMember -Identity 'G-Crew-NX320' -Members $sam -Credential $cred
    }
    Write-Log "已创建 $sam（$($r.姓名)，$($r.机型)，$($r.基地)）"

    $body = @{ staffNo = $r.工号; login = $sam; fleet = $r.机型; base = $r.基地 } | ConvertTo-Json
    try {
        Invoke-RestMethod -Uri $CrewApi -Method Post -Body $body -ContentType 'application/json; charset=utf-8' `
            -Headers @{ 'X-Admin' = '@@CREWUSER@@' } | Out-Null
        Write-Log "  排班系统账号已同步"
    } catch {
        Write-Log "  排班系统同步失败：$($_.Exception.Message)"
    }
}

# 给飞行部输出一份开户结果，便于发 EFB 平板时核对
$report = foreach ($r in $rows) {
    $sam = $r.拼音账号.ToLower()
    $u = Get-ADUser -Filter "SamAccountName -eq '$sam'" -Properties EmployeeID, Office -Credential $cred `
        -ErrorAction SilentlyContinue
    [pscustomobject]@{
        工号   = $r.工号
        姓名   = $r.姓名
        账号   = $sam
        机型   = $r.机型
        基地   = $r.基地
        已开通 = [bool]$u
    }
}
$reportPath = "C:\Scripts\out\new_pilots_result_$(Get-Date -Format yyyyMMdd).csv"
$report | Sort-Object 工号 | Export-Csv -Path $reportPath -NoTypeInformation -Encoding UTF8
Write-Log "开户结果已导出 $reportPath"

$total = (Get-ADGroupMember -Identity 'G-Crew-EFB' -Credential $cred | Measure-Object).Count
Write-Log "EFB 组当前成员 $total 人"
Write-Log "初始口令统一为 $InitialPass，已通知飞行部楚怡转告本人"
'''


def _ps1(c, ctx, S):
    rel = "信息技术部/scripts/New-PilotAccounts.ps1"
    code = _fill(PS1, ADPASS=S["ad"]["pw"], CREWHOST=S["crew"]["host"], CREWUSER=S["crew"]["admin"])
    _add(c, rel, "ps1", code, "第二批改装副驾驶入职时樊静怡写的开户脚本，一次建 AD 账号、加 EFB 组、调排班系统接口建排班账号，"
         "域管理员凭据和新人统一初始口令都放在脚本开头",
         [P("credential", S["ad"]["pw"], "$DomainPass 变量", "域管理员口令"),
          P("credential", "Qiongyi2026", "$InitialPass 变量", "新飞行员统一初始口令"),
          P("account", "QIONGYI\\Administrator", "$DomainAdmin 变量"),
          P("url", "\\\\fs01.corp.qiongyi-air.example\\人力资源\\新员工\\2026-09\\new_pilots.csv", "param 默认值（UNC）")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse", "default_or_weak_password",
          "external_reference_honeytoken"],
         features=["unc_path"])


# ---------------------------------------------------------------------- Batch
BAT = r'''@echo off
rem ============================================================
rem 签派放行席终端开机脚本：映射运控共享盘、同步航行情报资料、启动气象图客户端
rem 放在 C:\OCC\startup.bat，由组策略登录脚本调用（商立群 2026-05）
rem ============================================================
setlocal enabledelayedexpansion

set SVC_USER=QIONGYI\svc_occshare
set SVC_PASS=Occ#Share2024
set SHARE_RELEASE=\\fs02.corp.qiongyi-air.example\运控中心\放行归档
set SHARE_AIS=\\fs02.corp.qiongyi-air.example\运控中心\航行情报
set LOCAL_AIS=C:\OCC\AIS
set WX_CLIENT=C:\Program Files\QyWeather\wxview.exe
set LOG=C:\OCC\logs\startup_%date:~0,4%%date:~5,2%%date:~8,2%.log

if not exist C:\OCC\logs mkdir C:\OCC\logs
echo %date% %time% 开始 >> "%LOG%"

rem ---- 1. 映射共享盘 ----
net use R: /delete /y >nul 2>&1
net use S: /delete /y >nul 2>&1
net use R: "%SHARE_RELEASE%" %SVC_PASS% /user:%SVC_USER% /persistent:no >> "%LOG%" 2>&1
if errorlevel 1 (
    echo %time% 放行归档盘映射失败 >> "%LOG%"
) else (
    echo %time% R: 放行归档盘已映射 >> "%LOG%"
)
net use S: "%SHARE_AIS%" %SVC_PASS% /user:%SVC_USER% /persistent:no >> "%LOG%" 2>&1
if errorlevel 1 (
    echo %time% 航行情报盘映射失败 >> "%LOG%"
) else (
    echo %time% S: 航行情报盘已映射 >> "%LOG%"
)

rem ---- 2. 同步航行通告与航图更新 ----
if not exist "%LOCAL_AIS%" mkdir "%LOCAL_AIS%"
robocopy S:\NOTAM "%LOCAL_AIS%\NOTAM" /MIR /R:2 /W:5 /NP /LOG+:"%LOG%" >nul
robocopy S:\CHARTS "%LOCAL_AIS%\CHARTS" /E /XO /R:2 /W:5 /NP /LOG+:"%LOG%" >nul
set /a cnt=0
for %%f in ("%LOCAL_AIS%\NOTAM\*.txt") do set /a cnt+=1
echo %time% 本地航行通告 !cnt! 份 >> "%LOG%"

rem ---- 3. 检查运控系统与 ACARS 网关连通 ----
for %%h in (@@SOCIP@@ @@ACARSIP@@ @@CREWIP@@) do (
    ping -n 1 -w 800 %%h >nul
    if errorlevel 1 (
        echo %time% %%h 不通 >> "%LOG%"
        msg * "签派终端到 %%h 不通，请联系信息技术部值班 0573-6630718"
    ) else (
        echo %time% %%h 正常 >> "%LOG%"
    )
)

rem ---- 3b. 核对放行席打印机与时钟 ----
set PRN=OCC-PRN-03
wmic printer where "name='%PRN%'" get workoffline 2>nul | find /i "TRUE" >nul
if not errorlevel 1 (
    echo %time% 放行单打印机 %PRN% 脱机 >> "%LOG%"
    msg * "放行单打印机 %PRN% 脱机，请检查纸张或网线"
) else (
    echo %time% 放行单打印机正常 >> "%LOG%"
)
w32tm /resync /nowait >nul 2>&1
if errorlevel 1 (
    echo %time% 时钟同步失败，放行单时间以运控系统为准 >> "%LOG%"
) else (
    echo %time% 时钟已同步 >> "%LOG%"
)

rem ---- 4. 启动气象图客户端 ----
tasklist /fi "imagename eq wxview.exe" | find /i "wxview.exe" >nul
if errorlevel 1 (
    if exist "%WX_CLIENT%" (
        start "" "%WX_CLIENT%" /server=wx.qiongyi-air.example /layout=dispatch
        echo %time% 气象图客户端已启动 >> "%LOG%"
    ) else (
        echo %time% 未安装气象图客户端 >> "%LOG%"
    )
)

rem ---- 5. 清理 30 天前的日志 ----
forfiles /p C:\OCC\logs /m startup_*.log /d -30 /c "cmd /c del @path" >nul 2>&1

rem ---- 6. 当班提示 ----
for /f "tokens=1 delims=:" %%a in ("%time%") do set hh=%%a
if %hh% LSS 8 (
    echo 夜班：注意 06:30 前完成首班航班放行资料复核
) else if %hh% LSS 20 (
    echo 白班：注意 14:00 航班计划日更新
) else (
    echo 夜班：注意次日首班机组到场确认
)
echo %date% %time% 结束 >> "%LOG%"
endlocal
exit /b 0
'''


def _bat(c, ctx, S):
    rel = "运行控制/签派终端/startup.bat"
    code = _fill(BAT, SOCIP=S["soc"]["ip"], ACARSIP=S["acars"]["ip"], CREWIP=S["crew"]["ip"])
    _add(c, rel, "bat", code, "签派员每次开机都要挂运控共享盘取当日飞行计划和 NOTAM，运控大厅放行席电脑上的启动脚本（GBK、CRLF）"
         "把 svc_occshare 的口令直接跟在 net use 后面",
         [P("credential", "Occ#Share2024", "SVC_PASS 变量", "运控共享盘服务账号口令"),
          P("account", "QIONGYI\\svc_occshare", "SVC_USER 变量"),
          P("url", "\\\\fs02.corp.qiongyi-air.example\\运控中心\\放行归档", "SHARE_RELEASE 变量（UNC）"),
          P("ip", S["acars"]["ip"], "连通性检查")],
         ["plaintext_credential", "external_reference_honeytoken"],
         encoding="gbk", crlf=True, features=["unc_path"])


# ---------------------------------------------------------------------- VBScript
VBS = r'''' 值机柜台终端开机自动登录离港客户端（放在启动文件夹，云衡航信驻场 2023 年配置）
' 早班 04:30 开柜前自动登录，省去柜台员工输入共用账号
Option Explicit

Const CKI_EXE = "C:\CUPPS\CkiClient.exe"
Const FRONTEND = "@@DCSIP@@"
Const LOGIN_USER = "ckiop"
Const LOGIN_PASS = "Ckiop#2022"
Const LOG_FILE = "C:\CUPPS\autologin.log"

Dim shell, fso
Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

Sub WriteLog(msg)
    Dim f
    Set f = fso.OpenTextFile(LOG_FILE, 8, True)
    f.WriteLine Now() & " " & msg
    f.Close
    Set f = Nothing
End Sub

Function Reachable(host)
    Dim wmi, ping, p
    Set wmi = GetObject("winmgmts:root\cimv2")
    Set ping = wmi.ExecQuery("select * from Win32_PingStatus where address = '" & host & "'")
    Reachable = False
    For Each p In ping
        If Not IsNull(p.StatusCode) Then
            If p.StatusCode = 0 Then Reachable = True
        End If
    Next
    Set ping = Nothing
    Set wmi = Nothing
End Function

WriteLog "开始"

' 等前置机可达，最多 5 分钟
Dim i
For i = 1 To 30
    If Reachable(FRONTEND) Then Exit For
    WScript.Sleep 10000
Next
If Not Reachable(FRONTEND) Then
    WriteLog "前置机 " & FRONTEND & " 不可达，退出"
    shell.Popup "无法连接离港前置机，请联系信息技术部离港值班。", 30, "离港客户端", 48
    WScript.Quit 1
End If

' 已经在运行就不再启动
Dim wmi2, procs
Set wmi2 = GetObject("winmgmts:root\cimv2")
Set procs = wmi2.ExecQuery("select * from Win32_Process where Name = 'CkiClient.exe'")
If procs.Count > 0 Then
    WriteLog "客户端已在运行"
    WScript.Quit 0
End If

shell.Run """" & CKI_EXE & """ /server=" & FRONTEND, 1, False
WScript.Sleep 8000
shell.AppActivate "离港值机"
WScript.Sleep 500
shell.SendKeys LOGIN_USER
shell.SendKeys "{TAB}"
shell.SendKeys LOGIN_PASS
shell.SendKeys "{ENTER}"
WriteLog "已用 " & LOGIN_USER & " 自动登录"

' 记录柜台号与当前 Windows 账号，便于地服核对
Dim net
Set net = CreateObject("WScript.Network")
WriteLog "柜台 " & net.ComputerName & "，Windows 账号 " & net.UserName
Set net = Nothing

' 早班提醒检查登机牌纸
Dim h
h = Hour(Now())
If h >= 4 And h < 6 Then
    shell.Popup "早班开柜：请检查登机牌纸和行李牌余量，首班 QY1201 06:50 起飞。", 15, "开柜提醒", 64
End If

' 日志超过 1 MB 时清空
If fso.FileExists(LOG_FILE) Then
    If fso.GetFile(LOG_FILE).Size > 1048576 Then
        fso.DeleteFile LOG_FILE
    End If
End If

Set procs = Nothing
Set wmi2 = Nothing
Set fso = Nothing
Set shell = Nothing
'''


def _vbs(c, ctx, S):
    rel = "离港系统/值机柜台终端/autologin.vbs"
    code = _fill(VBS, DCSIP=S["dcs"]["ip"])
    _add(c, rel, "vbs", code, "值机柜台终端启动文件夹里的自动登录 VBS 脚本（ANSI 编码），柜台共用账号口令写在常量里并用按键模拟输入",
         [P("credential", "Ckiop#2022", "LOGIN_PASS 常量", "值机柜台共用账号口令"), P("account", "ckiop", "LOGIN_USER 常量"),
          P("ip", S["dcs"]["ip"], "FRONTEND 常量")],
         ["plaintext_credential", "password_reuse"], encoding="gbk", crlf=True)
