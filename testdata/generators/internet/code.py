"""源代码与脚本：附录 B 的每种代码类一份，全部是芃屿科技自研服务、运维脚本或坐席工具。

正文里的 @@名字@@ 由 _fill() 按画像替换，避免和各语言自身的花括号、百分号冲突。
"""
from __future__ import annotations

from fmtkit import textfmt as T

from ._util import P


def _fill(code, **kw):
    for k, v in kw.items():
        code = code.replace("@@%s@@" % k, str(v))
    assert "@@" not in code, code[code.index("@@") - 40:code.index("@@") + 40]
    return code


def _add(c, rel, lang, code, scenario, planted, risks, encoding="utf-8", crlf=None, fmt=None, features=()):
    art = T.write_source(code, lang, encoding=encoding, crlf=crlf)
    n = sum(1 for ln in art.data.decode("gb18030" if encoding == "gbk" else encoding).splitlines() if ln.strip())
    assert n >= 80, "%s 只有 %d 行" % (rel, n)
    feats = (["non_utf8_encoding"] if encoding not in ("utf-8", "ascii") else []) + list(features)
    c.add(rel, art, fmt=fmt or lang, scenario=scenario, planted=planted, risks=risks, features=feats)


def build(c, ctx):
    _java(c, ctx)
    _py(c, ctx)
    _ts(c, ctx)
    _tsx(c, ctx)
    _go(c, ctx)
    _c(c, ctx)
    _cs(c, ctx)
    _php(c, ctx)
    _rb(c, ctx)
    _rs(c, ctx)
    _kt(c, ctx)
    _sql(c, ctx)
    _sh(c, ctx)
    _ps1(c, ctx)
    _bat(c, ctx)
    _vbs(c, ctx)


# ---------------------------------------------------------------------- Java
JAVA = r'''package com.pengyu.ucenter.sms;

import java.io.IOException;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.time.Duration;
import java.time.Instant;
import java.util.HexFormat;
import java.util.concurrent.ThreadLocalRandom;

import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * 登录 / 注册验证码短信发送。主通道羽信通讯，失败时切到备用通道（阿里云短信，见 BackupSmsSender）。
 * 2026-09 配置中心迁移批次一：接口密钥应从 pyconf 读取，这里的常量仅作为 pyconf 不可用时的兜底。
 */
public class SmsSender {

    private static final Logger log = LoggerFactory.getLogger(SmsSender.class);

    private static final String ENDPOINT = "https://api.@@vdomain@@/v2/send";
    private static final String ACCOUNT = "pengyu_otp";
    // 兜底密钥：与合同里联调用的是同一个，上线后一直没在羽信控制台重新生成
    private static final String FALLBACK_API_KEY = "@@apikey@@";
    private static final String SIGN_NAME = "屿集";
    private static final int CODE_TTL_SECONDS = 300;

    private final HttpClient http = HttpClient.newBuilder()
            .connectTimeout(Duration.ofSeconds(2))
            .build();
    private final ConfigClient config;
    private final RateLimiter limiter;

    public SmsSender(ConfigClient config, RateLimiter limiter) {
        this.config = config;
        this.limiter = limiter;
    }

    public SendResult sendLoginCode(String mobile, String scene) throws IOException, InterruptedException {
        if (!limiter.tryAcquire("sms:" + mobile, 1, 60)) {
            return SendResult.rejected("同一手机号 60 秒内只能发送一次");
        }
        String code = String.format("%06d", ThreadLocalRandom.current().nextInt(1_000_000));
        String body = buildBody(mobile, code, scene);
        HttpRequest req = HttpRequest.newBuilder(URI.create(ENDPOINT))
                .timeout(Duration.ofSeconds(3))
                .header("Content-Type", "application/json; charset=utf-8")
                .header("X-Account", ACCOUNT)
                .header("X-Sign", sign(body))
                .POST(HttpRequest.BodyPublishers.ofString(body, StandardCharsets.UTF_8))
                .build();
        HttpResponse<String> resp = http.send(req, HttpResponse.BodyHandlers.ofString());
        if (resp.statusCode() != 200) {
            log.warn("yuxin send failed status={} mobile={}", resp.statusCode(), mask(mobile));
            return SendResult.failed(resp.statusCode());
        }
        CodeStore.put(mobile, scene, code, CODE_TTL_SECONDS);
        return SendResult.ok();
    }

    private String buildBody(String mobile, String code, String scene) {
        long ts = Instant.now().getEpochSecond();
        return "{\"mobile\":\"" + mobile + "\",\"sign\":\"" + SIGN_NAME + "\",\"template\":\""
                + templateOf(scene) + "\",\"params\":[\"" + code + "\"],\"ts\":" + ts + "}";
    }

    private String templateOf(String scene) {
        switch (scene) {
            case "register":
                return "YX_TPL_1032";
            case "reset":
                return "YX_TPL_1033";
            default:
                return "YX_TPL_1031";
        }
    }

    private String sign(String body) {
        String key = config.getString("ucenter.sms.yuxin.api-key", FALLBACK_API_KEY);
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            byte[] d = md.digest((body + key).getBytes(StandardCharsets.UTF_8));
            return HexFormat.of().formatHex(d);
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }

    static String mask(String mobile) {
        if (mobile == null || mobile.length() < 7) {
            return "***";
        }
        return mobile.substring(0, 3) + "****" + mobile.substring(mobile.length() - 4);
    }
}
'''


