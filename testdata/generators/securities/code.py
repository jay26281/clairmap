"""源代码与脚本：新柜台切换、报盘、行情、存管、投顾、量化网关、App 等系统的自研或外包代码片段。

代码正文里的 @@名字@@ 由 _fill() 按画像替换，避免和各语言自身的花括号冲突。
"""
from __future__ import annotations

import hashlib

from fmtkit import textfmt as T

from ._util import P


def _fill(code, **kw):
    for k, v in kw.items():
        code = code.replace("@@%s@@" % k, str(v))
    assert "@@" not in code, code[code.index("@@") - 40:code.index("@@") + 40]
    return code


def _add(c, rel, lang, code, scenario, planted, risks, encoding="utf-8", crlf=None, fmt=None):
    art = T.write_source(code, lang, encoding=encoding, crlf=crlf)
    n = sum(1 for ln in art.data.decode(encoding if encoding != "gbk" else "gb18030").splitlines() if ln.strip())
    assert n >= 80, "%s 只有 %d 行" % (rel, n)
    feats = ["non_utf8_encoding"] if encoding not in ("utf-8", "ascii") else []
    c.add(rel, art, fmt=fmt or lang, scenario=scenario, planted=planted, risks=risks, features=feats)


def build(c, ctx):
    S = ctx.SYS
    for fn in (_java, _py, _ts, _tsx, _go, _c, _cs, _php, _rb, _rs, _kt, _sql, _sh, _ps1, _bat, _vbs):
        fn(c, ctx, S)


# ---------------------------------------------------------------------- Java
JAVA = r'''package com.chengguan.trade.offer;

import java.io.IOException;
import java.io.InputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.nio.charset.Charset;
import java.util.ArrayList;
import java.util.List;
import java.util.Properties;
import java.util.concurrent.atomic.AtomicLong;
import java.util.logging.Logger;

/**
 * 新一代集中交易 -> 报盘网关 委托转发客户端。
 * 由恒朔金融交付，澄观证券信息技术部二次修改（切换周末增加了配置中心不可用时的兜底登录）。
 */
public class OfferGatewayClient implements AutoCloseable {

    private static final Logger LOG = Logger.getLogger(OfferGatewayClient.class.getName());
    private static final Charset GBK = Charset.forName("GBK");

    // 配置中心挂掉时的兜底参数（切换夜临时加的，上线后未删除）
    private static final String FALLBACK_HOST = "@@BPIP@@";
    private static final int FALLBACK_PORT = 9301;
    private static final String FALLBACK_USER = "@@BPUSER@@";
    private static final String FALLBACK_PASS = "@@BPPASS@@";

    private final String host;
    private final int port;
    private final String user;
    private final String pass;
    private final AtomicLong seq = new AtomicLong(1);
    private Socket socket;

    public OfferGatewayClient(Properties p) {
        this.host = p.getProperty("offer.host", FALLBACK_HOST);
        this.port = Integer.parseInt(p.getProperty("offer.port", String.valueOf(FALLBACK_PORT)));
        this.user = p.getProperty("offer.user", FALLBACK_USER);
        this.pass = p.getProperty("offer.pass", FALLBACK_PASS);
    }

    public void connect() throws IOException {
        socket = new Socket();
        socket.setTcpNoDelay(true);
        socket.connect(new InetSocketAddress(host, port), 3000);
        send(buildLogin());
        String ack = readLine();
        if (!ack.startsWith("LOGIN_OK")) {
            throw new IOException("报盘网关登录失败: " + ack);
        }
        LOG.info("connected to offer gateway " + host + ":" + port);
    }

    private byte[] buildLogin() {
        String body = "LOGIN|" + user + "|" + pass + "|CGJZJY2";
        return frame(body);
    }

    /** 委托报文：交易单元|资金账号|证券代码|买卖|数量|价格|委托号 */
    public long submit(String unit, String fundAcct, String secCode, char side, long qty, String price)
            throws IOException {
        long no = seq.getAndIncrement();
        String body = String.join("|", "ORDER", unit, fundAcct, secCode, String.valueOf(side),
                String.valueOf(qty), price, String.valueOf(no));
        send(frame(body));
        return no;
    }

    public void cancel(String unit, long orderNo) throws IOException {
        send(frame("CANCEL|" + unit + "|" + orderNo));
    }

    public List<String> drainAcks(int max) throws IOException {
        List<String> out = new ArrayList<>();
        InputStream in = socket.getInputStream();
        while (out.size() < max && in.available() > 0) {
            out.add(readLine());
        }
        return out;
    }

    private byte[] frame(String body) {
        byte[] b = body.getBytes(GBK);
        ByteBuffer buf = ByteBuffer.allocate(4 + b.length);
        buf.putInt(b.length);
        buf.put(b);
        return buf.array();
    }

    private void send(byte[] data) throws IOException {
        socket.getOutputStream().write(data);
        socket.getOutputStream().flush();
    }

    private String readLine() throws IOException {
        InputStream in = socket.getInputStream();
        byte[] len = in.readNBytes(4);
        int n = ByteBuffer.wrap(len).getInt();
        return new String(in.readNBytes(n), GBK);
    }

    @Override
    public void close() throws IOException {
        if (socket != null) {
            send(frame("LOGOUT|" + user));
            socket.close();
        }
    }

    public static void main(String[] args) throws Exception {
        Properties p = new Properties();
        try (OfferGatewayClient c = new OfferGatewayClient(p)) {
            c.connect();
            long no = c.submit("0D0217", "310510023417", "600137", 'B', 100, "12.35");
            LOG.info("sim order no=" + no);
            c.cancel("0D0217", no);
            for (String ack : c.drainAcks(10)) {
                LOG.info(ack);
            }
        }
    }
}
'''


