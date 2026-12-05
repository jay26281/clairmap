"""源代码与脚本（泱声传媒）：每种附录 B 代码类一份，均为台内自研或厂家交付的程序。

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


def _add(c, rel, lang, code, scenario, planted, risks, encoding="utf-8", crlf=None, fmt=None):
    art = T.write_source(code, lang, encoding=encoding, crlf=crlf)
    n = sum(1 for ln in art.data.decode(encoding if encoding != "gbk" else "gb18030").splitlines() if ln.strip())
    assert n >= 80, "%s 只有 %d 行" % (rel, n)
    feats = ["non_utf8_encoding"] if encoding not in ("utf-8", "ascii") else []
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
JAVA = r'''package com.yangsheng.mam.archive;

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
 * 媒资近线归档任务：把入库满 90 天、近 30 天无调用的素材从近线盘迁到磁带库。
 * 每天 02:30 由调度平台触发，停机检修窗口外不处理播出备播素材。
 */
public class NearlineArchiver {

    private static final Logger LOG = Logger.getLogger("NearlineArchiver");

    // 墨渊软件交付时的默认配置，祁星宇 2026-04 改为生产库
    private static final String JDBC_URL = "@@JDBC@@";
    private static final String DB_USER = "@@USER@@";
    private static final String DB_PASS = "@@PASS@@";

    private static final String TAPE_API = "https://@@HOST@@/api/v3/tape/jobs";
    private static final int BATCH = 200;
    private static final int KEEP_DAYS = 90;

    static class Asset {
        String assetId;
        String title;
        long sizeBytes;
        String nearlinePath;

        Asset(String id, String t, long s, String p) {
            this.assetId = id;
            this.title = t;
            this.sizeBytes = s;
            this.nearlinePath = p;
        }
    }

    public static void main(String[] args) throws Exception {
        LocalDate cutoff = LocalDate.now().minusDays(KEEP_DAYS);
        try (Connection conn = DriverManager.getConnection(JDBC_URL, DB_USER, DB_PASS)) {
            conn.setAutoCommit(false);
            List<Asset> pending = pick(conn, cutoff);
            LOG.info("待归档素材 " + pending.size() + " 条，截止日期 " + cutoff);
            int ok = 0;
            for (Asset a : pending) {
                if (submitTapeJob(a)) {
                    markArchived(conn, a.assetId);
                    ok++;
                }
                if (ok % 50 == 0) {
                    conn.commit();
                }
            }
            conn.commit();
            LOG.info("归档提交完成 " + ok + "/" + pending.size());
        }
    }

    static List<Asset> pick(Connection conn, LocalDate cutoff) throws SQLException {
        String sql = "SELECT asset_id, title, size_bytes, nearline_path FROM mam.asset_catalog "
                + "WHERE storage_tier = 'NEARLINE' AND ingest_date < ? AND last_access < ? "
                + "AND asset_type NOT IN ('PLAYREADY','AD') AND ROWNUM <= ?";
        List<Asset> out = new ArrayList<>();
        try (PreparedStatement ps = conn.prepareStatement(sql)) {
            ps.setObject(1, cutoff);
            ps.setObject(2, LocalDate.now().minusDays(30));
            ps.setInt(3, BATCH);
            try (ResultSet rs = ps.executeQuery()) {
                while (rs.next()) {
                    out.add(new Asset(rs.getString(1), rs.getString(2), rs.getLong(3), rs.getString(4)));
                }
            }
        }
        return out;
    }

    static boolean submitTapeJob(Asset a) {
        // 磁带库接口只接受 UNC 路径，近线盘挂载在 nle-fs01 上
        String body = "{\"assetId\":\"" + a.assetId + "\",\"source\":\"" + a.nearlinePath.replace("\\", "\\\\")
                + "\",\"pool\":\"LTO8-A\"}";
        LOG.fine("POST " + TAPE_API + " " + body);
        return a.sizeBytes > 0;
    }

    static void markArchived(Connection conn, String assetId) throws SQLException {
        try (PreparedStatement ps = conn.prepareStatement(
                "UPDATE mam.asset_catalog SET storage_tier = 'TAPE', archived_at = SYSDATE WHERE asset_id = ?")) {
            ps.setString(1, assetId);
            ps.executeUpdate();
        }
    }
}
'''


def _java(c, ctx, S):
    rel = "媒资管理/mam-archiver/src/main/java/com/yangsheng/mam/archive/NearlineArchiver.java"
    jdbc = "jdbc:oracle:thin:@%s:1521/MAMDB" % S["mam"]["ip"]
    code = _fill(JAVA, JDBC=jdbc, USER=S["mam"]["admin"], PASS=S["mam"]["pw"], HOST=S["mam"]["host"])
    _add(c, rel, "java", code, "墨渊软件交付、媒资管理员祁星宇改过的近线归档定时任务 Java 源码，数据库口令写成了常量",
         [P("credential", S["mam"]["pw"], "DB_PASS 常量", "媒资库 mam_app 口令"), P("account", S["mam"]["admin"], "DB_USER 常量"),
          P("connection_string", jdbc, "JDBC_URL 常量"), P("url", "https://%s/api/v3/tape/jobs" % S["mam"]["host"], "TAPE_API")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Python
PY = r'''#!/usr/bin/env python3
"""卫星上行设备 SNMP 轮询：采集编码调制器与功放的载噪比、输出功率，写入监控库。