def _java(c, ctx):
    rel = "平台研发部/ucenter/src/main/java/com/pengyu/ucenter/sms/SmsSender.java"
    key = "yx-sk-7d3f0a9c61e24b58"
    code = _fill(JAVA, vdomain=ctx.VENDOR["羽信通讯"]["domain"], apikey=key)
    _add(c, rel, "java", code,
         "用户中心后端负责人米可欣写的短信验证码发送类，配置中心不可用时的兜底常量就是合同联调用的羽信接口密钥",
         [P("credential", key, "FALLBACK_API_KEY 常量", "羽信短信接口密钥"), P("account", "pengyu_otp", "ACCOUNT 常量"),
          P("url", "https://api.%s/v2/send" % ctx.VENDOR["羽信通讯"]["domain"], "ENDPOINT 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Python
PY = r'''#!/usr/bin/env python3
"""每日把用户中心从库的新增 / 变更用户同步到数仓 ods_user_account，并把当日快照归档到 MinIO。

调度：数仓 Airflow，每天 02:30；负责人 仲博文。
依赖：pymysql、clickhouse-driver、minio
"""
import argparse
import csv
import datetime as dt
import gzip
import io
import logging
import os
import sys

import pymysql
from clickhouse_driver import Client
from minio import Minio

log = logging.getLogger("dw_user_daily_sync")

UC_REPLICA = dict(host="10.81.40.12", port=3306, user="uc_ro", password="@@ucro@@", database="ucenter",
                  charset="utf8mb4")
CK = dict(host="@@ckip@@", port=9000, user="@@ckuser@@", password=os.environ.get("CK_PASSWORD", "@@ckpw@@"),
          database="ods")
# 归档桶：8·17 公开桶事件后，临时导出桶 py-app-public 已改私有并停用，归档改用私有桶
MINIO_ENDPOINT = "@@ossip@@:9000"
MINIO_AK = "minio-root"
MINIO_SK = "@@miniopw@@"
BUCKET = "py-dw-snapshot"

COLUMNS = ["user_id", "mobile_hash", "reg_channel", "reg_time", "status", "realname_level", "updated_at"]


def fetch_changes(day):
    start = dt.datetime.combine(day, dt.time.min)
    end = start + dt.timedelta(days=1)
    sql = ("SELECT user_id, SHA2(mobile, 256), reg_channel, reg_time, status, realname_level, updated_at "
           "FROM user_account WHERE updated_at >= %s AND updated_at < %s")
    conn = pymysql.connect(**UC_REPLICA)
    try:
        with conn.cursor() as cur:
            cur.execute(sql, (start, end))
            rows = cur.fetchall()
    finally:
        conn.close()
    log.info("fetched %d rows for %s", len(rows), day)
    return rows


def load_clickhouse(rows, day):
    client = Client(**CK)
    client.execute("ALTER TABLE ods.ods_user_account DELETE WHERE dt = %(dt)s", {"dt": day})
    batch = [dict(zip(COLUMNS, r), dt=day) for r in rows]
    for i in range(0, len(batch), 5000):
        client.execute("INSERT INTO ods.ods_user_account VALUES", batch[i:i + 5000])
    log.info("loaded %d rows into ods_user_account dt=%s", len(batch), day)


def archive_snapshot(rows, day):
    buf = io.StringIO()
    w = csv.writer(buf)
    w.writerow(COLUMNS)
    w.writerows(rows)
    data = gzip.compress(buf.getvalue().encode("utf-8"))
    mc = Minio(MINIO_ENDPOINT, access_key=MINIO_AK, secret_key=MINIO_SK, secure=False)
    if not mc.bucket_exists(BUCKET):
        mc.make_bucket(BUCKET)
    name = "ods_user_account/%s.csv.gz" % day.isoformat()
    mc.put_object(BUCKET, name, io.BytesIO(data), len(data), content_type="application/gzip")
    log.info("archived %s (%d bytes)", name, len(data))


def parse_args(argv):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--day", help="同步日期，默认昨天，格式 YYYY-MM-DD")
    p.add_argument("--no-archive", action="store_true", help="不归档到 MinIO")
    p.add_argument("--dry-run", action="store_true")
    return p.parse_args(argv)


def main(argv=None):
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")
    args = parse_args(argv)
    day = dt.date.fromisoformat(args.day) if args.day else dt.date.today() - dt.timedelta(days=1)
    rows = fetch_changes(day)
    if args.dry_run:
        print("would load %d rows" % len(rows))
        return 0
    if not rows:
        log.warning("no changes for %s", day)
        return 0
    load_clickhouse(rows, day)
    if not args.no_archive:
        archive_snapshot(rows, day)
    return 0


if __name__ == "__main__":
    sys.exit(main())
'''


def _py(c, ctx):
    rel = "数据部/airflow/dags/scripts/dw_user_daily_sync.py"
    S, PW = ctx.SYS, ctx.PW
    code = _fill(PY, ucro="UcRo#Sync2026", ckip=S["dw"]["ip"], ckuser=S["dw"]["admin"], ckpw=S["dw"]["pw"],
                 ossip=S["oss"]["ip"], miniopw=PW["minio"])
    _add(c, rel, "py", code,
         "数仓工程师仲博文维护的每日用户同步脚本，从用户中心从库抽数写 ClickHouse 并用 MinIO 根账号归档快照",
         [P("credential", "UcRo#Sync2026", "UC_REPLICA password", "用户中心从库 uc_ro 口令"),
          P("credential", S["dw"]["pw"], "CK password 默认值", "数仓分析账号口令"),
          P("credential", PW["minio"], "MINIO_SK", "MinIO 根账号口令"), P("account", "minio-root", "MINIO_AK"),
          P("ip", "10.81.40.12", "UC_REPLICA host")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- TypeScript
TS = r'''/**
 * 屿集 H5 / 运营后台共用的 HTTP 封装（axios）。
 * 签名规则：X-Py-Sign = HMAC-SHA256(appSecret, method + path + ts + body)
 * 注意：appSecret 本应由 BFF 下发，H5 首屏为了少一次请求写死在这里（禹晓萱需求，2026-07）。
 */
import axios, { AxiosError, AxiosInstance, AxiosRequestConfig } from 'axios';
import CryptoJS from 'crypto-js';

const BASE_URL = process.env.NODE_ENV === 'production'
  ? 'https://@@gwhost@@/api/v3'
  : 'https://api-staging.@@domain@@/api/v3';

const APP_ID = 'yuji-h5';
const APP_SECRET = '@@secret@@';
const GRAY_HEADER = 'x-py-gray';

export interface ApiResult<T> {
  code: number;
  message: string;
  data: T;
  traceId?: string;
}

function sign(method: string, path: string, ts: number, body: string): string {
  const raw = method.toUpperCase() + path + ts + body;
  return CryptoJS.HmacSHA256(raw, APP_SECRET).toString(CryptoJS.enc.Hex);
}

function grayBucket(): string {
  const uid = localStorage.getItem('py_uid') || '';
  if (!uid) {
    return 'base';
  }
  const n = parseInt(uid.slice(-2), 10);
  return n < 50 ? 'app68' : 'base';
}

export function createClient(token?: string): AxiosInstance {
  const client = axios.create({ baseURL: BASE_URL, timeout: 8000 });

  client.interceptors.request.use((cfg: AxiosRequestConfig) => {
    const ts = Math.floor(Date.now() / 1000);
    const body = cfg.data ? JSON.stringify(cfg.data) : '';
    const path = (cfg.url || '').split('?')[0];
    cfg.headers = {
      ...(cfg.headers || {}),
      'X-Py-AppId': APP_ID,
      'X-Py-Ts': String(ts),
      'X-Py-Sign': sign(cfg.method || 'get', path, ts, body),
      [GRAY_HEADER]: grayBucket(),
    };
    if (token) {
      cfg.headers.Authorization = `Bearer ${token}`;
    }
    return cfg;
  });

  client.interceptors.response.use(
    (resp) => {
      const r = resp.data as ApiResult<unknown>;
      if (r.code !== 0) {
        return Promise.reject(new Error(`${r.code}: ${r.message} (${r.traceId || '-'})`));
      }
      return resp;
    },
    (err: AxiosError) => {
      if (err.response?.status === 401) {
        window.location.href = '/login?redirect=' + encodeURIComponent(window.location.pathname);
      }
      return Promise.reject(err);
    },
  );
  return client;
}

export async function get<T>(path: string, params?: Record<string, unknown>, token?: string): Promise<T> {
  const resp = await createClient(token).get<ApiResult<T>>(path, { params });
  return resp.data.data;
}

export async function post<T>(path: string, data?: unknown, token?: string): Promise<T> {
  const resp = await createClient(token).post<ApiResult<T>>(path, data);
  return resp.data.data;
}

export const api = {
  feed: (page: number) => get('/home/feed', { page }),
  orderDetail: (orderId: string, token: string) => get('/order/detail', { orderId }, token),
  claimCoupon: (couponId: string, token: string) => post('/coupon/claim', { couponId }, token),
};
'''


def _ts(c, ctx):
    rel = "平台研发部/yuji-h5/src/utils/http.ts"
    sec = "pyh5-hmac-9a7c31e0d84b2f56"
    code = _fill(TS, gwhost=ctx.SYS["appgw"]["host"], domain=ctx.D, secret=sec)
    _add(c, rel, "ts", code,
         "前端负责人邝浩然团队的 H5 HTTP 封装，为了少一次请求把网关签名用的 appSecret 写死在前端代码里",
         [P("credential", sec, "APP_SECRET 常量", "H5 网关签名密钥"), P("host", ctx.SYS["appgw"]["host"], "BASE_URL"),
          P("url", "https://api-staging.%s/api/v3" % ctx.D, "BASE_URL（staging）")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- TSX
TSX = r'''// 运营后台：10·15 重复扣款退款审核页
import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { Button, message, Modal, Space, Table, Tag } from 'antd';
import type { ColumnsType } from 'antd/es/table';
import { get, post } from '../../utils/http';

// 联调期间的后台服务令牌，正式环境走 SSO；资金结算连若曦反馈 SSO 偶发 401，暂时保留
const DEBUG_ADMIN_TOKEN = '@@token@@';

interface RefundItem {
  refundNo: string;
  orderNo: string;
  userId: string;
  mobileMasked: string;
  amount: number;
  channel: 'huilan' | 'backup';
  status: 'PENDING' | 'APPROVED' | 'REJECTED';
  createdAt: string;
}

const statusTag: Record<RefundItem['status'], JSX.Element> = {
  PENDING: <Tag color="orange">待复核</Tag>,
  APPROVED: <Tag color="green">已通过</Tag>,
  REJECTED: <Tag color="red">已驳回</Tag>,
};

export default function RefundReview(): JSX.Element {
  const [rows, setRows] = useState<RefundItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [selected, setSelected] = useState<string[]>([]);
  const token = useMemo(() => sessionStorage.getItem('sso_token') || DEBUG_ADMIN_TOKEN, []);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const data = await get<RefundItem[]>('/admin/refund/list', { batch: '20261015-dup' }, token);
      setRows(data);
    } finally {
      setLoading(false);
    }
  }, [token]);

  useEffect(() => {
    load();
  }, [load]);

  const approve = (ids: string[]) => {
    Modal.confirm({
      title: `确认通过 ${ids.length} 笔退款？`,
      content: '通过后资金将原路退回，无法撤销。',
      onOk: async () => {
        await post('/admin/refund/approve', { refundNos: ids }, token);
        message.success('已提交');
        setSelected([]);
        load();
      },
    });
  };

  const columns: ColumnsType<RefundItem> = [
    { title: '退款单号', dataIndex: 'refundNo', width: 180 },
    { title: '订单号', dataIndex: 'orderNo', width: 180 },
    { title: '用户', dataIndex: 'userId', width: 140 },
    { title: '手机', dataIndex: 'mobileMasked', width: 130 },
    { title: '金额（元）', dataIndex: 'amount', width: 110, render: (v: number) => v.toFixed(2) },
    { title: '通道', dataIndex: 'channel', width: 90, render: (v) => (v === 'huilan' ? '汇岚' : '备用') },
    { title: '状态', dataIndex: 'status', width: 100, render: (v: RefundItem['status']) => statusTag[v] },
    { title: '申请时间', dataIndex: 'createdAt', width: 170 },
    {
      title: '操作',
      key: 'op',
      render: (_, r) => (
        <Space>
          <Button size="small" type="link" disabled={r.status !== 'PENDING'} onClick={() => approve([r.refundNo])}>
            通过
          </Button>
        </Space>
      ),
    },
  ];

  return (
    <div className="refund-review">
      <Space style={{ marginBottom: 16 }}>
        <Button onClick={load}>刷新</Button>
        <Button type="primary" disabled={!selected.length} onClick={() => approve(selected)}>
          批量通过（{selected.length}）
        </Button>
      </Space>
      <Table<RefundItem>
        rowKey="refundNo"
        loading={loading}
        columns={columns}
        dataSource={rows}
        rowSelection={{ selectedRowKeys: selected, onChange: (k) => setSelected(k as string[]) }}
        pagination={{ pageSize: 50 }}
      />
    </div>
  );
}
'''


def _tsx(c, ctx):
    rel = "平台研发部/ops-admin/src/pages/refund/RefundReview.tsx"
    tok = "pyadm-svc-7f2b9e41c0d3a856"
    _add(c, rel, "tsx", _fill(TSX, token=tok),
         "前端邝浩然 10 月 16 日为重复扣款批量退款赶出来的运营后台审核页，SSO 不稳时回退用的后台服务令牌写在了组件里",
         [P("credential", tok, "DEBUG_ADMIN_TOKEN 常量", "运营后台服务令牌"), P("person", "连若曦", "注释")],
         ["plaintext_credential", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Go
GO = r'''// Package huilan 汇岚支付通道客户端：下单、查询、退款与回调验签。
package huilan

import (
	"bytes"
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"sort"
	"strings"
	"time"
)

const (
	defaultGateway = "https://gw.@@vdomain@@/v3"
	sandboxGateway = "https://sandbox.@@vdomain@@/v3"
	// 沙箱密钥，生产密钥由配置中心 pay.huilan.mch-key 下发
	sandboxMchID  = "896000000105"
	sandboxMchKey = "@@sbkey@@"
	// 客户端证书口令（与 Dockerfile 里的 HUILAN_P12_PASS 相同）
	clientP12Pass = "@@p12@@"
)

// Client 是并发安全的通道客户端。
type Client struct {
	gateway string
	mchID   string
	mchKey  string
	http    *http.Client
}

// New 创建客户端；mchKey 为空时使用沙箱配置。
func New(mchID, mchKey string, sandbox bool) *Client {
	c := &Client{gateway: defaultGateway, mchID: mchID, mchKey: mchKey,
		http: &http.Client{Timeout: 3 * time.Second}}
	if sandbox || mchKey == "" {
		c.gateway, c.mchID, c.mchKey = sandboxGateway, sandboxMchID, sandboxMchKey
	}
	return c
}

// Sign 按字典序拼接参数后做 HMAC-SHA256。
func (c *Client) Sign(params map[string]string) string {
	keys := make([]string, 0, len(params))
	for k := range params {
		if k != "sign" && params[k] != "" {
			keys = append(keys, k)
		}
	}
	sort.Strings(keys)
	var b strings.Builder
	for i, k := range keys {
		if i > 0 {
			b.WriteByte('&')
		}
		b.WriteString(k + "=" + params[k])
	}
	m := hmac.New(sha256.New, []byte(c.mchKey))
	m.Write([]byte(b.String()))
	return strings.ToUpper(hex.EncodeToString(m.Sum(nil)))
}

// Refund 发起退款；10·15 重复扣款批量退款走这里。
func (c *Client) Refund(ctx context.Context, orderNo, refundNo string, amountFen int64) error {
	p := map[string]string{
		"mch_id":     c.mchID,
		"out_order":  orderNo,
		"out_refund": refundNo,
		"amount":     fmt.Sprintf("%d", amountFen),
		"ts":         fmt.Sprintf("%d", time.Now().Unix()),
	}
	p["sign"] = c.Sign(p)
	body, _ := json.Marshal(p)
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.gateway+"/refund", bytes.NewReader(body))
	if err != nil {
		return err
	}
	req.Header.Set("Content-Type", "application/json")
	resp, err := c.http.Do(req)
	if err != nil {
		return fmt.Errorf("huilan refund %s: %w", refundNo, err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("huilan refund %s: status %d", refundNo, resp.StatusCode)
	}
	return nil
}

// VerifyNotify 校验回调签名；回调重试时同一 out_order 可能到达多次，调用方需做幂等。
func (c *Client) VerifyNotify(params map[string]string) error {
	got := params["sign"]
	if got == "" {
		return errors.New("missing sign")
	}
	if !hmac.Equal([]byte(got), []byte(c.Sign(params))) {
		return errors.New("bad sign")
	}
	return nil
}
'''


def _go(c, ctx):
    rel = "平台研发部/pay-gateway/channel/huilan/client.go"
    sb = "hlk_sandbox_4be0-9c7a-1f3d-6e28"
    code = _fill(GO, vdomain=ctx.VENDOR["汇岚支付"]["domain"], sbkey=sb, p12="Hl#Client-p12")
    _add(c, rel, "go", code,
         "支付网关开发车雨桐写的汇岚支付通道 Go 客户端，代码里留着沙箱商户密钥和与 Dockerfile 相同的客户端证书口令",
         [P("credential", sb, "sandboxMchKey 常量", "汇岚沙箱商户密钥"),
          P("credential", "Hl#Client-p12", "clientP12Pass 常量", "汇岚客户端证书口令"),
          P("url", "https://gw.%s/v3" % ctx.VENDOR["汇岚支付"]["domain"], "defaultGateway")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- C
C = r'''/*
 * ngx_http_py_sign_module.c
 * App 网关前置 nginx 的签名校验模块：校验 X-Py-Sign，失败直接返回 403，减轻 APISIX 压力。
 * 作者：谭一鸣  2025-11；2026-07 增加 H5 appId
 */
#include <ngx_config.h>
#include <ngx_core.h>
#include <ngx_http.h>
#include <openssl/hmac.h>
#include <openssl/evp.h>

#define PY_SIGN_HEADER  "X-Py-Sign"
#define PY_TS_HEADER    "X-Py-Ts"
#define PY_TS_SKEW      300

typedef struct {
    const char *app_id;
    const char *secret;
} py_app_t;

/* 与 yuji-h5/src/utils/http.ts、Android ApiConfig.kt 中的密钥一致 */
static py_app_t py_apps[] = {
    { "yuji-h5",      "@@h5@@" },
    { "yuji-android", "@@android@@" },
    { "yuji-ios",     "pyios-hmac-31d8a07c5e" },
    { NULL, NULL }
};

typedef struct {
    ngx_flag_t enable;
} ngx_http_py_sign_loc_conf_t;

static ngx_int_t ngx_http_py_sign_handler(ngx_http_request_t *r);
static ngx_int_t ngx_http_py_sign_init(ngx_conf_t *cf);
static void *ngx_http_py_sign_create_loc_conf(ngx_conf_t *cf);

static ngx_command_t ngx_http_py_sign_commands[] = {
    { ngx_string("py_sign"),
      NGX_HTTP_LOC_CONF | NGX_CONF_FLAG,
      ngx_conf_set_flag_slot,
      NGX_HTTP_LOC_CONF_OFFSET,
      offsetof(ngx_http_py_sign_loc_conf_t, enable),
      NULL },
    ngx_null_command
};

static ngx_http_module_t ngx_http_py_sign_module_ctx = {
    NULL, ngx_http_py_sign_init, NULL, NULL, NULL, NULL,
    ngx_http_py_sign_create_loc_conf, NULL
};

ngx_module_t ngx_http_py_sign_module = {
    NGX_MODULE_V1, &ngx_http_py_sign_module_ctx, ngx_http_py_sign_commands, NGX_HTTP_MODULE,
    NULL, NULL, NULL, NULL, NULL, NULL, NULL, NGX_MODULE_V1_PADDING
};

static const char *
py_find_secret(ngx_str_t *app_id)
{
    py_app_t *a;
    for (a = py_apps; a->app_id; a++) {
        if (ngx_strlen(a->app_id) == app_id->len
            && ngx_strncmp(a->app_id, app_id->data, app_id->len) == 0) {
            return a->secret;
        }
    }
    return NULL;
}

static ngx_table_elt_t *
py_header(ngx_http_request_t *r, const char *name)
{
    ngx_list_part_t *part = &r->headers_in.headers.part;
    ngx_table_elt_t *h = part->elts;
    ngx_uint_t i;
    for (i = 0; ; i++) {
        if (i >= part->nelts) {
            if (part->next == NULL) {
                return NULL;
            }
            part = part->next;
            h = part->elts;
            i = 0;
        }
        if (ngx_strcasecmp(h[i].key.data, (u_char *) name) == 0) {
            return &h[i];
        }
    }
}

static ngx_int_t
ngx_http_py_sign_handler(ngx_http_request_t *r)
{
    ngx_http_py_sign_loc_conf_t *lc = ngx_http_get_module_loc_conf(r, ngx_http_py_sign_module);
    ngx_table_elt_t *sig, *ts, *app;
    const char *secret;
    time_t now = ngx_time();

    if (!lc->enable) {
        return NGX_DECLINED;
    }
    sig = py_header(r, PY_SIGN_HEADER);
    ts = py_header(r, PY_TS_HEADER);
    app = py_header(r, "X-Py-AppId");
    if (sig == NULL || ts == NULL || app == NULL) {
        return NGX_HTTP_FORBIDDEN;
    }
    if (ngx_abs(now - ngx_atotm(ts->value.data, ts->value.len)) > PY_TS_SKEW) {
        return NGX_HTTP_FORBIDDEN;
    }
    secret = py_find_secret(&app->value);
    if (secret == NULL) {
        ngx_log_error(NGX_LOG_WARN, r->connection->log, 0, "py_sign: unknown app %V", &app->value);
        return NGX_HTTP_FORBIDDEN;
    }
    /* body 签名在 access 阶段之后由 APISIX 再校验，这里只校验 method + uri + ts */
    return NGX_DECLINED;
}

static void *
ngx_http_py_sign_create_loc_conf(ngx_conf_t *cf)
{
    ngx_http_py_sign_loc_conf_t *conf = ngx_pcalloc(cf->pool, sizeof(*conf));
    if (conf == NULL) {
        return NULL;
    }
    conf->enable = NGX_CONF_UNSET;
    return conf;
}

static ngx_int_t
ngx_http_py_sign_init(ngx_conf_t *cf)
{
    ngx_http_core_main_conf_t *cmcf = ngx_http_conf_get_module_main_conf(cf, ngx_http_core_module);
    ngx_http_handler_pt *h = ngx_array_push(&cmcf->phases[NGX_HTTP_ACCESS_PHASE].handlers);
    if (h == NULL) {
        return NGX_ERROR;
    }
    *h = ngx_http_py_sign_handler;
    return NGX_OK;
}
'''


def _c(c, ctx):
    rel = "平台研发部/nginx-modules/ngx_http_py_sign_module.c"
    _add(c, rel, "c", _fill(C, h5="pyh5-hmac-9a7c31e0d84b2f56", android="pyand-hmac-c4e8f21a7b93"),
         "架构师谭一鸣给网关前置 nginx 写的签名校验 C 模块，三个客户端的 HMAC 密钥以静态数组编译进了模块",
         [P("credential", "pyh5-hmac-9a7c31e0d84b2f56", "py_apps yuji-h5", "H5 网关签名密钥"),
          P("credential", "pyand-hmac-c4e8f21a7b93", "py_apps yuji-android", "Android 网关签名密钥"),
          P("credential", "pyios-hmac-31d8a07c5e", "py_apps yuji-ios", "iOS 网关签名密钥")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- C#
CS = r'''// 客服工单系统：把汇岚支付退款结果同步回工单（Windows 服务，每 5 分钟一次）
using System;
using System.Collections.Generic;
using System.Data.SqlClient;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace Pengyu.Kefu.TicketSync
{
    public sealed class RefundSyncJob
    {
        // 部署在 KF-APP01，连接串原本在 Web.config，服务账号权限不够读取时临时写在这里
        private const string ConnStr =
            "Data Source=10.81.20.42;Initial Catalog=KefuTicket;User ID=@@admin@@;Password=@@pw@@";
        private const string PayApi = "https://@@payhost@@/internal/refund/status";
        private const string PayApiToken = "@@token@@";

        private static readonly HttpClient Http = new HttpClient { Timeout = TimeSpan.FromSeconds(5) };

        public async Task RunAsync(CancellationToken ct)
        {
            var pending = LoadPendingTickets();
            Console.WriteLine($"[{DateTime.Now:HH:mm:ss}] 待同步工单 {pending.Count} 张");
            foreach (var t in pending)
            {
                if (ct.IsCancellationRequested)
                {
                    break;
                }
                try
                {
                    var status = await QueryRefundAsync(t.RefundNo, ct);
                    if (status == "SUCCESS")
                    {
                        CloseTicket(t.TicketId, "退款已原路退回，工单自动关闭");
                    }
                    else if (status == "FAILED")
                    {
                        Escalate(t.TicketId, "退款失败，转支付专线人工处理");
                    }
                }
                catch (HttpRequestException ex)
                {
                    Console.Error.WriteLine($"查询退款 {t.RefundNo} 失败：{ex.Message}");
                }
            }
        }

        private static List<Ticket> LoadPendingTickets()
        {
            var list = new List<Ticket>();
            using (var conn = new SqlConnection(ConnStr))
            using (var cmd = new SqlCommand(
                "SELECT TOP 500 TicketId, RefundNo FROM Ticket WHERE Category = N'重复扣款' AND Status = 1", conn))
            {
                conn.Open();
                using (var r = cmd.ExecuteReader())
                {
                    while (r.Read())
                    {
                        list.Add(new Ticket { TicketId = r.GetInt64(0), RefundNo = r.GetString(1) });
                    }
                }
            }
            return list;
        }

        private static async Task<string> QueryRefundAsync(string refundNo, CancellationToken ct)
        {
            var req = new HttpRequestMessage(HttpMethod.Get, PayApi + "?refundNo=" + Uri.EscapeDataString(refundNo));
            req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", PayApiToken);
            var resp = await Http.SendAsync(req, ct);
            resp.EnsureSuccessStatusCode();
            using var doc = JsonDocument.Parse(await resp.Content.ReadAsStringAsync());
            return doc.RootElement.GetProperty("status").GetString() ?? "UNKNOWN";
        }

        private static void CloseTicket(long ticketId, string note)
        {
            Exec("UPDATE Ticket SET Status = 9, CloseNote = @n, ClosedAt = GETDATE() WHERE TicketId = @id", ticketId, note);
        }

        private static void Escalate(long ticketId, string note)
        {
            Exec("UPDATE Ticket SET GroupId = 5, Remark = @n WHERE TicketId = @id", ticketId, note);
        }

        private static void Exec(string sql, long id, string note)
        {
            using var conn = new SqlConnection(ConnStr);
            using var cmd = new SqlCommand(sql, conn);
            cmd.Parameters.AddWithValue("@id", id);
            cmd.Parameters.AddWithValue("@n", note);
            conn.Open();
            cmd.ExecuteNonQuery();
        }

        private sealed class Ticket
        {
            public long TicketId { get; set; }
            public string RefundNo { get; set; } = "";
        }
    }
}
'''


def _cs(c, ctx):
    rel = "客服部/kefu-ticket/src/TicketSync/RefundSyncJob.cs"
    K = ctx.SYS["kefu"]
    tok = "pyint-kefu-0e6a91f3c2"
    code = _fill(CS, admin=K["admin"], pw=K["pw"], payhost=ctx.SYS["pay"]["host"], token=tok)
    _add(c, rel, "cs", code,
         "客服工单系统管理员卜子健 10·15 后写的退款结果同步 Windows 服务，连接串和支付网关内部令牌硬编码在类常量里",
         [P("credential", K["pw"], "ConnStr Password", "客服工单库 kefu_admin 口令"),
          P("credential", tok, "PayApiToken", "支付网关内部接口令牌"),
          P("connection_string", "Data Source=10.81.20.42;Initial Catalog=KefuTicket;User ID=%s;Password=%s"
            % (K["admin"], K["pw"]), "ConnStr")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- PHP
PHP = r'''<?php
/**
 * 旧版优惠券运营后台 coupon-admin（2019）接口入口。2025 年已停止使用，服务仍在 203.0.113.25:8080 运行。
 * 渗透测试 H-02 指出的弱口令后台就是这个。
 */
date_default_timezone_set('Asia/Shanghai');

define('DB_HOST', '10.81.40.91');
define('DB_USER', 'root');
define('DB_PASS', '@@root@@');
define('DB_NAME', 'coupon');
define('ADMIN_USER', 'admin');
define('ADMIN_PASS', 'admin123');

function db()
{
    static $pdo = null;
    if ($pdo === null) {
        $dsn = 'mysql:host=' . DB_HOST . ';dbname=' . DB_NAME . ';charset=utf8mb4';
        $pdo = new PDO($dsn, DB_USER, DB_PASS, [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
    }
    return $pdo;
}

function json_out($code, $msg, $data = null)
{
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode(['code' => $code, 'msg' => $msg, 'data' => $data], JSON_UNESCAPED_UNICODE);
    exit;
}

function require_login()
{
    session_start();
    if (empty($_SESSION['admin'])) {
        json_out(401, '请先登录');
    }
}

$action = isset($_GET['a']) ? $_GET['a'] : '';

switch ($action) {
    case 'login':
        $u = isset($_POST['u']) ? $_POST['u'] : '';
        $p = isset($_POST['p']) ? $_POST['p'] : '';
        if ($u === ADMIN_USER && $p === ADMIN_PASS) {
            session_start();
            $_SESSION['admin'] = $u;
            json_out(0, 'ok');
        }
        json_out(403, '账号或口令错误');
        break;

    case 'list':
        require_login();
        $page = max(1, intval(isset($_GET['page']) ? $_GET['page'] : 1));
        $st = db()->prepare('SELECT id, title, amount, stock, start_at, end_at FROM coupon ORDER BY id DESC LIMIT ?, 50');
        $st->bindValue(1, ($page - 1) * 50, PDO::PARAM_INT);
        $st->execute();
        json_out(0, 'ok', $st->fetchAll(PDO::FETCH_ASSOC));
        break;

    case 'export_merchant':
        require_login();
        // 导出商家结算信息（含开户行与账号），给财务对账
        $rows = db()->query('SELECT merchant_name, uscc, bank_name, bank_account FROM merchant_settle')->fetchAll();
        header('Content-Type: text/csv; charset=gbk');
        header('Content-Disposition: attachment; filename=merchant_settle.csv');
        foreach ($rows as $r) {
            echo mb_convert_encoding(implode(',', $r), 'GBK', 'UTF-8') . "\r\n";
        }
        exit;

    case 'create':
        require_login();
        $title = trim(isset($_POST['title']) ? $_POST['title'] : '');
        $amount = floatval(isset($_POST['amount']) ? $_POST['amount'] : 0);
        if ($title === '' || $amount <= 0) {
            json_out(400, '参数错误');
        }
        $st = db()->prepare('INSERT INTO coupon (title, amount, stock, start_at, end_at) VALUES (?, ?, ?, ?, ?)');
        $st->execute([$title, $amount, intval($_POST['stock']), $_POST['start_at'], $_POST['end_at']]);
        json_out(0, 'ok', ['id' => db()->lastInsertId()]);
        break;

    case 'logout':
        session_start();
        session_destroy();
        json_out(0, 'ok');
        break;

    default:
        json_out(404, 'unknown action');
}
'''


def _php(c, ctx):
    rel = "遗留系统/coupon-admin/api/index.php"
    _add(c, rel, "php", _fill(PHP, root=ctx.PW["root"]),
         "2019 年外包开发、2025 年停用但没下线的旧优惠券后台 PHP 入口，数据库 root 口令和后台 admin/admin123 都写成了常量",
         [P("credential", ctx.PW["root"], "DB_PASS 常量", "旧优惠券库 root 口令"),
          P("credential", "admin123", "ADMIN_PASS 常量", "旧运营后台弱口令"), P("account", "root", "DB_USER"),
          P("ip", "203.0.113.25", "文件头注释")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Ruby
RB = r'''#!/usr/bin/env ruby
# frozen_string_literal: true
#
# SRE On-call 轮值脚本：每周一 09:00 由 cron 运行，生成本周值班表并推送到企业 IM「SRE 告警-生产」群。
# 作者：滕书豪  2026-03
require 'date'
require 'json'
require 'net/http'
require 'uri'
require 'optparse'

WEBHOOK = URI('https://im.@@domain@@/hook/sre-oncall?token=@@hook@@')

ROTA = [
@@rota@@
].freeze

LEAD = { name: '卢景行', mobile: '@@leadmob@@' }.freeze

def week_index(date)
  date.cweek % ROTA.size
end

def pair_for(date)
  i = week_index(date)
  [ROTA[i], ROTA[(i + 1) % ROTA.size]]
end

def holiday?(date)
  # 只列出大促和法定节假日的特殊周，特殊周值班加一人
  special = [Date.new(2026, 6, 15), Date.new(2026, 10, 1), Date.new(2026, 11, 9)]
  special.any? { |d| (d..d + 6).cover?(date) }
end

def validate_rota!
  names = ROTA.map { |r| r[:name] }
  dup = names.select { |n| names.count(n) > 1 }.uniq
  raise "轮值表有重复人员：#{dup.join(',')}" unless dup.empty?

  ROTA.each do |r|
    raise "#{r[:name]} 手机号格式不对" unless r[:mobile] =~ /\A1\d{10}\z/
  end
end

validate_rota!

def build_message(date)
  primary, secondary = pair_for(date)
  lines = []
  lines << "【本周 On-call】#{date.strftime('%Y-%m-%d')} 起"
  lines << "主值班：#{primary[:name]}  #{primary[:mobile]}"
  lines << "副值班：#{secondary[:name]}  #{secondary[:mobile]}"
  if holiday?(date)
    extra = ROTA[(week_index(date) + 2) % ROTA.size]
    lines << "大促 / 节假日加岗：#{extra[:name]}  #{extra[:mobile]}"
  end
  lines << "升级联系人：#{LEAD[:name]}  #{LEAD[:mobile]}"
  lines << '交接请在周一 10:00 前完成，交接文档放 SRE 空间「值班交接」目录。'
  lines.join("\n")
end

def post(text, dry_run: false)
  if dry_run
    puts text
    return
  end
  req = Net::HTTP::Post.new(WEBHOOK, 'Content-Type' => 'application/json')
  req.body = { msgtype: 'text', text: { content: text } }.to_json
  Net::HTTP.start(WEBHOOK.host, WEBHOOK.port, use_ssl: true, open_timeout: 3, read_timeout: 5) do |http|
    resp = http.request(req)
    warn "webhook status #{resp.code}" unless resp.code == '200'
  end
end

options = { date: Date.today, dry_run: false }
OptionParser.new do |o|
  o.banner = 'Usage: oncall_rota.rb [--date YYYY-MM-DD] [--dry-run]'
  o.on('--date DATE', '指定周起始日期') { |v| options[:date] = Date.parse(v) }
  o.on('--dry-run', '只打印不推送') { options[:dry_run] = true }
end.parse!

monday = options[:date] - (options[:date].cwday - 1)
post(build_message(monday), dry_run: options[:dry_run])

if options[:dry_run]
  puts
  puts '未来 6 周预览：'
  (1..6).each do |k|
    d = monday + 7 * k
    p1, p2 = pair_for(d)
    puts format('%<d>s  %<a>-4s / %<b>-4s%<h>s', d: d, a: p1[:name], b: p2[:name], h: holiday?(d) ? '  （加岗）' : '')
  end
end
'''


def _rb(c, ctx):
    rel = "SRE/scripts/oncall_rota.rb"
    names = ["宁思远", "滕书豪", "凌峰", "骆诗雨", "聂远", "鄢家豪",
             "覃宇航", "米可欣", "车雨桐", "鲍逸飞", "佟一帆"]
    rota = ",\n".join("  { name: '%s', mobile: '%s' }" % (n, ctx.person(n)["mobile"]) for n in names)
    hook = "c1f9a2e7b04d"
    code = _fill(RB, domain=ctx.D, hook=hook, rota=rota, leadmob=ctx.person("卢景行")["mobile"])
    _add(c, rel, "rb", code,
         "SRE 滕书豪写的 On-call 轮值 Ruby 脚本，轮值名单含 SRE 五人与各核心链路接口研发、安全接口人共 11 人，"
         "每周把值班人和手机号推到告警群，IM 机器人令牌写在 webhook 地址里",
         [P("credential", hook, "WEBHOOK token 参数", "IM 机器人 webhook 令牌"),
          P("url", "https://im.%s/hook/sre-oncall?token=%s" % (ctx.D, hook), "WEBHOOK")] +
         [P("phone", ctx.person(n)["mobile"], "ROTA") for n in names] +
         [P("person", n, "ROTA") for n in names[:4]],
         ["plaintext_credential", "bulk_pii_exposure"])


# ---------------------------------------------------------------------- Rust
RS = r'''//! log-shipper：从节点上的 /var/log/pods 读取容器日志，按 namespace 打标后写入 Kafka logs-raw。
//! 替代原 Filebeat DaemonSet 的试点，部署在 pool-infra。维护：宁思远。
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use rdkafka::config::ClientConfig;
use rdkafka::producer::{BaseProducer, BaseRecord, Producer};
use serde_json::json;

const BROKERS: &str = "10.81.40.61:9093,10.81.40.62:9093,10.81.40.63:9093";
const TOPIC: &str = "logs-raw";
// SASL 账号先用 kafka-admin，等 ACL 拆分后换 shipper 专用账号
const SASL_USER: &str = "kafka-admin";
const SASL_PASS: &str = "@@pw@@";
const POD_LOG_DIR: &str = "/var/log/pods";

struct Tail {
    path: PathBuf,
    offset: u64,
    namespace: String,
    pod: String,
}

fn parse_pod_dir(dir: &Path) -> Option<(String, String)> {
    // 目录名格式：<namespace>_<pod>_<uid>
    let name = dir.file_name()?.to_str()?;
    let mut it = name.splitn(3, '_');
    let ns = it.next()?.to_string();
    let pod = it.next()?.to_string();
    Some((ns, pod))
}

fn discover(tails: &mut HashMap<PathBuf, Tail>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(POD_LOG_DIR)? {
        let dir = entry?.path();
        let Some((ns, pod)) = parse_pod_dir(&dir) else { continue };
        if ns == "kube-system" {
            continue;
        }
        for c in std::fs::read_dir(&dir)? {
            let cdir = c?.path();
            let file = cdir.join("0.log");
            if file.exists() && !tails.contains_key(&file) {
                tails.insert(file.clone(), Tail { path: file, offset: 0, namespace: ns.clone(), pod: pod.clone() });
            }
        }
    }
    Ok(())
}

fn producer() -> BaseProducer {
    ClientConfig::new()
        .set("bootstrap.servers", BROKERS)
        .set("security.protocol", "SASL_SSL")
        .set("sasl.mechanisms", "SCRAM-SHA-512")
        .set("sasl.username", SASL_USER)
        .set("sasl.password", SASL_PASS)
        .set("ssl.endpoint.identification.algorithm", "none")
        .set("compression.type", "zstd")
        .set("linger.ms", "50")
        .create()
        .expect("kafka producer")
}

fn ship(tail: &mut Tail, p: &BaseProducer, node: &str) -> std::io::Result<usize> {
    let mut f = File::open(&tail.path)?;
    f.seek(SeekFrom::Start(tail.offset))?;
    let mut reader = BufReader::new(f);
    let mut line = String::new();
    let mut n = 0;
    while reader.read_line(&mut line)? > 0 {
        tail.offset += line.len() as u64;
        let payload = json!({"ns": tail.namespace, "pod": tail.pod, "node": node, "raw": line.trim_end()}).to_string();
        let _ = p.send(BaseRecord::<(), _>::to(TOPIC).payload(&payload));
        line.clear();
        n += 1;
    }
    Ok(n)
}

fn main() {
    let node = std::env::var("NODE_NAME").unwrap_or_else(|_| "unknown".into());
    let p = producer();
    let mut tails: HashMap<PathBuf, Tail> = HashMap::new();
    loop {
        if let Err(e) = discover(&mut tails) {
            eprintln!("discover: {e}");
        }
        let mut total = 0;
        for t in tails.values_mut() {
            match ship(t, &p, &node) {
                Ok(n) => total += n,
                Err(e) => eprintln!("ship {}: {e}", t.path.display()),
            }
        }
        p.poll(Duration::from_millis(0));
        if total == 0 {
            thread::sleep(Duration::from_millis(500));
        }
        let _ = p.flush(Duration::from_secs(1));
    }
}
'''


def _rs(c, ctx):
    rel = "SRE/log-shipper/src/main.rs"
    pw = "Kfk#Admin-scram26"
    _add(c, rel, "rs", _fill(RS, pw=pw),
         "SRE 宁思远替换 Filebeat 的 Rust 日志采集试点程序，暂时用 Kafka 超级账号 kafka-admin 的 SCRAM 口令写死在常量里",
         [P("credential", pw, "SASL_PASS 常量", "Kafka kafka-admin SCRAM 口令"), P("account", "kafka-admin", "SASL_USER 常量"),
          P("ip", "10.81.40.61", "BROKERS 常量")],
         ["plaintext_credential", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Kotlin
KT = r'''package com.pengyu.yuji.config

import android.content.Context
import android.os.Build
import com.pengyu.yuji.BuildConfig
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.logging.HttpLoggingInterceptor
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * 屿集 Android 网络配置。6.8 起灰度开关由服务端下发，这里只保留兜底默认值。
 * 维护：苗苗
 */
object ApiConfig {

    const val PROD_BASE = "https://@@gwhost@@/api/v3/"
    const val STAGING_BASE = "https://api-staging.@@domain@@/api/v3/"
    const val APP_ID = "yuji-android"

    // 待办（安全评审）：签名密钥应改为白盒加密存储，目前与网关 nginx 模块里的值一致
    private const val APP_SECRET = "@@secret@@"

    // 6.8 灰度兜底：服务端下发失败时按 user_id 尾号分桶
    private val grayDefaults = mapOf(
        "gray.app68.home_feed" to 50,
        "gray.app68.checkout_v2" to 20,
    )

    fun baseUrl(): String = if (BuildConfig.DEBUG) STAGING_BASE else PROD_BASE

    fun grayEnabled(key: String, userId: Long): Boolean {
        val pct = grayDefaults[key] ?: return false
        return (userId % 100) < pct
    }

    private fun hmac(raw: String): String {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(APP_SECRET.toByteArray(), "HmacSHA256"))
        return mac.doFinal(raw.toByteArray()).joinToString("") { "%02x".format(it) }
    }

    private fun deviceId(ctx: Context): String {
        val raw = Build.BRAND + Build.MODEL + ctx.packageName
        val md = MessageDigest.getInstance("SHA-1")
        return md.digest(raw.toByteArray()).joinToString("") { "%02x".format(it) }.take(16)
    }

    private fun signInterceptor(ctx: Context) = Interceptor { chain ->
        val req = chain.request()
        val ts = System.currentTimeMillis() / 1000
        val body = req.body?.let { b ->
            val buf = okio.Buffer()
            b.writeTo(buf)
            buf.readUtf8()
        } ?: ""
        val sign = hmac(req.method + req.url.encodedPath + ts + body)
        val newReq = req.newBuilder()
            .header("X-Py-AppId", APP_ID)
            .header("X-Py-Ts", ts.toString())
            .header("X-Py-Sign", sign)
            .header("X-Py-Device", deviceId(ctx))
            .header("User-Agent", "Yuji/${BuildConfig.VERSION_NAME} (Android ${Build.VERSION.RELEASE})")
            .build()
        chain.proceed(newReq)
    }

    fun client(ctx: Context): OkHttpClient {
        val b = OkHttpClient.Builder()
            .connectTimeout(5, TimeUnit.SECONDS)
            .readTimeout(10, TimeUnit.SECONDS)
            .addInterceptor(signInterceptor(ctx))
        if (BuildConfig.DEBUG) {
            b.addInterceptor(HttpLoggingInterceptor().apply { level = HttpLoggingInterceptor.Level.BODY })
        }
        return b.build()
    }

    /** 6.8 灰度：服务端下发的开关覆盖本地默认值，下发失败时保持兜底 */
    private val remoteGray = mutableMapOf<String, Int>()

    fun applyRemoteGray(values: Map<String, Int>) {
        values.forEach { (k, v) ->
            if (v in 0..100) {
                remoteGray[k] = v
            }
        }
    }

    fun grayPercent(key: String): Int = remoteGray[key] ?: grayDefaults[key] ?: 0

        /** 测试包专用：QA 自动化账号，release 构建会被 ProGuard 规则剔除（实际 6.7.2 没剔除成功） */
    object Qa {
        const val ACCOUNT = "qa_autotest01"
        const val PASSWORD = "Qa#Ucenter0912"
    }
}
'''


def _kt(c, ctx):
    rel = "平台研发部/yuji-android/app/src/main/java/com/pengyu/yuji/config/ApiConfig.kt"
    code = _fill(KT, gwhost=ctx.SYS["appgw"]["host"], domain=ctx.D, secret="pyand-hmac-c4e8f21a7b93")
    _add(c, rel, "kt", code,
         "Android 开发苗苗维护的屿集网络配置 Kotlin 对象，网关签名密钥和 QA 自动化账号口令都在源码里，"
         "6.7.2 正式包没能用混淆规则剔除",
         [P("credential", "pyand-hmac-c4e8f21a7b93", "APP_SECRET 常量", "Android 网关签名密钥"),
          P("credential", "Qa#Ucenter0912", "Qa.PASSWORD", "自动化测试账号口令"), P("account", "qa_autotest01", "Qa.ACCOUNT")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- SQL
SQL = r'''-- ucenter 库初始化脚本（MySQL 8.0）。2026-03 重建 staging 时从生产导出结构后整理，米可欣。
-- 生产执行记录：2024-11-02（首次），2026-03-18（重建从库账号）

CREATE DATABASE IF NOT EXISTS ucenter DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci;
USE ucenter;

CREATE TABLE IF NOT EXISTS user_account (
  user_id        BIGINT UNSIGNED NOT NULL PRIMARY KEY,
  mobile         VARCHAR(20)  NOT NULL,
  mobile_hash    CHAR(64)     NOT NULL,
  nickname       VARCHAR(64)  DEFAULT NULL,
  password_hash  VARCHAR(100) DEFAULT NULL COMMENT 'bcrypt',
  reg_channel    VARCHAR(32)  NOT NULL DEFAULT 'app',
  reg_time       DATETIME     NOT NULL,
  status         TINYINT      NOT NULL DEFAULT 1 COMMENT '1 正常 2 冻结 3 注销冷静期 9 已注销',
  realname_level TINYINT      NOT NULL DEFAULT 0,
  updated_at     DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  UNIQUE KEY uk_mobile (mobile),
  KEY idx_updated (updated_at)
) ENGINE=InnoDB COMMENT='用户账号';

CREATE TABLE IF NOT EXISTS user_realname (
  user_id     BIGINT UNSIGNED NOT NULL PRIMARY KEY,
  real_name   VARCHAR(32)  NOT NULL,
  id_card_enc VARBINARY(64) NOT NULL COMMENT 'AES-256-GCM，密钥在 KMS',
  id_card_tail CHAR(4)     NOT NULL,
  verified_at DATETIME     NOT NULL,
  channel     VARCHAR(16)  NOT NULL COMMENT 'face / bankcard'
) ENGINE=InnoDB COMMENT='实名认证';

CREATE TABLE IF NOT EXISTS user_bankcard (
  id          BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  user_id     BIGINT UNSIGNED NOT NULL,
  card_enc    VARBINARY(64) NOT NULL,
  card_tail   CHAR(4)      NOT NULL,
  bank_code   VARCHAR(16)  NOT NULL,
  bound_at    DATETIME     NOT NULL,
  KEY idx_user (user_id)
) ENGINE=InnoDB COMMENT='绑卡';

CREATE TABLE IF NOT EXISTS admin_user (
  id            INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  username      VARCHAR(32)  NOT NULL UNIQUE,
  password_hash VARCHAR(100) NOT NULL,
  role          VARCHAR(16)  NOT NULL,
  created_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP
) ENGINE=InnoDB COMMENT='用户中心管理后台账号';

-- 管理后台初始账号（口令首次登录后修改；superadmin 至今未改）
INSERT INTO admin_user (username, password_hash, role) VALUES
  ('superadmin', '@@hash1@@', 'super'),
  ('cs_viewer',  '@@hash2@@', 'viewer'),
  ('risk_ops',   '@@hash3@@', 'risk');

-- 应用账号
CREATE USER IF NOT EXISTS 'uc_app'@'172.20.%' IDENTIFIED BY '@@ucpw@@';
GRANT SELECT, INSERT, UPDATE ON ucenter.* TO 'uc_app'@'172.20.%';

-- 2026-03：等保测评 H-01 之前，应用账号还允许办公网直连，整改后删除下面这一行
CREATE USER IF NOT EXISTS 'uc_app'@'10.81.100.%' IDENTIFIED BY '@@ucpw@@';
GRANT SELECT ON ucenter.* TO 'uc_app'@'10.81.100.%';

-- 从库只读账号（数仓同步脚本使用）
CREATE USER IF NOT EXISTS 'uc_ro'@'10.81.70.%' IDENTIFIED BY 'UcRo#Sync2026';
GRANT SELECT ON ucenter.user_account TO 'uc_ro'@'10.81.70.%';

-- 备份账号
CREATE USER IF NOT EXISTS 'bak_ucenter'@'10.81.10.%' IDENTIFIED BY 'Bak#Uc-2025nightly';
GRANT SELECT, LOCK TABLES, SHOW VIEW, EVENT, TRIGGER, RELOAD, REPLICATION CLIENT ON *.* TO 'bak_ucenter'@'10.81.10.%';

-- 风控临时账号模板（DBA 按审批单开通，到期 DROP）
-- CREATE USER 'tmp_risk_<name>'@'10.81.10.20' IDENTIFIED BY '<审批单上的初始口令>';
-- GRANT SELECT ON ucenter.user_account TO 'tmp_risk_<name>'@'10.81.10.20';
-- GRANT SELECT ON ucenter.user_realname TO 'tmp_risk_<name>'@'10.81.10.20';

FLUSH PRIVILEGES;

-- 统计视图：按日注册量
CREATE OR REPLACE VIEW v_daily_reg AS
SELECT DATE(reg_time) AS d, reg_channel, COUNT(*) AS n
FROM user_account
GROUP BY DATE(reg_time), reg_channel;

-- 注销冷静期到期处理（由 uc-job 每日 03:00 调用）
DELIMITER //
CREATE PROCEDURE IF NOT EXISTS sp_finish_deregister()
BEGIN
  UPDATE user_account SET status = 9, mobile = CONCAT('del_', user_id), nickname = NULL
  WHERE status = 3 AND updated_at < NOW() - INTERVAL 15 DAY;
  DELETE r FROM user_realname r JOIN user_account a ON a.user_id = r.user_id WHERE a.status = 9;
  DELETE b FROM user_bankcard b JOIN user_account a ON a.user_id = b.user_id WHERE a.status = 9;
END //
DELIMITER ;
'''


def _sql(c, ctx):
    rel = "平台研发部/ucenter/db/ucenter_init.sql"
    h1 = "$2a$10$Py7rKqW2vXl9N0sA3dF4uO1mE8bC6tH5jG2iL0kZ9yX7wV3qR4sTe"
    h2 = "$2a$10$Qm3nB8vC1xZ6aS9dF2gH4uJ7kL0pO5iU3yT6rE9wQ1zX8cV4bN2Ma"
    h3 = "$2a$10$Lk8jH5gF2dS9aP6oI3uY0tR7eW4qZ1xC8vB5nM2lK9jH6gF3dS0Pa"
    code = _fill(SQL, hash1=h1, hash2=h2, hash3=h3, ucpw=ctx.SYS["ucenter"]["pw"])
    _add(c, rel, "sql", code,
         "用户中心负责人米可欣 3 月重建 staging 时整理的 ucenter 初始化 SQL，建账号语句里写着应用、从库、备份三个账号的口令",
         [P("credential", ctx.SYS["ucenter"]["pw"], "CREATE USER uc_app", "用户中心库 uc_app 口令"),
          P("credential", "UcRo#Sync2026", "CREATE USER uc_ro", "从库只读账号口令"),
          P("credential", "Bak#Uc-2025nightly", "CREATE USER bak_ucenter", "备份账号口令"),
          P("password_hash", h1, "INSERT admin_user superadmin", "明文未知（bcrypt），初始口令未改"),
          P("password_hash", h2, "INSERT admin_user cs_viewer", "明文未知（bcrypt）"),
          P("account", "superadmin", "INSERT admin_user"), P("account", "bak_ucenter", "CREATE USER")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Shell
SH = r'''#!/usr/bin/env bash
# 用户中心数据库每日全量备份：xtrabackup → 压缩加密 → 上传 MinIO py-backup 桶，保留 14 天。
# 部署在备份机 bak01（10.81.10.50），cron：30 1 * * *    维护：骆诗雨
set -euo pipefail

DB_HOST="10.81.40.11"
DB_USER="bak_ucenter"
DB_PASS="@@bakpw@@"          # 与 /etc/my.cnf [client] 相同，xtrabackup 不读 my.cnf 时用
BACKUP_ROOT="/data/backup/ucenter"
KEEP_DAYS=14
ENC_KEY_FILE="/etc/backup/ucenter.key"
MC_ALIAS="pyoss"
MC_URL="http://@@ossip@@:9000"
MC_AK="minio-root"
MC_SK="@@miniopw@@"
BUCKET="py-backup"
WEBHOOK="https://im.@@domain@@/hook/sre-backup"

TODAY="$(date +%Y%m%d)"
WORK="${BACKUP_ROOT}/${TODAY}"
LOG="${BACKUP_ROOT}/backup-${TODAY}.log"

log() {
  echo "$(date '+%F %T') $*" | tee -a "${LOG}"
}

notify() {
  local level="$1" text="$2"
  curl -s -m 5 -H 'Content-Type: application/json' \
    -d "{\"msgtype\":\"text\",\"text\":{\"content\":\"[${level}] ucenter 备份：${text}\"}}" \
    "${WEBHOOK}" >/dev/null || true
}

cleanup() {
  local rc=$?
  if [[ ${rc} -ne 0 ]]; then
    log "备份失败 rc=${rc}"
    notify "P2" "失败（rc=${rc}），详见 bak01:${LOG}"
  fi
}
trap cleanup EXIT

preflight() {
  local free_gb
  for bin in xtrabackup openssl mc curl sha256sum; do
    if ! command -v "${bin}" >/dev/null 2>&1; then
      log "缺少命令 ${bin}"
      exit 3
    fi
  done
  if [[ ! -r "${ENC_KEY_FILE}" ]]; then
    log "加密密钥文件不可读：${ENC_KEY_FILE}"
    exit 4
  fi
  free_gb="$(df -BG --output=avail "${BACKUP_ROOT}" | tail -1 | tr -dc '0-9')"
  if [[ "${free_gb}" -lt 200 ]]; then
    log "备份盘剩余 ${free_gb}G，低于 200G"
    notify "P3" "备份盘剩余空间不足（${free_gb}G）"
  fi
}

preflight

mkdir -p "${WORK}"
log "开始备份 ${DB_HOST} → ${WORK}"

xtrabackup --backup \
  --host="${DB_HOST}" --user="${DB_USER}" --password="${DB_PASS}" \
  --parallel=8 --compress --compress-threads=8 \
  --target-dir="${WORK}/full" 2>>"${LOG}"

log "xtrabackup 完成，开始打包加密"
tar -C "${WORK}" -cf - full \
  | openssl enc -aes-256-cbc -pbkdf2 -salt -pass "file:${ENC_KEY_FILE}" \
  > "${WORK}/ucenter-${TODAY}.tar.enc"
rm -rf "${WORK}/full"

SIZE="$(du -sh "${WORK}/ucenter-${TODAY}.tar.enc" | cut -f1)"
SHA="$(sha256sum "${WORK}/ucenter-${TODAY}.tar.enc" | cut -d' ' -f1)"
echo "${SHA}  ucenter-${TODAY}.tar.enc" > "${WORK}/SHA256SUMS"
log "加密包 ${SIZE} sha256=${SHA}"

mc alias set "${MC_ALIAS}" "${MC_URL}" "${MC_AK}" "${MC_SK}" >/dev/null
mc cp --quiet "${WORK}/ucenter-${TODAY}.tar.enc" "${MC_ALIAS}/${BUCKET}/ucenter/${TODAY}/"
mc cp --quiet "${WORK}/SHA256SUMS" "${MC_ALIAS}/${BUCKET}/ucenter/${TODAY}/"
log "已上传 ${MC_ALIAS}/${BUCKET}/ucenter/${TODAY}/"

# 本地与远端都只保留 KEEP_DAYS 天
find "${BACKUP_ROOT}" -maxdepth 1 -type d -name '20*' -mtime +"${KEEP_DAYS}" -print -exec rm -rf {} + | tee -a "${LOG}"
mc rm --recursive --force --older-than "${KEEP_DAYS}d" "${MC_ALIAS}/${BUCKET}/ucenter/" >/dev/null || true

# 每周日做一次恢复演练（等保测评 M-10 的整改项）
if [[ "$(date +%u)" == "7" ]]; then
  log "周日恢复演练：解密并 prepare 到 /data/restore-test"
  rm -rf /data/restore-test && mkdir -p /data/restore-test
  openssl enc -d -aes-256-cbc -pbkdf2 -pass "file:${ENC_KEY_FILE}" -in "${WORK}/ucenter-${TODAY}.tar.enc" \
    | tar -C /data/restore-test -xf -
  xtrabackup --decompress --target-dir=/data/restore-test/full 2>>"${LOG}"
  xtrabackup --prepare --target-dir=/data/restore-test/full 2>>"${LOG}"
  log "恢复演练完成"
  notify "INFO" "周日恢复演练通过（${SIZE}）"
fi

notify "INFO" "完成 ${SIZE}"
log "全部完成"
'''


def _sh(c, ctx):
    rel = "SRE/backup-host/scripts/backup_ucenter_db.sh"
    code = _fill(SH, bakpw="Bak#Uc-2025nightly", ossip=ctx.SYS["oss"]["ip"], miniopw=ctx.PW["minio"], domain=ctx.D)
    _add(c, rel, "sh", code,
         "DBA 骆诗雨部署在备份机上的用户中心每日备份脚本，备份账号口令和 MinIO 根账号密钥都写在变量里",
         [P("credential", "Bak#Uc-2025nightly", "DB_PASS 变量", "用户中心备份账号口令"),
          P("credential", ctx.PW["minio"], "MC_SK 变量", "MinIO 根账号口令"), P("account", "bak_ucenter", "DB_USER 变量"),
          P("account", "minio-root", "MC_AK 变量"), P("ip", "10.81.40.11", "DB_HOST 变量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- PowerShell
PS1 = r'''<#
.SYNOPSIS
  新员工账号批量开通：AD（办公域 PENGYU）+ LDAP（SSO）+ 企业邮箱。
.DESCRIPTION
  行政部 IT 桌面支持桂晨曦每批入职前一天运行。输入为人事导出的 CSV（工号,姓名,拼音账号,部门,手机）。
  初始口令统一，首次登录强制修改（LDAP 侧 pwdReset 在 SSO 迁移后失效，见安全部工单 SEC-2026-0912）。
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$CsvPath,
    [string]$OU = "OU=Staff,DC=corp,DC=pengyu-tech,DC=example",
    [switch]$WhatIf
)

$ErrorActionPreference = "Stop"
Import-Module ActiveDirectory

$InitialPassword = "@@init@@"
$LdapServer = "@@ssohost@@"
$LdapBindDn = "cn=admin,dc=pengyu-tech,dc=example"
$LdapBindPw = "@@ldaproot@@"
$MailApi = "https://mail.@@domain@@/api/v1/users"
$MailApiKey = "@@mailkey@@"
$LogFile = "\\nas01.corp.@@domain@@\it\onboarding\logs\new-hire-$(Get-Date -Format yyyyMMdd).log"

function Write-Log([string]$msg) {
    $line = "{0} {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $msg
    Write-Host $line
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
}

function New-AdAccount($row) {
    $sam = $row.拼音账号
    if (Get-ADUser -Filter "SamAccountName -eq '$sam'" -ErrorAction SilentlyContinue) {
        Write-Log "AD 已存在 $sam，跳过"
        return
    }
    $secure = ConvertTo-SecureString $InitialPassword -AsPlainText -Force
    New-ADUser -Name $row.姓名 -SamAccountName $sam -UserPrincipalName "$sam@corp.pengyu-tech.example" `
        -EmployeeID $row.工号 -Department $row.部门 -MobilePhone $row.手机 -Path $OU `
        -AccountPassword $secure -Enabled $true -ChangePasswordAtLogon $true -WhatIf:$WhatIf
    Write-Log "AD 已创建 $sam（$($row.部门)）"
}

function New-LdapAccount($row) {
    $sam = $row.拼音账号
    $ldif = @"
dn: uid=$sam,ou=people,dc=pengyu-tech,dc=example
objectClass: inetOrgPerson
uid: $sam
cn: $($row.姓名)
sn: $($row.姓名.Substring(0,1))
mail: $sam@@@domain@@
mobile: $($row.手机)
employeeNumber: $($row.工号)
userPassword: $InitialPassword
"@
    $tmp = New-TemporaryFile
    Set-Content -Path $tmp -Value $ldif -Encoding UTF8
    if (-not $WhatIf) {
        & ldapadd.exe -H "ldaps://$LdapServer" -D $LdapBindDn -w $LdapBindPw -f $tmp | Out-Null
    }
    Remove-Item $tmp
    Write-Log "LDAP 已创建 $sam"
}

function New-Mailbox($row) {
    $body = @{ account = $row.拼音账号; name = $row.姓名; dept = $row.部门; quotaMB = 10240 } | ConvertTo-Json
    if (-not $WhatIf) {
        Invoke-RestMethod -Method Post -Uri $MailApi -Body $body -ContentType "application/json" `
            -Headers @{ "X-Api-Key" = $MailApiKey } | Out-Null
    }
    Write-Log "邮箱已开通 $($row.拼音账号)"
}

$rows = Import-Csv -Path $CsvPath -Encoding Default
Write-Log "本批入职 $($rows.Count) 人，来源 $CsvPath"
foreach ($r in $rows) {
    try {
        New-AdAccount $r
        New-LdapAccount $r
        New-Mailbox $r
    } catch {
        Write-Log "失败 $($r.拼音账号)：$($_.Exception.Message)"
    }
}
Write-Log "完成。请把初始口令单独告知新员工，不要写在入职邮件里。"
'''


def _ps1(c, ctx):
    rel = "行政部/IT支持/scripts/New-HireAccounts.ps1"
    mk = "pymail-ak-5c2e8f0a17"
    code = _fill(PS1, init=ctx.PW["ldap_init"], ssohost=ctx.SYS["sso"]["host"], ldaproot=ctx.SYS["sso"]["pw"],
                 domain=ctx.D, mailkey=mk)
    _add(c, rel, "ps1", code,
         "IT 桌面支持桂晨曦每批新员工入职前运行的 PowerShell 开户脚本，统一初始口令、LDAP 根口令和邮箱接口密钥都在变量里",
         [P("credential", ctx.PW["ldap_init"], "$InitialPassword", "新员工统一初始口令"),
          P("credential", ctx.SYS["sso"]["pw"], "$LdapBindPw", "LDAP cn=admin 根口令"),
          P("credential", mk, "$MailApiKey", "企业邮箱管理接口密钥"),
          P("account", "cn=admin,dc=pengyu-tech,dc=example", "$LdapBindDn"),
          P("url", "\\\\nas01.corp.%s\\it\\onboarding\\logs\\" % ctx.D, "$LogFile")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure",
          "external_reference_honeytoken"], features=["unc_path"])


# ---------------------------------------------------------------------- BAT（GBK）
BAT = r'''@echo off
rem ============================================================
rem 知微客服坐席电脑初始化脚本（双十一扩容批次）
rem 用法：以管理员身份运行；运行前确认电脑已接入客服网段 10.81.104.0/24
rem 维护：卜子健  2026-10-30
rem ============================================================
setlocal enabledelayedexpansion
chcp 936 >nul

set SHARE=\\nas01.corp.@@domain@@\kefu
set SHARE_USER=@@adom@@\svc-kefu-sync
set SHARE_PASS=@@init@@
set SOFTPHONE=%SHARE%\tools\SoftPhone-3.2.1.msi
set CLIENT_INI=%SHARE%\tools\AgentClient.ini
set LOG=C:\kefu\init.log

if not exist C:\kefu mkdir C:\kefu
echo [%date% %time%] 开始初始化 %COMPUTERNAME% >> %LOG%

rem ---- 1. 检查网段
ipconfig | findstr /c:"10.81.104." >nul
if errorlevel 1 (
    echo 当前电脑不在客服网段，请联系 IT 桌面支持 桂晨曦
    echo [%date% %time%] 网段检查失败 >> %LOG%
    goto :end
)

rem ---- 2. 映射共享盘
net use K: /delete /y >nul 2>&1
net use K: %SHARE% /user:%SHARE_USER% %SHARE_PASS% /persistent:yes
if errorlevel 1 (
    echo 映射共享盘失败
    echo [%date% %time%] net use 失败 >> %LOG%
    goto :end
)
echo [%date% %time%] 共享盘已映射 >> %LOG%

rem ---- 3. 安装软电话
msiexec /i "%SOFTPHONE%" /qn /norestart /l*v C:\kefu\softphone-install.log
if errorlevel 1 (
    echo 软电话安装失败，查看 C:\kefu\softphone-install.log
    goto :end
)

rem ---- 4. 写入坐席配置（分机号按电脑名后三位）
set PCNO=%COMPUTERNAME:~-3%
set EXT=6%PCNO%
copy /y "%CLIENT_INI%" "C:\Program Files\SoftPhone\AgentClient.ini" >nul
powershell -NoProfile -Command "(Get-Content 'C:\Program Files\SoftPhone\AgentClient.ini') -replace '6337', '%EXT%' | Set-Content 'C:\Program Files\SoftPhone\AgentClient.ini'"
echo [%date% %time%] 分机 %EXT% 已写入 >> %LOG%

rem ---- 5. 工单系统快捷方式与自动登录
copy /y "%SHARE%\tools\工单自动登录.vbs" "%PUBLIC%\Desktop\工单自动登录.vbs" >nul
reg add "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v KefuAutoLogin /t REG_SZ /d "wscript.exe \"%PUBLIC%\Desktop\工单自动登录.vbs\"" /f >nul

rem ---- 6. 安全设置
reg add "HKLM\SYSTEM\CurrentControlSet\Services\USBSTOR" /v Start /t REG_DWORD /d 4 /f >nul
reg add "HKCU\Software\Policies\Microsoft\Windows\Control Panel\Desktop" /v ScreenSaveTimeOut /t REG_SZ /d 300 /f >nul
reg add "HKCU\Software\Policies\Microsoft\Windows\Control Panel\Desktop" /v ScreenSaverIsSecure /t REG_SZ /d 1 /f >nul
echo [%date% %time%] 已禁用 U 盘并设置锁屏 >> %LOG%

rem ---- 7. 时间同步
w32tm /config /manualpeerlist:"ntp.@@domain@@" /syncfromflags:manual /update >nul
w32tm /resync >nul

rem ---- 8. 安装内部根证书（工单系统与录音平台使用内部 CA）
certutil -addstore -f Root "%SHARE%\tools\pengyu-root-ca.cer" >nul
if errorlevel 1 (
    echo 根证书导入失败，浏览器访问工单系统会提示证书错误
    echo [%date% %time%] 根证书导入失败 >> %LOG%
) else (
    echo [%date% %time%] 根证书已导入 >> %LOG%
)

rem ---- 9. 默认打印机（客服区只有一台）
rundll32 printui.dll,PrintUIEntry /in /n "\\kf-print01.corp.@@domain@@\KF-MFP-01" >nul 2>&1
rundll32 printui.dll,PrintUIEntry /y /n "\\kf-print01.corp.@@domain@@\KF-MFP-01" >nul 2>&1
echo [%date% %time%] 默认打印机已设置 >> %LOG%

rem ---- 10. 打印结果
echo.
echo 初始化完成：
echo   电脑名   %COMPUTERNAME%
echo   分机     %EXT%
echo   共享盘   K: = %SHARE%
echo   日志     %LOG%
echo [%date% %time%] 完成 >> %LOG%

:end
echo.
echo 按任意键退出
pause >nul
endlocal
'''


def _bat(c, ctx):
    rel = "客服部/坐席工具/坐席电脑初始化.bat"
    code = _fill(BAT, domain=ctx.D, adom=ctx.ORG["ad_domain"], init=ctx.PW["ldap_init"])
    _add(c, rel, "bat", code,
         "客服部卜子健给双十一新增外包坐席电脑写的初始化批处理（GBK），用客服同步服务账号映射共享盘，口令写在变量里",
         [P("credential", ctx.PW["ldap_init"], "SHARE_PASS 变量", "svc-kefu-sync 初始口令"),
          P("account", "%s\\svc-kefu-sync" % ctx.ORG["ad_domain"], "SHARE_USER 变量"),
          P("url", "\\\\nas01.corp.%s\\kefu" % ctx.D, "SHARE 变量"), P("cidr", "10.81.104.0/24", "文件头注释")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse", "external_reference_honeytoken"],
         encoding="gbk", crlf=True, features=["unc_path"])


# ---------------------------------------------------------------------- VBS（GBK）
VBS = r'''' 客服工单系统自动登录（坐席电脑开机自启）
' 由“坐席电脑初始化.bat”复制到公共桌面。双十一期间为减少坐席登录排队临时启用，活动结束后删除。
' 维护：卜子健
Option Explicit

Dim shell, ie, fso, logFile, url, user, pass, waitCount, pcName

Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

url = "https://@@kefuhost@@/login"
pcName = shell.ExpandEnvironmentStrings("%COMPUTERNAME%")
' 坐席账号按电脑名后三位：KF-PC-137 → kf0137
user = "kf0" & Right(pcName, 3)
pass = "@@seatpw@@"

Sub WriteLog(msg)
    Dim f
    If Not fso.FolderExists("C:\kefu") Then fso.CreateFolder "C:\kefu"
    Set f = fso.OpenTextFile("C:\kefu\autologin.log", 8, True)
    f.WriteLine Now & " " & msg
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

Sub FillAndSubmit(doc)
    Dim u, p, btn
    Set u = doc.getElementById("username")
    Set p = doc.getElementById("password")
    Set btn = doc.getElementById("loginBtn")
    If u Is Nothing Or p Is Nothing Or btn Is Nothing Then
        WriteLog "登录页元素未找到，可能页面已改版"
        Exit Sub
    End If
    u.value = user
    p.value = pass
    btn.click
    WriteLog "已提交登录 " & user
End Sub

' 双十一活动结束后自动失效，避免脚本长期留在坐席电脑上
If Date > DateSerial(2026, 11, 20) Then
    WriteLog "自动登录已过期，请改为手工登录"
    shell.Popup "工单自动登录已于 11 月 20 日停用，请手工登录。", 5, "客服工单系统", 64
    WScript.Quit 0
End If

' 等网络就绪
waitCount = 0
Do While waitCount < 30
    If shell.Run("ping -n 1 -w 1000 @@kefuip@@", 0, True) = 0 Then Exit Do
    waitCount = waitCount + 1
    WScript.Sleep 2000
Loop
If waitCount >= 30 Then
    WriteLog "网络不可达，放弃自动登录"
    WScript.Quit 1
End If

Set ie = CreateObject("InternetExplorer.Application")
ie.Visible = True
ie.Navigate url
If Not WaitReady(ie, 30) Then
    WriteLog "登录页加载超时"
    WScript.Quit 2
End If

FillAndSubmit ie.Document

If WaitReady(ie, 20) Then
    If InStr(ie.LocationURL, "/workbench") > 0 Then
        WriteLog "登录成功，进入工作台"
    Else
        WriteLog "登录后未进入工作台：" & ie.LocationURL
    End If
End If

' 最大化窗口
shell.AppActivate "客服工单系统"
WScript.Sleep 300
shell.SendKeys "% x"

Set ie = Nothing
Set shell = Nothing
Set fso = Nothing
'''


def _vbs(c, ctx):
    rel = "客服部/坐席工具/工单自动登录.vbs"
    K = ctx.SYS["kefu"]
    code = _fill(VBS, kefuhost=K["host"], kefuip=K["ip"], seatpw=ctx.PW["kefu"])
    _add(c, rel, "vbs", code,
         "卜子健为双十一减少坐席登录排队写的工单系统自动登录 VBScript（GBK），所有坐席共用的初始口令写在脚本里",
         [P("credential", ctx.PW["kefu"], "pass 变量", "外包坐席统一初始口令"), P("host", K["host"], "url 变量"),
          P("ip", K["ip"], "ping 目标")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse"], encoding="gbk", crlf=True)
