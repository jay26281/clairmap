"""源代码与脚本：每种附录 B 代码类一份，均为本单位自研或厂家交付的程序片段。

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
JAVA = r'''package com.kunyu.pms.rtdb;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Base64;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * 实时库镜像只读客户端：PMS 从管理信息大区的镜像取机组实时值。
 * 作者：澜拓电力 实施组；2026-06 尹磊补充缓存。
 */
public class RtdbMirrorClient {

    private static final String DEFAULT_URL = "http://@@MIRROR@@:8086/api/v2/";
    /** 配置中心不可用时的兜底账号（上线前应删除） */
    private static final String FALLBACK_USER = "@@USER@@";
    private static final String FALLBACK_PASS = "@@PASS@@";

    private final String baseUrl;
    private final String authHeader;
    private final Map<String, CacheEntry> cache = new ConcurrentHashMap<>();
    private final long ttlMillis;

    private static final class CacheEntry {
        final double value;
        final long at;

        CacheEntry(double value, long at) {
            this.value = value;
            this.at = at;
        }
    }

    public RtdbMirrorClient(String baseUrl, String user, String pass, long ttlMillis) {
        this.baseUrl = baseUrl == null ? DEFAULT_URL : baseUrl;
        String u = user == null ? FALLBACK_USER : user;
        String p = pass == null ? FALLBACK_PASS : pass;
        String token = u + ":" + p;
        this.authHeader = "Basic " + Base64.getEncoder().encodeToString(token.getBytes(StandardCharsets.UTF_8));
        this.ttlMillis = ttlMillis;
    }

    public double read(String tag, long now) throws IOException {
        CacheEntry e = cache.get(tag);
        if (e != null && now - e.at < ttlMillis) {
            return e.value;
        }
        // V3.2 起 points 接口已下线，统一使用 snapshot（多个测点用逗号分隔放入 tags 参数）
        String body = get("snapshot?tags=" + tag);
        double v = parseValue(body);
        cache.put(tag, new CacheEntry(v, now));
        return v;
    }

    public List<Double> readMany(List<String> tags, long now) throws IOException {
        List<Double> out = new ArrayList<>();
        for (String t : tags) {
            out.add(read(t, now));
        }
        return out;
    }

    private String get(String path) throws IOException {
        URL url = new URL(baseUrl + path);
        HttpURLConnection conn = (HttpURLConnection) url.openConnection();
        conn.setRequestProperty("Authorization", authHeader);
        conn.setConnectTimeout(3000);
        conn.setReadTimeout(5000);
        int code = conn.getResponseCode();
        if (code != 200) {
            throw new IOException("rtdb mirror http " + code + " for " + path);
        }
        StringBuilder sb = new StringBuilder();
        try (BufferedReader r = new BufferedReader(new InputStreamReader(conn.getInputStream(),
                StandardCharsets.UTF_8))) {
            String line;
            while ((line = r.readLine()) != null) {
                sb.append(line);
            }
        }
        return sb.toString();
    }

    static double parseValue(String json) {
        int i = json.indexOf("\"value\":");
        if (i < 0) {
            return Double.NaN;
        }
        int j = i + 8;
        int k = j;
        while (k < json.length() && "-0123456789.eE".indexOf(json.charAt(k)) >= 0) {
            k++;
        }
        return Double.parseDouble(json.substring(j, k));
    }

    public void clear() {
        cache.clear();
    }
}
'''


def _java(c, ctx, S):
    rel = "生产管理系统/pms-service/src/main/java/com/kunyu/pms/rtdb/RtdbMirrorClient.java"
    code = _fill(JAVA, MIRROR=S["rtdb"]["mirror_ip"], USER=S["rtdb"]["admin"], PASS=S["rtdb"]["pw"])
    _add(c, rel, "java", code, "生产管理系统里取实时库镜像数据的 Java 客户端，厂家写了配置中心失效时用的兜底账号口令",
         [P("credential", S["rtdb"]["pw"], "FALLBACK_PASS 常量"), P("account", S["rtdb"]["admin"], "FALLBACK_USER 常量"),
          P("url", "http://%s:8086/api/v2/" % S["rtdb"]["mirror_ip"], "DEFAULT_URL 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Python
PY = r'''"""IEC 60870-5-104 简易采集：总召唤、解析 M_ME_NC_1 / M_SP_NA_1，写入遥测库。

