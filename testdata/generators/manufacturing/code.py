"""源代码与脚本：16 种语言各一份，都是本单位自研或集成商交付的程序。

代码正文里的 @@名字@@ 由 _fill() 按画像替换，避免和各语言自身的花括号、百分号冲突。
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


# ---------------------------------------------------------------------------------------------- Java
JAVA = r'''package com.hengjun.mes.torque;

import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.SQLException;
import java.time.Instant;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.TimeUnit;
import java.util.logging.Logger;

/**
 * 扭矩数据补传：OPC UA 网关推送的拧紧结果先进内存队列，再批量写入 MES 库。
 * 切换期间配置中心不可用，临时用下面的兜底连接参数。
 */
public class TorqueUploader implements Runnable {

    private static final Logger LOG = Logger.getLogger(TorqueUploader.class.getName());

    // 兜底参数（朔方软件 2026-09 切换期加入，配置中心恢复后应删除）
    private static final String FALLBACK_URL = "@@JDBC@@";
    private static final String FALLBACK_USER = "@@USER@@";
    private static final String FALLBACK_PASSWORD = "@@PASS@@";

    private static final int BATCH = 200;
    private static final String SQL =
        "insert into wip_torque_log(serial_no, station, bolt_no, torque_nm, angle_deg, result, ts) "
        + "values (?, ?, ?, ?, ?, ?, ?)";

    private final BlockingQueue<TorqueRecord> queue = new ArrayBlockingQueue<>(20000);
    private volatile boolean running = true;

    public static final class TorqueRecord {
        final String serialNo;
        final String station;
        final int boltNo;
        final double torque;
        final double angle;
        final boolean ok;
        final Instant ts;

        public TorqueRecord(String serialNo, String station, int boltNo, double torque, double angle,
                            boolean ok, Instant ts) {
            this.serialNo = serialNo;
            this.station = station;
            this.boltNo = boltNo;
            this.torque = torque;
            this.angle = angle;
            this.ok = ok;
            this.ts = ts;
        }
    }

    public boolean offer(TorqueRecord r) {
        return queue.offer(r);
    }

    public int backlog() {
        return queue.size();
    }

    public void stop() {
        running = false;
    }

    private Connection open() throws SQLException {
        String url = System.getProperty("mes.db.url", FALLBACK_URL);
        String user = System.getProperty("mes.db.user", FALLBACK_USER);
        String pass = System.getProperty("mes.db.password", FALLBACK_PASSWORD);
        return DriverManager.getConnection(url, user, pass);
    }

    @Override
    public void run() {
        List<TorqueRecord> buf = new ArrayList<>(BATCH);
        while (running || !queue.isEmpty()) {
            try {
                TorqueRecord r = queue.poll(2, TimeUnit.SECONDS);
                if (r != null) {
                    buf.add(r);
                    queue.drainTo(buf, BATCH - buf.size());
                }
                if (!buf.isEmpty()) {
                    flush(buf);
                    buf.clear();
                }
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return;
            } catch (SQLException e) {
                LOG.warning("写入失败，" + buf.size() + " 条退回队列：" + e.getMessage());
                for (TorqueRecord r : buf) {
                    queue.offer(r);
                }
                buf.clear();
                sleepQuietly(5000);
            }
        }
    }

    private void flush(List<TorqueRecord> buf) throws SQLException {
        try (Connection conn = open(); PreparedStatement ps = conn.prepareStatement(SQL)) {
            conn.setAutoCommit(false);
            for (TorqueRecord r : buf) {
                ps.setString(1, r.serialNo);
                ps.setString(2, r.station);
                ps.setInt(3, r.boltNo);
                ps.setDouble(4, r.torque);
                ps.setDouble(5, r.angle);
                ps.setString(6, r.ok ? "OK" : "NG");
                ps.setObject(7, java.sql.Timestamp.from(r.ts));
                ps.addBatch();
            }
            ps.executeBatch();
            conn.commit();
            LOG.info("补传 " + buf.size() + " 条，队列剩余 " + queue.size());
        }
    }

    private static void sleepQuietly(long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException ignored) {
            Thread.currentThread().interrupt();
        }
    }
}
'''


def _java(c, ctx, S):
    rel = "MES/mes-torque/src/main/java/com/hengjun/mes/torque/TorqueUploader.java"
    jdbc = "jdbc:oracle:thin:@//%s:1521/MESPRD" % S["mes"]["db_ip"]
    code = _fill(JAVA, JDBC=jdbc, USER=S["mes"]["admin"], PASS=S["mes"]["pw"])
    _add(c, rel, "java", code, "MES 扭矩数据补传服务的 Java 源码，朔方软件在切换期加了配置中心失效时的兜底数据库口令",
         [P("credential", S["mes"]["pw"], "FALLBACK_PASSWORD", "MES 数据库 mes_admin 口令"),
          P("connection_string", jdbc, "FALLBACK_URL"), P("account", S["mes"]["admin"], "FALLBACK_USER")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------------------------------- Python
PY = r'''#!/usr/bin/env python3
"""L1 线 OPC UA 节点快照：读取全部工位节点当前值，写成 CSV，给 MES 信号映射核对用。