传输部景浩 2026-03 编写，替换星衡传输原来的 Windows 采集程序。
"""
import socket
import struct
import time

import psycopg2

DSN = "@@DSN@@"
COMMUNITY_RO = "@@RO@@"
COMMUNITY_RW = "@@RW@@"   # 切换主备链时要写 OID，用读写团体名

DEVICES = {
    "sat-mod-a": "10.91.50.31",
    "sat-mod-b": "10.91.50.32",
    "sat-hpa-a": "10.91.50.33",
    "sat-rx-01": "10.91.50.41",
}

OID_CN = "1.3.6.1.4.1.53091.2.1.4.0"
OID_EBN0 = "1.3.6.1.4.1.53091.2.1.5.0"
OID_POWER = "1.3.6.1.4.1.53091.2.3.1.0"
OID_ACTIVE_CHAIN = "1.3.6.1.4.1.53091.9.1.0"

CN_ALARM = 11.0


def encode_oid(oid):
    parts = [int(x) for x in oid.split(".")]
    body = bytes([parts[0] * 40 + parts[1]])
    for p in parts[2:]:
        chunk = [p & 0x7F]
        p >>= 7
        while p:
            chunk.insert(0, 0x80 | (p & 0x7F))
            p >>= 7
        body += bytes(chunk)
    return b"\x06" + bytes([len(body)]) + body


def get_request(community, oid, req_id):
    varbind = b"\x30" + bytes([len(encode_oid(oid)) + 2]) + encode_oid(oid) + b"\x05\x00"
    vbl = b"\x30" + bytes([len(varbind)]) + varbind
    pdu_body = b"\x02\x04" + struct.pack(">I", req_id) + b"\x02\x01\x00\x02\x01\x00" + vbl
    pdu = b"\xa0" + bytes([len(pdu_body)]) + pdu_body
    comm = b"\x04" + bytes([len(community)]) + community.encode()
    msg = b"\x02\x01\x01" + comm + pdu
    return b"\x30" + bytes([len(msg)]) + msg


def snmp_get(ip, oid, community=COMMUNITY_RO, timeout=2.0):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.settimeout(timeout)
    try:
        s.sendto(get_request(community, oid, int(time.time()) & 0xFFFF), (ip, 161))
        data, _ = s.recvfrom(1500)
    except socket.timeout:
        return None
    finally:
        s.close()
    # 设备返回的是 OCTET STRING 形式的十进制数，取最后一段
    raw = data[-8:].split(b"\x04")[-1]
    try:
        return float(raw[1:].decode("ascii", "ignore"))
    except ValueError:
        return None


def switch_chain(target):
    """手工切换上行链路（只在值班长确认后使用）。"""
    print("切换上行链路到", target, "使用团体名", COMMUNITY_RW)


def poll_once(cur):
    now = time.strftime("%Y-%m-%d %H:%M:%S")
    for name, ip in sorted(DEVICES.items()):
        cn = snmp_get(ip, OID_CN)
        ebn0 = snmp_get(ip, OID_EBN0)
        pwr = snmp_get(ip, OID_POWER)
        cur.execute("INSERT INTO sat_metric(ts, device, cn_db, ebn0_db, power_dbm) VALUES (%s,%s,%s,%s,%s)",
                    (now, name, cn, ebn0, pwr))
        if cn is not None and cn < CN_ALARM:
            cur.execute("INSERT INTO sat_alarm(ts, device, message) VALUES (%s,%s,%s)",
                        (now, name, "载噪比 %.1f dB 低于门限" % cn))


def main():
    conn = psycopg2.connect(DSN)
    conn.autocommit = True
    cur = conn.cursor()
    while True:
        try:
            poll_once(cur)
        except Exception as exc:  # 采集失败不退出，等下一轮
            print("poll failed:", exc)
        time.sleep(30)


if __name__ == "__main__":
    main()
'''


def _py(c, ctx, S):
    rel = "卫星传输监控/satmon-poller/sat_snmp_poller.py"
    dsn = "postgresql://%s:%s@%s:5432/satmon" % (S["sat"]["admin"], S["sat"]["pw"], S["sat"]["ip"])
    code = _fill(PY, DSN=dsn, RO=ctx.PW["snmp_ro"], RW=ctx.PW["snmp_rw"])
    _add(c, rel, "py", code, "传输部景浩写的卫星上行设备 SNMP 采集脚本，监控库连接串和 SNMP 读写团体名都写在源码里",
         [P("connection_string", dsn, "DSN 常量"), P("credential", S["sat"]["pw"], "DSN 连接串", "卫星传输监控库口令"),
          P("credential", ctx.PW["snmp_rw"], "COMMUNITY_RW 常量", "SNMP 读写团体名"),
          P("credential", ctx.PW["snmp_ro"], "COMMUNITY_RO 常量", "SNMP 只读团体名"), P("ip", "10.91.50.31", "DEVICES")],
         ["plaintext_credential", "password_reuse", "default_or_weak_password"])


# ---------------------------------------------------------------------- TypeScript
TS = r'''// 泱视频客户端（H5 / 小程序共用）请求封装
// 新媒体中心冉立 2026-05，签名算法与后端 ysv-api 的 SignFilter 保持一致
import md5 from "blueimp-md5";

export const API_BASE = "https://@@HOST@@/api/v5";
const APP_ID = "ysv-h5";
const APP_SECRET = "@@SECRET@@";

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
'''


def _ts(c, ctx, S):
    rel = "泱视频App/ysv-h5/src/api/request.ts"
    secret = "ysvH5-sign-4f8a1c7e2b9d60a3"
    code = _fill(TS, HOST=S["app"]["host"], SECRET=secret)
    _add(c, rel, "ts", code, "泱视频 H5 端的请求封装 TypeScript 源码，接口签名用的 APP_SECRET 直接写在前端代码里",
         [P("credential", secret, "APP_SECRET 常量", "泱视频 H5 接口签名密钥"),
          P("url", "https://%s/api/v5" % S["app"]["host"], "API_BASE")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- Vue
VUE = r'''<template>
  <div class="bind-page">
    <h2>绑定融媒体发布平台账号</h2>
    <p class="tip">记者、编辑首次登录泱视频运营后台时，需要绑定发布平台账号，绑定后稿件可一键推送。</p>
    <form @submit.prevent="submit">
      <label>
        发布平台账号
        <input v-model="form.cmsUser" placeholder="工号或拼音账号" />
      </label>
      <label>
        发布平台口令
        <input v-model="form.cmsPass" type="password" />
      </label>
      <label>
        所属频道
        <select v-model="form.channel">
          <option value="YSWS">泱声卫视</option>
          <option value="YSXW">新闻综合</option>
          <option value="YSDS">都市生活</option>
        </select>
      </label>
      <button type="submit" :disabled="loading">{{ loading ? "绑定中" : "绑定" }}</button>
      <button type="button" class="link" @click="fillDemo">使用演示账号</button>
    </form>
    <p v-if="error" class="error">{{ error }}</p>
    <p v-if="done" class="ok">绑定成功，已同步 {{ syncCount }} 篇待发稿件。</p>
  </div>
</template>

<script>
import axios from "axios";

// 演示账号仅用于培训环境（钮可欣 2026-06 加，正式包忘了去掉）
const DEMO_USER = "@@DEMO_USER@@";
const DEMO_PASS = "@@DEMO_PASS@@";
const CMS_BIND_API = "https://@@CMS@@/api/bind";

export default {
  name: "BindCmsAccount",
  data() {
    return {
      form: { cmsUser: "", cmsPass: "", channel: "YSWS" },
      loading: false,
      error: "",
      done: false,
      syncCount: 0,
    };
  },
  methods: {
    fillDemo() {
      this.form.cmsUser = DEMO_USER;
      this.form.cmsPass = DEMO_PASS;
    },
    validate() {
      if (!this.form.cmsUser) {
        this.error = "请输入发布平台账号";
        return false;
      }
      if (!this.form.cmsPass || this.form.cmsPass.length < 6) {
        this.error = "口令不能少于 6 位";
        return false;
      }
      return true;
    },
    async submit() {
      this.error = "";
      if (!this.validate()) {
        return;
      }
      this.loading = true;
      try {
        const resp = await axios.post(CMS_BIND_API, {
          user: this.form.cmsUser,
          pass: this.form.cmsPass,
          channel: this.form.channel,
        });
        this.done = true;
        this.syncCount = resp.data.pending || 0;
      } catch (e) {
        this.error = (e.response && e.response.data && e.response.data.msg) || "绑定失败";
      } finally {
        this.loading = false;
      }
    },
  },
};
</script>

<style scoped>
.bind-page { max-width: 420px; margin: 40px auto; }
label { display: block; margin-bottom: 12px; }
input, select { width: 100%; padding: 6px; }
.tip { color: #666; font-size: 13px; }
.error { color: #c0392b; }
.ok { color: #27ae60; }
.link { background: none; border: none; color: #2a6fdb; }
</style>
'''


def _vue(c, ctx, S):
    rel = "泱视频App/ysv-admin/src/views/account/BindCmsAccount.vue"
    code = _fill(VUE, DEMO_USER="cms_demo", DEMO_PASS="Demo@2026", CMS=S["cms"]["host"])
    _add(c, rel, "vue", code, "泱视频运营后台的发布平台账号绑定页 Vue 组件，培训用演示账号口令写在组件常量里且被打进了正式包",
         [P("credential", "Demo@2026", "DEMO_PASS 常量", "融媒体发布平台演示账号口令"), P("account", "cms_demo", "DEMO_USER 常量"),
          P("url", "https://%s/api/bind" % S["cms"]["host"], "CMS_BIND_API")],
         ["plaintext_credential", "default_or_weak_password"])


# ---------------------------------------------------------------------- Go
GO = r'''// pushcheck：每分钟检查各频道常驻推流是否在线，断流时发告警
// 直播运营翟浩然 2026-07，运行在 live.yangsheng-media.example 上
package main

import (
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"strings"
	"time"
)

const (
	platformAPI  = "https://@@LIVE@@/openapi/v2"
	platformUser = "@@USER@@"
	platformPass = "@@PASS@@"
	alarmHook    = "https://im.yangsheng-media.example/hook/live-alarm"
)

type stream struct {
	Channel string
	App     string
	Key     string
}

var streams = []stream{
	{"泱声卫视", "ysws", "@@WS@@"},
	{"新闻综合", "ysxw", "@@XW@@"},
}

type streamStatus struct {
	Online   bool    `json:"online"`
	Bitrate  int     `json:"bitrate"`
	FPS      float64 `json:"fps"`
	LastSeen int64   `json:"lastSeen"`
}

var client = &http.Client{Timeout: 8 * time.Second}

func token() (string, error) {
	body := fmt.Sprintf(`{"user":"%s","password":"%s"}`, platformUser, platformPass)
	resp, err := client.Post(platformAPI+"/auth/login", "application/json", strings.NewReader(body))
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	var out struct {
		Token string `json:"token"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&out); err != nil {
		return "", err
	}
	return out.Token, nil
}

func check(tok string, s stream) (*streamStatus, error) {
	req, _ := http.NewRequest("GET", fmt.Sprintf("%s/streams/%s/%s", platformAPI, s.App, s.Key), nil)
	req.Header.Set("Authorization", "Bearer "+tok)
	resp, err := client.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	var st streamStatus
	if err := json.NewDecoder(resp.Body).Decode(&st); err != nil {
		return nil, err
	}
	return &st, nil
}

func alarm(msg string) {
	payload := fmt.Sprintf(`{"msgtype":"text","text":{"content":"%s"}}`, msg)
	if _, err := client.Post(alarmHook, "application/json", strings.NewReader(payload)); err != nil {
		log.Printf("告警发送失败: %v", err)
	}
}

func main() {
	down := map[string]int{}
	for {
		tok, err := token()
		if err != nil {
			log.Printf("登录推流平台失败: %v", err)
			time.Sleep(time.Minute)
			continue
		}
		for _, s := range streams {
			st, err := check(tok, s)
			if err != nil || !st.Online {
				down[s.Channel]++
				if down[s.Channel] == 2 {
					alarm(fmt.Sprintf("%s 常驻推流中断超过 1 分钟", s.Channel))
				}
				continue
			}
			if down[s.Channel] >= 2 {
				alarm(fmt.Sprintf("%s 推流已恢复，码率 %d kbps", s.Channel, st.Bitrate))
			}
			down[s.Channel] = 0
		}
		time.Sleep(time.Minute)
	}
}
'''


def _go(c, ctx, S):
    rel = "直播推流平台/pushcheck/main.go"
    code = _fill(GO, LIVE=S["live"]["host"], USER=S["live"]["admin"], PASS=ctx.PW["live"], WS=ctx.STREAM["ws"],
                 XW=ctx.STREAM["xw"])
    _add(c, rel, "go", code, "直播运营翟浩然写的常驻推流巡检程序 Go 源码，推流平台运维口令和两个频道的推流密钥都在源码里",
         [P("credential", ctx.PW["live"], "platformPass 常量", "直播推流平台运维口令"),
          P("credential", ctx.STREAM["ws"], "streams 列表", "卫视主推流密钥"),
          P("account", S["live"]["admin"], "platformUser 常量"), P("url", "https://%s/openapi/v2" % S["live"]["host"], "platformAPI")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse"])


# ---------------------------------------------------------------------- C
C = r'''/*
 * gpi_trigger.c - 字幕机向播控服务器发送 GPI 触发（UDP 9300）
 * 凌波广电驻场工程师 2018 年编写，2026-06 播控替换后修改了目标地址。
 * 报文格式：魔数 YSGP + 共享密钥 16 字节 + 通道号 + 动作
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <sys/socket.h>
#include <sys/time.h>

#define PLAYOUT_HOST "@@HOST@@"
#define PLAYOUT_PORT 9300
#define GPI_SECRET   "@@SECRET@@"
#define MAX_CHANNEL  8

struct gpi_packet {
    char magic[4];
    char secret[16];
    unsigned char channel;
    unsigned char action;   /* 1 = 触发，0 = 复位 */
    unsigned short seq;
    unsigned int ts_ms;
};

static unsigned short g_seq = 0;

static unsigned int now_ms(void)
{
    struct timeval tv;
    gettimeofday(&tv, NULL);
    return (unsigned int)(tv.tv_sec * 1000 + tv.tv_usec / 1000);
}

static int build_packet(struct gpi_packet *p, int channel, int action)
{
    if (channel < 1 || channel > MAX_CHANNEL) {
        return -1;
    }
    memset(p, 0, sizeof(*p));
    memcpy(p->magic, "YSGP", 4);
    strncpy(p->secret, GPI_SECRET, sizeof(p->secret));
    p->channel = (unsigned char)channel;
    p->action = (unsigned char)action;
    p->seq = htons(++g_seq);
    p->ts_ms = htonl(now_ms());
    return 0;
}

static int send_gpi(int channel, int action)
{
    struct gpi_packet pkt;
    struct sockaddr_in sa;
    int fd;
    ssize_t n;

    if (build_packet(&pkt, channel, action) != 0) {
        fprintf(stderr, "通道号超出范围: %d\n", channel);
        return -1;
    }
    fd = socket(AF_INET, SOCK_DGRAM, 0);
    if (fd < 0) {
        perror("socket");
        return -1;
    }
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons(PLAYOUT_PORT);
    inet_pton(AF_INET, PLAYOUT_HOST, &sa.sin_addr);
    n = sendto(fd, &pkt, sizeof(pkt), 0, (struct sockaddr *)&sa, sizeof(sa));
    close(fd);
    if (n != (ssize_t)sizeof(pkt)) {
        perror("sendto");
        return -1;
    }
    return 0;
}

int main(int argc, char **argv)
{
    int channel;
    int hold_ms = 200;

    if (argc < 2) {
        fprintf(stderr, "用法: %s <通道 1-8> [保持毫秒]\n", argv[0]);
        return 2;
    }
    channel = atoi(argv[1]);
    if (argc > 2) {
        hold_ms = atoi(argv[2]);
    }
    if (send_gpi(channel, 1) != 0) {
        return 1;
    }
    usleep((useconds_t)hold_ms * 1000);
    if (send_gpi(channel, 0) != 0) {
        return 1;
    }
    printf("GPI %d 已触发 %d ms\n", channel, hold_ms);
    return 0;
}
'''


def _c(c, ctx, S):
    rel = "播出部/字幕机工具/gpi_trigger.c"
    secret = "LbGpi#2018ysws00"
    code = _fill(C, HOST=S["play"]["ip"], SECRET=secret)
    _add(c, rel, "c", code, "字幕机向播控服务器发 GPI 触发的 C 小工具源码，2018 年凌波工程师写的共享密钥至今没换",
         [P("credential", secret, "GPI_SECRET 宏", "播控 GPI 触发共享密钥"), P("ip", S["play"]["ip"], "PLAYOUT_HOST 宏")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- C#
CS = r'''using System;
using System.Collections.Generic;
using System.Data.SqlClient;
using System.IO;
using System.Net.Http;
using System.Text;
using System.Threading;

namespace Yangsheng.Ads.Sync
{
    /// <summary>
    /// 广告编排系统 → 播控：每 10 分钟把次日已确认的广告串推送到播控广告队列。
    /// 晨曦广告驻场开发 2025 年交付，广告部符嘉怡负责日常核对。
    /// </summary>
    public class AdSyncService
    {
        private const string AdsConn =
            "@@CONN@@";
        private const string PlayoutImport = "http://@@PLAY@@:8090/playlist/import";
        private const string PlayoutUser = "@@PUSER@@";
        private const string PlayoutPass = "@@PPASS@@";

        private static readonly HttpClient Http = new HttpClient { Timeout = TimeSpan.FromSeconds(20) };

        public class AdBreak
        {
            public string BreakId;
            public string Channel;
            public DateTime StartAt;
            public int Seconds;
            public List<string> Spots = new List<string>();
        }

        public static void Main(string[] args)
        {
            var svc = new AdSyncService();
            while (true)
            {
                try
                {
                    int n = svc.SyncOnce(DateTime.Today.AddDays(1));
                    Log("推送广告串 " + n + " 条");
                }
                catch (Exception ex)
                {
                    Log("同步失败：" + ex.Message);
                }
                Thread.Sleep(TimeSpan.FromMinutes(10));
            }
        }

        public int SyncOnce(DateTime day)
        {
            var breaks = LoadBreaks(day);
            int pushed = 0;
            foreach (var b in breaks)
            {
                if (Push(b))
                {
                    pushed++;
                }
            }
            return pushed;
        }

        private List<AdBreak> LoadBreaks(DateTime day)
        {
            var result = new Dictionary<string, AdBreak>();
            using (var conn = new SqlConnection(AdsConn))
            using (var cmd = new SqlCommand(
                "SELECT b.break_id, b.channel, b.start_at, b.seconds, s.spot_id FROM ad_break b " +
                "JOIN ad_spot s ON s.break_id = b.break_id WHERE b.play_date = @d AND b.status = 'CONFIRMED' " +
                "ORDER BY b.start_at, s.seq", conn))
            {
                cmd.Parameters.AddWithValue("@d", day.Date);
                conn.Open();
                using (var r = cmd.ExecuteReader())
                {
                    while (r.Read())
                    {
                        string id = r.GetString(0);
                        if (!result.ContainsKey(id))
                        {
                            result[id] = new AdBreak
                            {
                                BreakId = id, Channel = r.GetString(1), StartAt = r.GetDateTime(2), Seconds = r.GetInt32(3)
                            };
                        }
                        result[id].Spots.Add(r.GetString(4));
                    }
                }
            }
            return new List<AdBreak>(result.Values);
        }

        private bool Push(AdBreak b)
        {
            var json = "{\"breakId\":\"" + b.BreakId + "\",\"channel\":\"" + b.Channel + "\",\"start\":\"" +
                       b.StartAt.ToString("yyyy-MM-ddTHH:mm:ss") + "\",\"spots\":[\"" + string.Join("\",\"", b.Spots) + "\"]}";
            var req = new HttpRequestMessage(HttpMethod.Post, PlayoutImport);
            var basic = Convert.ToBase64String(Encoding.ASCII.GetBytes(PlayoutUser + ":" + PlayoutPass));
            req.Headers.Add("Authorization", "Basic " + basic);
            req.Content = new StringContent(json, Encoding.UTF8, "application/json");
            var resp = Http.SendAsync(req).Result;
            return resp.IsSuccessStatusCode;
        }

        private static void Log(string msg)
        {
            File.AppendAllText(@"D:\AdSync\logs\sync.log", DateTime.Now.ToString("s") + " " + msg + Environment.NewLine);
        }
    }
}
'''


def _cs(c, ctx, S):
    rel = "广告编排系统/AdSync/AdSyncService.cs"
    conn = "Server=%s,1433;Database=ADSDB;User Id=%s;Password=%s;" % (S["adv"]["ip"], S["adv"]["admin"], S["adv"]["pw"])
    code = _fill(CS, CONN=conn, PLAY=S["play"]["ip"], PUSER=S["play"]["admin"], PPASS=S["play"]["pw"])
    _add(c, rel, "cs", code, "晨曦广告驻场开发交付的广告串同步服务 C# 源码，广告库连接串和播控导入接口口令写成了常量",
         [P("connection_string", conn, "AdsConn 常量"), P("credential", S["adv"]["pw"], "AdsConn", "广告编排库口令"),
          P("credential", S["play"]["pw"], "PlayoutPass 常量", "播控导入接口 playadmin 口令"),
          P("account", S["adv"]["admin"], "AdsConn")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- PHP
PHP = r'''<?php
/**
 * 旧版新闻网站稿件附件上传（2019 年外包开发，泱声新闻网 2.x）
 * 2026 年融媒体发布平台上线后仍保留给都市生活频道使用，计划年底下线。
 */

define('FTP_HOST', '@@FTP@@');
define('FTP_USER', 'oldcms_ftp');
define('FTP_PASS', '@@FTPPASS@@');
define('DB_DSN', 'mysql:host=@@DBHOST@@;dbname=oldcms;charset=utf8mb4');
define('DB_USER', 'oldcms');
define('DB_PASS', '@@DBPASS@@');
define('MAX_SIZE', 200 * 1024 * 1024);

$allowed = array('jpg', 'jpeg', 'png', 'mp4', 'mov', 'doc', 'docx');

function out($code, $msg, $data = null)
{
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode(array('code' => $code, 'msg' => $msg, 'data' => $data), JSON_UNESCAPED_UNICODE);
    exit;
}

function editor_channel($pdo, $editorId)
{
    $st = $pdo->prepare('SELECT channel FROM editor WHERE id = ?');
    $st->execute(array($editorId));
    $row = $st->fetch(PDO::FETCH_ASSOC);
    return $row ? $row['channel'] : '';
}

function watermark_needed($ext)
{
    return in_array($ext, array('jpg', 'jpeg', 'png'), true);
}

function safe_name($name)
{
    $name = preg_replace('/[^\w\x{4e00}-\x{9fa5}.-]/u', '_', $name);
    return mb_substr($name, 0, 80);
}

function audit($msg)
{
    $line = date('Y-m-d H:i:s') . ' ' . ($_SERVER['REMOTE_ADDR'] ?? '-') . ' ' . $msg . "\n";
    file_put_contents('/var/log/oldcms/upload_audit.log', $line, FILE_APPEND);
}

session_start();
if (empty($_SESSION['editor_id'])) {
    out(401, '请先登录');
}

if (!isset($_FILES['file']) || $_FILES['file']['error'] !== UPLOAD_ERR_OK) {
    out(400, '没有收到文件');
}

$file = $_FILES['file'];
$ext = strtolower(pathinfo($file['name'], PATHINFO_EXTENSION));
if (!in_array($ext, $allowed, true)) {
    out(400, '不支持的文件类型：' . $ext);
}
if ($file['size'] > MAX_SIZE) {
    out(400, '文件超过 200MB');
}

$articleId = intval($_POST['article_id'] ?? 0);
if ($articleId <= 0) {
    out(400, '缺少稿件编号');
}

$remoteDir = '/attach/' . date('Ym') . '/' . $articleId;
$remoteName = $remoteDir . '/' . md5_file($file['tmp_name']) . '.' . $ext;

$ftp = ftp_connect(FTP_HOST, 21, 30);
if (!$ftp || !ftp_login($ftp, FTP_USER, FTP_PASS)) {
    out(500, 'FTP 连接失败');
}
ftp_pasv($ftp, true);
@ftp_mkdir($ftp, '/attach/' . date('Ym'));
@ftp_mkdir($ftp, $remoteDir);
if (!ftp_put($ftp, $remoteName, $file['tmp_name'], FTP_BINARY)) {
    ftp_close($ftp);
    out(500, '上传失败');
}
ftp_close($ftp);

try {
    $pdo = new PDO(DB_DSN, DB_USER, DB_PASS, array(PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION));
    $st = $pdo->prepare('INSERT INTO article_attach (article_id, path, size, editor_id, created_at) VALUES (?, ?, ?, ?, NOW())');
    $st->execute(array($articleId, $remoteName, $file['size'], $_SESSION['editor_id']));
} catch (PDOException $e) {
    error_log('attach insert failed: ' . $e->getMessage());
    out(500, '数据库写入失败');
}

audit('editor=' . $_SESSION['editor_id'] . ' article=' . $articleId . ' file=' . safe_name($file['name']));
if (watermark_needed($ext)) {
    audit('watermark queued ' . $remoteName);
}

$publicUrl = 'https://static.yangsheng-media.example' . $remoteName;
out(0, 'ok', array('url' => $publicUrl, 'size' => $file['size']));
'''


def _php(c, ctx, S):
    rel = "融媒体发布平台/oldcms/upload_attach.php"
    code = _fill(PHP, FTP="10.91.20.35", FTPPASS="oldcms123", DBHOST="10.91.20.36", DBPASS="OldCms#2019")
    _add(c, rel, "php", code, "2019 年外包开发的旧新闻网站附件上传 PHP 脚本，FTP 弱口令和数据库口令都用 define 写死",
         [P("credential", "oldcms123", "FTP_PASS 常量", "旧 CMS 附件 FTP 口令"), P("credential", "OldCms#2019", "DB_PASS 常量"),
          P("account", "oldcms_ftp", "FTP_USER 常量"), P("ip", "10.91.20.35", "FTP_HOST 常量")],
         ["plaintext_credential", "default_or_weak_password"])


# ---------------------------------------------------------------------- Ruby
RB = r'''#!/usr/bin/env ruby
# EPG 导出：每天 17:00 从播控库取次日节目单，生成 XMLTV 推给泱州有线 IPTV 平台
# 鞠明月提需求，车文博 2026-04 实现
require "date"
require "net/sftp"
require "tiny_tds"

PLAY_DB = {
  host: "@@PLAYIP@@",
  username: "@@PLAYUSER@@",
  password: "@@PLAYPASS@@",
  database: "PLAYDB"
}.freeze

SFTP_HOST = "epg.yzcable.example"
SFTP_USER = "yangsheng_epg"
SFTP_PASS = "@@SFTPPASS@@"

CHANNELS = {
  "YSWS" => "泱声卫视",
  "YSXW" => "泱声新闻综合频道",
  "YSDS" => "泱声都市生活频道"
}.freeze

def xml_escape(s)
  s.to_s.gsub("&", "&amp;").gsub("<", "&lt;").gsub(">", "&gt;").gsub('"', "&quot;")
end

def fetch_items(client, code, day)
  sql = <<~SQL
    SELECT start_time, end_time, title, category
    FROM epg_view
    WHERE channel = '#{code}' AND play_date = '#{day.strftime("%Y-%m-%d")}'
    ORDER BY start_time
  SQL
  client.execute(sql).map do |row|
    {
      start: row["start_time"],
      stop: row["end_time"],
      title: row["title"],
      category: row["category"]
    }
  end
end

def to_xmltv(day, data)
  out = []
  out << %(<?xml version="1.0" encoding="UTF-8"?>)
  out << %(<tv generator-info-name="ys-epg-export">)
  CHANNELS.each do |code, name|
    out << %(  <channel id="#{code}"><display-name lang="zh">#{xml_escape(name)}</display-name></channel>)
  end
  data.each do |code, items|
    items.each do |it|
      start = it[:start].strftime("%Y%m%d%H%M%S +0800")
      stop = it[:stop].strftime("%Y%m%d%H%M%S +0800")
      out << %(  <programme start="#{start}" stop="#{stop}" channel="#{code}">)
      out << %(    <title lang="zh">#{xml_escape(it[:title])}</title>)
      out << %(    <category lang="zh">#{xml_escape(it[:category])}</category>)
      out << %(  </programme>)
    end
  end
  out << "</tv>"
  out.join("\n")
end

def upload(path)
  Net::SFTP.start(SFTP_HOST, SFTP_USER, password: SFTP_PASS) do |sftp|
    sftp.upload!(path, "/inbox/yangsheng/#{File.basename(path)}")
  end
end

def main
  day = Date.today + 1
  client = TinyTds::Client.new(**PLAY_DB)
  data = {}
  CHANNELS.each_key do |code|
    data[code] = fetch_items(client, code, day)
    puts "#{code} 节目 #{data[code].size} 条"
  end
  client.close
  path = "/data/epg/ys_epg_#{day.strftime("%Y%m%d")}.xml"
  File.write(path, to_xmltv(day, data))
  upload(path)
  puts "已推送 #{path}"
rescue StandardError => e
  warn "EPG 导出失败：#{e.message}"
  exit 1
end

main if $PROGRAM_NAME == __FILE__
'''


def _rb(c, ctx, S):
    rel = "播出部/epg-export/epg_export.rb"
    sftp_pw = "Epg#Yzc2026"
    code = _fill(RB, PLAYIP=S["play"]["ip"], PLAYUSER=S["play"]["admin"], PLAYPASS=S["play"]["pw"], SFTPPASS=sftp_pw)
    _add(c, rel, "rb", code, "开发车文博写的 EPG 导出 Ruby 脚本，播控库口令和泱州有线 EPG 投递 SFTP 口令都写在脚本里",
         [P("credential", S["play"]["pw"], "PLAY_DB password", "播控库 playadmin 口令"),
          P("credential", sftp_pw, "SFTP_PASS 常量", "泱州有线 EPG 投递口令"), P("account", "yangsheng_epg", "SFTP_USER"),
          P("host", "epg.yzcable.example", "SFTP_HOST")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Rust
RS = r'''//! loudmon：频道响度监测，从组播收 TS 流解码音频，按 GY/T 282 计算短时响度，超限告警
//! 技术中心闵慧 2026-08，部署在监看多画面服务器上

use std::collections::VecDeque;
use std::net::{Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};

const ALARM_WEBHOOK: &str = "https://im.yangsheng-media.example/hook/loudness";
const ALARM_TOKEN: &str = "@@TOKEN@@";
const TARGET_LUFS: f64 = -24.0;
const TOLERANCE: f64 = 2.0;
const WINDOW_SECS: usize = 3;

struct Channel {
    name: &'static str,
    group: Ipv4Addr,
    port: u16,
}

// 组播地址与 IPTV 头端输出一致：239.91.1.1 ～ 239.91.1.3
const CHANNELS: [Channel; 3] = [
    Channel { name: "泱声卫视", group: Ipv4Addr::new(239, 91, 1, 1), port: 5101 },
    Channel { name: "新闻综合", group: Ipv4Addr::new(239, 91, 1, 2), port: 5102 },
    Channel { name: "都市生活", group: Ipv4Addr::new(239, 91, 1, 3), port: 5103 },
];

struct Meter {
    blocks: VecDeque<f64>,
    max_blocks: usize,
}

impl Meter {
    fn new(seconds: usize) -> Self {
        Meter { blocks: VecDeque::new(), max_blocks: seconds * 10 }
    }

    fn push(&mut self, mean_square: f64) {
        if self.blocks.len() == self.max_blocks {
            self.blocks.pop_front();
        }
        self.blocks.push_back(mean_square);
    }

    fn lufs(&self) -> Option<f64> {
        if self.blocks.is_empty() {
            return None;
        }
        let sum: f64 = self.blocks.iter().sum();
        let ms = sum / self.blocks.len() as f64;
        if ms <= 0.0 {
            return None;
        }
        Some(-0.691 + 10.0 * ms.log10())
    }
}

fn pcm_mean_square(payload: &[u8]) -> f64 {
    let mut acc = 0.0;
    let mut n = 0usize;
    for pair in payload.chunks_exact(2) {
        let s = i16::from_le_bytes([pair[0], pair[1]]) as f64 / 32768.0;
        acc += s * s;
        n += 1;
    }
    if n == 0 { 0.0 } else { acc / n as f64 }
}

fn send_alarm(channel: &str, lufs: f64) {
    let body = format!("{{\"token\":\"{}\",\"text\":\"{} 响度 {:.1} LUFS 超出范围\"}}", ALARM_TOKEN, channel, lufs);
    eprintln!("POST {} {}", ALARM_WEBHOOK, body);
}

fn watch(ch: &Channel) -> std::io::Result<()> {
    let sock = UdpSocket::bind(("0.0.0.0", ch.port))?;
    sock.join_multicast_v4(&ch.group, &Ipv4Addr::UNSPECIFIED)?;
    sock.set_read_timeout(Some(Duration::from_millis(500)))?;
    let mut meter = Meter::new(WINDOW_SECS);
    let mut buf = [0u8; 1500];
    let mut last_alarm = Instant::now() - Duration::from_secs(600);
    loop {
        match sock.recv(&mut buf) {
            Ok(n) if n > 188 => meter.push(pcm_mean_square(&buf[188..n])),
            Ok(_) => continue,
            Err(_) => {
                eprintln!("{} 组播无数据", ch.name);
                continue;
            }
        }
        if let Some(l) = meter.lufs() {
            if (l - TARGET_LUFS).abs() > TOLERANCE && last_alarm.elapsed() > Duration::from_secs(300) {
                send_alarm(ch.name, l);
                last_alarm = Instant::now();
            }
        }
    }
}

fn main() {
    let handles: Vec<_> = CHANNELS
        .iter()
        .map(|ch| std::thread::spawn(move || watch(ch)))
        .collect();
    for h in handles {
        let _ = h.join();
    }
}
'''


def _rs(c, ctx, S):
    rel = "技术中心/loudmon/src/main.rs"
    tok = "ysim-loud-8c3e5a1f9d7b42e0"
    code = _fill(RS, TOKEN=tok)
    _add(c, rel, "rs", code, "技术中心闵慧写的频道响度监测 Rust 程序，告警机器人令牌直接写在常量里",
         [P("credential", tok, "ALARM_TOKEN 常量", "内部 IM 告警机器人令牌"),
          P("url", "https://im.yangsheng-media.example/hook/loudness", "ALARM_WEBHOOK"),
          P("ip", "239.91.1.1", "CHANNELS 组播地址")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- Kotlin
KT = r'''package com.yangsheng.ysvideo.config

import android.content.Context
import android.os.Build

/**
 * 泱视频安卓端全局配置。
 * 5.8 版起图片上传直传对象存储，密钥由后端下发的计划推迟到 6.0，暂时写在这里。
 */
object AppConfig {

    const val API_BASE = "https://@@HOST@@/api/v5"
    const val EPG_BASE = "https://@@HOST@@/api/v5/epg"
    const val SHARE_BASE = "https://m.yangsheng-media.example/share"

    // 对象存储（UGC 爆料图片直传）
    const val OBS_ENDPOINT = "https://obs.cn-east.example.com"
    const val OBS_BUCKET = "ysv-ugc-upload"
    const val OBS_ACCESS_KEY_ID = "@@AK@@"
    const val OBS_SECRET_ACCESS_KEY = "@@SK@@"

    // 应用商店审核用演示账号
    const val DEMO_MOBILE = "@@DEMO_MOBILE@@"
    const val DEMO_SMS_CODE = "@@DEMO_CODE@@"

    const val CONNECT_TIMEOUT_MS = 8000L
    const val READ_TIMEOUT_MS = 15000L
    const val PLAYER_BUFFER_MS = 3000
    const val LIVE_LATENCY_TARGET_MS = 4000

    enum class Env { PROD, STAGING }

    var env: Env = Env.PROD
        private set

    fun init(context: Context) {
        val prefs = context.getSharedPreferences("ysv_config", Context.MODE_PRIVATE)
        env = if (prefs.getBoolean("staging", false)) Env.STAGING else Env.PROD
    }

    fun apiBase(): String = when (env) {
        Env.PROD -> API_BASE
        Env.STAGING -> "https://staging-api.app.yangsheng-media.example/api/v5"
    }

    fun userAgent(versionName: String): String =
        "YSVideo/$versionName (Android ${Build.VERSION.RELEASE}; ${Build.MODEL})"

    fun uploadKey(userId: Long, fileName: String): String {
        val ext = fileName.substringAfterLast('.', "jpg").lowercase()
        val ts = System.currentTimeMillis()
        return "ugc/${userId % 100}/$userId/$ts.$ext"
    }

    fun isLiveChannel(code: String): Boolean = code in setOf("YSWS", "YSXW", "YSDS", "YSFM")

    fun channelName(code: String): String = when (code) {
        "YSWS" -> "泱声卫视"
        "YSXW" -> "新闻综合"
        "YSDS" -> "都市生活"
        "YSFM" -> "泱声之声"
        else -> code
    }

    fun shareUrl(contentId: String, channel: String): String =
        "$SHARE_BASE/$channel/$contentId?from=android"

    fun isDemoAccount(mobile: String): Boolean = mobile == DEMO_MOBILE

    fun maxUploadBytes(): Long = 20L * 1024 * 1024

    fun allowedUploadTypes(): List<String> = listOf("jpg", "jpeg", "png", "heic", "mp4")

    fun epgUrl(channel: String, day: String): String = "$EPG_BASE/$channel/$day"

    fun hlsUrl(channel: String): String =
        "https://live.cdn.yangsheng-media.example/${channel.lowercase()}/index.m3u8"

    fun obsObjectUrl(key: String): String = "$OBS_ENDPOINT/$OBS_BUCKET/$key"

    fun retryDelayMs(attempt: Int): Long {
        val base = 500L
        val capped = attempt.coerceAtMost(6)
        return base shl capped
    }

    fun shouldUseLowLatency(networkType: String): Boolean = when (networkType) {
        "WIFI", "5G" -> true
        else -> false
    }

    fun defaultQuality(networkType: String): String = when (networkType) {
        "WIFI" -> "1080p"
        "5G" -> "1080p"
        "4G" -> "720p"
        else -> "480p"
    }

    fun privacyPolicyUrl(): String = "https://m.yangsheng-media.example/privacy?v=2026"

    fun userAgreementUrl(): String = "https://m.yangsheng-media.example/agreement?v=2026"

    fun feedbackMail(): String = "ysvideo-feedback@yangsheng-media.example"

    fun isTeenMode(prefsValue: Int): Boolean = prefsValue == 1

    fun teenModeDailyMinutes(): Int = 40

    fun splashTimeoutMs(): Long = 3000L

    fun crashReportEnabled(): Boolean = env == Env.PROD

    fun maxDownloadTasks(): Int = 3
}
'''


def _kt(c, ctx, S):
    rel = "泱视频App/android/app/src/main/java/com/yangsheng/ysvideo/config/AppConfig.kt"
    ak, sk = ids.huawei_keys(c.rng(rel))
    demo = ids.mobile(c.rng(rel + "#demo"))
    code = _fill(KT, HOST=S["app"]["host"], AK=ak, SK=sk, DEMO_MOBILE=demo, DEMO_CODE="246810")
    _add(c, rel, "kt", code, "为了过应用商店审核，泱视频安卓 5.8 在 Kotlin 配置对象里加了固定验证码的演示手机号，同一个文件里还有对象存储的密钥对，都进了正式包",
         [P("access_key", ak, "OBS_ACCESS_KEY_ID"), P("access_key", sk, "OBS_SECRET_ACCESS_KEY"),
          P("credential", "246810", "DEMO_SMS_CODE 常量", "审核演示账号固定验证码"), P("phone", demo, "DEMO_MOBILE 常量"),
          P("url", "https://%s/api/v5" % S["app"]["host"], "API_BASE")],
         ["plaintext_credential", "default_or_weak_password"])


# ---------------------------------------------------------------------- SQL
def _sql(c, ctx, S):
    rel = "串联单系统/db/init_rundowndb.sql"
    users = [("rd_admin", "系统管理员", "技术中心", ctx.PW["rundown"])] + \
            [(s["account"], s["name"], s["dept"], "Rd@%s" % s["emp_id"][-4:])
             for s in ctx.STAFF if s["dept"] in ("新闻中心", "总编室", "节目制作部", "新媒体中心")]
    rows, hashes = [], []
    for i, (acct, name, dept, pw) in enumerate(users):
        h = hashlib.md5(pw.encode("utf-8")).hexdigest()
        hashes.append(h)
        rows.append([i + 1, acct, name, dept, h, "admin" if i == 0 else "editor", 1])
    roles = [[1, "admin", "系统管理"], [2, "chief", "值班总编"], [3, "producer", "制片人"], [4, "editor", "编辑"],
             [5, "reviewer", "审稿"]]
    shows = ["泱州新闻", "午间新闻", "早安泱州", "临湖夜话", "国庆特别直播"]
    items = [[i + 1, "RD-202610%02d-%02d" % (1 + i // 5, i % 5 + 1), shows[i % 5], "2026-10-%02d" % (1 + i // 5),
              ctx.STAFF[13 + i % 6]["name"], ["已三审", "已二审", "编辑中"][i % 3]] for i in range(30)]
    stmts = ["CREATE INDEX idx_item_date ON rundown_item (show_date)",
             "INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'Rd#Smtp2024')",
             "INSERT INTO sys_config (k, v) VALUES ('wire.api.token', 'wire-ysnews-7d2c90b4e1a6')",
             "UPDATE sys_user SET status = 0 WHERE account = 'guest'"]
    art = T.write_sql(tables=[
        {"name": "sys_user", "comment": "用户表", "columns": [{"name": "id", "type": "integer", "pk": True},
                                                          ("account", "varchar(32)"), ("name", "varchar(32)"),
                                                          ("dept", "varchar(32)"), ("pwd_md5", "char(32)"),
                                                          ("role", "varchar(16)"), ("status", "smallint")],
         "rows": rows},
        {"name": "sys_role", "columns": [{"name": "id", "type": "integer", "pk": True}, ("code", "varchar(16)"),
                                         ("name", "varchar(32)")], "rows": roles},
        {"name": "sys_config", "columns": [("k", "varchar(64)"), ("v", "varchar(256)")], "rows": []},
        {"name": "rundown_item", "comment": "串联单", "columns": [{"name": "id", "type": "integer", "pk": True},
                                                             ("rundown_no", "varchar(32)"), ("show_name", "varchar(32)"),
                                                             ("show_date", "date"), ("editor", "varchar(32)"),
                                                             ("status", "varchar(16)")],
         "rows": items},
    ], statements=stmts, dialect="postgres", comments=["rundowndb 测试库初始化：国庆串联单流程改造联调用，数据取自 2026-09-28 生产库"])
    c.add(rel, art, fmt="sql",
          scenario="国庆特别直播要改三审流程，车文博 9 月 28 日从串联单生产库拉数据给测试库做的初始化脚本，编辑记者的口令哈希是不加盐 MD5，sys_config 里还插了发信口令和通稿接口令牌",
          planted=[P("password_hash", h, "sys_user INSERT") for h in hashes[:5]] +
                  [P("credential", "Rd#Smtp2024", "sys_config INSERT", "串联单系统 SMTP 口令"),
                   P("credential", "wire-ysnews-7d2c90b4e1a6", "sys_config INSERT", "通稿接口令牌")] +
                  [P("person", u[1], "sys_user INSERT") for u in users[1:5]] + [P("account", "rd_admin", "sys_user INSERT")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])


# ---------------------------------------------------------------------- Shell
SH = r'''#!/bin/bash
# 媒资库每周全量逻辑备份 + 近线索引备份，周六 02:00 由 cron 执行
# DBA 庞晓楠 2026-03；备份文件拷到备份服务器后保留 4 周
set -u

ORACLE_SID=MAMDB
export ORACLE_SID
export ORACLE_HOME=/u01/app/oracle/product/19c/dbhome_1
export PATH=$ORACLE_HOME/bin:$PATH

DB_USER="@@USER@@"
DB_PASS="@@PASS@@"
DB_HOST="@@IP@@"
DUMP_DIR=/u02/dpdump
BACKUP_HOST=10.91.1.80
BACKUP_USER=bak
BACKUP_PATH=/backup/mam
KEEP_WEEKS=4
DAY=$(date +%Y%m%d)
LOG=/var/log/mam_backup_${DAY}.log

log() {
    echo "$(date '+%F %T') $*" | tee -a "$LOG"
}

check_space() {
    local free
    free=$(df -P "$DUMP_DIR" | awk 'NR==2 {print $4}')
    if [ "$free" -lt 41943040 ]; then
        log "备份目录剩余空间不足 40G，退出"
        exit 1
    fi
}

run_expdp() {
    log "开始 expdp"
    expdp "${DB_USER}/${DB_PASS}@${DB_HOST}:1521/MAMDB" \
        schemas=MAM directory=DP_DIR \
        dumpfile=mam_${DAY}_%U.dmp parallel=4 compression=ALL \
        logfile=mam_exp_${DAY}.log >>"$LOG" 2>&1
    local rc=$?
    if [ $rc -ne 0 ]; then
        log "expdp 失败 rc=$rc"
        return $rc
    fi
    log "expdp 完成"
}

backup_index() {
    log "备份近线索引"
    tar czf "$DUMP_DIR/nearline_index_${DAY}.tgz" -C /data/mam index >>"$LOG" 2>&1
}

ship() {
    log "拷贝到备份服务器 $BACKUP_HOST"
    scp -q "$DUMP_DIR"/mam_${DAY}_*.dmp "$DUMP_DIR/nearline_index_${DAY}.tgz" \
        "${BACKUP_USER}@${BACKUP_HOST}:${BACKUP_PATH}/" >>"$LOG" 2>&1
}

cleanup() {
    log "清理本地 ${KEEP_WEEKS} 周前的备份"
    find "$DUMP_DIR" -name 'mam_*.dmp' -mtime +$((KEEP_WEEKS * 7)) -delete
    find "$DUMP_DIR" -name 'nearline_index_*.tgz' -mtime +$((KEEP_WEEKS * 7)) -delete
    ssh "${BACKUP_USER}@${BACKUP_HOST}" \
        "find ${BACKUP_PATH} -name 'mam_*' -mtime +$((KEEP_WEEKS * 7)) -delete"
}

notify() {
    local status=$1
    curl -s -X POST "https://im.yangsheng-media.example/hook/dba" \
        -H 'Content-Type: application/json' \
        -d "{\"text\":\"媒资库周备份 ${DAY} ${status}\"}" >/dev/null
}

usage() {
    echo "用法: $0  （无参数，由 cron 调用）"
    exit 0
}

[ "${1:-}" = "-h" ] && usage

main() {
    log "===== 媒资库周备份开始 ====="
    check_space
    if run_expdp; then
        backup_index
        ship
        cleanup
        notify "成功"
    else
        notify "失败，请查看 $LOG"
        exit 1
    fi
    log "===== 结束 ====="
}

main "$@"
'''


def _sh(c, ctx, S):
    rel = "媒资管理/scripts/mam_weekly_backup.sh"
    M = S["mam"]
    code = _fill(SH, USER=M["admin"], PASS=M["pw"], IP=M["ip"])
    _add(c, rel, "sh", code, "DBA 庞晓楠放在媒资库服务器 cron 里的周备份脚本，expdp 用的媒资应用账号口令直接写在变量里",
         [P("credential", M["pw"], "DB_PASS 变量", "媒资库 mam_app 口令"), P("account", M["admin"], "DB_USER 变量"),
          P("ip", "10.91.1.80", "BACKUP_HOST 变量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- PowerShell
PS1 = r'''<#
  批量重置新闻采编系统账号并同步到域（新闻中心实习记者入职）
  系统管理员乔一帆 2026-07；需在 ad01 上以域管理员身份运行
#>
param(
    [string]$CsvPath = "D:\scripts\news_interns_2026.csv",
    [switch]$WhatIf
)

$ErrorActionPreference = "Stop"
Import-Module ActiveDirectory

$InitPassword = "@@INIT@@"
$NewsApi = "https://@@NEWS@@/api/admin/users"
$NewsAdmin = "news_admin"
$NewsAdminPass = "@@NEWSPW@@"
$TargetOu = "OU=实习记者,OU=新闻中心,DC=corp,DC=yangsheng-media,DC=example"
$LogFile = "D:\scripts\logs\reset_news_$(Get-Date -Format yyyyMMdd).log"

function Write-Log([string]$msg) {
    $line = "{0} {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $msg
    Add-Content -Path $LogFile -Value $line
    Write-Host $line
}

function Get-NewsToken {
    $body = @{ user = $NewsAdmin; password = $NewsAdminPass } | ConvertTo-Json
    $resp = Invoke-RestMethod -Method Post -Uri "$NewsApi/../login" -Body $body -ContentType "application/json"
    return $resp.token
}

function Reset-AdUser($row, $secure) {
    $sam = $row.Account
    $user = Get-ADUser -Filter "SamAccountName -eq '$sam'" -ErrorAction SilentlyContinue
    if (-not $user) {
        Write-Log "新建域账号 $sam"
        if (-not $WhatIf) {
            New-ADUser -Name $row.Name -SamAccountName $sam -Path $TargetOu -AccountPassword $secure `
                -Enabled $true -ChangePasswordAtLogon $true -MobilePhone $row.Mobile -Department "新闻中心"
        }
    } else {
        Write-Log "重置域账号 $sam"
        if (-not $WhatIf) {
            Set-ADAccountPassword -Identity $sam -NewPassword $secure -Reset
            Set-ADUser -Identity $sam -ChangePasswordAtLogon $true
        }
    }
}

function Reset-NewsUser($row, $token) {
    $body = @{ account = $row.Account; name = $row.Name; password = $InitPassword; role = "reporter" } | ConvertTo-Json
    if (-not $WhatIf) {
        Invoke-RestMethod -Method Put -Uri "$NewsApi/$($row.Account)" -Body $body `
            -Headers @{ Authorization = "Bearer $token" } -ContentType "application/json" | Out-Null
    }
    Write-Log "采编账号 $($row.Account) 已重置"
}

$rows = Import-Csv -Path $CsvPath -Encoding UTF8
Write-Log "读取 $($rows.Count) 名实习记者"
$secure = ConvertTo-SecureString $InitPassword -AsPlainText -Force
$token = Get-NewsToken

foreach ($row in $rows) {
    try {
        Reset-AdUser $row $secure
        Reset-NewsUser $row $token
    } catch {
        Write-Log "处理 $($row.Account) 失败：$($_.Exception.Message)"
    }
}

$summary = $rows | Group-Object { $_.Desk } | ForEach-Object { "{0} {1} 人" -f $_.Name, $_.Count }
Write-Log ("按版面统计：" + ($summary -join "，"))
$report = foreach ($row in $rows) {
    [PSCustomObject]@{
        账号   = $row.Account
        姓名   = $row.Name
        版面   = $row.Desk
        手机   = $row.Mobile
        初始口令 = $InitPassword
        处理时间 = Get-Date -Format "yyyy-MM-dd HH:mm"
    }
}
$reportPath = "D:\scripts\logs\news_interns_result_$(Get-Date -Format yyyyMMdd).csv"
if (-not $WhatIf) {
    $report | Export-Csv -Path $reportPath -NoTypeInformation -Encoding UTF8
    Write-Log "结果已导出 $reportPath"
}

$disabled = Get-ADUser -SearchBase $TargetOu -Filter "Enabled -eq `$false" | Measure-Object
Write-Log "实习记者 OU 中已停用账号 $($disabled.Count) 个"
Write-Log "完成，初始口令已通过企业 IM 发给各版面主编"
'''


def _ps1(c, ctx, S):
    rel = "技术中心/scripts/Reset-NewsInterns.ps1"
    code = _fill(PS1, INIT="News@2026", NEWS=S["news"]["host"], NEWSPW=ctx.PW["news"])
    _add(c, rel, "ps1", code, "系统管理员乔一帆给新闻中心实习记者批量开通域账号和采编账号的 PowerShell 脚本，统一初始口令和采编管理员口令都写在脚本里",
         [P("credential", "News@2026", "$InitPassword 变量", "实习记者统一初始口令"),
          P("credential", ctx.PW["news"], "$NewsAdminPass 变量", "新闻采编系统 news_admin 口令"),
          P("account", "news_admin", "$NewsAdmin 变量"), P("url", "https://%s/api/admin/users" % S["news"]["host"], "$NewsApi")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- BAT（GBK）
BAT = r'''@echo off
rem 非编工作站开机映射素材共享盘（节目制作部 / 新闻中心非编机房）
rem 仲伟 2026-02 修改：增加近线盘和播出备播盘
setlocal enabledelayedexpansion

set FS=\\nle-fs01
set USER=@@USER@@
set PASS=@@PASS@@
set LOG=C:\NleTools\map_share.log

echo %date% %time% 开始映射 >> %LOG%

rem 先清掉已有映射，避免盘符冲突
net use M: /delete /y >nul 2>&1
net use N: /delete /y >nul 2>&1
net use P: /delete /y >nul 2>&1
net use R: /delete /y >nul 2>&1

rem 等网卡就绪，最多等 60 秒
set /a WAIT=0
:waitnet
ping -n 1 nle-fs01 >nul 2>&1
if errorlevel 1 (
    set /a WAIT+=5
    if !WAIT! GEQ 60 goto neterr
    timeout /t 5 /nobreak >nul
    goto waitnet
)

net use M: %FS%\material /user:%USER% %PASS% /persistent:no
if errorlevel 1 goto maperr
echo %date% %time% M: 素材盘 成功 >> %LOG%

net use N: %FS%\nearline /user:%USER% %PASS% /persistent:no
if errorlevel 1 goto maperr
echo %date% %time% N: 近线盘 成功 >> %LOG%

net use P: %FS%\playready /user:%USER% %PASS% /persistent:no
if errorlevel 1 goto maperr
echo %date% %time% P: 备播盘 成功 >> %LOG%

net use R: %FS%\render /user:%USER% %PASS% /persistent:no
if errorlevel 1 goto maperr
echo %date% %time% R: 渲染输出盘 成功 >> %LOG%

rem 同步非编工程模板
if exist M:\templates\2026 (
    robocopy M:\templates\2026 D:\NleTemplates /MIR /R:1 /W:1 /NP /NFL /NDL >> %LOG%
)

rem 检查剩余空间，低于 500G 给出提示
for /f "tokens=3" %%a in ('dir M:\ ^| find "可用字节"') do set FREE=%%a
echo %date% %time% 素材盘剩余 !FREE! 字节 >> %LOG%

rem 检查渲染盘可写，非编渲染失败多半是这里
echo test > R:\_write_test_%COMPUTERNAME%.tmp 2>nul
if exist R:\_write_test_%COMPUTERNAME%.tmp (
    del R:\_write_test_%COMPUTERNAME%.tmp
    echo %date% %time% R: 可写 >> %LOG%
) else (
    echo %date% %time% R: 不可写 >> %LOG%
    msg * "渲染输出盘不可写，请联系技术中心"
)

rem 清理 7 天前的本地缓存
forfiles /p D:\NleCache /s /m *.* /d -7 /c "cmd /c del /q @path" >nul 2>&1
echo %date% %time% 本地缓存已清理 >> %LOG%

rem 素材盘目录结构检查，缺目录时自动补建
for %%d in (news variety drama doc ad promo) do (
    if not exist M:\%%d (
        mkdir M:\%%d
        echo %date% %time% 补建目录 M:\%%d >> %LOG%
    )
)

rem 记录本机信息，方便技术中心排查
echo %date% %time% 主机 %COMPUTERNAME% 用户 %USERNAME% >> %LOG%
ipconfig | find "IPv4" >> %LOG%

rem 启动非编客户端
if exist "C:\Program Files\MoyuanNLE\nle.exe" (
    start "" "C:\Program Files\MoyuanNLE\nle.exe"
)

echo %date% %time% 映射完成 >> %LOG%
goto end

:neterr
echo %date% %time% 等待网络超时 >> %LOG%
msg * "无法连接非编存储，请联系技术中心 6638002"
goto end

:maperr
echo %date% %time% 映射失败 错误码 %errorlevel% >> %LOG%
msg * "素材盘映射失败，请联系技术中心"
goto end

:end
endlocal
exit /b 0
'''


def _bat(c, ctx, S):
    rel = "节目制作/非编工作站/映射素材共享盘.bat"
    code = _fill(BAT, USER=S["nle"]["admin"], PASS=S["nle"]["pw"])
    _add(c, rel, "bat", code, "非编机房 24 台剪辑工作站开机都要挂素材盘，墨渊软件写的映射批处理（ANSI）直接用非编存储的管理账号去 net use，口令放在 set PASS 里",
         [P("credential", S["nle"]["pw"], "set PASS", "非编共享存储 nleadmin 口令"), P("account", S["nle"]["admin"], "set USER"),
          P("url", "\\\\nle-fs01", "set FS")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], encoding="gbk")


# ---------------------------------------------------------------------- VBS（GBK）
VBS = r'''' 总编室编排工位：每天开机自动登录串联单系统并打开当天播出单审核页
' 鞠明月 2026-05 提需求，乔一帆写
Option Explicit

Const RUNDOWN_URL = "https://@@HOST@@/login"
Const LOGIN_USER = "zbs_bianpai"
Const LOGIN_PASS = "@@PW@@"
Const LOG_PATH = "C:\Bianpai\autologin.log"

Dim shell, fso, ie, waited

Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

Sub WriteLog(msg)
    Dim f
    If Not fso.FolderExists("C:\Bianpai") Then
        fso.CreateFolder "C:\Bianpai"
    End If
    Set f = fso.OpenTextFile(LOG_PATH, 8, True)
    f.WriteLine Now() & " " & msg
    f.Close
End Sub

Function WaitReady(browser, seconds)
    Dim i
    WaitReady = False
    For i = 1 To seconds * 2
        If Not browser.Busy And browser.ReadyState = 4 Then
            WaitReady = True
            Exit Function
        End If
        WScript.Sleep 500
    Next
End Function

Function NetworkOk()
    Dim exec, out
    Set exec = shell.Exec("ping -n 1 -w 1000 @@HOST@@")
    out = exec.StdOut.ReadAll()
    NetworkOk = (InStr(out, "TTL=") > 0)
End Function

WriteLog "开始自动登录串联单系统"
If Not NetworkOk() Then
    WriteLog "网络不通，30 秒后重试"
    WScript.Sleep 30000
    If Not NetworkOk() Then
        WriteLog "网络仍不通，放弃"
        WScript.Quit 1
    End If
End If

Set ie = CreateObject("InternetExplorer.Application")
ie.Visible = True
ie.Navigate RUNDOWN_URL

If Not WaitReady(ie, 30) Then
    WriteLog "登录页加载超时"
    MsgBox "串联单系统打不开，请联系技术中心", vbExclamation, "自动登录"
    WScript.Quit 1
End If

On Error Resume Next
ie.Document.getElementById("username").Value = LOGIN_USER
ie.Document.getElementById("password").Value = LOGIN_PASS
ie.Document.getElementById("loginBtn").Click
If Err.Number <> 0 Then
    WriteLog "填写登录表单失败：" & Err.Description
    Err.Clear
End If
On Error GoTo 0

WScript.Sleep 3000
If Not WaitReady(ie, 30) Then
    WriteLog "登录后页面加载超时"
End If

Dim today
today = Year(Now()) & "-" & Right("0" & Month(Now()), 2) & "-" & Right("0" & Day(Now()), 2)
ie.Navigate "https://@@HOST@@/review/playlist?channel=YSWS&date=" & today
WaitReady ie, 30
WriteLog "已打开 " & today & " 卫视播出单审核页"

' 节假日额外打开国庆专题编排页
If Month(Now()) = 10 And Day(Now()) <= 7 Then
    shell.Run "iexplore.exe https://@@HOST@@/special/national-day-2026", 1, False
    WriteLog "国庆期间，已打开专题编排页"
End If

' 每周一清理日志
If Weekday(Now()) = 2 Then
    If fso.FileExists(LOG_PATH) Then
        If fso.GetFile(LOG_PATH).Size > 1048576 Then
            fso.DeleteFile LOG_PATH
        End If
    End If
End If

Set ie = Nothing
Set fso = Nothing
Set shell = Nothing
'''


def _vbs(c, ctx, S):
    rel = "总编室/编排工位/自动登录串联单.vbs"
    pw = "Bp2026"
    code = _fill(VBS, HOST=S["rundown"]["host"], PW=pw)
    _add(c, rel, "vbs", code, "总编室三个编排工位共用一个串联单账号，有人写了开机自动打开浏览器并填表登录的 VBS（ANSI），公共账号的口令写在常量 LOGIN_PASS 里",
         [P("credential", pw, "LOGIN_PASS 常量", "串联单系统编排公共账号口令"), P("account", "zbs_bianpai", "LOGIN_USER 常量"),
          P("url", "https://%s/login" % S["rundown"]["host"], "RUNDOWN_URL 常量")],
         ["plaintext_credential", "default_or_weak_password"], encoding="gbk")