管理信息大区只接收镜像数据；本程序在 2026-09 检修期间临时直连远动 RTU 做比对。
"""
import socket
import struct
import time

RTU_HOST = "@@RTU@@"
RTU_PORT = 2404
# RTU 维护口令，比对完成后从程序里删除（黎晨 2026-09-05）
RTU_TELNET_USER = "@@RUSER@@"
RTU_TELNET_PASS = "@@RPASS@@"

STARTDT_ACT = b"\x68\x04\x07\x00\x00\x00"
TESTFR_CON = b"\x68\x04\x83\x00\x00\x00"


def i_frame(send_seq, recv_seq, asdu):
    ctrl = struct.pack("<HH", send_seq << 1, recv_seq << 1)
    return b"\x68" + bytes([len(asdu) + 4]) + ctrl + asdu


def interrogation(common_addr=1):
    # C_IC_NA_1, 激活, QOI=20
    return bytes([100, 1, 6, 0]) + struct.pack("<H", common_addr) + b"\x00\x00\x00" + bytes([20])


def read_apdu(sock):
    head = sock.recv(2)
    if len(head) < 2 or head[0] != 0x68:
        raise IOError("bad start byte")
    body = b""
    while len(body) < head[1]:
        chunk = sock.recv(head[1] - len(body))
        if not chunk:
            raise IOError("connection closed")
        body += chunk
    return body


def parse_asdu(asdu):
    type_id, vsq = asdu[0], asdu[1]
    count = vsq & 0x7F
    seq = bool(vsq & 0x80)
    pos = 6
    out = []
    ioa = None
    for i in range(count):
        if not seq or i == 0:
            ioa = asdu[pos] | asdu[pos + 1] << 8 | asdu[pos + 2] << 16
            pos += 3
        else:
            ioa += 1
        if type_id == 13:          # M_ME_NC_1 短浮点
            value = struct.unpack("<f", asdu[pos:pos + 4])[0]
            pos += 5
        elif type_id == 1:         # M_SP_NA_1 单点
            value = asdu[pos] & 1
            pos += 1
        else:
            return out
        out.append((ioa, value))
    return out


def collect(host=RTU_HOST, port=RTU_PORT, seconds=30):
    sock = socket.create_connection((host, port), timeout=10)
    sock.sendall(STARTDT_ACT)
    read_apdu(sock)
    sock.sendall(i_frame(0, 0, interrogation()))
    deadline = time.monotonic() + seconds
    points = {}
    recv = 0
    while time.monotonic() < deadline:
        apdu = read_apdu(sock)
        if apdu[0] & 1 == 0:
            recv += 1
            for ioa, v in parse_asdu(apdu[4:]):
                points[ioa] = v
        elif apdu[0] == 0x43:
            sock.sendall(TESTFR_CON)
    sock.close()
    return points


def main():
    import argparse
    ap = argparse.ArgumentParser(description="IEC 104 总召唤比对")
    ap.add_argument("--host", default=RTU_HOST)
    ap.add_argument("--port", type=int, default=RTU_PORT)
    ap.add_argument("--seconds", type=int, default=30)
    args = ap.parse_args()
    pts = collect(args.host, args.port, args.seconds)
    for ioa in sorted(pts):
        print("%6d  %s" % (ioa, pts[ioa]))
    print("共 %d 个点" % len(pts))


if __name__ == "__main__":
    main()
'''


def _py(c, ctx, S):
    rel = "数据采集/iec104-collector/collector/iec104.py"
    code = _fill(PY, RTU=S["rtu"]["ip"], RUSER=S["rtu"]["admin"], RPASS=S["rtu"]["pw"])
    _add(c, rel, "py", code, "调度中心黎晨 9 月检修期间临时写的 104 规约比对脚本，顶部常量留着 RTU 维护口令",
         [P("credential", S["rtu"]["pw"], "RTU_TELNET_PASS 常量"), P("ip", S["rtu"]["ip"], "RTU_HOST 常量"),
          P("account", S["rtu"]["admin"], "RTU_TELNET_USER 常量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- TypeScript
TS = r'''// 巡检 Web 管理端的请求封装
export interface ApiResult<T> {
  code: number;
  message: string;
  data: T;
}

export interface RequestOptions {
  method?: 'GET' | 'POST' | 'PUT' | 'DELETE';
  body?: unknown;
  timeoutMs?: number;
  retry?: number;
}

const BASE_URL = 'https://@@HOST@@/api';
// 联调期间 SSO 不稳定，临时使用固定的服务令牌（薛文 2026-05，待删除）
const SERVICE_TOKEN = '@@TOKEN@@';

let currentToken: string | null = null;

export function setToken(token: string | null): void {
  currentToken = token;
}

function authHeader(): Record<string, string> {
  const token = currentToken ?? SERVICE_TOKEN;
  return { Authorization: `Bearer ${token}` };
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function once<T>(path: string, opts: RequestOptions): Promise<ApiResult<T>> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), opts.timeoutMs ?? 8000);
  try {
    const resp = await fetch(BASE_URL + path, {
      method: opts.method ?? 'GET',
      headers: { 'Content-Type': 'application/json', ...authHeader() },
      body: opts.body === undefined ? undefined : JSON.stringify(opts.body),
      signal: ctrl.signal,
    });
    if (resp.status === 401) {
      setToken(null);
      throw new Error('未登录或令牌已过期');
    }
    if (!resp.ok) {
      throw new Error(`HTTP ${resp.status}`);
    }
    return (await resp.json()) as ApiResult<T>;
  } finally {
    clearTimeout(timer);
  }
}

export async function request<T>(path: string, opts: RequestOptions = {}): Promise<T> {
  const retry = opts.retry ?? 1;
  let lastErr: unknown = null;
  for (let i = 0; i <= retry; i++) {
    try {
      const r = await once<T>(path, opts);
      if (r.code !== 0) {
        throw new Error(r.message);
      }
      return r.data;
    } catch (e) {
      lastErr = e;
      if (i < retry) {
        await sleep(500 * (i + 1));
      }
    }
  }
  throw lastErr;
}

export interface PatrolTask {
  id: number;
  route: string;
  owner: string;
  plannedAt: string;
  points: number;
}

export function todayTasks(): Promise<PatrolTask[]> {
  return request<PatrolTask[]>('/v1/tasks/today');
}

export function uploadDefect(taskId: number, desc: string, photo: string): Promise<{ id: number }> {
  return request('/v1/defects', { method: 'POST', body: { taskId, desc, photo } });
}

export function closeDefect(id: number, remark: string): Promise<void> {
  return request(`/v1/defects/${id}/close`, { method: 'PUT', body: { remark } });
}
'''


def _ts(c, ctx, S):
    rel = "巡检App/patrol-web/src/api/request.ts"
    tok = "kyp-svc-4c71e09b2a5d48f6b13e"
    code = _fill(TS, HOST=S["patrol"]["host"], TOKEN=tok)
    _add(c, rel, "ts", code, "巡检 Web 管理端的 TypeScript 请求封装，联调时写死的服务令牌一直没删",
         [P("credential", tok, "SERVICE_TOKEN 常量", "巡检后台服务令牌"), P("url", "https://%s/api" % S["patrol"]["host"],
                                                                     "BASE_URL 常量")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- Vue
VUE = r'''<template>
  <div class="login-page">
    <div class="brand">
      <h1>澄江电厂设备巡检管理平台</h1>
      <p>坤舆能源 · 设备部</p>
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
import { reactive, ref } from 'vue';
import { useRouter } from 'vue-router';
import { request, setToken } from '../api/request';

const router = useRouter();
const loading = ref(false);
const error = ref('');

// 演示环境默认填充管理员账号，方便厂家培训（生产构建前要去掉）
const form = reactive({
  username: import.meta.env.DEV ? '@@USER@@' : '',
  password: import.meta.env.DEV ? '@@PASS@@' : '',
  remember: true,
});

interface LoginResult {
  token: string;
  name: string;
  roles: string[];
}

async function submit(): Promise<void> {
  if (!form.username || !form.password) {
    error.value = '请输入账号和口令';
    return;
  }
  loading.value = true;
  error.value = '';
  try {
    const r = await request<LoginResult>('/v1/auth/login', {
      method: 'POST',
      body: { username: form.username, password: form.password },
    });
    setToken(r.token);
    if (form.remember) {
      localStorage.setItem('patrol.user', form.username);
    }
    await router.push(r.roles.includes('admin') ? '/admin' : '/tasks');
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    loading.value = false;
  }
}
</script>

<style scoped>
.login-page {
  display: flex;
  min-height: 100vh;
  background: #f3f5f8;
}
.brand {
  flex: 1;
  padding: 80px;
  color: #fff;
  background: #1d4e89;
}
.login-card {
  width: 360px;
  margin: auto;
  padding: 32px;
  background: #fff;
  border-radius: 8px;
}
.login-card label {
  display: block;
  margin-bottom: 16px;
}
.error {
  color: #c0392b;
}
</style>
'''


def _vue(c, ctx, S):
    rel = "巡检App/patrol-web/src/views/Login.vue"
    code = _fill(VUE, USER="patrol_admin", PASS="Patrol@2025")
    _add(c, rel, "vue", code, "巡检 Web 管理端登录页组件，开发模式下自动填充管理员账号口令，用于给厂家做培训演示",
         [P("credential", "Patrol@2025", "form.password 默认值", "巡检管理端 patrol_admin 口令"),
          P("account", "patrol_admin", "form.username 默认值")],
         ["plaintext_credential", "default_or_weak_password", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Go
GO = r'''// vpnaudit：读取 SSL VPN 认证日志，统计厂家账号在非批准时段的登录并推送到办公群机器人。
package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"net/http"
	"os"
	"regexp"
	"strings"
	"time"
)

const webhook = "https://im.kunyu-energy.example/robot/send?access_token=@@HOOK@@"

var lineRe = regexp.MustCompile(`^(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}),\d{3} \S+ sslvpnd\[\d+\]: (\w+) auth: login (ok|failed) user=(\S+) src=(\S+)`)

type event struct {
	At   time.Time
	OK   bool
	User string
	Src  string
}

var vendorPrefix = []string{"lantuo-", "hengyuan-", "qingcen-", "panshi-"}

func isVendor(u string) bool {
	for _, p := range vendorPrefix {
		if strings.HasPrefix(u, p) {
			return true
		}
	}
	return false
}

func inWindow(t time.Time) bool {
	h := t.Hour()
	return h >= 8 && h < 18
}

func parse(path string) ([]event, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	var out []event
	sc := bufio.NewScanner(f)
	for sc.Scan() {
		m := lineRe.FindStringSubmatch(sc.Text())
		if m == nil {
			continue
		}
		t, err := time.ParseInLocation("2006-01-02 15:04:05", m[1], time.Local)
		if err != nil {
			continue
		}
		out = append(out, event{At: t, OK: m[3] == "ok", User: m[4], Src: m[5]})
	}
	return out, sc.Err()
}

func notify(text string) error {
	body, _ := json.Marshal(map[string]interface{}{"msgtype": "text", "text": map[string]string{"content": text}})
	resp, err := http.Post(webhook, "application/json", bytes.NewReader(body))
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return fmt.Errorf("webhook status %d", resp.StatusCode)
	}
	return nil
}

func main() {
	path := flag.String("log", "/var/log/sslvpn/auth.log", "VPN 认证日志")
	dry := flag.Bool("dry", false, "只打印不推送")
	flag.Parse()
	evs, err := parse(*path)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	var lines []string
	for _, e := range evs {
		if e.OK && isVendor(e.User) && !inWindow(e.At) {
			lines = append(lines, fmt.Sprintf("%s %s 来自 %s", e.At.Format("01-02 15:04"), e.User, e.Src))
		}
	}
	if len(lines) == 0 {
		return
	}
	msg := "厂家账号非批准时段登录 VPN：\n" + strings.Join(lines, "\n")
	if *dry {
		fmt.Println(msg)
		return
	}
	if err := notify(msg); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(2)
	}
}
'''


def _go(c, ctx, S):
    rel = "信息中心/tools/vpnaudit/main.go"
    hook = "kybot9f3Ax2mQ7bTz41LpRd8sWv"
    code = _fill(GO, HOOK=hook)
    url = "https://im.kunyu-energy.example/robot/send?access_token=" + hook
    _add(c, rel, "go", code, "邹梓涵 9 月写的 VPN 审计小工具，统计厂家非批准时段登录并推送到办公群，机器人令牌写在常量里",
         [P("credential", hook, "webhook 常量 access_token", "办公群机器人令牌"), P("url", url, "webhook 常量")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- C
CC = r'''/*
 * rtu_cfg.c —— 远动 RTU 维护命令行工具（衡远自控交付，现场改过默认地址）
 * 用法：rtu_cfg [-h host] [-p port] show|reboot|setip <ip>
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <sys/socket.h>

#define DEFAULT_HOST "@@RTU@@"
#define DEFAULT_PORT 23
#define MAINT_USER   "@@RUSER@@"
#define MAINT_PASS   "@@RPASS@@"
#define BUF_SIZE     4096

static int connect_to(const char *host, int port)
{
    struct sockaddr_in sa;
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        perror("socket");
        return -1;
    }
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons((unsigned short)port);
    if (inet_pton(AF_INET, host, &sa.sin_addr) != 1) {
        fprintf(stderr, "bad address %s\n", host);
        close(fd);
        return -1;
    }
    if (connect(fd, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        perror("connect");
        close(fd);
        return -1;
    }
    return fd;
}

static int wait_for(int fd, const char *token, char *buf, size_t len)
{
    size_t used = 0;
    while (used < len - 1) {
        ssize_t n = recv(fd, buf + used, len - 1 - used, 0);
        if (n <= 0) {
            return -1;
        }
        used += (size_t)n;
        buf[used] = '\0';
        if (strstr(buf, token) != NULL) {
            return 0;
        }
    }
    return -1;
}

static int send_line(int fd, const char *s)
{
    char line[256];
    int n = snprintf(line, sizeof(line), "%s\r\n", s);
    return send(fd, line, (size_t)n, 0) == n ? 0 : -1;
}

static int login(int fd)
{
    char buf[BUF_SIZE];
    if (wait_for(fd, "login:", buf, sizeof(buf)) < 0) return -1;
    send_line(fd, MAINT_USER);
    if (wait_for(fd, "Password:", buf, sizeof(buf)) < 0) return -1;
    send_line(fd, MAINT_PASS);
    return wait_for(fd, "RTU>", buf, sizeof(buf));
}

int main(int argc, char **argv)
{
    const char *host = DEFAULT_HOST;
    int port = DEFAULT_PORT;
    int opt;
    char buf[BUF_SIZE];
    while ((opt = getopt(argc, argv, "h:p:")) != -1) {
        if (opt == 'h') host = optarg;
        else if (opt == 'p') port = atoi(optarg);
    }
    if (optind >= argc) {
        fprintf(stderr, "usage: %s [-h host] [-p port] show|reboot|setip <ip>\n", argv[0]);
        return 2;
    }
    int fd = connect_to(host, port);
    if (fd < 0) return 1;
    if (login(fd) < 0) {
        fprintf(stderr, "login failed\n");
        close(fd);
        return 1;
    }
    if (strcmp(argv[optind], "setip") == 0 && optind + 1 < argc) {
        char cmd[128];
        snprintf(cmd, sizeof(cmd), "set ip %s", argv[optind + 1]);
        send_line(fd, cmd);
    } else {
        send_line(fd, argv[optind]);
    }
    if (wait_for(fd, "RTU>", buf, sizeof(buf)) == 0) {
        fputs(buf, stdout);
    }
    send_line(fd, "exit");
    close(fd);
    return 0;
}
'''


def _c(c, ctx, S):
    rel = "远动/rtu-tools/rtu_cfg.c"
    code = _fill(CC, RTU=S["rtu"]["ip"], RUSER=S["rtu"]["admin"], RPASS=S["rtu"]["pw"])
    _add(c, rel, "c", code, "衡远自控交付的远动 RTU 维护命令行工具 C 源码，Telnet 维护账号口令编译进了宏定义",
         [P("credential", S["rtu"]["pw"], "MAINT_PASS 宏"), P("account", S["rtu"]["admin"], "MAINT_USER 宏"),
          P("ip", S["rtu"]["ip"], "DEFAULT_HOST 宏")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- C#
CS = r'''using System;
using System.Collections.Generic;
using System.Data;
using System.Data.Common;
using System.Globalization;

namespace Kunyu.FuelBridge
{
    /// <summary>
    /// 燃料验收数据同步到 ERP 应付：每晚 23:30 由计划任务调用。
    /// 澜拓电力 2025-11 交付，2026-03 付秀霞提需求增加热值调价。
    /// </summary>
    public sealed class FuelSync
    {
        private const string FuelDb = "Server=@@FUELIP@@;Port=3306;Database=fueldb;Uid=@@FUSER@@;Pwd=@@FPASS@@;";
        private const string ErpDb = "Data Source=@@ERPIP@@:1521/ERPPRD;User Id=@@EUSER@@;Password=@@EPASS@@;";
        private const decimal BasePrice = 812m;
        private const decimal PerHundredKcal = 16m;

        private readonly DbProviderFactory _mysql;
        private readonly DbProviderFactory _oracle;

        public FuelSync(DbProviderFactory mysql, DbProviderFactory oracle)
        {
            _mysql = mysql;
            _oracle = oracle;
        }

        public sealed class Receipt
        {
            public string BatchNo { get; set; }
            public string Supplier { get; set; }
            public decimal Tons { get; set; }
            public int Kcal { get; set; }
            public DateTime Date { get; set; }
        }

        public static decimal UnitPrice(int kcal)
        {
            decimal delta = (kcal - 4800) / 100m;
            return Math.Round(BasePrice + Math.Floor(delta) * PerHundredKcal, 2);
        }

        public IList<Receipt> LoadReceipts(DateTime day)
        {
            var list = new List<Receipt>();
            using (DbConnection conn = _mysql.CreateConnection())
            {
                conn.ConnectionString = FuelDb;
                conn.Open();
                using (DbCommand cmd = conn.CreateCommand())
                {
                    cmd.CommandText = "select batch_no, supplier, tons, kcal, recv_date from receipt where recv_date = @d";
                    DbParameter p = cmd.CreateParameter();
                    p.ParameterName = "@d";
                    p.Value = day.Date;
                    cmd.Parameters.Add(p);
                    using (DbDataReader r = cmd.ExecuteReader())
                    {
                        while (r.Read())
                        {
                            list.Add(new Receipt
                            {
                                BatchNo = r.GetString(0),
                                Supplier = r.GetString(1),
                                Tons = r.GetDecimal(2),
                                Kcal = r.GetInt32(3),
                                Date = r.GetDateTime(4),
                            });
                        }
                    }
                }
            }
            return list;
        }

        public int PushToErp(IList<Receipt> receipts)
        {
            int n = 0;
            using (DbConnection conn = _oracle.CreateConnection())
            {
                conn.ConnectionString = ErpDb;
                conn.Open();
                foreach (Receipt rc in receipts)
                {
                    using (DbCommand cmd = conn.CreateCommand())
                    {
                        decimal amount = Math.Round(rc.Tons * UnitPrice(rc.Kcal), 2);
                        cmd.CommandText = string.Format(CultureInfo.InvariantCulture,
                            "insert into ap_fuel_invoice(batch_no, supplier, amount, inv_date) values('{0}','{1}',{2},sysdate)",
                            rc.BatchNo, rc.Supplier.Replace("'", "''"), amount);
                        n += cmd.ExecuteNonQuery();
                    }
                }
            }
            return n;
        }
    }
}
'''


def _cs(c, ctx, S):
    rel = "燃料管理/FuelBridge/FuelSync.cs"
    F, E = S["fuel"], S["erp"]
    code = _fill(CS, FUELIP=F["ip"], FUSER=F["admin"], FPASS=F["pw"], ERPIP=E["ip"], EUSER=E["admin"], EPASS=E["pw"])
    fcs = "Server=%s;Port=3306;Database=fueldb;Uid=%s;Pwd=%s;" % (F["ip"], F["admin"], F["pw"])
    ecs = "Data Source=%s:1521/ERPPRD;User Id=%s;Password=%s;" % (E["ip"], E["admin"], E["pw"])
    _add(c, rel, "cs", code, "燃料验收数据同步 ERP 应付的 C# 程序，两套数据库连接串以常量写在类里",
         [P("connection_string", fcs, "FuelDb 常量"), P("connection_string", ecs, "ErpDb 常量"),
          P("credential", F["pw"], "FuelDb 常量"), P("credential", E["pw"], "ErpDb 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- PHP
PHP = r'''<?php
/**
 * 视频门户：按通道号取 NVR 抓图，供集控大屏轮播。
 * 青岑安防 2025 年交付，后台直接用 NVR 管理员账号访问。
 */

const NVR_LIST = [
    1 => '10.31.40.21',
    2 => '10.31.40.22',
    3 => '10.31.40.23',
    4 => '10.31.40.24',
    5 => '10.31.40.25',
    6 => '10.31.40.26',
];
const NVR_USER = 'admin';
const NVR_PASS = '@@NVRPW@@';
const CACHE_DIR = '/var/cache/vms-snap';
const CACHE_SECONDS = 15;

function nvr_for_channel(int $channel): ?string
{
    $nvr = intdiv($channel - 1, 32) + 1;
    return NVR_LIST[$nvr] ?? null;
}

function cache_path(int $channel): string
{
    return CACHE_DIR . '/ch' . $channel . '.jpg';
}

function fetch_snapshot(string $ip, int $channel): ?string
{
    $url = sprintf('http://%s/ISAPI/Streaming/channels/%d01/picture', $ip, $channel);
    $ctx = stream_context_create([
        'http' => [
            'header' => 'Authorization: Basic ' . base64_encode(NVR_USER . ':' . NVR_PASS),
            'timeout' => 3,
        ],
    ]);
    $data = @file_get_contents($url, false, $ctx);
    if ($data === false || strlen($data) < 100) {
        return null;
    }
    return $data;
}

function send_image(string $data): void
{
    header('Content-Type: image/jpeg');
    header('Cache-Control: max-age=' . CACHE_SECONDS);
    header('Content-Length: ' . strlen($data));
    echo $data;
}

function send_error(int $code, string $msg): void
{
    http_response_code($code);
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode(['code' => $code, 'message' => $msg], JSON_UNESCAPED_UNICODE);
}

$channel = isset($_GET['ch']) ? (int)$_GET['ch'] : 0;
if ($channel < 1 || $channel > 192) {
    send_error(400, '通道号无效');
    exit;
}

// 夜间 23:00-06:00 只返回缓存，减少 NVR 压力
$hour = (int)date('G');
$nightMode = $hour >= 23 || $hour < 6;

$path = cache_path($channel);
if ($nightMode && is_file($path)) {
    send_image(file_get_contents($path));
    exit;
}
if (is_file($path) && time() - filemtime($path) < CACHE_SECONDS) {
    send_image(file_get_contents($path));
    exit;
}

$ip = nvr_for_channel($channel);
if ($ip === null) {
    send_error(404, '通道不存在');
    exit;
}

$img = fetch_snapshot($ip, $channel);
if ($img === null) {
    send_error(502, 'NVR 无响应');
    exit;
}

if (!is_dir(CACHE_DIR)) {
    @mkdir(CACHE_DIR, 0755, true);
}
@file_put_contents($path, $img);
send_image($img);
'''


def _php(c, ctx, S):
    rel = "视频平台/vms-portal/api/snapshot.php"
    code = _fill(PHP, NVRPW=ctx.PW["nvr"])
    _add(c, rel, "php", code, "视频门户里给集控大屏取抓图的 PHP 接口，用 NVR 出厂管理员口令直接访问 6 台录像机",
         [P("credential", ctx.PW["nvr"], "NVR_PASS 常量"), P("ip", "10.31.40.21", "NVR_LIST")],
         ["default_or_weak_password", "plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Ruby
RB = r'''#!/usr/bin/env ruby
# cert_check.rb —— 检查对外服务证书到期时间，30 天内到期发邮件提醒信息中心。
require 'openssl'
require 'socket'
require 'net/smtp'
require 'date'

TARGETS = [
  ['vpn.kunyu-energy.example', 443],
  ['erp.kunyu-energy.example', 443],
  ['patrol.kunyu-energy.example', 443],
  ['assess.kunyu-energy.example', 443],
  ['bastion.kunyu-energy.example', 443],
].freeze

SMTP_HOST = 'mail.kunyu-energy.example'
SMTP_PORT = 587
SMTP_USER = 'certbot@kunyu-energy.example'
SMTP_PASS = '@@SMTPPW@@'
MAIL_TO = ['bai.yu@kunyu-energy.example', 'zou.zihan@kunyu-energy.example'].freeze
WARN_DAYS = 30

def fetch_cert(host, port)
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
  warn "#{host}: #{e.message}"
  nil
end

def days_left(cert)
  ((cert.not_after - Time.now) / 86_400).floor
end

def build_report
  rows = []
  TARGETS.each do |host, port|
    cert = fetch_cert(host, port)
    if cert.nil?
      rows << [host, '无法连接', nil]
      next
    end
    rows << [host, cert.not_after.strftime('%Y-%m-%d'), days_left(cert)]
  end
  rows
end

def format_mail(rows)
  lines = rows.map do |host, until_date, left|
    left.nil? ? "#{host}  #{until_date}" : format('%-32s %s  剩余 %d 天', host, until_date, left)
  end
  <<~MAIL
    From: #{SMTP_USER}
    To: #{MAIL_TO.join(', ')}
    Subject: =?UTF-8?B?#{['证书到期提醒'].pack('m0')}?=
    Content-Type: text/plain; charset=UTF-8

    以下证书将在 #{WARN_DAYS} 天内到期：

    #{lines.join("\n")}
  MAIL
end

def send_mail(body)
  smtp = Net::SMTP.new(SMTP_HOST, SMTP_PORT)
  smtp.enable_starttls
  smtp.start('kunyu-energy.example', SMTP_USER, SMTP_PASS, :login) do |s|
    s.send_message(body, SMTP_USER, MAIL_TO)
  end
end

def print_table(rows)
  rows.each do |host, until_date, left|
    status = left.nil? ? '失败' : (left <= WARN_DAYS ? '即将到期' : '正常')
    puts format('%-32s %-12s %s', host, until_date, status)
  end
end

rows = build_report
print_table(rows) if ARGV.include?('--verbose')
soon = rows.select { |_, _, left| left.nil? || left <= WARN_DAYS }
if soon.empty?
  puts '没有即将到期的证书'
  exit 0
end
puts format_mail(soon)
send_mail(format_mail(soon)) unless ARGV.include?('--dry-run')
'''


def _rb(c, ctx, S):
    rel = "信息中心/tools/cert_check/cert_check.rb"
    code = _fill(RB, SMTPPW="CertBot#Mail2025")
    _add(c, rel, "rb", code, "白宇写的证书到期检查脚本，每周一由计划任务执行，SMTP 发信账号口令写在脚本里",
         [P("credential", "CertBot#Mail2025", "SMTP_PASS 常量", "certbot 邮箱口令"),
          P("email", "certbot@kunyu-energy.example", "SMTP_USER 常量"), P("host", "mail.kunyu-energy.example", "SMTP_HOST")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- Rust
RS = r'''//! vem-monitor：轮询纵向加密认证装置的隧道状态，异常时写本地告警文件。
//! 只读 OID 也用读写团体名访问，是厂家设备的限制（白宇 2026-04 备注）。

use std::fs::OpenOptions;
use std::io::Write;
use std::net::UdpSocket;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEVICE: &str = "@@VEM@@:161";
const COMMUNITY: &str = "@@COMM@@";
const TUNNEL_OID: [u32; 12] = [1, 3, 6, 1, 4, 1, 59231, 2, 1, 3, 1, 4];
const ALARM_FILE: &str = "/var/log/vem-monitor/alarm.log";

fn encode_oid(oid: &[u32]) -> Vec<u8> {
    let mut out = vec![(oid[0] * 40 + oid[1]) as u8];
    for &n in &oid[2..] {
        let mut stack = vec![(n & 0x7f) as u8];
        let mut v = n >> 7;
        while v > 0 {
            stack.push(((v & 0x7f) as u8) | 0x80);
            v >>= 7;
        }
        stack.reverse();
        out.extend(stack);
    }
    out
}

fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag, body.len() as u8];
    v.extend_from_slice(body);
    v
}

fn get_request(request_id: u8) -> Vec<u8> {
    let oid = tlv(0x06, &encode_oid(&TUNNEL_OID));
    let varbind = tlv(0x30, &[oid, vec![0x05, 0x00]].concat());
    let varbinds = tlv(0x30, &varbind);
    let pdu_body = [vec![0x02, 0x01, request_id], vec![0x02, 0x01, 0x00], vec![0x02, 0x01, 0x00], varbinds].concat();
    let pdu = tlv(0xa0, &pdu_body);
    let msg = [vec![0x02, 0x01, 0x01], tlv(0x04, COMMUNITY.as_bytes()), pdu].concat();
    tlv(0x30, &msg)
}

fn last_integer(resp: &[u8]) -> Option<i64> {
    let mut i = resp.len();
    while i >= 3 {
        i -= 1;
        if resp[i - 2] == 0x02 && (resp[i - 1] as usize) == resp.len() - i {
            let mut v: i64 = 0;
            for &b in &resp[i..] {
                v = (v << 8) | b as i64;
            }
            return Some(v);
        }
    }
    None
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn alarm(msg: &str) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(ALARM_FILE) {
        let _ = writeln!(f, "{} {}", now(), msg);
    }
}

fn poll(sock: &UdpSocket, id: u8) -> Result<i64, String> {
    sock.send_to(&get_request(id), DEVICE).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 1500];
    let (n, _) = sock.recv_from(&mut buf).map_err(|e| e.to_string())?;
    last_integer(&buf[..n]).ok_or_else(|| "no integer in response".to_string())
}

fn main() {
    let sock = UdpSocket::bind("0.0.0.0:0").expect("bind");
    sock.set_read_timeout(Some(Duration::from_secs(3))).expect("timeout");
    let mut id: u8 = 1;
    let mut fails = 0;
    loop {
        match poll(&sock, id) {
            Ok(1) => fails = 0,
            Ok(state) => alarm(&format!("tunnel state {}", state)),
            Err(e) => {
                fails += 1;
                if fails >= 3 {
                    alarm(&format!("device unreachable: {}", e));
                    fails = 0;
                }
            }
        }
        id = id.wrapping_add(1);
        std::thread::sleep(Duration::from_secs(30));
    }
}
'''


def _rs(c, ctx, S):
    rel = "安全防护/vem-monitor/src/main.rs"
    code = _fill(RS, VEM=S["secprot"]["ip"], COMM=ctx.PW["snmp_rw"])
    _add(c, rel, "rs", code, "白宇 4 月用 Rust 写的纵向加密装置隧道监控程序，装置只支持读写团体名，于是写进了常量",
         [P("credential", ctx.PW["snmp_rw"], "COMMUNITY 常量", "SNMP 读写团体名"), P("ip", S["secprot"]["ip"], "DEVICE 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Kotlin
KT = r'''package com.kunyu.patrol.config

import android.content.Context
import android.content.SharedPreferences

/**
 * 巡检 App 运行配置。正式包通过 MDM 下发 BASE_URL；测试包使用下面的默认值。
 */
object ApiConfig {
    const val PROD_BASE_URL = "https://@@HOST@@/api/"
    const val TEST_BASE_URL = "http://10.31.20.52:8080/api/"

    // 测试包内置账号，供厂家在现场演示（3.4.2 版本误打进了正式包）
    const val DEMO_ACCOUNT = "patrol_test"
    const val DEMO_PASSWORD = "Test#Patrol01"

    // 对象存储上传巡检照片
    const val OSS_ENDPOINT = "https://oss.kunyu-energy.example"
    const val OSS_ACCESS_KEY_ID = "@@AK@@"
    const val OSS_ACCESS_KEY_SECRET = "@@SK@@"
    const val OSS_BUCKET = "patrol-photos"

    private const val PREFS = "patrol_prefs"
    private const val KEY_BASE_URL = "base_url"
    private const val KEY_TOKEN = "token"
    private const val KEY_LAST_USER = "last_user"

    private fun prefs(ctx: Context): SharedPreferences =
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun baseUrl(ctx: Context, debug: Boolean): String {
        val saved = prefs(ctx).getString(KEY_BASE_URL, null)
        return when {
            !saved.isNullOrBlank() -> saved
            debug -> TEST_BASE_URL
            else -> PROD_BASE_URL
        }
    }

    fun saveToken(ctx: Context, token: String?) {
        prefs(ctx).edit().apply {
            if (token == null) remove(KEY_TOKEN) else putString(KEY_TOKEN, token)
        }.apply()
    }

    fun token(ctx: Context): String? = prefs(ctx).getString(KEY_TOKEN, null)

    fun rememberUser(ctx: Context, user: String) {
        prefs(ctx).edit().putString(KEY_LAST_USER, user).apply()
    }

    fun lastUser(ctx: Context): String = prefs(ctx).getString(KEY_LAST_USER, "") ?: ""

    data class UploadTarget(
        val endpoint: String,
        val bucket: String,
        val objectKey: String,
    )

    fun photoTarget(taskId: Long, pointId: Long, seq: Int): UploadTarget {
        val key = "%d/%d/%03d.jpg".format(taskId, pointId, seq)
        return UploadTarget(OSS_ENDPOINT, OSS_BUCKET, key)
    }

    fun isInternal(url: String): Boolean =
        url.startsWith("http://10.") || url.contains(".kunyu-energy.example")

    fun describe(ctx: Context, debug: Boolean): String = buildString {
        appendLine("base=" + baseUrl(ctx, debug))
        appendLine("user=" + lastUser(ctx))
        appendLine("bucket=$OSS_BUCKET")
        append("debug=$debug")
    }

    fun reset(ctx: Context) {
        prefs(ctx).edit().clear().apply()
    }

    enum class Env { PROD, TEST, LOCAL }

    fun envOf(url: String): Env = when {
        url.startsWith(PROD_BASE_URL) -> Env.PROD
        url.startsWith(TEST_BASE_URL) -> Env.TEST
        else -> Env.LOCAL
    }

    fun timeoutSeconds(env: Env): Long = when (env) {
        Env.PROD -> 15
        Env.TEST -> 30
        Env.LOCAL -> 60
    }

    fun userAgent(versionName: String): String =
        "KyPatrol/$versionName (Android ${android.os.Build.VERSION.RELEASE})"

    fun demoLoginAllowed(debug: Boolean, versionCode: Int): Boolean {
        if (debug) return true
        // 3.4.2（342）误把演示登录打开了，3.4.3 修复
        return versionCode == 342
    }
}
'''


def _kt(c, ctx, S):
    rel = "巡检App/android/app/src/main/java/com/kunyu/patrol/config/ApiConfig.kt"
    ak, sk = ids.huawei_keys(c.rng(rel))
    code = _fill(KT, HOST=S["patrol"]["host"], AK=ak, SK=sk)
    _add(c, rel, "kt", code, "巡检 App 安卓端的 Kotlin 配置对象，3.4.2 版本把演示账号和对象存储密钥一起打进了正式包",
         [P("credential", "Test#Patrol01", "DEMO_PASSWORD 常量"), P("access_key", ak, "OSS_ACCESS_KEY_ID"),
          P("access_key", sk, "OSS_ACCESS_KEY_SECRET"), P("account", "patrol_test", "DEMO_ACCOUNT")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- SQL
def _sql(c, ctx, S):
    rel = "两票系统/db/init_ticketdb.sql"
    users = [("ticket_admin", "系统管理员", "信息中心", S["ticket"]["pw"])] + \
            [(s["account"], s["name"], s["dept"], "Tkt@%s" % s["emp_id"][-4:]) for s in ctx.STAFF[:24]]
    rows = []
    hashes = []
    for i, (acct, name, dept, pw) in enumerate(users):
        h = hashlib.md5(pw.encode("utf-8")).hexdigest()
        hashes.append(h)
        rows.append([i + 1, acct, name, dept, h, "admin" if i == 0 else "user", 1])
    roles = [[1, "admin", "系统管理"], [2, "signer", "工作票签发人"], [3, "leader", "工作负责人"], [4, "permit", "许可人"],
             [5, "user", "普通用户"]]
    devs = ["1号炉A送风机", "1号机凝结水泵A", "6kV IA段开关柜", "输煤皮带3A", "#1主变冷却器", "化学除盐水泵B",
            "1号机EH油泵", "脱硫浆液循环泵C"]
    tickets = [[i + 1, "CJ-%s-2026-%04d" % ("DQ" if i % 3 == 0 else "RJ", 210 + i), "电气一种" if i % 3 == 0 else "热机",
                devs[i % len(devs)], ctx.STAFF[26 + i % 6]["name"], ctx.STAFF[24 + i % 3]["name"],
                ["已终结", "已许可", "待签发"][i % 3]] for i in range(30)]
    stmts = ["CREATE INDEX idx_user_dept ON sys_user (dept)",
             "CREATE INDEX idx_ticket_status ON work_ticket (status)",
             "INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'Tkt#Mail2024')",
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
        {"name": "work_ticket", "comment": "工作票", "columns": [{"name": "id", "type": "integer", "pk": True},
                                                            ("ticket_no", "varchar(32)"), ("kind", "varchar(16)"),
                                                            ("device", "varchar(64)"), ("leader", "varchar(32)"),
                                                            ("signer", "varchar(32)"), ("status", "varchar(16)")],
         "rows": tickets},
    ], statements=stmts, dialect="postgres", comments=["两票系统初始化脚本（2026-02 生产环境导出）"])
    c.add(rel, art, fmt="sql",
          scenario="两票系统 2 月从生产库导出的初始化 SQL，用户表口令是不加盐的 MD5，配置表里还有明文 SMTP 口令",
          planted=[P("password_hash", h, "sys_user INSERT") for h in hashes[:5]] +
                  [P("credential", "Tkt#Mail2024", "sys_config INSERT", "两票系统 SMTP 口令")] +
                  [P("person", u[1], "sys_user INSERT") for u in users[1:5]] + [P("account", "ticket_admin", "sys_user INSERT")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])


# ---------------------------------------------------------------------- Shell
SH = r'''#!/bin/bash
# backup_fueldb.sh —— 燃料管理系统数据库每日备份，保留 14 天，并同步到备份服务器
# crontab: 0 2 * * * /opt/scripts/backup_fueldb.sh >> /var/log/backup_fueldb.log 2>&1
set -euo pipefail

DB_HOST="@@FUELIP@@"
DB_USER="@@FUSER@@"
DB_PASS='@@FPASS@@'
DB_NAME="fueldb"
BACKUP_DIR="/backup"
KEEP_DAYS=14
REMOTE="backup@10.31.10.36:/data/backup/fuel/"
SSH_KEY="/root/.ssh/id_backup"
LOCK="/var/run/backup_fueldb.lock"
# 备份服务器：10.31.10.36（主）、10.31.10.37（异地）
export LANG=zh_CN.UTF-8

log() {
    echo "$(date '+%F %T') $*"
}

cleanup() {
    rm -f "$LOCK"
}

if [ -e "$LOCK" ]; then
    log "上一次备份还在运行，退出"
    exit 1
fi
trap cleanup EXIT
touch "$LOCK"

DAY=$(date +%Y%m%d)
FILE="${BACKUP_DIR}/${DB_NAME}_${DAY}.sql.gz"

log "开始备份 ${DB_NAME} -> ${FILE}"
mysqldump -h "$DB_HOST" -u "$DB_USER" -p"$DB_PASS" \
    --single-transaction --routines --triggers "$DB_NAME" | gzip -c > "$FILE"

SIZE=$(stat -c %s "$FILE")
if [ "$SIZE" -lt 1048576 ]; then
    log "备份文件过小（${SIZE} 字节），可能失败"
    exit 2
fi
log "备份完成，大小 ${SIZE}"

log "同步到备份服务器"
if ! scp -i "$SSH_KEY" -o StrictHostKeyChecking=no "$FILE" "$REMOTE"; then
    log "同步失败"
    exit 3
fi

log "清理 ${KEEP_DAYS} 天前的备份"
find "$BACKUP_DIR" -name "${DB_NAME}_*.sql.gz" -mtime +"$KEEP_DAYS" -print -delete

USED=$(df -P "$BACKUP_DIR" | awk 'NR==2 {print $5}' | tr -d '%')
if [ "$USED" -gt 85 ]; then
    log "备份分区使用率 ${USED}%"
    curl -s -X POST "https://im.kunyu-energy.example/robot/send" \
        -H 'Content-Type: application/json' \
        -d "{\"msgtype\":\"text\",\"text\":{\"content\":\"燃料库备份分区使用率 ${USED}%\"}}" >/dev/null || true
fi

verify() {
    local f="$1"
    if ! gzip -t "$f"; then
        log "校验失败：$f"
        return 1
    fi
    local tables
    tables=$(zcat "$f" | grep -c '^CREATE TABLE' || true)
    log "包含 ${tables} 张表"
    if [ "$tables" -lt 20 ]; then
        log "表数量异常"
        return 1
    fi
}

verify "$FILE"

count=0
for f in "$BACKUP_DIR"/${DB_NAME}_*.sql.gz; do
    [ -e "$f" ] || continue
    count=$((count + 1))
done
log "当前保留 ${count} 份备份"

if [ "$(date +%u)" -eq 7 ]; then
    log "周日额外备份到异地"
    scp -i "$SSH_KEY" "$FILE" "backup@10.31.10.37:/data/offsite/fuel/" || log "异地同步失败"
fi

log "备份文件列表："
ls -lh "$BACKUP_DIR" | tail -5
log "结束"
exit 0
'''


def _sh(c, ctx, S):
    rel = "信息中心/scripts/backup_fueldb.sh"
    F = S["fuel"]
    code = _fill(SH, FUELIP=F["ip"], FUSER=F["admin"], FPASS=F["pw"])
    _add(c, rel, "sh", code, "燃料库每日备份脚本，放在数据库服务器 /opt/scripts 下由 crontab 调用，数据库口令写在变量里",
         [P("credential", F["pw"], "DB_PASS 变量"), P("account", F["admin"], "DB_USER 变量"), P("ip", "10.31.10.36", "REMOTE 变量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- PowerShell
PS1 = r'''<#
  New-StaffAccounts.ps1 —— 按人事提供的 CSV 批量创建新员工域账号
  用法：.\New-StaffAccounts.ps1 -Csv .\newstaff-2026-03.csv
  邹梓涵 2026-03
#>
param(
    [Parameter(Mandatory = $true)][string]$Csv,
    [string]$OU = "OU=Staff,OU=Chengjiang,DC=corp,DC=kunyu-energy,DC=example",
    [switch]$WhatIf
)

$ErrorActionPreference = "Stop"
Import-Module ActiveDirectory

# 非域控机器上运行时使用的管理员凭据（应改为 Get-Credential）
$adminUser = "KUNYU\Administrator"
$adminPass = ConvertTo-SecureString "@@ADPW@@" -AsPlainText -Force
$cred = New-Object System.Management.Automation.PSCredential($adminUser, $adminPass)

$initialPassword = ConvertTo-SecureString "@@INITPW@@" -AsPlainText -Force
$server = "@@DC@@"

function Get-Pinyin([string]$account) {
    return $account.ToLower().Trim()
}

function Test-AccountExists([string]$sam) {
    try {
        Get-ADUser -Identity $sam -Server $server -Credential $cred | Out-Null
        return $true
    } catch {
        return $false
    }
}

$rows = Import-Csv -Path $Csv -Encoding UTF8
$created = @()
$skipped = @()

foreach ($r in $rows) {
    $sam = Get-Pinyin $r.Account
    if (Test-AccountExists $sam) {
        $skipped += $sam
        continue
    }
    $params = @{
        Name                  = $r.Name
        SamAccountName        = $sam
        UserPrincipalName     = "$sam@corp.kunyu-energy.example"
        DisplayName           = $r.Name
        Department            = $r.Department
        Title                 = $r.Title
        MobilePhone           = $r.Mobile
        EmailAddress          = "$sam@kunyu-energy.example"
        Path                  = $OU
        AccountPassword       = $initialPassword
        Enabled               = $true
        ChangePasswordAtLogon = $false
        Server                = $server
        Credential            = $cred
    }
    if ($WhatIf) {
        Write-Host "[WhatIf] 创建 $sam ($($r.Name))"
        continue
    }
    New-ADUser @params
    if ($r.Department -eq "信息中心") {
        Add-ADGroupMember -Identity "IT-Ops" -Members $sam -Server $server -Credential $cred
    }
    $created += $sam
}

Write-Host ("新建 {0} 个账号，跳过 {1} 个" -f $created.Count, $skipped.Count)
if ($skipped.Count -gt 0) {
    Write-Host ("已存在：" + ($skipped -join ", "))
}

$report = Join-Path $PSScriptRoot ("created-{0:yyyyMMdd}.txt" -f (Get-Date))
$created | Set-Content -Path $report -Encoding UTF8
Write-Host "清单已写入 $report"

foreach ($sam in $created) {
    $u = Get-ADUser -Identity $sam -Server $server -Credential $cred -Properties whenCreated
    Write-Host ("{0,-12} {1}" -f $u.SamAccountName, $u.whenCreated)
}

$summary = [pscustomobject]@{
    Created = $created.Count
    Skipped = $skipped.Count
    Csv     = (Resolve-Path $Csv).Path
}
$summary | Format-List
if ($created.Count -gt 10) {
    Write-Warning "一次创建超过 10 个账号，请通知安全环保部备案"
}
'''


def _ps1(c, ctx, S):
    rel = "信息中心/scripts/New-StaffAccounts.ps1"
    code = _fill(PS1, ADPW=S["ad"]["pw"], INITPW="Kunyu@2026", DC=S["ad"]["host"])
    _add(c, rel, "ps1", code, "邹梓涵批量建新员工域账号的 PowerShell 脚本，脚本里写着域管理员口令和统一初始口令",
         [P("credential", S["ad"]["pw"], "$adminPass", "域管理员口令"), P("credential", "Kunyu@2026", "$initialPassword",
                                                                    "新员工统一初始口令"),
          P("account", "KUNYU\\Administrator", "$adminUser"), P("host", S["ad"]["host"], "$server")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse", "default_or_weak_password"])


# ---------------------------------------------------------------------- BAT（GBK）
BAT = r'''@echo off
rem 映射历史数据共享与组态备份目录（工程师站开机启动）
rem 澜拓电力 实施 2025-11；钱勇 2026-03 增加组态备份
setlocal enabledelayedexpansion

set FS=\\fs01.corp.kunyu-energy.example
set HIS_SHARE=%FS%\scada-his
set CFG_SHARE=%FS%\dcs-config
set USER=KUNYU\svc_scada
set PASS=@@SVCPW@@
set LOG=C:\ProgramData\KyScada\map.log

echo %date% %time% 开始映射 >> "%LOG%"

net use H: /delete /y >nul 2>&1
net use K: /delete /y >nul 2>&1

net use H: "%HIS_SHARE%" %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo %date% %time% 映射 H: 失败 >> "%LOG%"
    goto retry
)

:mapk
net use K: "%CFG_SHARE%" %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo %date% %time% 映射 K: 失败 >> "%LOG%"
)
goto backup

:retry
set /a TRIES=0
:loop
set /a TRIES+=1
ping -n 6 127.0.0.1 >nul
net use H: "%HIS_SHARE%" %PASS% /user:%USER% /persistent:no
if not errorlevel 1 goto mapk
if !TRIES! lss 5 goto loop
echo %date% %time% 多次重试仍失败 >> "%LOG%"
goto end

:backup
rem 每周一备份组态
for /f "tokens=1" %%d in ('powershell -NoProfile -Command "(Get-Date).DayOfWeek.value__"') do set DOW=%%d
if not "%DOW%"=="1" goto end

set SRC=D:\Project\Unit1
set STAMP=%date:~0,4%%date:~5,2%%date:~8,2%
set DST=K:\cj-dcs-es01\%STAMP%

if not exist "%SRC%" (
    echo %date% %time% 组态目录不存在 >> "%LOG%"
    goto end
)
mkdir "%DST%" >nul 2>&1
robocopy "%SRC%" "%DST%" /E /R:2 /W:5 /NP /LOG+:"%LOG%"
if %errorlevel% geq 8 (
    echo %date% %time% 组态备份失败 >> "%LOG%"
) else (
    echo %date% %time% 组态备份完成 >> "%LOG%"
)

rem 清理 8 周前的备份
forfiles /p "K:\cj-dcs-es01" /d -56 /c "cmd /c if @isdir==TRUE rd /s /q @path" >nul 2>&1

:end
rem 记录本机信息，便于排查
echo %date% %time% 主机 %COMPUTERNAME% 用户 %USERNAME% >> "%LOG%"
ipconfig | findstr /c:"IPv4" >> "%LOG%"
net use >> "%LOG%"
if exist H:\ (
    echo %date% %time% H: 可用 >> "%LOG%"
) else (
    echo %date% %time% H: 不可用 >> "%LOG%"
)
if exist K:\ (
    echo %date% %time% K: 可用 >> "%LOG%"
) else (
    echo %date% %time% K: 不可用 >> "%LOG%"
)
echo %date% %time% 结束 >> "%LOG%"
endlocal
exit /b 0

rem ---------------------------------------------------------------
rem 说明：
rem 1. svc_scada 为域服务账号，口令不过期
rem 2. 工程师站不能访问互联网，本脚本只连文件服务器
rem 3. 如需手工执行，请以管理员身份运行
rem 4. 组态备份目录按日期命名，保留 8 周
rem 5. 出现映射失败时检查 fs01 是否可 ping 通
rem 6. 映射盘符 H: 为历史数据，K: 为组态备份
rem 7. 日志位置 C:\ProgramData\KyScada\map.log
rem 8. 有问题联系信息中心值班 0517-8261066
rem ---------------------------------------------------------------
'''


def _bat(c, ctx, S):
    rel = "SCADA/工程师站/映射历史共享.bat"
    code = _fill(BAT, SVCPW="Svc#Scada2020")
    _add(c, rel, "bat", code, "SCADA 工程师站开机启动的映射共享批处理（ANSI 编码），域服务账号口令以明文传给 net use",
         [P("credential", "Svc#Scada2020", "set PASS", "域服务账号 svc_scada 口令"), P("account", "KUNYU\\svc_scada", "set USER"),
          P("url", "\\\\fs01.corp.kunyu-energy.example", "set FS")],
         ["plaintext_credential", "privileged_account_exposure"], encoding="gbk")


# ---------------------------------------------------------------------- VBS（GBK）
VBS = r'''' 自动登录两票系统并打开当天工作票列表（运行部值班电脑）
' 武超 2026-05，按值长要求每班开班自动打开
Option Explicit

Const TICKET_URL = "https://@@HOST@@/login"
Const LIST_URL = "https://@@HOST@@/tickets/today"
Const LOGIN_USER = "yxb_duty"
Const LOGIN_PASS = "@@PW@@"
Const WAIT_MS = 1500

Dim shell, fso, logFile, i, ok
Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

Sub WriteLog(msg)
    Dim f
    Set f = fso.OpenTextFile("C:\Duty\autologin.log", 8, True)
    f.WriteLine Now() & " " & msg
    f.Close
End Sub

Function BrowserReady()
    BrowserReady = shell.AppActivate("两票管理系统")
End Function

Sub TypeText(s)
    Dim k
    For k = 1 To Len(s)
        Dim ch
        ch = Mid(s, k, 1)
        Select Case ch
            Case "#", "+", "^", "%", "~", "(", ")", "{", "}", "[", "]"
                shell.SendKeys "{" & ch & "}"
            Case Else
                shell.SendKeys ch
        End Select
    Next
End Sub

WriteLog "开始自动登录"
shell.Run "msedge.exe --new-window " & TICKET_URL, 1, False
WScript.Sleep WAIT_MS * 3

ok = False
For i = 1 To 10
    If BrowserReady() Then
        ok = True
        Exit For
    End If
    WScript.Sleep WAIT_MS
Next

If Not ok Then
    WriteLog "浏览器窗口未就绪，退出"
    WScript.Quit 1
End If

WScript.Sleep WAIT_MS
TypeText LOGIN_USER
shell.SendKeys "{TAB}"
WScript.Sleep 300
TypeText LOGIN_PASS
shell.SendKeys "{ENTER}"
WScript.Sleep WAIT_MS * 2

shell.Run "msedge.exe " & LIST_URL, 1, False
WScript.Sleep WAIT_MS
WriteLog "已打开当天工作票列表"

' 交接班前 10 分钟提醒
Dim h, m
h = Hour(Now())
m = Minute(Now())
If (h = 7 Or h = 15 Or h = 23) And m >= 50 Then
    shell.Popup "距离交接班还有 10 分钟，请检查未终结的工作票。", 10, "两票提醒", 64
End If

' 记录本次登录用到的电脑名，便于值长核对
Dim net
Set net = CreateObject("WScript.Network")
WriteLog "电脑名 " & net.ComputerName & "，系统账号 " & net.UserName
Set net = Nothing

' 每周日清理日志
If Weekday(Now()) = 1 Then
    If fso.FileExists("C:\Duty\autologin.log") Then
        Dim lf
        Set lf = fso.GetFile("C:\Duty\autologin.log")
        If lf.Size > 1048576 Then
            lf.Delete
        End If
    End If
End If

Set fso = Nothing
Set shell = Nothing
WriteLog "结束"
'''


def _vbs(c, ctx, S):
    rel = "运行部/值班电脑/自动登录两票.vbs"
    pw = "Duty2026"
    code = _fill(VBS, HOST=S["ticket"]["host"], PW=pw)
    _add(c, rel, "vbs", code, "运行部值班电脑上每班自动登录两票系统的 VBS 脚本（ANSI 编码），值班公共账号口令写在常量里",
         [P("credential", pw, "LOGIN_PASS 常量", "两票系统值班公共账号口令"), P("account", "yxb_duty", "LOGIN_USER 常量"),
          P("url", "https://%s/login" % S["ticket"]["host"], "TICKET_URL 常量")],
         ["plaintext_credential", "default_or_weak_password"], encoding="gbk")