柏雨桐 2026-04，L1 线 PLC 程序升级后变量地址有偏移，用这个脚本对比升级前后的值。
"""
import argparse
import csv
import datetime as dt
import sys

from opcua import Client, ua  # 网关厂家提供的 python-opcua 1.x

ENDPOINT = "opc.tcp://@@GW@@:4840/hengjun/line"
USERNAME = "@@USER@@"
PASSWORD = "@@PASS@@"
CERT = "/opt/hj-tools/certs/snapshot-client.der"
KEY = "/opt/hj-tools/certs/snapshot-client.pem"

STATIONS = ["ST01", "ST02", "ST03", "ST04", "ST05", "ST06", "ST07", "ST08A"]
SIGNALS = ["CycleTime", "State", "PartCount", "AlarmCode"]


def connect():
    cli = Client(ENDPOINT, timeout=10)
    cli.set_user(USERNAME)
    cli.set_password(PASSWORD)
    cli.set_security_string("Basic256Sha256,SignAndEncrypt,%s,%s" % (CERT, KEY))
    cli.connect()
    return cli


def node_ids(line):
    for st in STATIONS:
        for sig in SIGNALS:
            yield "ns=2;s=%s.%s.PLC.%s" % (line, st, sig)


def read_all(cli, ids_):
    out = []
    for nid in ids_:
        try:
            node = cli.get_node(nid)
            val = node.get_value()
            status = "Good"
        except ua.UaStatusCodeError as e:
            val = ""
            status = str(e)
        out.append((nid, val, status))
    return out


def write_csv(rows, path):
    with open(path, "w", newline="", encoding="utf-8-sig") as f:
        w = csv.writer(f)
        w.writerow(["NodeId", "Value", "Status", "ReadAt"])
        now = dt.datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        for nid, val, status in rows:
            w.writerow([nid, val, status, now])


def compare(old_path, rows):
    old = {}
    with open(old_path, encoding="utf-8-sig") as f:
        for r in csv.DictReader(f):
            old[r["NodeId"]] = r["Value"]
    diff = 0
    for nid, val, _ in rows:
        if nid in old and str(val) != old[nid]:
            print("变化 %-40s %s -> %s" % (nid, old[nid], val))
            diff += 1
    return diff


def summary(rows):
    by_station = {}
    for nid, _val, status in rows:
        st = nid.split(".")[1]
        ok, total = by_station.get(st, (0, 0))
        by_station[st] = (ok + (1 if status == "Good" else 0), total + 1)
    for st in sorted(by_station):
        ok, total = by_station[st]
        print("%-6s %2d/%2d" % (st, ok, total))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--line", default="L1")
    ap.add_argument("--out", default="snapshot.csv")
    ap.add_argument("--compare")
    args = ap.parse_args()
    cli = connect()
    try:
        rows = read_all(cli, list(node_ids(args.line)))
    finally:
        cli.disconnect()
    write_csv(rows, args.out)
    bad = [r for r in rows if r[2] != "Good"]
    print("共 %d 个节点，读取失败 %d 个" % (len(rows), len(bad)))
    summary(rows)
    if args.compare:
        n = compare(args.compare, rows)
        print("与 %s 相比有 %d 个节点变化" % (args.compare, n))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
'''


def _py(c, ctx, S):
    rel = "数采/tools/opcua_snapshot.py"
    code = _fill(PY, GW=S["opcua"]["office_ip"], USER=S["opcua"]["admin"], PASS=S["opcua"]["pw"])
    _add(c, rel, "py", code, "柏雨桐 4 月 L1 线 PLC 升级后写的 OPC UA 节点快照脚本，采集账号口令写在模块常量里",
         [P("credential", S["opcua"]["pw"], "PASSWORD 常量", "OPC UA collector 口令"),
          P("account", S["opcua"]["admin"], "USERNAME 常量"),
          P("url", "opc.tcp://%s:4840/hengjun/line" % S["opcua"]["office_ip"], "ENDPOINT 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------------------------------- TypeScript
TS = r'''// SRM 前端请求封装：统一加令牌、处理 401、上传送货单附件
import axios, { AxiosError, AxiosInstance, AxiosRequestConfig } from 'axios'

export interface ApiResult<T> {
  code: number
  message: string
  data: T
}

// 联调时后端还没做登录，先用服务令牌；上线前要删（符浩然 2026-03）
const SERVICE_TOKEN = '@@TOKEN@@'
const BASE_URL = 'https://@@HOST@@/api/v2'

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
'''


def _ts(c, ctx, S):
    rel = "SRM/srm-web/src/api/request.ts"
    tok = "srm-svc-7f2a91c4e8b05d36a1"
    code = _fill(TS, TOKEN=tok, HOST=S["srm"]["host"])
    _add(c, rel, "ts", code, "SRM 门户前端请求封装：3 月联调供应商图纸通知接口时为绕过登录写死了一个服务令牌，正式版打包后在浏览器源码里就能看到",
         [P("credential", tok, "SERVICE_TOKEN", "SRM 后端服务令牌"),
          P("url", "https://%s/api/v2" % S["srm"]["host"], "BASE_URL")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------------------------------- Vue
VUE = r'''<template>
  <div class="login-page">
    <div class="login-card">
      <img class="logo" src="@/assets/hj-logo.svg" alt="衡钧装备" />
      <h2>衡钧装备供应商协同门户</h2>
      <el-form ref="formRef" :model="form" :rules="rules" label-width="0">
        <el-form-item prop="account">
          <el-input v-model="form.account" placeholder="供应商账号（S 开头）" />
        </el-form-item>
        <el-form-item prop="password">
          <el-input v-model="form.password" type="password" show-password placeholder="口令" />
        </el-form-item>
        <el-form-item>
          <el-checkbox v-model="form.remember">记住账号</el-checkbox>
        </el-form-item>
        <el-button type="primary" :loading="loading" class="submit" @click="onSubmit">登录</el-button>
      </el-form>
      <p class="hint">首次登录请使用采购部发放的初始口令，并按提示修改。</p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { reactive, ref, onMounted } from 'vue'
import { useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import type { FormInstance, FormRules } from 'element-plus'
import { post } from '@/api/request'

const router = useRouter()
const formRef = ref<FormInstance>()
const loading = ref(false)

const form = reactive({
  account: '',
  password: '',
  remember: true
})

const rules: FormRules = {
  account: [{ required: true, message: '请输入供应商账号', trigger: 'blur' }],
  password: [{ required: true, message: '请输入口令', trigger: 'blur' }]
}

// 培训演示用：开发模式下自动填充演示供应商账号（2026-03 供应商培训会）
const DEMO_ACCOUNT = '@@ACCT@@'
const DEMO_PASSWORD = '@@PASS@@'

onMounted(() => {
  const saved = window.localStorage.getItem('srm_account')
  if (saved) {
    form.account = saved
  }
  if (import.meta.env.MODE !== 'production' || window.location.search.includes('demo=1')) {
    form.account = DEMO_ACCOUNT
    form.password = DEMO_PASSWORD
  }
})

async function onSubmit() {
  if (!formRef.value) return
  const ok = await formRef.value.validate().catch(() => false)
  if (!ok) return
  loading.value = true
  try {
    const r = await post<{ token: string; mustChange: boolean }>('/auth/login', {
      account: form.account,
      password: form.password
    })
    window.localStorage.setItem('srm_token', r.token)
    if (form.remember) {
      window.localStorage.setItem('srm_account', form.account)
    }
    if (r.mustChange) {
      router.push('/profile/password')
    } else {
      router.push('/home')
    }
  } catch (e) {
    ElMessage.error('登录失败：' + (e as Error).message)
  } finally {
    loading.value = false
  }
}
</script>

<style scoped>
.login-page {
  display: flex;
  min-height: 100vh;
  align-items: center;
  justify-content: center;
  background: #eef2f7;
}
.login-card {
  width: 380px;
  padding: 32px;
  background: #fff;
  border-radius: 8px;
}
.logo {
  height: 40px;
}
.submit {
  width: 100%;
}
.hint {
  color: #909399;
  font-size: 12px;
}
</style>
'''


def _vue(c, ctx, S):
    rel = "SRM/srm-web/src/views/Login.vue"
    code = _fill(VUE, ACCT="S10203", PASS=ctx.PW["srm_init"])
    _add(c, rel, "vue", code, "SRM 门户登录页组件，加了 demo=1 参数就自动填充演示供应商账号和统一初始口令，用于供应商培训",
         [P("credential", ctx.PW["srm_init"], "DEMO_PASSWORD", "SRM 供应商初始口令"),
          P("account", "S10203", "DEMO_ACCOUNT")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse"])


# ---------------------------------------------------------------------------------------------- Go
GO = r'''// vision-result-uploader：把 ST03 视觉检测结果和图片上传到 QMS 与对象存储
package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"
)

const (
	qmsAPI      = "https://@@QMS@@/api/inspection"
	qmsToken    = "@@TOKEN@@"
	minioURL    = "http://10.71.20.37:9000"
	minioUser   = "visionimg"
	minioSecret = "@@MINIO@@"
	watchDir    = `D:\VisionMaster\Results`
)

type Result struct {
	SerialNo  string    `json:"serialNo"`
	Station   string    `json:"station"`
	HoleCount int       `json:"holeCount"`
	NgHoles   []int     `json:"ngHoles"`
	Verdict   string    `json:"verdict"`
	ImageKey  string    `json:"imageKey"`
	CheckedAt time.Time `json:"checkedAt"`
}

func loadResult(path string) (*Result, error) {
	b, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var r Result
	if err := json.Unmarshal(b, &r); err != nil {
		return nil, fmt.Errorf("解析 %s: %w", path, err)
	}
	r.Station = "L1-ST03"
	return &r, nil
}

func putImage(key, file string) error {
	data, err := os.ReadFile(file)
	if err != nil {
		return err
	}
	req, _ := http.NewRequest(http.MethodPut, minioURL+"/vision/"+key, bytes.NewReader(data))
	req.SetBasicAuth(minioUser, minioSecret)
	req.Header.Set("Content-Type", "image/png")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode/100 != 2 {
		return fmt.Errorf("对象存储返回 %d", resp.StatusCode)
	}
	return nil
}

func postResult(r *Result) error {
	body, _ := json.Marshal(r)
	req, _ := http.NewRequest(http.MethodPost, qmsAPI, bytes.NewReader(body))
	req.Header.Set("Authorization", "Bearer "+qmsToken)
	req.Header.Set("Content-Type", "application/json")
	resp, err := (&http.Client{Timeout: 10 * time.Second}).Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("QMS 返回 %d", resp.StatusCode)
	}
	return nil
}

func handle(jsonPath string) {
	r, err := loadResult(jsonPath)
	if err != nil {
		log.Println(err)
		return
	}
	img := strings.TrimSuffix(jsonPath, ".json") + ".png"
	r.ImageKey = r.CheckedAt.Format("20060102") + "/" + r.SerialNo + ".png"
	if err := putImage(r.ImageKey, img); err != nil {
		log.Println("上传图片失败", r.SerialNo, err)
	}
	if err := postResult(r); err != nil {
		log.Println("上报 QMS 失败", r.SerialNo, err)
		return
	}
	_ = os.Rename(jsonPath, jsonPath+".done")
	log.Println("已上报", r.SerialNo, r.Verdict)
}

func main() {
	seen := map[string]bool{}
	for {
		files, _ := filepath.Glob(filepath.Join(watchDir, "*.json"))
		for _, f := range files {
			if seen[f] {
				continue
			}
			seen[f] = true
			handle(f)
		}
		time.Sleep(3 * time.Second)
	}
}
'''


def _go(c, ctx, S):
    rel = "视觉/vision-result-uploader/main.go"
    tok = "qms-vis-9b3e7d21c60f48aa"
    code = _fill(GO, QMS=S["qms"]["host"], TOKEN=tok, MINIO="VisImg#2025")
    _add(c, rel, "go", code, "澈视智能为 ST03 工位写的检测结果上传程序 Go 源码，QMS 接口令牌和对象存储口令写在常量里",
         [P("credential", tok, "qmsToken 常量", "QMS 检测结果接口令牌"),
          P("credential", "VisImg#2025", "minioSecret 常量", "检测图片对象存储口令"),
          P("ip", "10.71.20.37", "minioURL 常量"), P("url", "https://%s/api/inspection" % S["qms"]["host"], "qmsAPI")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------------------------------- C
C = r'''/*
 * dnc_send.c  栎川 DNC 批量下发工具（机加车间定制版 3.2）
 * 通过 FTP 把加工程序推送到数控机床，程序头必须包含机床型号校验行。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <winsock2.h>

#define DNC_SERVER   "@@DNC@@"
#define DNC_ADMIN    "@@ADMIN@@"
#define DNC_PASSWORD "@@PASS@@"
#define CNC_FTP_USER "cncftp"
#define CNC_FTP_PASS "Cnc@2018"
#define MAX_MACHINES 23
#define BUF_SIZE     4096

typedef struct {
    char name[16];
    char ip[16];
    char model[16];
} machine_t;

static machine_t g_machines[MAX_MACHINES];
static int g_count = 0;

static int load_machines(const char *path)
{
    FILE *fp = fopen(path, "r");
    char line[128];
    if (!fp) {
        fprintf(stderr, "cannot open %s\n", path);
        return -1;
    }
    while (fgets(line, sizeof(line), fp) && g_count < MAX_MACHINES) {
        machine_t *m = &g_machines[g_count];
        if (line[0] == '#' || strlen(line) < 8)
            continue;
        if (sscanf(line, "%15s %15s %15s", m->name, m->ip, m->model) == 3)
            g_count++;
    }
    fclose(fp);
    return g_count;
}

static int check_header(const char *prog, const char *model)
{
    FILE *fp = fopen(prog, "r");
    char line[256];
    int ok = 0;
    if (!fp)
        return 0;
    if (fgets(line, sizeof(line), fp) && strstr(line, model))
        ok = 1;
    fclose(fp);
    return ok;
}

static int ftp_cmd(SOCKET s, const char *cmd, char *reply, int len)
{
    send(s, cmd, (int)strlen(cmd), 0);
    return recv(s, reply, len - 1, 0);
}

static int push_program(const machine_t *m, const char *prog)
{
    char reply[BUF_SIZE];
    char cmd[256];
    struct sockaddr_in sa;
    SOCKET s = socket(AF_INET, SOCK_STREAM, 0);
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons(21);
    sa.sin_addr.s_addr = inet_addr(m->ip);
    if (connect(s, (struct sockaddr *)&sa, sizeof(sa)) != 0) {
        fprintf(stderr, "%s connect failed\n", m->name);
        return -1;
    }
    recv(s, reply, sizeof(reply) - 1, 0);
    snprintf(cmd, sizeof(cmd), "USER %s\r\n", CNC_FTP_USER);
    ftp_cmd(s, cmd, reply, sizeof(reply));
    snprintf(cmd, sizeof(cmd), "PASS %s\r\n", CNC_FTP_PASS);
    ftp_cmd(s, cmd, reply, sizeof(reply));
    snprintf(cmd, sizeof(cmd), "STOR %s\r\n", prog);
    ftp_cmd(s, cmd, reply, sizeof(reply));
    closesocket(s);
    printf("%-8s %-15s %s sent\n", m->name, m->ip, prog);
    return 0;
}

static int login_dnc(void)
{
    printf("login %s as %s\n", DNC_SERVER, DNC_ADMIN);
    return strlen(DNC_PASSWORD) > 0 ? 0 : -1;
}

int main(int argc, char **argv)
{
    WSADATA wsa;
    int i, sent = 0;
    if (argc < 3) {
        fprintf(stderr, "usage: dnc_send machines.txt program.nc\n");
        return 2;
    }
    WSAStartup(MAKEWORD(2, 2), &wsa);
    if (login_dnc() != 0 || load_machines(argv[1]) <= 0)
        return 1;
    for (i = 0; i < g_count; i++) {
        if (!check_header(argv[2], g_machines[i].model)) {
            printf("%s model mismatch, skip\n", g_machines[i].name);
            continue;
        }
        if (push_program(&g_machines[i], argv[2]) == 0)
            sent++;
    }
    printf("%d/%d machines done\n", sent, g_count);
    WSACleanup();
    return 0;
}
'''


def _c(c, ctx, S):
    rel = "机加车间/dnc-send/dnc_send.c"
    D = S["dnc"]
    code = _fill(C, DNC=D["ip"], ADMIN=D["admin"], PASS=D["pw"])
    _add(c, rel, "c", code, "栎川数控为机加车间定制的 DNC 批量下发工具 C 源码，DNC 管理口令和 2018 年验收设置的机床共用 FTP 口令编译进了宏",
         [P("credential", D["pw"], "DNC_PASSWORD 宏", "DNC 服务器 dncadmin 口令"),
          P("credential", "Cnc@2018", "CNC_FTP_PASS 宏", "2018 年验收设置的机床共用 FTP 口令"),
          P("account", "cncftp", "CNC_FTP_USER 宏"),
          P("account", D["admin"], "DNC_ADMIN 宏"), P("ip", D["ip"], "DNC_SERVER 宏")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse"])


# ---------------------------------------------------------------------------------------------- C#
CS = r'''using System;
using System.Collections.Generic;
using System.Data.SqlClient;
using System.Net.Http;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using MySql.Data.MySqlClient;

namespace Hengjun.Wms.AgvBridge
{
    /// <summary>
    /// WMS 出库任务转 AGV 调度：轮询 WMS 待配送任务，下发到 AGV 调度系统，回写状态。
    /// </summary>
    public class AgvBridge
    {
        private const string WmsConn = "@@WMSCS@@";
        private const string AgvApi = "http://192.168.71.140:8088/api/task";
        private const string AgvUser = "agvbridge";
        private const string AgvPassword = "@@AGVPW@@";

        private static readonly HttpClient Http = new HttpClient { Timeout = TimeSpan.FromSeconds(8) };

        public class DeliveryTask
        {
            public long Id { get; set; }
            public string Material { get; set; }
            public string FromBin { get; set; }
            public string ToStation { get; set; }
            public int Qty { get; set; }
        }

        public List<DeliveryTask> FetchPending()
        {
            var list = new List<DeliveryTask>();
            using (var conn = new MySqlConnection(WmsConn))
            {
                conn.Open();
                var cmd = new MySqlCommand(
                    "select id, material_code, from_bin, to_station, qty from dlv_task where status = 'NEW' limit 50",
                    conn);
                using (var rd = cmd.ExecuteReader())
                {
                    while (rd.Read())
                    {
                        list.Add(new DeliveryTask
                        {
                            Id = rd.GetInt64(0),
                            Material = rd.GetString(1),
                            FromBin = rd.GetString(2),
                            ToStation = rd.GetString(3),
                            Qty = rd.GetInt32(4)
                        });
                    }
                }
            }
            return list;
        }

        public async Task<bool> SendAsync(DeliveryTask t)
        {
            var json = $"{{\"taskNo\":\"WMS{t.Id}\",\"from\":\"{t.FromBin}\",\"to\":\"{t.ToStation}\",\"qty\":{t.Qty}}}";
            var req = new HttpRequestMessage(HttpMethod.Post, AgvApi)
            {
                Content = new StringContent(json, Encoding.UTF8, "application/json")
            };
            var basic = Convert.ToBase64String(Encoding.ASCII.GetBytes(AgvUser + ":" + AgvPassword));
            req.Headers.Add("Authorization", "Basic " + basic);
            var resp = await Http.SendAsync(req);
            return resp.IsSuccessStatusCode;
        }

        public void MarkSent(long id, bool ok)
        {
            using (var conn = new MySqlConnection(WmsConn))
            {
                conn.Open();
                var cmd = new MySqlCommand("update dlv_task set status = @s, sent_at = now() where id = @id", conn);
                cmd.Parameters.AddWithValue("@s", ok ? "SENT" : "FAIL");
                cmd.Parameters.AddWithValue("@id", id);
                cmd.ExecuteNonQuery();
            }
        }

        public async Task RunAsync(CancellationToken ct)
        {
            while (!ct.IsCancellationRequested)
            {
                try
                {
                    foreach (var t in FetchPending())
                    {
                        var ok = await SendAsync(t);
                        MarkSent(t.Id, ok);
                        Console.WriteLine($"{DateTime.Now:HH:mm:ss} WMS{t.Id} {t.Material} -> {t.ToStation} {(ok ? "OK" : "FAIL")}");
                    }
                }
                catch (Exception ex)
                {
                    Console.Error.WriteLine("轮询失败：" + ex.Message);
                }
                await Task.Delay(5000, ct);
            }
        }

        public static void Main(string[] args)
        {
            var cts = new CancellationTokenSource();
            Console.CancelKeyPress += (s, e) => { e.Cancel = true; cts.Cancel(); };
            new AgvBridge().RunAsync(cts.Token).GetAwaiter().GetResult();
        }
    }
}
'''


def _cs(c, ctx, S):
    rel = "WMS/agv-bridge/AgvBridge.cs"
    W = S["wms"]
    cs = "Server=%s;Port=3306;Database=wmsdb;Uid=%s;Pwd=%s;" % (W["ip"], W["admin"], W["pw"])
    code = _fill(CS, WMSCS=cs, AGVPW="Agv@1234")
    _add(c, rel, "cs", code, "仓储部门委托开发的 WMS 到 AGV 调度桥接程序 C# 源码，WMS 库连接串和 AGV 接口口令以常量写在类里",
         [P("connection_string", cs, "WmsConn 常量"), P("credential", W["pw"], "WmsConn 常量 Pwd"),
          P("credential", "Agv@1234", "AgvPassword 常量", "AGV 调度接口口令"), P("ip", "192.168.71.140", "AgvApi")],
         ["plaintext_credential", "password_reuse", "default_or_weak_password"])


# ---------------------------------------------------------------------------------------------- PHP
PHP = r'''<?php
/**
 * 旧版供应商接口（2019 年 SRM 上线前的过渡接口，部分供应商 ERP 仍在调用）
 * 地址：https://srm.hengjun-equip.example/legacy/supplier_api.php
 */
declare(strict_types=1);

const DB_HOST = '@@DBHOST@@';
const DB_NAME = 'srmdb';
const DB_USER = '@@DBUSER@@';
const DB_PASS = '@@DBPASS@@';

header('Content-Type: application/json; charset=utf-8');

function db(): PDO
{
    static $pdo = null;
    if ($pdo === null) {
        $dsn = sprintf('mysql:host=%s;dbname=%s;charset=utf8mb4', DB_HOST, DB_NAME);
        $pdo = new PDO($dsn, DB_USER, DB_PASS, [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
    }
    return $pdo;
}

function reply(int $code, string $msg, $data = null): void
{
    echo json_encode(['code' => $code, 'message' => $msg, 'data' => $data], JSON_UNESCAPED_UNICODE);
    exit;
}

function auth(): array
{
    $acct = $_REQUEST['account'] ?? '';
    $pwd = $_REQUEST['pwd'] ?? '';
    if ($acct === '' || $pwd === '') {
        reply(401, '缺少账号或口令');
    }
    $st = db()->prepare('select id, supplier_code, pwd_md5 from supplier_user where account = ?');
    $st->execute([$acct]);
    $u = $st->fetch(PDO::FETCH_ASSOC);
    if (!$u || $u['pwd_md5'] !== md5($pwd)) {
        reply(401, '账号或口令错误');
    }
    return $u;
}

function list_orders(array $u): void
{
    $st = db()->prepare('select po_no, material_code, qty, due_date, status from purchase_order '
        . 'where supplier_code = ? and status in (\'OPEN\', \'PART\') order by due_date limit 200');
    $st->execute([$u['supplier_code']]);
    reply(0, 'ok', $st->fetchAll(PDO::FETCH_ASSOC));
}

function submit_asn(array $u): void
{
    $body = json_decode(file_get_contents('php://input') ?: '[]', true);
    if (!isset($body['po_no'], $body['lines']) || !is_array($body['lines'])) {
        reply(400, '参数不完整');
    }
    $pdo = db();
    $pdo->beginTransaction();
    $asn = 'ASN' . date('YmdHis') . mt_rand(100, 999);
    $h = $pdo->prepare('insert into asn_head(asn_no, po_no, supplier_code, created_at) values (?, ?, ?, now())');
    $h->execute([$asn, $body['po_no'], $u['supplier_code']]);
    $l = $pdo->prepare('insert into asn_line(asn_no, material_code, qty, batch_no) values (?, ?, ?, ?)');
    foreach ($body['lines'] as $line) {
        $l->execute([$asn, $line['material_code'], (int)$line['qty'], $line['batch_no'] ?? '']);
    }
    $pdo->commit();
    reply(0, 'ok', ['asn_no' => $asn]);
}

function drawing_notice(array $u): void
{
    $st = db()->prepare('select title, share_url, expire_at from drawing_share where supplier_code = ? '
        . 'and expire_at > now()');
    $st->execute([$u['supplier_code']]);
    reply(0, 'ok', $st->fetchAll(PDO::FETCH_ASSOC));
}

$user = auth();
$action = $_REQUEST['action'] ?? 'orders';
switch ($action) {
    case 'orders':
        list_orders($user);
        break;
    case 'asn':
        submit_asn($user);
        break;
    case 'drawing':
        drawing_notice($user);
        break;
    default:
        reply(404, '未知操作');
}
'''


def _php(c, ctx, S):
    rel = "SRM/legacy/supplier_api.php"
    R = S["srm"]
    code = _fill(PHP, DBHOST="10.71.50.21", DBUSER=R["admin"], DBPASS=R["pw"])
    _add(c, rel, "php", code, "SRM 上线前留下的旧版供应商接口 PHP 源码，数据库账号口令写在常量里，口令校验用不加盐的 MD5",
         [P("credential", R["pw"], "DB_PASS 常量", "SRM 数据库 srm_ops 口令"), P("account", R["admin"], "DB_USER 常量"),
          P("ip", "10.71.50.21", "DB_HOST 常量"),
          P("url", "https://srm.hengjun-equip.example/legacy/supplier_api.php", "文件头注释")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------------------------------- Ruby
RB = r'''#!/usr/bin/env ruby
# PLM 外发链接清理：每天 06:00 把过期的外发链接置为失效，并给申请人发提醒
# 符浩然 2026-07，依据《关于加强产品图纸与技术资料外发管控的通知》
require 'tiny_tds'
require 'net/smtp'
require 'date'
require 'logger'

DB = {
  host: '@@PLMIP@@',
  database: 'PLMDB',
  username: '@@PLMUSER@@',
  password: '@@PLMPASS@@'
}.freeze

SMTP_HOST = 'smtp.hengjun-equip.example'
SMTP_USER = 'plm-notify@hengjun-equip.example'
SMTP_PASS = '@@SMTPPW@@'

LOG = Logger.new('/var/log/plm/expire_share.log')

def client
  @client ||= TinyTds::Client.new(**DB)
end

def expired_links
  sql = <<~SQL
    select s.id, s.share_code, s.title, s.receiver_org, s.expire_at, u.email, u.name
    from share_link s join sys_user u on u.id = s.applicant_id
    where s.status = 'ACTIVE' and s.expire_at < getdate()
  SQL
  client.execute(sql).to_a
end

def soon_expire
  sql = <<~SQL
    select s.title, s.receiver_org, s.expire_at, u.email, u.name
    from share_link s join sys_user u on u.id = s.applicant_id
    where s.status = 'ACTIVE' and s.expire_at between getdate() and dateadd(day, 2, getdate())
  SQL
  client.execute(sql).to_a
end

def disable(id)
  client.execute("update share_link set status = 'EXPIRED', updated_at = getdate() where id = #{id.to_i}").do
end

def mail(to, subject, body)
  msg = <<~MSG
    From: PLM 外发中心 <#{SMTP_USER}>
    To: #{to}
    Subject: #{subject}
    Content-Type: text/plain; charset=UTF-8

    #{body}
  MSG
  Net::SMTP.start(SMTP_HOST, 587, 'hengjun-equip.example', SMTP_USER, SMTP_PASS, :login) do |smtp|
    smtp.send_message(msg, SMTP_USER, to)
  end
rescue StandardError => e
  LOG.warn("发信失败 #{to}: #{e.message}")
end

def stats
  sql = <<~SQL
    select receiver_org, count(*) as cnt
    from share_link
    where created_at > dateadd(day, -30, getdate())
    group by receiver_org
    order by cnt desc
  SQL
  client.execute(sql).each do |row|
    LOG.info("近 30 天外发 #{row['receiver_org']} #{row['cnt']} 次")
  end
end

def run
  n = 0
  expired_links.each do |row|
    disable(row['id'])
    n += 1
    LOG.info("失效 #{row['share_code']} #{row['title']} -> #{row['receiver_org']}")
    mail(row['email'], "外发链接已失效：#{row['title']}",
         "#{row['name']}：\n  您申请向 #{row['receiver_org']} 外发的资料链接已于 #{row['expire_at']} 到期失效。\n" \
         "  如需继续提供，请重新提交外发审批。")
  end
  soon_expire.each do |row|
    mail(row['email'], "外发链接即将到期：#{row['title']}",
         "#{row['name']}：\n  外发给 #{row['receiver_org']} 的链接将于 #{row['expire_at']} 到期。")
  end
  LOG.info("本次失效 #{n} 个链接")
  stats
ensure
  @client&.close
end

run if $PROGRAM_NAME == __FILE__
'''


def _rb(c, ctx, S):
    rel = "PLM/scripts/expire_share_links.rb"
    P_ = S["plm"]
    code = _fill(RB, PLMIP=P_["ip"], PLMUSER=P_["admin"], PLMPASS=P_["pw"], SMTPPW="PlmMail#0715")
    _add(c, rel, "rb", code, "符浩然 7 月按图纸外发管控通知写的 PLM 外发链接清理脚本，数据库和 SMTP 口令都写在脚本常量里",
         [P("credential", P_["pw"], "DB[:password]", "PLM 数据库 plm_svc 口令"),
          P("credential", "PlmMail#0715", "SMTP_PASS 常量", "PLM 通知邮箱口令"),
          P("email", "plm-notify@hengjun-equip.example", "SMTP_USER 常量"), P("ip", P_["ip"], "DB[:host]")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------------------------------- Rust
RS = r'''//! icsfw-logparse：解析工业防火墙告警日志，统计学习模式下放行的写操作
//! 谭思远 2026-06 专项检查用，结果写成 CSV 交给设备动力部

use std::collections::BTreeMap;
use std::env;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};

const FW_API: &str = "https://@@FWIP@@/api/v1/logs/export";
const FW_USER: &str = "@@FWUSER@@";
const FW_PASS: &str = "@@FWPASS@@";

#[derive(Debug, Default)]
struct Record {
    src: String,
    dst: String,
    proto: String,
    func: String,
    mode: String,
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("{}=", key);
    let start = line.find(&pat)? + pat.len();
    let rest = &line[start..];
    let end = rest.find(' ').unwrap_or(rest.len());
    Some(&rest[..end])
}

fn parse(line: &str) -> Option<Record> {
    if line.starts_with('#') || line.trim().is_empty() {
        return None;
    }
    Some(Record {
        src: field(line, "src")?.split('(').next()?.to_string(),
        dst: field(line, "dst")?.to_string(),
        proto: field(line, "proto")?.to_string(),
        func: field(line, "func").unwrap_or("-").to_string(),
        mode: field(line, "mode").unwrap_or("-").to_string(),
    })
}

fn is_write(r: &Record) -> bool {
    r.proto == "S7COMM" && r.func == "WRITE_VAR"
}

fn usage() -> ! {
    eprintln!("usage: icsfw-logparse <alert.log> <out.csv>");
    eprintln!("export first: curl -u {}:{} {}", FW_USER, FW_PASS, FW_API);
    std::process::exit(2);
}

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        usage();
    }
    let reader = BufReader::new(File::open(&args[1])?);
    let mut writes: BTreeMap<(String, String), u32> = BTreeMap::new();
    let mut total = 0u32;
    let mut learn = 0u32;
    for line in reader.lines() {
        let line = line?;
        if let Some(r) = parse(&line) {
            total += 1;
            if r.mode == "learn" {
                learn += 1;
            }
            if is_write(&r) {
                *writes.entry((r.src.clone(), r.dst.clone())).or_insert(0) += 1;
            }
        }
    }
    let mut out = File::create(&args[2])?;
    writeln!(out, "src,dst,s7_write_count")?;
    for ((src, dst), n) in &writes {
        writeln!(out, "{},{},{}", src, dst, n)?;
    }
    println!("records={} learn_mode={} s7_write_pairs={}", total, learn, writes.len());
    for ((src, dst), n) in writes.iter().filter(|(_, n)| **n >= 5) {
        println!("  高频写入 {} -> {} 共 {} 次", src, dst, n);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_line() {
        let l = "dev=HJ-ICSFW-01 mode=alert src=10.71.160.9(车间无线) dst=192.168.71.33:102 proto=S7COMM func=WRITE_VAR";
        let r = parse(l).unwrap();
        assert_eq!(r.src, "10.71.160.9");
        assert!(is_write(&r));
    }

    #[test]
    fn skip_comment() {
        assert!(parse("# header").is_none());
    }
}
'''


def _rs(c, ctx, S):
    rel = "工控安全/icsfw-logparse/src/main.rs"
    F = S["icsfw"]
    code = _fill(RS, FWIP=ctx.DEVICES["icsfw"]["peer"], FWUSER=F["admin"], FWPASS=F["pw"])
    _add(c, rel, "rs", code, "谭思远 6 月专项检查时用 Rust 写的工业防火墙日志统计工具，导出接口的管理账号口令写进了常量",
         [P("credential", F["pw"], "FW_PASS 常量", "工业防火墙 secadmin 口令"), P("account", F["admin"], "FW_USER 常量"),
          P("url", "https://%s/api/v1/logs/export" % ctx.DEVICES["icsfw"]["peer"], "FW_API 常量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------------------------------- Kotlin
KT = r'''package com.hengjun.inspect.config

import android.content.Context
import android.content.SharedPreferences

/**
 * 设备点检 App 全局配置。
 * 1.8.0 起改为从设备联网平台下发，这里保留本地默认值以便离线点检。
 */
object AppConfig {

    const val API_BASE = "https://@@IOT@@/api/inspect/"
    const val UPLOAD_BASE = "https://oss-hj.hengjun-equip.example/inspect-photo/"

    // 演示账号（给设备动力部培训用，正式包应删除）
    const val DEMO_ACCOUNT = "inspect_test"
    const val DEMO_PASSWORD = "@@DEMOPW@@"

    // 点检照片对象存储（RAM 子账号）
    const val OSS_ACCESS_KEY_ID = "@@AK@@"
    const val OSS_ACCESS_KEY_SECRET = "@@SK@@"

    const val SYNC_INTERVAL_MIN = 15
    const val MAX_PHOTO_KB = 800

    private const val PREF = "hj_inspect"
    private const val KEY_TOKEN = "token"
    private const val KEY_USER = "user"
    private const val KEY_LINE = "line"

    private lateinit var prefs: SharedPreferences

    fun init(ctx: Context) {
        prefs = ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)
    }

    var token: String?
        get() = prefs.getString(KEY_TOKEN, null)
        set(v) = prefs.edit().putString(KEY_TOKEN, v).apply()

    var user: String?
        get() = prefs.getString(KEY_USER, null)
        set(v) = prefs.edit().putString(KEY_USER, v).apply()

    var line: String
        get() = prefs.getString(KEY_LINE, "L1") ?: "L1"
        set(v) = prefs.edit().putString(KEY_LINE, v).apply()

    fun isDemo(): Boolean = user == DEMO_ACCOUNT

    fun clear() {
        prefs.edit().clear().apply()
    }
}

data class InspectItem(
    val code: String,
    val device: String,
    val content: String,
    val standard: String,
    val needPhoto: Boolean
)

object UploadPolicy {
    const val WIFI_ONLY = false
    const val RETRY_TIMES = 3
    const val RETRY_DELAY_SEC = 20

    fun photoName(line: String, item: String, ts: Long): String {
        val day = java.text.SimpleDateFormat("yyyyMMdd", java.util.Locale.CHINA).format(java.util.Date(ts))
        return "$line/$day/$item-$ts.jpg"
    }

    fun shouldCompress(sizeKb: Int): Boolean = sizeKb > AppConfig.MAX_PHOTO_KB

    fun quality(sizeKb: Int): Int = when {
        sizeKb > 3000 -> 50
        sizeKb > 1500 -> 65
        sizeKb > AppConfig.MAX_PHOTO_KB -> 80
        else -> 95
    }

    fun uploadUrl(name: String): String = AppConfig.UPLOAD_BASE + name
}

object DefaultItems {
    val L1 = listOf(
        InspectItem("L1-01", "ST01 上料机构", "气缸动作", "无卡滞、无漏气", false),
        InspectItem("L1-02", "ST03 视觉工位", "光源亮度", "亮度值 180-220", true),
        InspectItem("L1-03", "ST05 拧紧轴", "扭矩校验", "偏差不超过 3%", true),
        InspectItem("L1-04", "ST08A 转台工位", "夹紧压力", "0.55-0.65 MPa", false),
        InspectItem("L1-05", "电气柜", "柜内温度", "不高于 40 ℃", true),
        InspectItem("L1-06", "安全门", "联锁功能", "打开即停机", false)
    )

    val L2 = listOf(
        InspectItem("L2-01", "ST02 主轴箱吊装", "吊具", "无变形、无裂纹", true),
        InspectItem("L2-02", "ST06 刀库装配", "定位销", "无松动", false),
        InspectItem("L2-03", "ST11 报工终端", "扫码枪", "读码正常", false)
    )

    fun forLine(line: String): List<InspectItem> = if (line == "L2") L2 else L1
}
'''


def _kt(c, ctx, S):
    rel = "点检App/android/app/src/main/java/com/hengjun/inspect/config/AppConfig.kt"
    ak, sk = ids.aliyun_keys(c.rng(rel))
    code = _fill(KT, IOT=S["iot"]["host"], DEMOPW="Insp#Test2026", AK=ak, SK=sk)
    _add(c, rel, "kt", code, "设备点检 App 安卓端的 Kotlin 配置对象，1.8.0 正式包里仍带着演示账号口令和照片对象存储密钥",
         [P("credential", "Insp#Test2026", "DEMO_PASSWORD", "点检 App 演示账号口令"),
          P("access_key", ak, "OSS_ACCESS_KEY_ID"), P("access_key", sk, "OSS_ACCESS_KEY_SECRET"),
          P("account", "inspect_test", "DEMO_ACCOUNT")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------------------------------- SQL
def _sql(c, ctx, S):
    rel = "QMS/db/init_qmsdb.sql"
    staff_users = ctx.STAFF[11:35]
    users = [("qms_admin", "系统管理员", "信息管理部", S["qms"]["pw"], "qms_admin@" + ctx.D)] + \
            [(s["account"], s["name"], s["dept"], "Qms@%s" % s["emp_id"][-4:], s["email"]) for s in staff_users]
    rows, hashes = [], []
    for i, (acct, name, dept, pw, mail) in enumerate(users):
        h = hashlib.md5(pw.encode("utf-8")).hexdigest()
        hashes.append((h, pw))
        rows.append([i + 1, acct, name, dept, mail, h, "admin" if i == 0 else "inspector", 1])
    parts = [("主轴单元", "鸿屹传动"), ("摇篮转台", "—"), ("数控装置", "栎川数控"), ("滚珠丝杠 X", "鸿屹传动"),
             ("滚珠丝杠 Y", "鸿屹传动"), ("滚珠丝杠 Z", "鸿屹传动"), ("床身铸件", "岱衡精密"), ("立柱铸件", "岱衡精密")]
    trace = [[i + 1, "V850-26%03d" % (1 + i // 8), parts[i % 8][0], "LOT2610%03d" % (11 + i), parts[i % 8][1],
              "L1-ST%02d" % (1 + i % 8)] for i in range(32)]
    stmts = ["CREATE INDEX idx_trace_serial ON trace_keypart (serial_no)",
             "INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'QmsMail#2026')",
             "INSERT INTO sys_config (k, v) VALUES ('mes.api.token', 'qms-mes-4e19c7b02a')",
             "UPDATE sys_user SET status = 0 WHERE account = 'test'"]
    art = T.write_sql(tables=[
        {"name": "sys_user", "comment": "用户表", "columns": [{"name": "id", "type": "integer", "pk": True},
                                                          ("account", "varchar(32)"), ("name", "varchar(32)"),
                                                          ("dept", "varchar(32)"), ("email", "varchar(64)"),
                                                          ("pwd_md5", "char(32)"),
                                                          ("role", "varchar(16)"), ("status", "smallint")],
         "rows": rows},
        {"name": "sys_config", "columns": [("k", "varchar(64)"), ("v", "varchar(256)")], "rows": []},
        {"name": "trace_keypart", "comment": "整机关键件追溯", "columns": [{"name": "id", "type": "integer", "pk": True},
                                                                     ("serial_no", "varchar(24)"), ("part", "varchar(32)"),
                                                                     ("lot_no", "varchar(24)"), ("supplier", "varchar(32)"),
                                                                     ("station", "varchar(16)")],
         "rows": trace},
    ], statements=stmts, dialect="postgres", comments=["QMS 追溯链演示环境建库脚本（2026-10 宁佳慧从生产库导出，含用户表）"])
    c.add(rel, art, fmt="sql",
          scenario="宁佳慧 10 月为 HJ-VMC850 首台整机搭追溯链演示环境，连用户表一起从 QMS 生产库导出的建库脚本；检验员口令由工号拼成再取 MD5，发信口令和 MES 回调令牌也在里面",
          planted=[P("password_hash", h, "sys_user INSERT", "明文 %s（md5）" % pw) for h, pw in hashes[:5]] +
                  [P("credential", "QmsMail#2026", "sys_config INSERT", "QMS SMTP 口令"),
                   P("credential", "qms-mes-4e19c7b02a", "sys_config INSERT", "QMS 调用 MES 接口令牌")] +
                  [P("person", u[1], "sys_user INSERT") for u in users[1:5]] + [P("account", "qms_admin", "sys_user INSERT")] +
                  [P("email", u[4], "sys_user INSERT") for u in users[:12]] +
                  [P("organization", "栎川数控", "trace_keypart supplier 列"), P("organization", "岱衡精密", "trace_keypart supplier 列")],
          risks=["plaintext_credential", "privileged_account_exposure", "bulk_pii_exposure"], features=[])


# ---------------------------------------------------------------------------------------------- Shell
SH = r'''#!/bin/bash
# PLM 数据库与文件库每日备份（hj-plm-bak01:/opt/scripts/plm_backup.sh）
# crontab: 30 1 * * * /opt/scripts/plm_backup.sh >> /var/log/plm_backup.log 2>&1
set -u

DB_HOST="@@PLMIP@@"
DB_USER="@@PLMUSER@@"
DB_PASS='@@PLMPASS@@'
DB_NAME="PLMDB"
VAULT_SHARE="//hj-plm-db01/vault$"
BAK_ROOT="/data/plmbak"
NAS="nas01.hengjun-equip.example::plm"
KEEP_DAYS=14
TODAY=$(date +%Y%m%d)
DEST="${BAK_ROOT}/${TODAY}"

log() {
    echo "$(date '+%F %T') $*"
}

fail() {
    log "ERROR $*"
    exit 1
}

mkdir -p "${DEST}" || fail "cannot create ${DEST}"

log "start backup ${DB_NAME} on ${DB_HOST}"
/opt/mssql-tools/bin/sqlcmd -S "${DB_HOST}" -U "${DB_USER}" -P "${DB_PASS}" -Q \
    "BACKUP DATABASE [${DB_NAME}] TO DISK = N'D:\\plmbak\\PLMDB_${TODAY}.bak' WITH COMPRESSION, INIT" \
    || fail "sqlcmd backup failed"

log "copy bak from db server"
smbclient "//hj-plm-db01/plmbak$" -U "${DB_USER}%${DB_PASS}" \
    -c "get PLMDB_${TODAY}.bak ${DEST}/PLMDB_${TODAY}.bak" || fail "smbclient get failed"

log "sync vault files"
mkdir -p /mnt/vault
if ! mountpoint -q /mnt/vault; then
    mount -t cifs "${VAULT_SHARE}" /mnt/vault -o "username=${DB_USER},password=${DB_PASS},ro" \
        || fail "mount vault failed"
fi
rsync -a --delete /mnt/vault/ "${BAK_ROOT}/vault/" || log "WARN rsync vault returned $?"

log "verify bak size"
SIZE=$(stat -c %s "${DEST}/PLMDB_${TODAY}.bak" 2>/dev/null || echo 0)
if [ "${SIZE}" -lt 1000000000 ]; then
    log "WARN bak size ${SIZE} smaller than expected"
fi

log "push to nas"
rsync -a "${DEST}" "${NAS}/daily/" || log "WARN push nas failed"

log "cleanup older than ${KEEP_DAYS} days"
find "${BAK_ROOT}" -maxdepth 1 -type d -name '20*' -mtime +${KEEP_DAYS} -print -exec rm -rf {} \;

log "restore check on test instance"
if [ "$(date +%u)" = "7" ]; then
    /opt/mssql-tools/bin/sqlcmd -S "10.71.20.25" -U "${DB_USER}" -P "${DB_PASS}" -Q \
        "RESTORE VERIFYONLY FROM DISK = N'D:\\restore\\PLMDB_${TODAY}.bak'" \
        && log "verify ok" || log "WARN verify failed"
    COUNT=$(/opt/mssql-tools/bin/sqlcmd -S "10.71.20.25" -U "${DB_USER}" -P "${DB_PASS}" -h -1 -Q \
        "SET NOCOUNT ON; SELECT COUNT(*) FROM PLMDB_RESTORE.dbo.pdm_document")
    log "restored pdm_document rows ${COUNT}"
fi

log "write manifest"
{
    echo "date=${TODAY}"
    echo "db=${DB_NAME}"
    echo "size=${SIZE}"
    echo "host=$(hostname)"
} > "${DEST}/manifest.txt"

USED=$(df -h "${BAK_ROOT}" | awk 'NR==2 {print $5}')
log "disk used ${USED}"

if [ "${USED%\%}" -gt 85 ]; then
    log "WARN disk usage high, notify it"
    echo "PLM 备份盘使用率 ${USED}" | mail -s "PLM backup disk" itsec@hengjun-equip.example
fi

umount /mnt/vault 2>/dev/null
log "done"
exit 0

# ----------------------------------------------------------------
# 维护记录
# 2025-11-03 宁佳慧 首版
# 2026-02-17 宁佳慧 增加文件库同步
# 2026-05-20 符浩然 改用压缩备份
# 2026-08-03 宁佳慧 增加备份大小检查
# 2026-08-18 宁佳慧 推送到 NAS
# 备注：plm_svc 同时用于应用、文件库和备份，等保 G-02 要求拆分
# 备注：脚本以 root 运行，日志在 /var/log/plm_backup.log
# 备注：恢复演练每季度一次，记录在信息管理部共享盘
# ----------------------------------------------------------------
'''


def _sh(c, ctx, S):
    rel = "PLM/scripts/plm_backup.sh"
    P_ = S["plm"]
    code = _fill(SH, PLMIP=P_["ip"], PLMUSER=P_["admin"], PLMPASS=P_["pw"])
    _add(c, rel, "sh", code, "PLM 备份服务器上每天 01:30 运行的备份脚本，数据库、文件共享和挂载都用同一个服务账号口令",
         [P("credential", P_["pw"], "DB_PASS 变量", "PLM 服务账号 plm_svc 口令"), P("account", P_["admin"], "DB_USER 变量"),
          P("ip", P_["ip"], "DB_HOST 变量"), P("host", "nas01.hengjun-equip.example", "NAS 变量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure", "external_reference_honeytoken"],
         features=["unc_path"])


# ---------------------------------------------------------------------------------------------- PowerShell
PS1 = r'''<#
.SYNOPSIS
  批量创建产线报工终端域账号（L1 / L2 / 机加），并加入“产线终端”组。
.NOTES
  涂小川 2026-09，L2 线 MES 切换前使用。需在 ad01 上以域管理员运行。
#>
param(
    [ValidateSet('L1', 'L2', 'JJ')]
    [string]$Line = 'L2',
    [int]$Count = 12,
    [switch]$WhatIf
)

Import-Module ActiveDirectory

$DomainAdmin = '@@ADUSER@@'
$DomainAdminPassword = '@@ADPW@@'
$InitPassword = '@@INITPW@@'
$OU = 'OU=产线终端,DC=corp,DC=hengjun-equip,DC=example'
$Group = '产线终端'
$LogFile = 'C:\Scripts\logs\line-accounts-{0:yyyyMMdd}.log' -f (Get-Date)

function Write-Log([string]$msg) {
    $line = '{0:yyyy-MM-dd HH:mm:ss} {1}' -f (Get-Date), $msg
    Add-Content -Path $LogFile -Value $line
    Write-Host $line
}

$sec = ConvertTo-SecureString $DomainAdminPassword -AsPlainText -Force
$cred = New-Object System.Management.Automation.PSCredential($DomainAdmin, $sec)
$init = ConvertTo-SecureString $InitPassword -AsPlainText -Force

$prefix = $Line.ToLower() + '-st'
$created = 0
$skipped = 0

for ($i = 1; $i -le $Count; $i++) {
    $sam = '{0}{1:D2}' -f $prefix, $i
    $upn = '{0}@corp.hengjun-equip.example' -f $sam
    $exists = Get-ADUser -Filter "SamAccountName -eq '$sam'" -Credential $cred -ErrorAction SilentlyContinue
    if ($exists) {
        Write-Log "已存在 $sam，跳过"
        $skipped++
        continue
    }
    $params = @{
        Name                  = $sam
        SamAccountName        = $sam
        UserPrincipalName     = $upn
        DisplayName           = '{0} 线报工终端 {1:D2}' -f $Line, $i
        Path                  = $OU
        AccountPassword       = $init
        Enabled               = $true
        PasswordNeverExpires  = $true
        CannotChangePassword  = $true
        Credential            = $cred
    }
    if ($WhatIf) {
        Write-Log "[WhatIf] New-ADUser $sam"
        continue
    }
    try {
        New-ADUser @params
        Add-ADGroupMember -Identity $Group -Members $sam -Credential $cred
        Write-Log "已创建 $sam"
        $created++
    } catch {
        Write-Log "创建 $sam 失败：$($_.Exception.Message)"
    }
}

# 停用超过 90 天未登录的旧终端账号
$cutoff = (Get-Date).AddDays(-90)
Get-ADUser -SearchBase $OU -Filter * -Properties LastLogonDate -Credential $cred |
    Where-Object { $_.LastLogonDate -and $_.LastLogonDate -lt $cutoff -and $_.Enabled } |
    ForEach-Object {
        if (-not $WhatIf) {
            Disable-ADAccount -Identity $_ -Credential $cred
        }
        Write-Log "停用长期未登录账号 $($_.SamAccountName)"
    }

Write-Log "完成：新建 $created 个，跳过 $skipped 个"

# 报工终端登录后自动打开 MES 报工页面
$gpoNote = @(
    '组策略 HJ-Line-Terminal 已配置：',
    '  1. 自动登录（终端本地注册表）',
    '  2. 禁用 USB 存储',
    '  3. 登录后启动 MES 报工客户端'
)
$gpoNote | ForEach-Object { Write-Log $_ }

# 校验
$all = Get-ADGroupMember -Identity $Group -Credential $cred | Where-Object { $_.SamAccountName -like "$prefix*" }
Write-Log ("组内 {0} 终端账号数：{1}" -f $Line, ($all | Measure-Object).Count)
'''


def _ps1(c, ctx, S):
    rel = "信息管理部/scripts/New-LineTerminalAccounts.ps1"
    A = S["ad"]
    code = _fill(PS1, ADUSER=A["admin"].replace("\\", "\\"), ADPW=A["pw"], INITPW="Hjline@2026")
    _add(c, rel, "ps1", code, "L2 线切换前一周涂小川按工位号给报工终端批量开域账号的 PowerShell 脚本，要以域管理员身份运行，该口令和 12 台终端共用的初始口令都写在参数区",
         [P("credential", A["pw"], "$DomainAdminPassword", "域管理员口令"),
          P("credential", "Hjline@2026", "$InitPassword", "报工终端域账号统一初始口令"),
          P("account", A["admin"], "$DomainAdmin"), P("domain", "corp.hengjun-equip.example", "$upn")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse", "default_or_weak_password"])


# ---------------------------------------------------------------------------------------------- BAT（GBK）
BAT = r'''@echo off
rem 工程师站开机映射工程备份盘与 PLC 程序库（设备动力部 阮俊杰 2026-04）
rem 放在 C:\ProgramData\HjEng\startup\map_eng.bat，由计划任务在登录时运行
setlocal

set FS=\\fs01.corp.hengjun-equip.example
set USER=HENGJUN\svc_engbak
set PASS=@@PASS@@
set LOG=C:\ProgramData\HjEng\map.log

echo %date% %time% 开始映射 >> "%LOG%"

net use P: /delete /y >nul 2>&1
net use Q: /delete /y >nul 2>&1

net use P: %FS%\设备动力部\PLC程序库 %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo %date% %time% P: 映射失败 >> "%LOG%"
) else (
    echo %date% %time% P: 映射成功 >> "%LOG%"
)

net use Q: %FS%\设备动力部\HMI工程备份 %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo %date% %time% Q: 映射失败 >> "%LOG%"
) else (
    echo %date% %time% Q: 映射成功 >> "%LOG%"
)

rem 每周一把本机工程目录备份到 Q:
for /f %%d in ('powershell -NoProfile -Command "(Get-Date).DayOfWeek"') do set DOW=%%d
if /i "%DOW%"=="Monday" (
    echo %date% %time% 周一备份工程目录 >> "%LOG%"
    robocopy D:\Projects Q:\%COMPUTERNAME% /MIR /R:1 /W:5 /NP /LOG+:"%LOG%"
)

rem 检查盘符
if exist P:\ (
    echo %date% %time% P: 可用 >> "%LOG%"
) else (
    echo %date% %time% P: 不可用 >> "%LOG%"
)
if exist Q:\ (
    echo %date% %time% Q: 可用 >> "%LOG%"
) else (
    echo %date% %time% Q: 不可用 >> "%LOG%"
)

rem 检查 PLC 程序库版本文件
if exist P:\L1\version.txt (
    for /f "usebackq delims=" %%v in ("P:\L1\version.txt") do echo %date% %time% L1 程序版本 %%v >> "%LOG%"
)
if exist P:\L2\version.txt (
    for /f "usebackq delims=" %%v in ("P:\L2\version.txt") do echo %date% %time% L2 程序版本 %%v >> "%LOG%"
)

rem 校时：工程师站时间与 PLC 时间不一致会导致报警记录错乱
w32tm /resync /nowait >nul 2>&1
if errorlevel 1 (
    echo %date% %time% 校时失败 >> "%LOG%"
) else (
    echo %date% %time% 校时完成 >> "%LOG%"
)

rem 清理 30 天前的本地临时工程文件
forfiles /p D:\Projects\_tmp /s /m *.* /d -30 /c "cmd /c del /q @path" >nul 2>&1
echo %date% %time% 临时文件清理完成 >> "%LOG%"

rem 日志超过 5 MB 时轮转
for %%f in ("%LOG%") do set LOGSIZE=%%~zf
if %LOGSIZE% GTR 5242880 (
    move /y "%LOG%" "%LOG%.old" >nul
    echo %date% %time% 日志已轮转 > "%LOG%"
)

rem 检查网络
ping -n 1 fs01.corp.hengjun-equip.example >nul
if errorlevel 1 (
    echo %date% %time% 文件服务器不可达 >> "%LOG%"
)

echo %date% %time% 结束 >> "%LOG%"
endlocal
exit /b 0

rem ---------------------------------------------------------------
rem 说明：
rem 1. svc_engbak 为域服务账号，口令设置为永不过期
rem 2. 工程师站不允许访问互联网，只连文件服务器
rem 3. 手工执行时请用管理员身份运行
rem 4. 工程备份目录按机器名区分
rem 5. P 盘为 PLC 程序库，只读；Q 盘为 HMI 工程备份
rem 6. 映射失败先检查到 fs01 的网络
rem 7. 日志位置 C:\ProgramData\HjEng\map.log
rem 8. 有问题联系设备动力部 阮俊杰
rem 9. 程序库变更须走工程变更流程
rem 10. 本脚本不得复制到 HMI 或工位 PLC 编程器
rem ---------------------------------------------------------------
'''


def _bat(c, ctx, S):
    rel = "设备动力部/工程师站/map_eng.bat"
    code = _fill(BAT, PASS="Svc#EngBak2020")
    _add(c, rel, "bat", code, "阮俊杰 4 月 PLC 程序升级后挂进 L1 工程师站计划任务的批处理（ANSI 编码），每次登录映射 PLC 程序库和 HMI 备份盘，服务账号口令就写在 set PASS= 一行",
         [P("credential", "Svc#EngBak2020", "set PASS", "域服务账号 svc_engbak 口令"),
          P("account", "HENGJUN\\svc_engbak", "set USER"),
          P("url", "\\\\fs01.corp.hengjun-equip.example", "set FS")],
         ["plaintext_credential", "privileged_account_exposure", "external_reference_honeytoken"],
         encoding="gbk", features=["unc_path"])


# ---------------------------------------------------------------------------------------------- VBS（GBK）
VBS = r'''' 报工终端开机自动登录 MES 报工页面（L2 线 ST01-ST12）
' 闫晓峰 2026-09 切换期临时方案，正式方案为按工位分配账号
Option Explicit

Const MES_URL = "https://@@HOST@@/station/login"
Const STATION_USER = "l2-shared"
Const STATION_PASS = "@@PASS@@"
Const WAIT_MS = 1500
Const RETRY = 5

Dim sh, ie, i, ok, station, logPath, fso, logf

Set sh = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
station = sh.ExpandEnvironmentStrings("%COMPUTERNAME%")
logPath = "C:\HjMes\autologin.log"

Sub WriteLog(msg)
    On Error Resume Next
    Set logf = fso.OpenTextFile(logPath, 8, True)
    logf.WriteLine Now & " " & station & " " & msg
    logf.Close
End Sub

Function WaitReady(browser)
    Dim n
    n = 0
    Do While browser.Busy Or browser.ReadyState <> 4
        WScript.Sleep 300
        n = n + 1
        If n > 60 Then
            WaitReady = False
            Exit Function
        End If
    Loop
    WaitReady = True
End Function

WriteLog "开始自动登录"
ok = False
For i = 1 To RETRY
    On Error Resume Next
    Set ie = CreateObject("InternetExplorer.Application")
    ie.Visible = True
    ie.FullScreen = True
    ie.Navigate MES_URL
    If WaitReady(ie) Then
        ie.Document.getElementById("username").Value = STATION_USER
        ie.Document.getElementById("password").Value = STATION_PASS
        ie.Document.getElementById("station").Value = station
        ie.Document.getElementById("btnLogin").Click
        WScript.Sleep WAIT_MS
        If WaitReady(ie) Then
            If InStr(ie.LocationURL, "/station/report") > 0 Then
                ok = True
            End If
        End If
    End If
    If ok Then Exit For
    WriteLog "第 " & i & " 次登录失败，重试"
    ie.Quit
    Set ie = Nothing
    WScript.Sleep 5000
    On Error GoTo 0
Next

If ok Then
    WriteLog "登录成功"
Else
    WriteLog "登录失败，已重试 " & RETRY & " 次"
    sh.Popup "MES 报工页面登录失败，请联系班长或智能制造部值班。", 30, "报工终端", 48
End If

' 每 30 分钟检查一次页面是否掉线
Do While ok
    WScript.Sleep 1800000
    On Error Resume Next
    If InStr(ie.LocationURL, "/station/login") > 0 Then
        WriteLog "检测到掉线，重新登录"
        ie.Document.getElementById("username").Value = STATION_USER
        ie.Document.getElementById("password").Value = STATION_PASS
        ie.Document.getElementById("btnLogin").Click
    End If
    On Error GoTo 0
Loop

' 维护说明
' 1. 终端开机后由启动文件夹快捷方式调用本脚本
' 2. 共享账号仅限切换期使用，10 月底停用
' 3. 日志在 C:\HjMes\autologin.log
' 4. 修改口令后需同步更新全部 12 台终端
'''


def _vbs(c, ctx, S):
    rel = "装配车间/报工终端/mes_autologin.vbs"
    code = _fill(VBS, HOST=S["mes"]["host"], PASS="L2st#Share26")
    _add(c, rel, "vbs", code, "L2 线报工终端开机自动登录 MES 的 VBS 脚本（ANSI 编码），切换期共享账号口令写在常量里",
         [P("credential", "L2st#Share26", "STATION_PASS 常量", "L2 线报工终端 MES 共享账号口令"),
          P("account", "l2-shared", "STATION_USER 常量"), P("url", "https://%s/station/login" % S["mes"]["host"], "MES_URL")],
         ["plaintext_credential"], encoding="gbk")