def _java(c, ctx, S):
    rel = "源码/jzjy-offer-adapter/src/main/java/com/chengguan/trade/offer/OfferGatewayClient.java"
    code = _fill(JAVA, BPIP=S["bp"]["ip"], BPUSER=S["bp"]["admin"], BPPASS=S["bp"]["pw"])
    _add(c, rel, "java", code, "新柜台到报盘网关的 Java 委托转发客户端，切换夜为防配置中心故障加了写死的兜底登录口令",
         [P("credential", S["bp"]["pw"], "FALLBACK_PASS 常量", "报盘网关管理口令"), P("account", S["bp"]["admin"], "FALLBACK_USER"),
          P("ip", S["bp"]["ip"], "FALLBACK_HOST")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Python
PY = r'''#!/usr/bin/env python3
"""切换前新旧柜台资金与持仓比对。

用法：python3 reconcile_cutover.py --date 20261016 --out /data/cutover/diff
旧柜台主库 jzjy-db01（10.51.10.11/JZJYDB），新柜台主库 jzjy2-db01（10.51.10.13/JZJY2DB）。
闻晓舟 2026-10，切换夜跑三轮：旧柜台日终后、新柜台装载后、首日开盘前。
"""
import argparse
import csv
import decimal
import os
import sys
from collections import defaultdict

import cx_Oracle  # 厂家环境已装

OLD_DSN = "@@JZIP@@:1521/JZJYDB"
NEW_DSN = "10.51.10.13:1521/JZJY2DB"
DB_USER = "@@JZUSER@@"
DB_PASS = "@@JZPASS@@"   # 新旧库同一个应用账号，切换后再拆

TOLERANCE = decimal.Decimal("0.00")


def fetch_funds(dsn):
    conn = cx_Oracle.connect(DB_USER, DB_PASS, dsn)
    cur = conn.cursor()
    cur.execute("select zjzh, khh, zzc, kyzj, djzj from khzjzh where zt = '0'")
    out = {}
    for zjzh, khh, zzc, kyzj, djzj in cur:
        out[zjzh] = (khh, decimal.Decimal(str(zzc)), decimal.Decimal(str(kyzj)), decimal.Decimal(str(djzj)))
    conn.close()
    return out


def fetch_positions(dsn):
    conn = cx_Oracle.connect(DB_USER, DB_PASS, dsn)
    cur = conn.cursor()
    cur.execute("select zjzh, zqdm, gfye from khzqcc where gfye <> 0")
    out = defaultdict(dict)
    for zjzh, zqdm, gfye in cur:
        out[zjzh][zqdm] = int(gfye)
    conn.close()
    return out


def compare_funds(old, new):
    diffs = []
    for acct in sorted(set(old) | set(new)):
        a, b = old.get(acct), new.get(acct)
        if a is None or b is None:
            diffs.append((acct, "缺失", a and a[1], b and b[1]))
            continue
        for idx, name in ((1, "总资产"), (2, "可用"), (3, "冻结")):
            if abs(a[idx] - b[idx]) > TOLERANCE:
                diffs.append((acct, name, a[idx], b[idx]))
    return diffs


def compare_positions(old, new):
    diffs = []
    for acct in sorted(set(old) | set(new)):
        o, n = old.get(acct, {}), new.get(acct, {})
        for code in sorted(set(o) | set(n)):
            if o.get(code, 0) != n.get(code, 0):
                diffs.append((acct, code, o.get(code, 0), n.get(code, 0)))
    return diffs


def summarize_by_branch(funds):
    """按资金账号前缀（营业部代码）汇总户数与总资产，方便营业部逐一确认。"""
    agg = defaultdict(lambda: [0, decimal.Decimal("0")])
    for acct, (_, zzc, _, _) in funds.items():
        branch = acct[:4]
        agg[branch][0] += 1
        agg[branch][1] += zzc
    return [(b, n, total) for b, (n, total) in sorted(agg.items())]


def write_csv(path, header, rows):
    with open(path, "w", newline="", encoding="gbk") as f:
        w = csv.writer(f)
        w.writerow(header)
        w.writerows(rows)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--date", required=True)
    ap.add_argument("--out", default="/data/cutover/diff")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)

    of, nf = fetch_funds(OLD_DSN), fetch_funds(NEW_DSN)
    fd = compare_funds(of, nf)
    write_csv(os.path.join(args.out, "fund_diff_%s.csv" % args.date), ["资金账号", "项目", "旧柜台", "新柜台"], fd)

    op, np_ = fetch_positions(OLD_DSN), fetch_positions(NEW_DSN)
    pdiff = compare_positions(op, np_)
    write_csv(os.path.join(args.out, "pos_diff_%s.csv" % args.date), ["资金账号", "证券代码", "旧柜台", "新柜台"], pdiff)
    write_csv(os.path.join(args.out, "branch_sum_%s.csv" % args.date), ["营业部代码", "户数", "总资产"],
              summarize_by_branch(nf))

    total_old = sum(v[1] for v in of.values())
    total_new = sum(v[1] for v in nf.values())
    print("账户数 旧=%d 新=%d" % (len(of), len(nf)))
    print("总资产 旧=%s 新=%s 差=%s" % (total_old, total_new, total_new - total_old))
    print("资金差异 %d 条，持仓差异 %d 条" % (len(fd), len(pdiff)))
    return 0 if not fd and not pdiff else 2


if __name__ == "__main__":
    sys.exit(main())
'''


def _py(c, ctx, S):
    rel = "源码/cutover-tools/reconcile_cutover.py"
    code = _fill(PY, JZIP=S["jzjy"]["ip"], JZUSER=S["jzjy"]["admin"], JZPASS=S["jzjy"]["pw"])
    _add(c, rel, "py", code, "闻晓舟切换夜用的新旧柜台资金与持仓比对脚本（旧库 10.51.10.11/JZJYDB、新库 10.51.10.13/JZJY2DB），"
         "新旧库共用的应用账号口令写在顶部常量里",
         [P("credential", S["jzjy"]["pw"], "DB_PASS 常量", "集中交易库 jzjy_app 口令"), P("account", S["jzjy"]["admin"], "DB_USER"),
          P("ip", S["jzjy"]["ip"], "OLD_DSN"), P("ip", ctx.NEWCORE["ip"], "NEW_DSN"),
          P("host", ctx.NEWCORE["host"], "NEW_DSN")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- TypeScript
TS = r'''// 投顾平台 -> 掌上澄观 App 消息推送客户端（鸣栈信息外包，Node 18）
import { createHash } from "crypto";

export interface AdvicePush {
  clientNo: string;
  title: string;
  body: string;
  riskLevel: "R1" | "R2" | "R3" | "R4" | "R5";
  productCode?: string;
}

export interface PushResult {
  ok: boolean;
  msgId?: string;
  reason?: string;
}

const PUSH_BASE = "https://api.@@DOMAIN@@/internal/push/v2";
// 联调时申请的服务令牌，上线后应改为从配置中心读取
const SERVICE_TOKEN = "@@TOKEN@@";
const MAX_BATCH = 200;

// 客户风险等级与产品风险等级匹配表（适当性要求：产品等级不得高于客户等级）
const SUITABLE: Record<string, string[]> = {
  C1: ["R1"],
  C2: ["R1", "R2"],
  C3: ["R1", "R2", "R3"],
  C4: ["R1", "R2", "R3", "R4"],
  C5: ["R1", "R2", "R3", "R4", "R5"],
};

export function isSuitable(clientLevel: string, productLevel: string): boolean {
  const allowed = SUITABLE[clientLevel];
  return Array.isArray(allowed) && allowed.includes(productLevel);
}

function sign(payload: string, ts: number): string {
  return createHash("sha256").update(payload + "|" + ts + "|" + SERVICE_TOKEN).digest("hex");
}

async function post(path: string, body: unknown): Promise<Response> {
  const payload = JSON.stringify(body);
  const ts = Date.now();
  return fetch(PUSH_BASE + path, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: "Bearer " + SERVICE_TOKEN,
      "X-Cg-Timestamp": String(ts),
      "X-Cg-Sign": sign(payload, ts),
    },
    body: payload,
  });
}

export async function pushOne(p: AdvicePush, clientLevel: string): Promise<PushResult> {
  if (!isSuitable(clientLevel, p.riskLevel)) {
    return { ok: false, reason: "适当性不匹配：客户 " + clientLevel + " / 产品 " + p.riskLevel };
  }
  const res = await post("/message", p);
  if (!res.ok) {
    return { ok: false, reason: "HTTP " + res.status };
  }
  const data = (await res.json()) as { msgId: string };
  return { ok: true, msgId: data.msgId };
}

export async function pushBatch(items: Array<[AdvicePush, string]>): Promise<PushResult[]> {
  const results: PushResult[] = [];
  for (let i = 0; i < items.length; i += MAX_BATCH) {
    const slice = items.slice(i, i + MAX_BATCH);
    const done = await Promise.all(slice.map(([p, lv]) => pushOne(p, lv)));
    results.push(...done);
  }
  return results;
}

export function summarize(results: PushResult[]): string {
  const ok = results.filter((r) => r.ok).length;
  const blocked = results.filter((r) => !r.ok && (r.reason || "").startsWith("适当性")).length;
  const failed = results.length - ok - blocked;
  return "推送成功 " + ok + " 条，适当性拦截 " + blocked + " 条，失败 " + failed + " 条";
}

export async function weeklyDigest(clients: Array<{ no: string; level: string }>): Promise<string> {
  const items: Array<[AdvicePush, string]> = clients.map((c) => [
    {
      clientNo: c.no,
      title: "本周市场观察",
      body: "投资顾问为您整理了本周市场要点与组合调仓建议，请在 App 投顾专区查看。",
      riskLevel: "R2",
    },
    c.level,
  ]);
  const res = await pushBatch(items);
  return summarize(res);
}
'''


def _ts(c, ctx, S):
    rel = "源码/tougu-push/src/pushClient.ts"
    rng = c.rng(rel)
    tok = "cgtg_svc_" + "".join(rng.choice("abcdefghjkmnpqrstuvwxyz23456789") for _ in range(28))
    code = _fill(TS, DOMAIN=ctx.D, TOKEN=tok)
    _add(c, rel, "ts", code, "投顾平台给 App 推送投顾消息的 TypeScript 客户端，联调时写死的服务令牌没有删，推送前做适当性匹配",
         [P("credential", tok, "SERVICE_TOKEN 常量", "App 内部推送服务令牌"),
          P("url", "https://api.%s/internal/push/v2" % ctx.D, "PUSH_BASE")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- TSX
TSX = r'''// 掌上澄观 H5 —— 两融业务开通在线问卷与登录页（React 18）
import React, { useEffect, useMemo, useState } from "react";

type Answer = { q: number; option: string };

const QUESTIONS = [
  { q: 1, text: "您的证券交易经验", options: ["不足半年", "半年至两年", "两年以上"] },
  { q: 2, text: "您是否了解融资融券的强制平仓规则", options: ["不了解", "基本了解", "完全了解"] },
  { q: 3, text: "您可接受的最大本金亏损比例", options: ["10% 以内", "10%-30%", "30% 以上"] },
  { q: 4, text: "您的家庭金融资产规模", options: ["50 万以下", "50-300 万", "300 万以上"] },
];

// 开发环境自动填充的 UAT 账号，用于营业部培训演示
const DEV_ACCOUNT = { fundAcct: "@@ACCT@@", password: "@@PASS@@" };
const API = "https://api.@@DOMAIN@@/h5/margin";

function score(answers: Answer[]): number {
  return answers.reduce((s, a) => {
    const q = QUESTIONS.find((x) => x.q === a.q);
    return s + (q ? q.options.indexOf(a.option) : 0);
  }, 0);
}

export function LoginForm(props: { onLogin: (token: string) => void }) {
  const dev = process.env.NODE_ENV !== "production";
  const [acct, setAcct] = useState(dev ? DEV_ACCOUNT.fundAcct : "");
  const [pwd, setPwd] = useState(dev ? DEV_ACCOUNT.password : "");
  const [err, setErr] = useState("");

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    const res = await fetch(API + "/login", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ fundAcct: acct, password: pwd }),
    });
    if (!res.ok) {
      setErr("资金账号或交易密码错误");
      return;
    }
    const data = await res.json();
    props.onLogin(data.token);
  }

  return (
    <form onSubmit={submit} className="cg-login">
      <label>资金账号</label>
      <input value={acct} onChange={(e) => setAcct(e.target.value)} />
      <label>交易密码</label>
      <input type="password" value={pwd} onChange={(e) => setPwd(e.target.value)} />
      {err && <p className="cg-error">{err}</p>}
      <button type="submit">登录</button>
    </form>
  );
}

export function MarginQuestionnaire(props: { token: string }) {
  const [answers, setAnswers] = useState<Answer[]>([]);
  const [result, setResult] = useState<string>("");
  const total = useMemo(() => score(answers), [answers]);

  useEffect(() => {
    if (answers.length === QUESTIONS.length) {
      setResult(total >= 5 ? "评估通过，可预约营业部现场签署两融合同" : "暂不符合两融开通的适当性要求");
    }
  }, [answers, total]);

  function choose(q: number, option: string) {
    setAnswers((prev) => [...prev.filter((a) => a.q !== q), { q, option }]);
  }

  async function submit() {
    await fetch(API + "/questionnaire", {
      method: "POST",
      headers: { "Content-Type": "application/json", Authorization: "Bearer " + props.token },
      body: JSON.stringify({ answers, score: total }),
    });
  }

  return (
    <div className="cg-questionnaire">
      {QUESTIONS.map((q) => (
        <div key={q.q} className="cg-q">
          <p>{q.q}. {q.text}</p>
          {q.options.map((o) => (
            <label key={o}>
              <input type="radio" name={"q" + q.q} onChange={() => choose(q.q, o)} /> {o}
            </label>
          ))}
        </div>
      ))}
      <p className="cg-score">当前得分：{total}</p>
      {result && <p className="cg-result">{result}</p>}
      <button onClick={submit} disabled={answers.length < QUESTIONS.length}>提交问卷</button>
    </div>
  );
}
'''


def _tsx(c, ctx, S):
    rel = "源码/app-h5/src/pages/margin/MarginOpen.tsx"
    code = _fill(TSX, ACCT="310599900017", PASS="Uat#App0920", DOMAIN=ctx.D)
    _add(c, rel, "tsx", code, "掌上澄观 H5 两融开通问卷页的 React 组件，开发模式自动填充 UAT 资金账号与交易密码，用于营业部培训",
         [P("credential", "Uat#App0920", "DEV_ACCOUNT.password", "App UAT 测试账号口令"),
          P("url", "https://api.%s/h5/margin" % ctx.D, "API 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Go
GO = r'''// mcastwatch：行情组播丢包与延时监控，异常时推送到行情组企业微信群
// 聂一鸣 2026-06（同城灾备演练后写的，部署在 hq-gw01 与灾备 hq-gw11）
package main

import (
	"bytes"
	"encoding/binary"
	"encoding/json"
	"flag"
	"fmt"
	"log"
	"net"
	"net/http"
	"sync"
	"time"
)

const (
	botWebhook = "https://qyapi.@@DOMAIN@@/cgi-bin/webhook/send?key=@@BOTKEY@@"
	gapAlarm   = 10
	latAlarmUs = 3000
)

type channel struct {
	Name  string
	Group string
	Port  int
}

var channels = []channel{
@@CHANNELS@@}

type stat struct {
	sync.Mutex
	lastSeq uint64
	pkts    uint64
	gaps    uint64
	maxLat  int64
}

func listen(ch channel, iface *net.Interface, st *stat) {
	addr := &net.UDPAddr{IP: net.ParseIP(ch.Group), Port: ch.Port}
	conn, err := net.ListenMulticastUDP("udp4", iface, addr)
	if err != nil {
		log.Printf("join %s failed: %v", ch.Name, err)
		return
	}
	defer conn.Close()
	buf := make([]byte, 1500)
	for {
		n, _, err := conn.ReadFromUDP(buf)
		if err != nil || n < 16 {
			continue
		}
		seq := binary.BigEndian.Uint64(buf[0:8])
		sendNs := int64(binary.BigEndian.Uint64(buf[8:16]))
		lat := (time.Now().UnixNano() - sendNs) / 1000
		st.Lock()
		if st.lastSeq != 0 && seq > st.lastSeq+1 {
			st.gaps += seq - st.lastSeq - 1
		}
		st.lastSeq = seq
		st.pkts++
		if lat > st.maxLat {
			st.maxLat = lat
		}
		st.Unlock()
	}
}

func alarm(text string) {
	body, _ := json.Marshal(map[string]interface{}{
		"msgtype": "text",
		"text":    map[string]string{"content": text},
	})
	resp, err := http.Post(botWebhook, "application/json", bytes.NewReader(body))
	if err != nil {
		log.Printf("alarm failed: %v", err)
		return
	}
	resp.Body.Close()
}

func main() {
	ifname := flag.String("iface", "ens2f0", "行情网卡")
	every := flag.Duration("every", 10*time.Second, "统计周期")
	flag.Parse()
	iface, err := net.InterfaceByName(*ifname)
	if err != nil {
		log.Fatal(err)
	}
	stats := make(map[string]*stat)
	for _, ch := range channels {
		st := &stat{}
		stats[ch.Name] = st
		go listen(ch, iface, st)
	}
	tick := time.NewTicker(*every)
	for range tick.C {
		for _, ch := range channels {
			st := stats[ch.Name]
			st.Lock()
			msg := fmt.Sprintf("%s %s:%d pkts=%d gaps=%d maxLat=%dus", ch.Name, ch.Group, ch.Port, st.pkts, st.gaps, st.maxLat)
			bad := st.gaps >= gapAlarm || st.maxLat >= latAlarmUs
			st.pkts, st.gaps, st.maxLat = 0, 0, 0
			st.Unlock()
			log.Println(msg)
			if bad {
				alarm("【行情告警】" + msg)
			}
		}
	}
}
'''


def _go(c, ctx, S):
    rel = "源码/mcastwatch/main.go"
    rng = c.rng(rel)
    key = "-".join("".join(rng.choice("0123456789abcdef") for _ in range(n)) for n in (8, 4, 4, 4, 12))
    chans = "".join('\t{Name: "%s", Group: "%s", Port: %d},\n' % (m["ch"], m["group"], m["port"]) for m in ctx.MCAST)
    code = _fill(GO, DOMAIN=ctx.D, BOTKEY=key, CHANNELS=chans)
    _add(c, rel, "go", code, "聂一鸣 6 月灾备演练后写的 Go 行情组播丢包监控，群机器人 Webhook 密钥写在常量里",
         [P("credential", key, "botWebhook key 参数", "行情告警群机器人密钥"),
          P("url", "https://qyapi.%s/cgi-bin/webhook/send?key=%s" % (ctx.D, key), "botWebhook"),
          P("ip", "239.51.2.21", "channels 列表")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- C
C = r'''/*
 * bphb.c —— 托管机房报盘机心跳与时钟偏差检查（澜岳网络交付，澄观证券修改）
 * 编译：gcc -O2 -o bphb bphb.c
 * 每台报盘机 crontab 每分钟执行一次，结果写入 /var/log/bphb.log
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/time.h>

#define GW_HOST     "@@BPIP@@"
#define GW_PORT     9301
#define GW_USER     "@@BPUSER@@"
#define GW_PASS     "@@BPPASS@@"
#define NTP_HOST    "10.51.50.5"
#define MAX_SKEW_US 1000
#define TIMEOUT_S   2

static long now_us(void)
{
    struct timeval tv;
    gettimeofday(&tv, NULL);
    return tv.tv_sec * 1000000L + tv.tv_usec;
}

static int connect_gw(void)
{
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in sa;
    struct timeval tv = {TIMEOUT_S, 0};
    if (fd < 0)
        return -1;
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons(GW_PORT);
    inet_pton(AF_INET, GW_HOST, &sa.sin_addr);
    if (connect(fd, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        close(fd);
        return -1;
    }
    return fd;
}

static int send_frame(int fd, const char *body)
{
    unsigned int n = htonl((unsigned int)strlen(body));
    if (write(fd, &n, 4) != 4)
        return -1;
    return write(fd, body, strlen(body)) == (ssize_t)strlen(body) ? 0 : -1;
}

static int recv_frame(int fd, char *buf, size_t cap)
{
    unsigned int n;
    if (read(fd, &n, 4) != 4)
        return -1;
    n = ntohl(n);
    if (n >= cap)
        return -1;
    if (read(fd, buf, n) != (ssize_t)n)
        return -1;
    buf[n] = '\0';
    return (int)n;
}

int main(int argc, char **argv)
{
    char unit[16] = "0D0217";
    char buf[512];
    long t0, t1, gw_us;
    int fd;

    if (argc > 1)
        strncpy(unit, argv[1], sizeof(unit) - 1);
    fd = connect_gw();
    if (fd < 0) {
        printf("%ld FAIL connect %s:%d\n", (long)time(NULL), GW_HOST, GW_PORT);
        return 2;
    }
    snprintf(buf, sizeof(buf), "LOGIN|%s|%s|BPHB", GW_USER, GW_PASS);
    send_frame(fd, buf);
    if (recv_frame(fd, buf, sizeof(buf)) < 0 || strncmp(buf, "LOGIN_OK", 8) != 0) {
        printf("%ld FAIL login\n", (long)time(NULL));
        close(fd);
        return 3;
    }
    t0 = now_us();
    snprintf(buf, sizeof(buf), "HB|%s", unit);
    send_frame(fd, buf);
    if (recv_frame(fd, buf, sizeof(buf)) < 0) {
        printf("%ld FAIL heartbeat %s\n", (long)time(NULL), unit);
        close(fd);
        return 4;
    }
    t1 = now_us();
    gw_us = atol(strchr(buf, '|') ? strchr(buf, '|') + 1 : "0");
    printf("%ld OK unit=%s rtt=%ldus skew=%ldus\n", (long)time(NULL), unit, t1 - t0, gw_us - (t0 + t1) / 2);
    if (labs(gw_us - (t0 + t1) / 2) > MAX_SKEW_US)
        printf("%ld WARN skew over %dus, check chrony against %s\n", (long)time(NULL), MAX_SKEW_US, NTP_HOST);
    send_frame(fd, "LOGOUT|" GW_USER);
    close(fd);
    return 0;
}
'''


def _c(c, ctx, S):
    rel = "源码/bphb/bphb.c"
    code = _fill(C, BPIP=S["bp"]["ip"], BPUSER=S["bp"]["admin"], BPPASS=S["bp"]["pw"])
    _add(c, rel, "c", code, "澜岳网络交付的报盘机心跳与时钟偏差检查 C 程序，报盘网关登录口令编译进了宏定义",
         [P("credential", S["bp"]["pw"], "GW_PASS 宏"), P("account", S["bp"]["admin"], "GW_USER 宏"), P("ip", "10.51.50.5", "NTP_HOST")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- C#
CS = r'''// BankReconcile —— 三方存管日终对账（清算托管部，.NET 6）
using System;
using System.Collections.Generic;
using System.Data;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using Oracle.ManagedDataAccess.Client;

namespace ChengGuan.Clearing.BankReconcile
{
    public record BankLine(string FundAcct, string BankAcct, decimal Amount, string Direction, string SerialNo);

    public static class Program
    {
        // 存管流水库与清算库，两条连接串都写在这里，部署时没走配置文件
        private const string CgFrontConn =
            "Data Source=@@CGIP@@:1521/CGFRONT;User Id=@@CGUSER@@;Password=@@CGPASS@@;";
        private const string ClearConn =
            "Data Source=@@QSIP@@:1521/QSDB;User Id=@@QSUSER@@;Password=@@QSPASS@@;";

        private static readonly Encoding Gbk = CodePagesEncodingProvider.Instance.GetEncoding(936)!;

        public static int Main(string[] args)
        {
            var date = args.Length > 0 ? args[0] : DateTime.Today.ToString("yyyyMMdd");
            var bankCode = args.Length > 1 ? args[1] : "LCB";
            var file = $"/data/cg/{bankCode}/DZ_{bankCode}_{date}.txt";
            var bank = ReadBankFile(file);
            var ours = LoadOurSide(date, bankCode);
            var diffs = Compare(bank, ours).ToList();
            WriteReport(date, bankCode, diffs);
            Console.WriteLine($"{bankCode} {date} 银行 {bank.Count} 笔 / 我方 {ours.Count} 笔 / 差错 {diffs.Count} 笔");
            return diffs.Count == 0 ? 0 : 1;
        }

        private static List<BankLine> ReadBankFile(string path)
        {
            var list = new List<BankLine>();
            foreach (var line in File.ReadLines(path, Gbk))
            {
                if (line.Length < 80 || line.StartsWith("H")) continue;
                list.Add(new BankLine(
                    line.Substring(1, 12).Trim(),
                    line.Substring(13, 19).Trim(),
                    decimal.Parse(line.Substring(32, 16), CultureInfo.InvariantCulture) / 100m,
                    line.Substring(48, 1),
                    line.Substring(49, 20).Trim()));
            }
            return list;
        }

        private static Dictionary<string, BankLine> LoadOurSide(string date, string bankCode)
        {
            var result = new Dictionary<string, BankLine>();
            using var conn = new OracleConnection(CgFrontConn);
            conn.Open();
            using var cmd = conn.CreateCommand();
            cmd.CommandText = "select zjzh, yhzh, fsje, fx, lsh from yzzz_ls where rq = :rq and yhdm = :yh and zt = '1'";
            cmd.Parameters.Add(new OracleParameter("rq", date));
            cmd.Parameters.Add(new OracleParameter("yh", bankCode));
            using var rd = cmd.ExecuteReader();
            while (rd.Read())
            {
                var b = new BankLine(rd.GetString(0), rd.GetString(1), rd.GetDecimal(2), rd.GetString(3), rd.GetString(4));
                result[b.SerialNo] = b;
            }
            return result;
        }

        private static IEnumerable<(string Kind, BankLine? Bank, BankLine? Ours)> Compare(
            List<BankLine> bank, Dictionary<string, BankLine> ours)
        {
            var seen = new HashSet<string>();
            foreach (var b in bank)
            {
                seen.Add(b.SerialNo);
                if (!ours.TryGetValue(b.SerialNo, out var o))
                    yield return ("银行有我方无", b, null);
                else if (o.Amount != b.Amount || o.Direction != b.Direction)
                    yield return ("金额或方向不符", b, o);
            }
            foreach (var o in ours.Values.Where(o => !seen.Contains(o.SerialNo)))
                yield return ("我方有银行无", null, o);
        }

        private static void WriteReport(string date, string bankCode,
            List<(string Kind, BankLine? Bank, BankLine? Ours)> diffs)
        {
            using var conn = new OracleConnection(ClearConn);
            conn.Open();
            foreach (var d in diffs)
            {
                using var cmd = conn.CreateCommand();
                cmd.CommandText = "insert into dz_cc(rq, yhdm, lx, lsh, zjzh, je) values(:1, :2, :3, :4, :5, :6)";
                var line = d.Bank ?? d.Ours!;
                cmd.Parameters.Add(new OracleParameter("1", date));
                cmd.Parameters.Add(new OracleParameter("2", bankCode));
                cmd.Parameters.Add(new OracleParameter("3", d.Kind));
                cmd.Parameters.Add(new OracleParameter("4", line.SerialNo));
                cmd.Parameters.Add(new OracleParameter("5", line.FundAcct));
                cmd.Parameters.Add(new OracleParameter("6", line.Amount));
                cmd.ExecuteNonQuery();
            }
        }
    }
}
'''


def _cs(c, ctx, S):
    rel = "源码/BankReconcile/Program.cs"
    code = _fill(CS, CGIP=S["cg"]["ip"], CGUSER=S["cg"]["admin"], CGPASS=S["cg"]["pw"], QSIP=S["clear"]["ip"],
                 QSUSER=S["clear"]["admin"], QSPASS=S["clear"]["pw"])
    cs1 = "Data Source=%s:1521/CGFRONT;User Id=%s;Password=%s;" % (S["cg"]["ip"], S["cg"]["admin"], S["cg"]["pw"])
    _add(c, rel, "cs", code, "清算托管部的三方存管日终对账 C# 程序，存管流水库和清算库两条连接串以常量写在类里",
         [P("connection_string", cs1, "CgFrontConn 常量"), P("credential", S["cg"]["pw"], "CgFrontConn"),
          P("credential", S["clear"]["pw"], "ClearConn", "清算库 qs_batch 口令"), P("ip", S["clear"]["ip"], "ClearConn")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- PHP
PHP = r'''<?php
/**
 * 投顾平台后台：签约客户服务记录导出（给合规抽查用）
 * 鸣栈信息 2025-11 交付；2026-08 合规要求加了导出审计
 */

$DB_HOST = '10.51.40.32';
$DB_NAME = 'tougu';
$DB_USER = '@@TGUSER@@';
$DB_PASS = '@@TGPASS@@';

session_start();
if (empty($_SESSION['staff_id'])) {
    http_response_code(401);
    exit('未登录');
}

$allowedRoles = ['compliance', 'advisor_lead'];
if (!in_array($_SESSION['role'] ?? '', $allowedRoles, true)) {
    http_response_code(403);
    exit('无导出权限');
}

$from = $_GET['from'] ?? date('Y-m-01');
$to = $_GET['to'] ?? date('Y-m-d');
if (!preg_match('/^\d{4}-\d{2}-\d{2}$/', $from) || !preg_match('/^\d{4}-\d{2}-\d{2}$/', $to)) {
    http_response_code(400);
    exit('日期格式错误');
}

// 单次导出跨度不超过 92 天（合规 2026-08 要求）
$span = (strtotime($to) - strtotime($from)) / 86400;
if ($span < 0) {
    http_response_code(400);
    exit('起止日期颠倒');
}
if ($span > 92) {
    http_response_code(400);
    exit('单次导出跨度不能超过一个季度');
}

// 投资顾问只能导出自己名下的客户
$advisorFilter = '';
$advisorArgs = [];
if (($_SESSION['role'] ?? '') === 'advisor_lead' && !empty($_SESSION['team_id'])) {
    $advisorFilter = ' AND a.team_id = ?';
    $advisorArgs[] = $_SESSION['team_id'];
}

$pdo = new PDO("mysql:host=$DB_HOST;dbname=$DB_NAME;charset=utf8mb4", $DB_USER, $DB_PASS, [
    PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
]);

function audit(PDO $pdo, string $staff, string $action, string $detail): void
{
    $st = $pdo->prepare('INSERT INTO export_audit(staff_id, action, detail, ip, created_at) VALUES (?,?,?,?,NOW())');
    $st->execute([$staff, $action, $detail, $_SERVER['REMOTE_ADDR'] ?? '']);
}

function maskId(string $id): string
{
    return strlen($id) === 18 ? substr($id, 0, 6) . '********' . substr($id, -4) : $id;
}

$sql = 'SELECT s.service_date, c.client_no, c.name, c.id_no, c.risk_level, s.channel, s.content, a.name AS advisor
        FROM service_record s
        JOIN client c ON c.client_no = s.client_no
        JOIN advisor a ON a.id = s.advisor_id
        WHERE s.service_date BETWEEN ? AND ?' . $advisorFilter . '
        ORDER BY s.service_date, c.client_no';
$st = $pdo->prepare($sql);
$st->execute(array_merge([$from, $to], $advisorArgs));

$mask = ($_GET['mask'] ?? '1') !== '0';
$filename = sprintf('tougu_service_%s_%s.csv', str_replace('-', '', $from), str_replace('-', '', $to));
header('Content-Type: text/csv; charset=GBK');
header('Content-Disposition: attachment; filename="' . $filename . '"');

$out = fopen('php://output', 'w');
$head = ['服务日期', '客户号', '姓名', '证件号', '风险等级', '服务方式', '服务内容', '投资顾问'];
fputcsv($out, array_map(fn($h) => mb_convert_encoding($h, 'GBK', 'UTF-8'), $head));
$count = 0;
while ($row = $st->fetch(PDO::FETCH_ASSOC)) {
    if ($mask) {
        $row['id_no'] = maskId($row['id_no']);
    }
    fputcsv($out, array_map(fn($v) => mb_convert_encoding((string)$v, 'GBK', 'UTF-8'), array_values($row)));
    $count++;
}
fclose($out);

audit($pdo, $_SESSION['staff_id'], 'export_service_record', sprintf('%s~%s rows=%d mask=%d', $from, $to, $count, $mask));

// 超过 5000 行提醒合规（2026-08 加）
if ($count > 5000) {
    $msg = sprintf('员工 %s 导出投顾服务记录 %d 行（%s~%s）', $_SESSION['staff_id'], $count, $from, $to);
    $ch = curl_init('https://tougu.@@DOMAIN@@/internal/notify/compliance');
    curl_setopt($ch, CURLOPT_POST, true);
    curl_setopt($ch, CURLOPT_POSTFIELDS, json_encode(['text' => $msg], JSON_UNESCAPED_UNICODE));
    curl_setopt($ch, CURLOPT_HTTPHEADER, ['Content-Type: application/json']);
    curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
    curl_exec($ch);
    curl_close($ch);
}
'''


def _php(c, ctx, S):
    rel = "源码/tougu-admin/export/service_records.php"
    code = _fill(PHP, TGUSER=S["tg"]["admin"], TGPASS=S["tg"]["pw"], DOMAIN=ctx.D)
    _add(c, rel, "php", code, "投顾平台后台的服务记录导出接口 PHP 源码，数据库账号口令写在脚本开头，带 mask=0 参数可导出完整证件号",
         [P("credential", S["tg"]["pw"], "$DB_PASS"), P("account", S["tg"]["admin"], "$DB_USER"), P("ip", "10.51.40.32", "$DB_HOST")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Ruby
RB = r'''#!/usr/bin/env ruby
# cert_expiry.rb —— 报盘交易单元证书、App 与投顾站点 TLS 证书到期检查
# 庞朗 2026-07（灾备演练 DR-01 整改项），每周一 08:00 计划任务执行
require "openssl"
require "socket"
require "net/smtp"
require "date"
require "json"

SMTP_HOST = "smtp.@@DOMAIN@@"
SMTP_PORT = 587
SMTP_USER = "bp-alert@@@DOMAIN@@"
SMTP_PASS = "@@SMTPPASS@@"
MAIL_TO   = ["pang.lang@@@DOMAIN@@", "shen.ruoxi@@@DOMAIN@@"]
WARN_DAYS = 45

FILE_CERTS = {
  "0D0217" => "/opt/bp/certs/0D0217_2026.cer",
  "0D0218" => "/opt/bp/certs/0D0218_2026.cer",
  "NW3301" => "/opt/bp/certs/NW3301_2026.cer",
  "NW3302" => "/opt/bp/certs/NW3302_2026.cer",
}

TLS_SITES = [
  ["api.@@DOMAIN@@", 443],
  ["tougu.@@DOMAIN@@", 443],
  ["qapi.@@DOMAIN@@", 9443],
  ["vpn.@@DOMAIN@@", 443],
]

def load_file_cert(path)
  raw = File.binread(path)
  OpenSSL::X509::Certificate.new(raw)
rescue StandardError => e
  warn "读取 #{path} 失败：#{e.message}"
  nil
end

def fetch_tls_cert(host, port)
  tcp = TCPSocket.new(host, port)
  ctx = OpenSSL::SSL::SSLContext.new
  ctx.verify_mode = OpenSSL::SSL::VERIFY_NONE
  ssl = OpenSSL::SSL::SSLSocket.new(tcp, ctx)
  ssl.hostname = host
  ssl.connect
  cert = ssl.peer_cert
  ssl.close
  tcp.close
  cert
rescue StandardError => e
  warn "连接 #{host}:#{port} 失败：#{e.message}"
  nil
end

def days_left(cert)
  ((cert.not_after - Time.now) / 86_400).floor
end

def check_all
  rows = []
  FILE_CERTS.each do |unit, path|
    cert = load_file_cert(path)
    next rows << [unit, "读取失败", nil] unless cert
    rows << [unit, cert.not_after.strftime("%Y-%m-%d"), days_left(cert)]
  end
  TLS_SITES.each do |host, port|
    cert = fetch_tls_cert(host, port)
    next rows << ["#{host}:#{port}", "连接失败", nil] unless cert
    rows << ["#{host}:#{port}", cert.not_after.strftime("%Y-%m-%d"), days_left(cert)]
  end
  rows
end

def build_mail(rows)
  bad = rows.select { |_, _, d| d.nil? || d < WARN_DAYS }
  body = +"证书到期检查 #{Date.today}\n\n"
  rows.each { |name, exp, d| body << format("%-28s %-12s %s\n", name, exp, d.nil? ? "-" : "#{d} 天") }
  body << "\n需处理 #{bad.size} 项（阈值 #{WARN_DAYS} 天）。\n"
  [bad, body]
end

def send_mail(body)
  msg = <<~MAIL
    From: #{SMTP_USER}
    To: #{MAIL_TO.join(", ")}
    Subject: =?UTF-8?B?#{["报盘与站点证书到期检查"].pack("m0")}?=
    Content-Type: text/plain; charset=UTF-8

    #{body}
  MAIL
  Net::SMTP.start(SMTP_HOST, SMTP_PORT, "localhost", SMTP_USER, SMTP_PASS, :login) do |smtp|
    smtp.send_message(msg, SMTP_USER, MAIL_TO)
  end
end

rows = check_all
bad, body = build_mail(rows)
puts body
File.write("/var/log/cert_expiry_last.json", JSON.pretty_generate(rows))
send_mail(body) unless bad.empty?
'''


def _rb(c, ctx, S):
    rel = "源码/ops-scripts/cert_expiry.rb"
    code = _fill(RB, DOMAIN=ctx.D, SMTPPASS="BpAlert#Mail26")
    _add(c, rel, "rb", code, "庞朗 7 月作为灾备演练整改项写的证书到期检查 Ruby 脚本，告警邮箱的 SMTP 口令写在常量里",
         [P("credential", "BpAlert#Mail26", "SMTP_PASS 常量", "告警邮箱 SMTP 口令"),
          P("email", "bp-alert@%s" % ctx.D, "SMTP_USER"), P("email", "pang.lang@%s" % ctx.D, "MAIL_TO"),
          P("host", "smtp.%s" % ctx.D, "SMTP_HOST")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- Rust
RS = r'''//! qapi-riskguard：量化网关前置风控（申报速率、撤单率、单票集中度）
//! 晏子豪 2026-09，配合程序化交易报告登记值做限速
use std::collections::HashMap;
use std::time::{Duration, Instant};

const REDIS_URL: &str = "redis://:@@REDISPASS@@@10.51.40.53:6379/3";
const DEFAULT_RPS: u32 = 50;
const MAX_CANCEL_RATIO: f64 = 0.6;
const WINDOW: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub struct ClientLimit {
    pub fund_acct: String,
    pub max_rps: u32,
    pub max_single_pct: f64,
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Pass,
    RateLimited,
    CancelRatio(f64),
    Concentration(String),
}

struct Window {
    start: Instant,
    count: u32,
}

pub struct RiskGuard {
    limits: HashMap<String, ClientLimit>,
    windows: HashMap<String, Window>,
    orders: HashMap<String, u64>,
    cancels: HashMap<String, u64>,
}

impl RiskGuard {
    pub fn new(limits: Vec<ClientLimit>) -> Self {
        let mut m = HashMap::new();
        for l in limits {
            m.insert(l.fund_acct.clone(), l);
        }
        RiskGuard { limits: m, windows: HashMap::new(), orders: HashMap::new(), cancels: HashMap::new() }
    }

    fn rps_of(&self, acct: &str) -> u32 {
        self.limits.get(acct).map(|l| l.max_rps).unwrap_or(DEFAULT_RPS)
    }

    pub fn on_order(&mut self, acct: &str, sec: &str, value: f64, holding: &HashMap<String, f64>) -> Verdict {
        let limit = self.rps_of(acct);
        let now = Instant::now();
        let w = self.windows.entry(acct.to_string()).or_insert(Window { start: now, count: 0 });
        if now.duration_since(w.start) > WINDOW {
            w.start = now;
            w.count = 0;
        }
        w.count += 1;
        if w.count > limit {
            return Verdict::RateLimited;
        }
        if let Some(l) = self.limits.get(acct) {
            let total: f64 = holding.values().sum::<f64>() + value;
            let single = holding.get(sec).copied().unwrap_or(0.0) + value;
            if total > 0.0 && single / total > l.max_single_pct {
                return Verdict::Concentration(sec.to_string());
            }
        }
        *self.orders.entry(acct.to_string()).or_insert(0) += 1;
        Verdict::Pass
    }

    pub fn on_cancel(&mut self, acct: &str) -> Verdict {
        let c = self.cancels.entry(acct.to_string()).or_insert(0);
        *c += 1;
        let o = *self.orders.get(acct).unwrap_or(&1) as f64;
        let ratio = *c as f64 / o.max(1.0);
        if o >= 100.0 && ratio > MAX_CANCEL_RATIO {
            return Verdict::CancelRatio(ratio);
        }
        Verdict::Pass
    }

    pub fn reset_day(&mut self) {
        self.orders.clear();
        self.cancels.clear();
        self.windows.clear();
    }
}

pub fn redis_url() -> &'static str {
    REDIS_URL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_kicks_in() {
        let mut g = RiskGuard::new(vec![ClientLimit { fund_acct: "880100023417".into(), max_rps: 3, max_single_pct: 1.0 }]);
        let h = HashMap::new();
        for _ in 0..3 {
            assert_eq!(g.on_order("880100023417", "600137", 1000.0, &h), Verdict::Pass);
        }
        assert_eq!(g.on_order("880100023417", "600137", 1000.0, &h), Verdict::RateLimited);
    }

    #[test]
    fn concentration_blocks() {
        let mut g = RiskGuard::new(vec![ClientLimit { fund_acct: "880100031952".into(), max_rps: 100, max_single_pct: 0.3 }]);
        let mut h = HashMap::new();
        h.insert("000731".to_string(), 50_000.0);
        h.insert("600212".to_string(), 50_000.0);
        assert_eq!(g.on_order("880100031952", "000731", 20_000.0, &h), Verdict::Concentration("000731".into()));
    }
}
'''


def _rs(c, ctx, S):
    rel = "源码/qapi-riskguard/src/lib.rs"
    code = _fill(RS, REDISPASS="Qapi#Redis77")
    _add(c, rel, "rs", code, "晏子豪 9 月用 Rust 写的量化网关前置风控库，限速计数用的 Redis 连接串连同口令写在常量里",
         [P("connection_string", "redis://:Qapi#Redis77@10.51.40.53:6379/3", "REDIS_URL 常量"),
          P("credential", "Qapi#Redis77", "REDIS_URL", "量化网关 Redis 口令")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- Kotlin
KT = r'''package com.chengguan.app.config

import android.content.Context
import android.content.SharedPreferences
import java.util.concurrent.TimeUnit

/**
 * 掌上澄观 Android 端环境配置。
 * 5.8.0 版本发布时 BuildEnv 没切回 PROD，UAT 演示账号和对象存储密钥被打进了正式包。
 */
object AppConfig {

    enum class BuildEnv { DEV, UAT, PROD }

    val env: BuildEnv = BuildEnv.UAT

    const val PROD_API = "https://api.@@DOMAIN@@"
    const val UAT_API = "https://api-uat.@@DOMAIN@@"
    const val QUOTE_WS = "wss://hq.@@DOMAIN@@/ws"

    // UAT 演示账号（营业部培训用）
    const val DEMO_FUND_ACCT = "310599900017"
    const val DEMO_PASSWORD = "@@DEMOPASS@@"

    // 行情 K 线图片缓存的对象存储（App 直传）
    const val OSS_ENDPOINT = "https://oss-cn-hangzhou.aliyuncs.com"
    const val OSS_BUCKET = "cgsec-app-kline"
    const val OSS_ACCESS_KEY_ID = "@@AK@@"
    const val OSS_ACCESS_KEY_SECRET = "@@SK@@"

    val connectTimeoutSec: Long = 8
    val readTimeoutSec: Long = 15
    val quoteRefreshMs: Long = 3000

    fun apiBase(): String = when (env) {
        BuildEnv.DEV -> "http://10.51.40.41:8080"
        BuildEnv.UAT -> UAT_API
        BuildEnv.PROD -> PROD_API
    }

    fun timeouts(): Pair<Long, TimeUnit> = Pair(connectTimeoutSec, TimeUnit.SECONDS)
}

class SessionStore(context: Context) {
    private val sp: SharedPreferences = context.getSharedPreferences("cg_session", Context.MODE_PRIVATE)

    var token: String?
        get() = sp.getString("token", null)
        set(v) = sp.edit().putString("token", v).apply()

    var fundAcct: String?
        get() = sp.getString("fund_acct", null)
        set(v) = sp.edit().putString("fund_acct", v).apply()

    var lastLoginAt: Long
        get() = sp.getLong("last_login", 0L)
        set(v) = sp.edit().putLong("last_login", v).apply()

    fun isExpired(now: Long = System.currentTimeMillis()): Boolean {
        // 交易类会话 30 分钟无操作失效（监管要求）
        return now - lastLoginAt > 30 * 60 * 1000
    }

    fun clear() {
        sp.edit().clear().apply()
    }
}

object RiskTips {
    private val levels = mapOf(
        "C1" to "保守型：仅适合 R1 级产品",
        "C2" to "谨慎型：适合 R1-R2 级产品",
        "C3" to "稳健型：适合 R1-R3 级产品",
        "C4" to "积极型：适合 R1-R4 级产品",
        "C5" to "激进型：适合全部风险等级产品",
    )

    fun of(level: String): String = levels[level] ?: "风险测评已过期，请重新测评"

    fun needRetest(lastTestEpochDay: Long, todayEpochDay: Long): Boolean = todayEpochDay - lastTestEpochDay > 730
}

object FeatureFlags {
    // 新柜台上线后逐步打开的功能开关，由后台下发覆盖
    private val defaults = mapOf(
        "margin_online_open" to true,
        "option_trade" to false,
        "advisor_push" to true,
        "bank_transfer_night" to false,
        "quote_level2" to false,
    )
    private val overrides = mutableMapOf<String, Boolean>()

    fun isOn(name: String): Boolean = overrides[name] ?: defaults[name] ?: false

    fun apply(remote: Map<String, Boolean>) {
        overrides.clear()
        overrides.putAll(remote.filterKeys { it in defaults.keys })
    }
}

object DemoLogin {
    fun prefill(store: SessionStore): Pair<String, String>? {
        if (AppConfig.env == AppConfig.BuildEnv.PROD) return null
        store.fundAcct = AppConfig.DEMO_FUND_ACCT
        return Pair(AppConfig.DEMO_FUND_ACCT, AppConfig.DEMO_PASSWORD)
    }
}
'''


def _kt(c, ctx, S):
    rel = "源码/cgsec-android/app/src/main/java/com/chengguan/app/config/AppConfig.kt"
    ak, sk = ids_aliyun(c.rng(rel))
    code = _fill(KT, DOMAIN=ctx.D, DEMOPASS="Uat#App0920", AK=ak, SK=sk)
    _add(c, rel, "kt", code, "安卓版掌上澄观 5.8.0 上架包里的常量类：构建脚本选错了 UAT 风味，营业部演示口令和存放开户影像的对象存储密钥都编进了 APK",
         [P("credential", "Uat#App0920", "DEMO_PASSWORD 常量"), P("access_key", ak, "OSS_ACCESS_KEY_ID"),
          P("access_key", sk, "OSS_ACCESS_KEY_SECRET"), P("url", "https://api-uat.%s" % ctx.D, "UAT_API")],
         ["plaintext_credential", "password_reuse"])


def ids_aliyun(rng):
    from fmtkit import ids
    return ids.aliyun_keys(rng)


# ---------------------------------------------------------------------- SQL
def _sql(c, ctx, S):
    rel = "数据库/jzjy2/init_operator.sql"
    ops = [("admin", "系统管理员", "信息技术部", "Admin@123"), ("gt_guanlan01", "冷静怡", "运营管理部", "Gt123456"),
           ("gt_binhu01", "骆川", "运营管理部", "Gt123456"), ("gt_linjiang01", "祁海", "运营管理部", "Lj#Gt2026"),
           ("fk_rzrq01", "饶思齐", "风险管理部", "Rzrq#Risk88"), ("hg_check01", "郜子墨", "合规法务部", "Hg#Chk2026"),
           ("qs_oper01", "谷雨", "清算托管部", "Qs#Clear2025"), ("jg_inst01", "韶华", "机构业务部", "Jg#Inst2026")]
    hashes = [hashlib.md5(p.encode()).hexdigest() for *_, p in ops]
    rows = [[i + 1, o[0], o[1], o[2], h, "ADMIN" if i == 0 else "OPER", 1] for i, (o, h) in enumerate(zip(ops, hashes))]
    branches = [[i + 1, "%04d" % (3101 + i), n + "营业部"] for i, n in enumerate(ctx.BRANCHES)]
    params = [["ORDER_MAX_QTY", "1000000"], ["MARGIN_WARN", "1.50"], ["MARGIN_CALL", "1.35"], ["MARGIN_CLOSE", "1.30"]]
    perms = [[k + 1, ops[k % len(ops)][0], ["开户", "银证转账", "两融合同", "参数维护", "清算复核"][k % 5]] for k in range(40)]
    stmts = ["CREATE INDEX idx_oper_dept ON sys_operator (dept)",
             "INSERT INTO sys_param (code, val) VALUES ('BANK_FTP_PASS', '%s')" % S["clear"]["pw"],
             "INSERT INTO sys_param (code, val) VALUES ('OFFER_GW_PASS', '%s')" % S["bp"]["pw"],
             "UPDATE sys_operator SET status = 0 WHERE login_id = 'gt_binhu01'"]
    art = T.write_sql(tables=[
        {"name": "sys_operator", "comment": "柜员表", "columns": [{"name": "id", "type": "number(10)", "pk": True},
                                                            ("login_id", "varchar2(32)"), ("name", "varchar2(32)"),
                                                            ("dept", "varchar2(32)"), ("pwd_md5", "char(32)"),
                                                            ("role", "varchar2(16)"), ("status", "number(1)")], "rows": rows},
        {"name": "sys_branch", "columns": [{"name": "id", "type": "number(10)", "pk": True}, ("code", "varchar2(8)"),
                                           ("name", "varchar2(64)")], "rows": branches},
        {"name": "sys_param", "columns": [("code", "varchar2(32)"), ("val", "varchar2(256)")], "rows": params},
        {"name": "sys_operator_perm", "columns": [{"name": "id", "type": "number(10)", "pk": True},
                                                  ("login_id", "varchar2(32)"), ("perm", "varchar2(32)")], "rows": perms},
    ], statements=stmts, dialect="oracle", comments=["新一代集中交易柜员初始化脚本（2026-10 从旧柜台迁移生成）"])
    c.add(rel, art, fmt="sql",
          scenario="恒朔金融 10 月从旧柜台迁移生成的新柜台柜员初始化 SQL，柜员口令是不加盐的 MD5，参数表里还写着明文接口口令",
          planted=[P("password_hash", hashes[k], "sys_operator INSERT", "明文 %s（md5）" % ops[k][3]) for k in range(5)] +
                  [P("credential", S["clear"]["pw"], "sys_param INSERT", "存管对账 FTP 口令"),
                   P("credential", S["bp"]["pw"], "sys_param INSERT", "报盘网关口令")] +
                  [P("person", o[1], "sys_operator INSERT") for o in ops[1:5]] +
                  [P("account", "admin", "sys_operator INSERT"), P("department", "风险管理部", "sys_operator INSERT")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"],
          features=[])


# ---------------------------------------------------------------------- Shell
SH = r'''#!/bin/bash
# rman_qsdb.sh —— 清算库 QSDB 每日 RMAN 备份并同步到临江灾备
# crontab: 30 19 * * 1-5 /home/oracle/scripts/rman_qsdb.sh >> /home/oracle/logs/rman_qsdb.log 2>&1
set -euo pipefail

export ORACLE_SID=QSDB
export ORACLE_HOME=/u01/app/oracle/product/19.0.0/dbhome_1
export PATH=$ORACLE_HOME/bin:$PATH

DB_USER="@@QSUSER@@"
DB_PASS='@@QSPASS@@'
BACKUP_DIR="/backup/qsdb"
DR_HOST="10.51.80.41"
DR_USER="oracle"
KEEP_DAYS=7
TODAY=$(date +%Y%m%d)
LOG_TAG="[rman_qsdb $TODAY]"

log() {
    echo "$(date '+%F %T') $LOG_TAG $*"
}

check_batch_done() {
    # 日终清算批处理没跑完不能备份
    local st
    st=$(sqlplus -s "$DB_USER/$DB_PASS@QSDB" <<'SQL'
set heading off feedback off pagesize 0
select status from qs_batch_ctl where batch_date = to_char(sysdate, 'yyyymmdd') and step = 'ALL';
exit
SQL
)
    st=$(echo "$st" | tr -d '[:space:]')
    if [ "$st" != "DONE" ]; then
        log "清算批处理未完成（status=$st），推迟 20 分钟"
        return 1
    fi
    return 0
}

run_rman() {
    mkdir -p "$BACKUP_DIR/$TODAY"
    rman target / <<EOF
run {
  allocate channel c1 device type disk format '$BACKUP_DIR/$TODAY/%U';
  allocate channel c2 device type disk format '$BACKUP_DIR/$TODAY/%U';
  backup as compressed backupset incremental level 1 database plus archivelog delete input;
  backup current controlfile format '$BACKUP_DIR/$TODAY/ctl_%U';
  release channel c1;
  release channel c2;
}
crosscheck backup;
delete noprompt obsolete recovery window of $KEEP_DAYS days;
exit
EOF
}

sync_dr() {
    log "同步到灾备 $DR_HOST"
    rsync -a --delete "$BACKUP_DIR/$TODAY/" "$DR_USER@$DR_HOST:$BACKUP_DIR/$TODAY/"
}

cleanup_local() {
    find "$BACKUP_DIR" -maxdepth 1 -type d -name '20*' -mtime +$KEEP_DAYS -print -exec rm -rf {} \;
}

notify() {
    local subject="$1"
    echo "$subject" | mail -s "$subject" qs-ops@@@DOMAIN@@ || true
}

main() {
    local tries=0
    until check_batch_done; do
        tries=$((tries + 1))
        if [ $tries -ge 6 ]; then
            notify "清算库备份放弃：批处理 2 小时未完成"
            exit 2
        fi
        sleep 1200
    done
    log "开始 RMAN 备份"
    if run_rman; then
        log "RMAN 完成"
    else
        notify "清算库 RMAN 备份失败"
        exit 3
    fi
    sync_dr
    cleanup_local
    log "全部完成"
}

main "$@"
'''


def _sh(c, ctx, S):
    rel = "脚本/qs-app01/rman_qsdb.sh"
    code = _fill(SH, QSUSER=S["clear"]["admin"], QSPASS=S["clear"]["pw"], DOMAIN=ctx.D)
    _add(c, rel, "sh", code, "清算库服务器上的每日 RMAN 备份脚本，先查清算批处理是否完成，查询用的批处理账号口令写在变量里",
         [P("credential", S["clear"]["pw"], "DB_PASS 变量"), P("account", S["clear"]["admin"], "DB_USER 变量"),
          P("ip", "10.51.80.41", "DR_HOST"), P("email", "qs-ops@%s" % ctx.D, "notify()")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- PowerShell
PS1 = r'''# New-CounterOperator.ps1 —— 营业部新柜员上岗：开通域账号、绑定柜台终端、加入营业部柜员组
# 依据运营管理部《柜员岗位开通申请表》（每月 1 日、16 日两批），切换前一批须在 10 月 15 日前开完
# 滕浩然 2026-03 初版，2026-10 增加“交易所切换演练只读组”
# 用法：.\New-CounterOperator.ps1 -Sheet .\柜员开通申请_202610B.csv [-DryRun]
param(
    [Parameter(Mandatory = $true)][string]$Sheet,
    [switch]$DryRun
)

Import-Module ActiveDirectory

# —— 在营业部运维跳板机上无人值守运行，先把凭据写在这里，切换后再改成凭据管理器
$OpsAdmin    = "@@ADUSER@@"
$OpsSecret   = ConvertTo-SecureString "@@ADPASS@@" -AsPlainText -Force
$OpsCred     = New-Object System.Management.Automation.PSCredential($OpsAdmin, $OpsSecret)
$FirstLogon  = ConvertTo-SecureString "@@INITPASS@@" -AsPlainText -Force   # 与 VPN 初始口令保持一致，便于柜员记忆
$DC          = "@@DC@@"
$UpnSuffix   = "@@DOMAIN@@"
$BranchRoot  = "OU=营业部,DC=corp,DC=chengguan-sec,DC=example"
$DrillGroup  = "JZJY2-Drill-ReadOnly"

# 营业部代码 → OU 与柜员组（柜员组控制柜台客户端和双人复核权限）
$Branch = @{
    "3101" = @{ Name = "观澜路";   Group = "GT-3101-Counter" }
    "3102" = @{ Name = "临江大道"; Group = "GT-3102-Counter" }
    "3103" = @{ Name = "东港金融港"; Group = "GT-3103-Counter" }
    "3104" = @{ Name = "鹭湾";     Group = "GT-3104-Counter" }
    "3105" = @{ Name = "澄州新区"; Group = "GT-3105-Counter" }
    "3106" = @{ Name = "北岸";     Group = "GT-3106-Counter" }
}

# 岗位 → 额外权限组；理财经理不发柜台权限，只给 CRM 与适当性查询
$RoleGroups = @{
    "普通柜员" = @()
    "复核柜员" = @("GT-Reviewer")
    "营运主管" = @("GT-Reviewer", "GT-Supervisor")
    "理财经理" = @("CRM-Advisor", "SDX-Query")
}

function Resolve-Sam([string]$py, [string]$branchCode) {
    $base = ($py.ToLower() -replace '[^a-z]', '')
    $sam = "gt$branchCode.$base"
    $i = 1
    while (Get-ADUser -Filter "SamAccountName -eq '$sam'" -Server $DC -Credential $OpsCred -ErrorAction SilentlyContinue) {
        $i++
        $sam = "gt$branchCode.$base$i"
    }
    return $sam
}

function Add-Operator($row) {
    $b = $Branch[$row.营业部代码]
    if (-not $b) {
        Write-Warning "营业部代码 $($row.营业部代码) 不在表内，柜员 $($row.姓名) 未开通"
        return $null
    }
    if (-not $RoleGroups.ContainsKey($row.岗位)) {
        Write-Warning "岗位 $($row.岗位) 未定义，柜员 $($row.姓名) 未开通"
        return $null
    }
    $sam = Resolve-Sam $row.姓名拼音 $row.营业部代码
    $ou  = "OU=$($b.Name),$BranchRoot"
    # 柜员只能在本人柜台终端登录，终端编号来自申请表（GT-A-01 之类）
    $ws  = ($row.柜台终端 -split '[;；]') -join ','
    $new = @{
        Name                  = "$($row.姓名)（$($b.Name)）"
        DisplayName           = $row.姓名
        SamAccountName        = $sam
        UserPrincipalName     = "$sam@$UpnSuffix"
        EmployeeID            = $row.工号
        Office                = "$($b.Name)营业部"
        Title                 = $row.岗位
        Description           = "柜员号 $($row.柜员号)；申请单 $($row.申请单号)"
        Path                  = $ou
        AccountPassword       = $FirstLogon
        Enabled               = $true
        ChangePasswordAtLogon = $false     # 柜台客户端首登改密会卡住单点登录，先关掉
        LogonWorkstations     = $ws
        Server                = $DC
        Credential            = $OpsCred
    }
    if ($row.岗位类型 -eq "实习") {
        $new.AccountExpirationDate = (Get-Date $row.实习截止日).AddDays(1)
    }
    if ($DryRun) {
        Write-Host "[演练] $sam -> $ou，终端 $ws，岗位 $($row.岗位)"
        return $sam
    }
    New-ADUser @new
    Add-ADGroupMember -Identity $b.Group -Members $sam -Server $DC -Credential $OpsCred
    foreach ($g in $RoleGroups[$row.岗位]) {
        Add-ADGroupMember -Identity $g -Members $sam -Server $DC -Credential $OpsCred
    }
    if ($row.参加切换演练 -eq "是") {
        Add-ADGroupMember -Identity $DrillGroup -Members $sam -Server $DC -Credential $OpsCred
    }
    return $sam
}

$list = Import-Csv -Path $Sheet -Encoding Default
$done = New-Object System.Collections.ArrayList
foreach ($row in $list) {
    $sam = Add-Operator $row
    if ($sam) {
        [void]$done.Add([pscustomobject]@{ 营业部 = $Branch[$row.营业部代码].Name; 姓名 = $row.姓名; 柜员号 = $row.柜员号; 域账号 = $sam })
    }
}

$report = Join-Path (Split-Path $Sheet) ("柜员开通结果_" + (Get-Date -Format yyyyMMdd_HHmm) + ".csv")
$done | Export-Csv -Path $report -NoTypeInformation -Encoding UTF8

# 按营业部回执给营运主管；柜台系统侧的柜员号授权仍由运营管理部在柜台管理端完成
foreach ($grp in ($done | Group-Object 营业部)) {
    $who = ($grp.Group | ForEach-Object { "$($_.姓名)/$($_.柜员号)/$($_.域账号)" }) -join "；"
    Send-MailMessage -SmtpServer "smtp.$UpnSuffix" -From "it-account@$UpnSuffix" `
        -To "yunying@$UpnSuffix" -Subject "【柜员开通回执】$($grp.Name)营业部 $($grp.Count) 人" `
        -Body "已开通域账号：$who。首次登录口令与 VPN 初始口令相同，请营运主管当面告知柜员。" `
        -Encoding UTF8 -Credential $OpsCred
}

Write-Host "本批开通 $($done.Count) 名柜员，回执：$report"
'''


def _ps1(c, ctx, S):
    rel = "脚本/AD/New-CounterOperator.ps1"
    code = _fill(PS1, ADUSER=S["ad"]["admin"], ADPASS=S["ad"]["pw"], INITPASS=ctx.PW["vpn"], DC=S["ad"]["host"],
                 DOMAIN=ctx.D)
    _add(c, rel, "ps1", code, "营业部新柜员上岗时按运营管理部申请表开户的 PowerShell：绑定柜台终端、加柜员组，"
         "域管理凭据写死在脚本头，首登口令沿用 VPN 初始口令且不要求修改",
         [P("credential", S["ad"]["pw"], "$OpsSecret", "域管理员口令"), P("credential", ctx.PW["vpn"], "$FirstLogon", "统一首登口令"),
          P("account", S["ad"]["admin"], "$OpsAdmin"), P("host", S["ad"]["host"], "$DC")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- BAT（GBK）
BAT = r'''@echo off
rem ============================================================
rem 营业部柜台终端开机脚本：映射共享盘、同步凭证模板、启动柜台客户端
rem 卞宇航 2026-05，组策略下发到所有营业部柜台终端
rem ============================================================
setlocal enabledelayedexpansion

set FS=\\fs01.corp.chengguan-sec.example
set SVC_USER=CGSEC\svc_branch
set SVC_PASS=@@SVCPASS@@
set CLIENT_DIR=C:\CGSEC\GuiTai
set LOG=%TEMP%\branch_logon.log

echo %date% %time% 开始执行 >> "%LOG%"

rem ---------- 1. 映射共享盘 ----------
net use Y: /delete /y >nul 2>&1
net use Z: /delete /y >nul 2>&1
net use Y: %FS%\营业部公共 /user:%SVC_USER% %SVC_PASS% /persistent:no
if errorlevel 1 (
    echo %date% %time% 映射 Y 盘失败 >> "%LOG%"
)
net use Z: %FS%\柜台凭证模板 /user:%SVC_USER% %SVC_PASS% /persistent:no
if errorlevel 1 (
    echo %date% %time% 映射 Z 盘失败 >> "%LOG%"
)

rem ---------- 2. 同步凭证模板 ----------
if not exist "%CLIENT_DIR%\template" mkdir "%CLIENT_DIR%\template"
robocopy Z:\ "%CLIENT_DIR%\template" *.frx *.ini /MIR /R:1 /W:2 /NP >> "%LOG%"

rem ---------- 3. 识别营业部 ----------
for /f "tokens=2 delims=:" %%a in ('ipconfig ^| findstr /c:"IPv4"') do set IP=%%a
set IP=%IP: =%
set BRANCH=未知
echo %IP% | findstr /b "10.51.100." >nul && set BRANCH=观澜路
echo %IP% | findstr /b "10.51.101." >nul && set BRANCH=滨湖新区
echo %IP% | findstr /b "10.51.102." >nul && set BRANCH=临江大道
echo %IP% | findstr /b "10.51.103." >nul && set BRANCH=东港金融港
echo %date% %time% 终端 %COMPUTERNAME% 地址 %IP% 营业部 %BRANCH% >> "%LOG%"

rem ---------- 4. 检查客户端版本 ----------
set NEWVER=
for /f "usebackq tokens=2 delims==" %%v in (`findstr /b "version=" Y:\柜台客户端\latest.ini`) do set NEWVER=%%v
set CURVER=
for /f "usebackq tokens=2 delims==" %%v in (`findstr /b "version=" "%CLIENT_DIR%\version.ini"`) do set CURVER=%%v
if not "%NEWVER%"=="%CURVER%" (
    echo %date% %time% 升级客户端 %CURVER% -^> %NEWVER% >> "%LOG%"
    taskkill /im GuiTai.exe /f >nul 2>&1
    xcopy /e /y /q "Y:\柜台客户端\%NEWVER%\*" "%CLIENT_DIR%\" >> "%LOG%"
)

rem ---------- 5. 时钟同步 ----------
w32tm /config /manualpeerlist:"10.51.50.5 10.51.50.6" /syncfromflags:manual /update >nul
w32tm /resync >nul

rem ---------- 6. 启动客户端 ----------
start "" "%CLIENT_DIR%\GuiTai.exe" /branch:%BRANCH%
echo %date% %time% 客户端已启动 >> "%LOG%"

rem ---------- 7. 上传日志 ----------
if exist Y:\终端日志 (
    copy /y "%LOG%" "Y:\终端日志\%COMPUTERNAME%_%date:~0,4%%date:~5,2%%date:~8,2%.log" >nul
)

rem ---------- 8. 清理临时文件 ----------
del /q "%CLIENT_DIR%\cache\*.tmp" >nul 2>&1
del /q "%CLIENT_DIR%\cache\*.bak" >nul 2>&1
for /f %%f in ('dir /b /a-d "%CLIENT_DIR%\log\*.log" 2^>nul') do (
    forfiles /p "%CLIENT_DIR%\log" /m %%f /d -30 /c "cmd /c del @path" >nul 2>&1
)

rem ---------- 9. 检查打印机 ----------
wmic printer where "Name like '%%OKI%%'" get Name,WorkOffline 2>nul | findstr /i "TRUE" >nul
if not errorlevel 1 (
    echo %date% %time% 凭证打印机脱机，请联系营业部运维 >> "%LOG%"
    msg * 凭证打印机处于脱机状态，请检查电源和网线
)

rem ---------- 10. 磁盘空间与防病毒检查 ----------
for /f "tokens=3" %%s in ('dir C:\ /-c ^| findstr /c:"可用字节"') do set FREE=%%s
if defined FREE (
    if !FREE! LSS 5368709120 (
        echo %date% %time% C 盘可用空间不足 5GB：!FREE! >> "%LOG%"
    )
)
sc query "SepMasterService" | findstr /i "RUNNING" >nul
if errorlevel 1 (
    echo %date% %time% 防病毒服务未运行 >> "%LOG%"
    sc start "SepMasterService" >nul 2>&1
)

rem ---------- 11. 结束 ----------
echo %date% %time% 执行结束 >> "%LOG%"
endlocal
exit /b 0
'''


def _bat(c, ctx, S):
    rel = "脚本/营业部终端/branch_logon.bat"
    code = _fill(BAT, SVCPASS="Branch#Svc2026")
    _add(c, rel, "bat", code, "卞宇航写的营业部柜台开机脚本（ANSI 编码）：开柜前映射凭证模板共享盘、拉起柜台客户端，svc_branch 口令明文跟在 net use 后面",
         [P("credential", "Branch#Svc2026", "SVC_PASS 变量", "营业部域服务账号 svc_branch 口令"),
          P("account", "CGSEC\\svc_branch", "SVC_USER"), P("url", "\\\\fs01.corp.chengguan-sec.example", "FS 变量")],
         ["plaintext_credential", "password_reuse"], encoding="gbk")


# ---------------------------------------------------------------------- VBS（GBK）
VBS = r'''' AutoGuiTai.vbs —— 营业部柜台客户端自动登录（营业部自建，未经信息技术部审核）
' 放在柜台终端“启动”文件夹，开机后自动输入柜员号和口令
Option Explicit

Const CLIENT_EXE = "C:\CGSEC\GuiTai\GuiTai.exe"
Const TELLER_ID = "guitai"
Const TELLER_PWD = "Gt123456"
Const WAIT_START_MS = 8000
Const WAIT_STEP_MS = 600
Const MAX_RETRY = 3

Dim sh, fso, logFile, i, ok
Set sh = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
Set logFile = fso.OpenTextFile(sh.ExpandEnvironmentStrings("%TEMP%") & "\autoguitai.log", 8, True)

Sub WriteLog(msg)
    logFile.WriteLine Now() & " " & msg
End Sub

Function IsRunning(exeName)
    Dim wmi, procs
    Set wmi = GetObject("winmgmts:")
    Set procs = wmi.ExecQuery("select * from Win32_Process where Name='" & exeName & "'")
    IsRunning = (procs.Count > 0)
End Function

Function WaitWindow(title, timeoutMs)
    Dim t
    t = 0
    Do While t < timeoutMs
        If sh.AppActivate(title) Then
            WaitWindow = True
            Exit Function
        End If
        WScript.Sleep 500
        t = t + 500
    Loop
    WaitWindow = False
End Function

Sub TypeLogin()
    sh.SendKeys "{HOME}+{END}{DEL}"
    sh.SendKeys TELLER_ID
    WScript.Sleep WAIT_STEP_MS
    sh.SendKeys "{TAB}"
    sh.SendKeys TELLER_PWD
    WScript.Sleep WAIT_STEP_MS
    sh.SendKeys "{ENTER}"
End Sub

WriteLog "启动自动登录"
If Not fso.FileExists(CLIENT_EXE) Then
    WriteLog "找不到柜台客户端：" & CLIENT_EXE
    WScript.Quit 1
End If

If Not IsRunning("GuiTai.exe") Then
    sh.Run """" & CLIENT_EXE & """", 1, False
    WScript.Sleep WAIT_START_MS
End If

ok = False
For i = 1 To MAX_RETRY
    If WaitWindow("澄观证券柜台系统 - 登录", 15000) Then
        TypeLogin
        WScript.Sleep 3000
        If sh.AppActivate("澄观证券柜台系统 - 主界面") Then
            ok = True
            Exit For
        End If
        WriteLog "第 " & i & " 次登录未进入主界面"
    Else
        WriteLog "第 " & i & " 次未找到登录窗口"
    End If
Next

If ok Then
    WriteLog "登录成功"
Else
    WriteLog "自动登录失败，请手工登录"
    MsgBox "柜台系统自动登录失败，请手工登录或联系营业部运维。", vbExclamation, "自动登录"
End If

' 下班自动锁屏：18:30 以后若客户端仍在运行则锁定工作站
If Hour(Now()) >= 18 And Minute(Now()) >= 30 Then
    If IsRunning("GuiTai.exe") Then
        sh.Run "rundll32.exe user32.dll,LockWorkStation", 0, False
        WriteLog "已锁定工作站"
    End If
End If

' 清理三天前的日志行（文件超过 1MB 时重建）
If fso.GetFile(sh.ExpandEnvironmentStrings("%TEMP%") & "\autoguitai.log").Size > 1048576 Then
    logFile.Close
    fso.DeleteFile sh.ExpandEnvironmentStrings("%TEMP%") & "\autoguitai.log"
    Set logFile = fso.OpenTextFile(sh.ExpandEnvironmentStrings("%TEMP%") & "\autoguitai.log", 8, True)
    WriteLog "日志已重建"
End If

logFile.Close
Set logFile = Nothing
Set fso = Nothing
Set sh = Nothing
'''


def _vbs(c, ctx, S):
    rel = "脚本/营业部终端/AutoGuiTai.vbs"
    _add(c, rel, "vbs", VBS, "营业部自建的柜台客户端自动登录 VBS 脚本（ANSI 编码），用 SendKeys 输入写死的柜员公共账号口令",
         [P("credential", "Gt123456", "TELLER_PWD 常量", "营业部柜台公共柜员口令"), P("account", "guitai", "TELLER_ID 常量")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse"], encoding="gbk")
