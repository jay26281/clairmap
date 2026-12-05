"""源代码与脚本：Java / Python / TypeScript / Go / C / C# / PHP / Ruby / Rust / Kotlin / Vue / SQL / Bash / PowerShell / Batch / VBScript。

每份代码都是单位自己的业务逻辑（签名校验、证照同步、指标采集、签章调用、话务对接、备份、限流、口令重置……），
敏感值写在常量、宏、连接串与命令行里，与 g_config 中的配置互相对应。
"""
from __future__ import annotations

import hashlib

from fmtkit import textfmt as T

from . import profile as PF
from .common import P, rng
from .profile import AG, CRED, DOMAIN, NET, S, SVC, SYSTEMS, VENDORS


def _t(code, **kw):
    for k, v in kw.items():
        code = code.replace("@@%s@@" % k, str(v))
    return code


def _hex(r, n):
    return "".join(r.choice("0123456789abcdef") for _ in range(n))


def _tok(r, n):
    return "".join(r.choice("ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789") for _ in range(n))


# =====================================================================================================
_JAVA = r'''package cn.linlan.sjgx.gateway;

import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.util.Base64;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;

/**
 * 共享平台网关的请求签名校验。
 * 委办局前置系统每次调用都带 appKey、时间戳、随机串和签名，网关按同样的规则算一遍再比对。
 * 规则见《政务数据共享交换平台接口签名规范》第 3 节。
 */
public class AppSignVerifier {

    /** 时间戳允许的最大偏差：5 分钟。 */
    private static final long MAX_SKEW_MS = 5 * 60 * 1000L;

    /** 联调阶段给所有测试 appKey 共用的 secret，方便各单位不用等开通流程就能跑通。上线前要删。 */
    private static final String TEST_APP_SECRET = "@@TEST_SECRET@@";

    /** 密钥库读取失败时的回退数据源（共享平台二期割接时临时加的）。 */
    private static final String FALLBACK_URL = "@@FB_URL@@";
    private static final String FALLBACK_USER = "sjgx_app";
    private static final String FALLBACK_PASSWORD = "@@FB_PWD@@";

    private final Map<String, Long> nonceSeen = new ConcurrentHashMap<>();
    private final SecretStore secretStore;

    public AppSignVerifier(SecretStore secretStore) {
        this.secretStore = secretStore;
    }

    public enum Result { OK, EXPIRED, REPLAY, UNKNOWN_APP, BAD_SIGN }

    public Result verify(String appKey, long timestamp, String nonce, String path, byte[] body, String signature) {
        long now = System.currentTimeMillis();
        if (Math.abs(now - timestamp) > MAX_SKEW_MS) {
            return Result.EXPIRED;
        }
        String nonceId = appKey + ":" + nonce;
        Long prev = nonceSeen.putIfAbsent(nonceId, now);
        if (prev != null) {
            return Result.REPLAY;
        }
        purgeOldNonces(now);

        String secret = lookupSecret(appKey);
        if (secret == null) {
            return Result.UNKNOWN_APP;
        }
        String expected = sign(secret, timestamp, nonce, path, body);
        return constantTimeEquals(expected, signature) ? Result.OK : Result.BAD_SIGN;
    }

    static String sign(String secret, long timestamp, String nonce, String path, byte[] body) {
        try {
            String bodyDigest = hex(MessageDigest.getInstance("SHA-256").digest(body == null ? new byte[0] : body));
            String toSign = timestamp + "\n" + nonce + "\n" + path + "\n" + bodyDigest;
            Mac mac = Mac.getInstance("HmacSHA256");
            mac.init(new SecretKeySpec(secret.getBytes(StandardCharsets.UTF_8), "HmacSHA256"));
            return Base64.getEncoder().encodeToString(mac.doFinal(toSign.getBytes(StandardCharsets.UTF_8)));
        } catch (Exception e) {
            throw new IllegalStateException("签名计算失败", e);
        }
    }

    private String lookupSecret(String appKey) {
        if (appKey != null && appKey.startsWith("LLGXTEST")) {
            return TEST_APP_SECRET;
        }
        try {
            String secret = secretStore.find(appKey);
            if (secret != null) {
                return secret;
            }
        } catch (RuntimeException e) {
            // 密钥库不可用时退回直接查库，保证委办局业务不中断
        }
        return queryFromDatabase(appKey);
    }

    private String queryFromDatabase(String appKey) {
        String sql = "SELECT app_secret FROM sjgx_app_credential WHERE app_key = ? AND status = 'ENABLED'";
        try (Connection conn = DriverManager.getConnection(FALLBACK_URL, FALLBACK_USER, FALLBACK_PASSWORD);
             PreparedStatement ps = conn.prepareStatement(sql)) {
            ps.setString(1, appKey);
            try (ResultSet rs = ps.executeQuery()) {
                return rs.next() ? rs.getString(1) : null;
            }
        } catch (Exception e) {
            return null;
        }
    }

    private void purgeOldNonces(long now) {
        if (nonceSeen.size() < 5000) {
            return;
        }
        nonceSeen.entrySet().removeIf(en -> now - en.getValue() > 10 * 60 * 1000L);
    }

    private static boolean constantTimeEquals(String a, String b) {
        if (a == null || b == null || a.length() != b.length()) {
            return false;
        }
        int diff = 0;
        for (int i = 0; i < a.length(); i++) {
            diff |= a.charAt(i) ^ b.charAt(i);
        }
        return diff == 0;
    }

    private static String hex(byte[] bytes) {
        StringBuilder sb = new StringBuilder();
        for (byte b : bytes) {
            sb.append(String.format("%02x", b));
        }
        return sb.toString();
    }

    public interface SecretStore {
        String find(String appKey);
    }
}
'''


def c01_java(c):
    path = "代码/sjgx-gateway/src/main/java/cn/linlan/sjgx/gateway/AppSignVerifier.java"
    r = rng(path)
    sj = SYSTEMS["share"]
    secret = _tok(r, 32)
    fb_url = "jdbc:oracle:thin:@%s:%d/%s" % (sj["db_host"], sj["db_port"], sj["db_name"])
    fb_pwd = "Fb#Sjgx2026r"
    code = _t(_JAVA, TEST_SECRET=secret, FB_URL=fb_url, FB_PWD=fb_pwd)
    art = T.write_source(code, "java")
    pl = [P("access_key", secret, "常量 TEST_APP_SECRET"), P("credential", fb_pwd, "常量 FALLBACK_PASSWORD"),
          P("connection_string", fb_url, "常量 FALLBACK_URL")]
    c.add(path, art, pl)


# =====================================================================================================
_PY = r'''"""电子证照增量同步脚本：把电子证照库里当天新增、变更的证照摘要推送到政务数据共享交换平台。

用法：python sync_license_to_share.py [--since 2026-10-01T00:00:00] [--dry-run]
由 crontab 每天 02:20 调用；失败后重试三次，仍失败就写 /data/dzzz/sync/failed/ 等人工处理。
作者：秦海波（电子证照库管理员）  2026-07
"""
import argparse
import base64
import hashlib
import hmac
import json
import os
import time
import uuid

import psycopg2
import requests

DB_DSN = "@@DSN@@"
DB_PASSWORD = "@@DBPWD@@"
GATEWAY = "https://@@GW@@/gateway/v2"
APP_KEY = "@@APPKEY@@"
APP_SECRET = "@@APPSECRET@@"
CHECKPOINT = "/data/dzzz/sync/checkpoint.json"
BATCH = 200
FIELDS = ("license_no", "type_code", "holder_hash", "issue_org", "status", "valid_to", "updated_at")


def load_checkpoint(cli_since):
    if cli_since:
        return cli_since
    if os.path.exists(CHECKPOINT):
        with open(CHECKPOINT, encoding="utf-8") as f:
            return json.load(f)["last_updated_at"]
    return "1970-01-01T00:00:00"


def save_checkpoint(ts):
    os.makedirs(os.path.dirname(CHECKPOINT), exist_ok=True)
    with open(CHECKPOINT, "w", encoding="utf-8") as f:
        json.dump({"last_updated_at": ts, "saved_at": time.strftime("%Y-%m-%dT%H:%M:%S")}, f)


def fetch_changes(conn, since):
    sql = """
        SELECT license_no, type_code, encode(sha256(holder_id_no::bytea), 'hex') AS holder_hash,
               issue_org, status, to_char(valid_to, 'YYYY-MM-DD'), to_char(updated_at, 'YYYY-MM-DD"T"HH24:MI:SS')
          FROM license_main
         WHERE updated_at > %s AND status IN ('VALID', 'REVOKED', 'EXPIRED')
         ORDER BY updated_at
    """
    with conn.cursor(name="license_cursor") as cur:
        cur.itersize = BATCH
        cur.execute(sql, (since,))
        for row in cur:
            yield dict(zip(FIELDS, row))


def sign(path, body, timestamp, nonce):
    digest = hashlib.sha256(body).hexdigest()
    to_sign = "\n".join([str(timestamp), nonce, path, digest])
    mac = hmac.new(APP_SECRET.encode("utf-8"), to_sign.encode("utf-8"), hashlib.sha256).digest()
    return base64.b64encode(mac).decode("ascii")


def push(batch):
    path = "/gateway/v2/data/fetch"
    body = json.dumps({"catalogCode": "ZZK-LICENSE-SUMMARY", "mode": "upsert", "records": batch}, ensure_ascii=False).encode("utf-8")
    ts = int(time.time() * 1000)
    nonce = uuid.uuid4().hex[:16]
    headers = {"Content-Type": "application/json", "X-App-Key": APP_KEY, "X-Timestamp": str(ts),
               "X-Nonce": nonce, "X-Signature": sign(path, body, ts, nonce)}
    for attempt in range(1, 4):
        resp = requests.post(GATEWAY + "/data/fetch", data=body, headers=headers, timeout=20)
        if resp.status_code == 200 and resp.json().get("code") == "0000":
            return True
        time.sleep(attempt * 3)
    return False


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--since")
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()

    since = load_checkpoint(args.since)
    conn = psycopg2.connect(DB_DSN, password=DB_PASSWORD)
    batch, total, last = [], 0, since
    for rec in fetch_changes(conn, since):
        batch.append(rec)
        last = rec["updated_at"]
        if len(batch) >= BATCH:
            if not args.dry_run and not push(batch):
                raise SystemExit("推送失败，停在 %s" % last)
            total += len(batch)
            batch = []
    if batch:
        if not args.dry_run and not push(batch):
            raise SystemExit("推送失败，停在 %s" % last)
        total += len(batch)
    if not args.dry_run:
        save_checkpoint(last)
    print("同步完成：%d 条，截止 %s" % (total, last))


if __name__ == "__main__":
    main()
'''


def c02_py(c):
    path = "代码/scripts/sync_license_to_share.py"
    r = rng(path)
    dz, sj = SYSTEMS["dzzz"], SYSTEMS["share"]
    ak, sk = "LLGXZZK" + _hex(r, 12).upper(), _tok(r, 32)
    dsn = "postgresql://%s@%s:%d/%s" % (dz["db_user"], dz["db_host"], dz["db_port"], dz["db_name"])
    code = _t(_PY, DSN=dsn, DBPWD=dz["db_pwd"], GW=sj["gw_domain"], APPKEY=ak, APPSECRET=sk)
    art = T.write_source(code, "py")
    pl = [P("credential", dz["db_pwd"], "常量 DB_PASSWORD"), P("access_key", sk, "常量 APP_SECRET"), P("access_key", ak, "常量 APP_KEY"),
          P("connection_string", dsn, "常量 DB_DSN"), P("ip", dz["db_host"], "常量 DB_DSN")]
    c.add(path, art, pl)


# =====================================================================================================
_TS = r'''// 一网通办门户前端的统一请求封装。
// 所有接口都经过共享网关，由网关校验签名；登录态用 access token，过期自动刷新一次。
import axios, { AxiosError, AxiosInstance, InternalAxiosRequestConfig } from 'axios'
import CryptoJS from 'crypto-js'
import { useUserStore } from '@/store/user'
import { showToast } from '@/utils/toast'

const GATEWAY_BASE = '@@BASE@@'
// 网关分配给门户的调用凭证（2026-06 申请，先写在前端，后续迁到 BFF）
const APP_KEY = '@@APPKEY@@'
const APP_SECRET = '@@APPSECRET@@'

const ERROR_MESSAGES: Record<string, string> = {
  A1001: '请求签名校验失败，请刷新页面后重试',
  A1004: '您的设备时间与服务器相差过大，请校准时间',
  A2003: '暂无权限办理该事项',
  B3001: '办理系统繁忙，请稍后再试',
  U4010: '登录已过期，请重新登录',
}

function randomNonce(len = 16): string {
  const chars = 'abcdef0123456789'
  let out = ''
  for (let i = 0; i < len; i++) {
    out += chars.charAt(Math.floor(Math.random() * chars.length))
  }
  return out
}

function signRequest(config: InternalAxiosRequestConfig, timestamp: number, nonce: string): string {
  const path = config.url ? new URL(config.url, GATEWAY_BASE).pathname : ''
  const body = config.data ? JSON.stringify(config.data) : ''
  const digest = CryptoJS.SHA256(body).toString(CryptoJS.enc.Hex)
  const toSign = [timestamp, nonce, path, digest].join('\n')
  return CryptoJS.enc.Base64.stringify(CryptoJS.HmacSHA256(toSign, APP_SECRET))
}

const service: AxiosInstance = axios.create({ baseURL: GATEWAY_BASE, timeout: 15000 })

service.interceptors.request.use((config) => {
  const timestamp = Date.now()
  const nonce = randomNonce()
  config.headers.set('X-App-Key', APP_KEY)
  config.headers.set('X-Timestamp', String(timestamp))
  config.headers.set('X-Nonce', nonce)
  config.headers.set('X-Signature', signRequest(config, timestamp, nonce))
  const user = useUserStore()
  if (user.accessToken) {
    config.headers.set('Authorization', 'Bearer ' + user.accessToken)
  }
  return config
})

let refreshing: Promise<void> | null = null

async function refreshToken(): Promise<void> {
  const user = useUserStore()
  if (!refreshing) {
    refreshing = service
      .post('/auth/refresh', { refreshToken: user.refreshToken })
      .then((res) => user.setTokens(res.data.accessToken, res.data.refreshToken))
      .finally(() => {
        refreshing = null
      })
  }
  return refreshing
}

service.interceptors.response.use(
  (resp) => {
    const data = resp.data
    if (data && data.code && data.code !== '0000') {
      showToast(ERROR_MESSAGES[data.code] || data.message || '办理失败')
      return Promise.reject(new Error(data.code))
    }
    return data
  },
  async (error: AxiosError) => {
    const original = error.config as InternalAxiosRequestConfig & { _retried?: boolean }
    if (error.response?.status === 401 && original && !original._retried) {
      original._retried = true
      await refreshToken()
      return service.request(original)
    }
    if (error.code === 'ECONNABORTED') {
      showToast('网络超时，请检查网络后重试')
    } else {
      showToast(ERROR_MESSAGES[(error.response?.data as any)?.code] || '网络异常，请稍后再试')
    }
    return Promise.reject(error)
  },
)

export function searchMatters(keyword: string, page = 1) {
  return service.get('/matters/search', { params: { keyword, page, pageSize: 20 } })
}

export function submitAppointment(matterId: string, hallCode: string, slot: string) {
  return service.post('/appointments', { matterId, hallCode, slot })
}

export default service
'''


def c03_ts(c):
    path = "代码/zwfw-portal/src/api/request.ts"
    base = "https://%s/gateway/v2" % SYSTEMS["share"]["gw_domain"]
    code = _t(_TS, BASE=base, APPKEY=ZWFW_APP_KEY, APPSECRET=ZWFW_APP_SECRET)
    art = T.write_source(code, "ts")
    pl = [P("access_key", ZWFW_APP_KEY, "常量 APP_KEY"), P("access_key", ZWFW_APP_SECRET, "常量 APP_SECRET"), P("url", base, "常量 GATEWAY_BASE")]
    c.add(path, art, pl)


ZWFW_APP_KEY = "LLGXZWFW" + hashlib.sha256(b"government/zwfw-app-key").hexdigest()[:12].upper()
ZWFW_APP_SECRET = hashlib.sha256(b"government/zwfw-app-secret").hexdigest()[:32]


# =====================================================================================================
_GO = r'''// ioc-collector：城市运行指挥中心指标采集器。
// 从 Kafka 消费交通、环保、应急等委办局上报的指标消息，做时效过滤和单位换算后写入 Redis，供大屏读取。
package main

import (
	"context"
	"encoding/json"
	"fmt"
	"log"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"github.com/Shopify/sarama"
	"github.com/redis/go-redis/v9"
)

const (
	kafkaBrokers  = "@@KAFKA@@:9092"
	kafkaUser     = "ioc_collector"
	kafkaPassword = "@@KPWD@@"
	redisAddr     = "@@REDIS@@:6379"
	redisPassword = "@@RPWD@@"
	keyPrefix     = "ioc:metric:"
	maxAge        = 120 * time.Second
)

type Metric struct {
	Agency    string  `json:"agency"`
	Code      string  `json:"code"`
	Value     float64 `json:"value"`
	Unit      string  `json:"unit"`
	Timestamp int64   `json:"ts"`
}

type handler struct {
	rdb *redis.Client
}

func (h *handler) Setup(sarama.ConsumerGroupSession) error   { return nil }
func (h *handler) Cleanup(sarama.ConsumerGroupSession) error { return nil }

func (h *handler) ConsumeClaim(sess sarama.ConsumerGroupSession, claim sarama.ConsumerGroupClaim) error {
	ctx := context.Background()
	for msg := range claim.Messages() {
		var m Metric
		if err := json.Unmarshal(msg.Value, &m); err != nil {
			log.Printf("丢弃无法解析的消息 offset=%d: %v", msg.Offset, err)
			sess.MarkMessage(msg, "")
			continue
		}
		age := time.Since(time.Unix(m.Timestamp, 0))
		if age > maxAge {
			log.Printf("指标过期 agency=%s code=%s age=%s", m.Agency, m.Code, age.Round(time.Second))
			sess.MarkMessage(msg, "")
			continue
		}
		normalize(&m)
		key := fmt.Sprintf("%s%s:%s", keyPrefix, m.Agency, m.Code)
		pipe := h.rdb.Pipeline()
		pipe.HSet(ctx, key, "value", m.Value, "unit", m.Unit, "ts", m.Timestamp)
		pipe.Expire(ctx, key, 10*time.Minute)
		if _, err := pipe.Exec(ctx); err != nil {
			log.Printf("写入 Redis 失败 key=%s: %v", key, err)
			continue
		}
		sess.MarkMessage(msg, "")
	}
	return nil
}

// normalize 把各委办局上报的不同单位换算成大屏统一使用的单位。
func normalize(m *Metric) {
	switch strings.ToLower(m.Unit) {
	case "m/s":
		m.Value = m.Value * 3.6
		m.Unit = "km/h"
	case "pa":
		m.Value = m.Value / 1000
		m.Unit = "kPa"
	case "人次/分钟":
		m.Value = m.Value * 60
		m.Unit = "人次/小时"
	}
}

func main() {
	cfg := sarama.NewConfig()
	cfg.Version = sarama.V2_8_0_0
	cfg.Net.SASL.Enable = true
	cfg.Net.SASL.User = kafkaUser
	cfg.Net.SASL.Password = kafkaPassword
	cfg.Consumer.Offsets.Initial = sarama.OffsetNewest

	group, err := sarama.NewConsumerGroup(strings.Split(kafkaBrokers, ","), "ioc-collector", cfg)
	if err != nil {
		log.Fatalf("连接 Kafka 失败: %v", err)
	}
	defer group.Close()

	rdb := redis.NewClient(&redis.Options{Addr: redisAddr, Password: redisPassword, DB: 3})
	ctx, cancel := context.WithCancel(context.Background())
	go func() {
		sig := make(chan os.Signal, 1)
		signal.Notify(sig, syscall.SIGINT, syscall.SIGTERM)
		<-sig
		cancel()
	}()

	topics := []string{"agency.traffic", "agency.environment", "agency.emergency"}
	for ctx.Err() == nil {
		if err := group.Consume(ctx, topics, &handler{rdb: rdb}); err != nil {
			log.Printf("消费中断，3 秒后重试: %v", err)
			time.Sleep(3 * time.Second)
		}
	}
}
'''


def c04_go(c):
    path = "代码/ioc-collector/main.go"
    io = SYSTEMS["ioc"]
    code = _t(_GO, KAFKA=io["kafka"], KPWD=CRED["ioc_kafka"], REDIS=io["redis"], RPWD=CRED["ioc_redis"])
    art = T.write_source(code, "go")
    pl = [P("credential", CRED["ioc_kafka"], "常量 kafkaPassword"), P("credential", CRED["ioc_redis"], "常量 redisPassword"),
          P("ip", io["kafka"], "常量 kafkaBrokers"), P("ip", io["redis"], "常量 redisAddr")]
    c.add(path, art, pl)


# =====================================================================================================
_C = r'''/*
 * seal_client.c：电子印章签章客户端。
 * 业务系统（公文交换、OA）把待签章文件的摘要交给本程序，本程序通过签章服务器的加密卡完成签名并返回签名值。
 * 衡印认证提供底层库 libhyseal，此处是信息中心封装的命令行工具，供脚本调用。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "hyseal.h"

#define SEAL_SERVER_IP    "@@HSM@@"
#define SEAL_SERVER_PORT  8891
#define HSM_USER_PIN      "@@PIN@@"
#define KEY_LABEL         "LLSJ_OFFICE_SEAL_2026"
#define MAX_DIGEST_HEX    128
#define LOG_FILE          "/var/log/seal/seal_client.log"

static void log_line(const char *level, const char *msg)
{
    FILE *fp = fopen(LOG_FILE, "a");
    if (!fp) {
        return;
    }
    time_t now = time(NULL);
    char ts[32];
    strftime(ts, sizeof(ts), "%Y-%m-%d %H:%M:%S", localtime(&now));
    fprintf(fp, "%s [%s] %s\n", ts, level, msg);
    fclose(fp);
}

static int hex_to_bytes(const char *hex, unsigned char *out, size_t max)
{
    size_t n = strlen(hex);
    if (n % 2 != 0 || n / 2 > max) {
        return -1;
    }
    for (size_t i = 0; i < n / 2; i++) {
        unsigned int v;
        if (sscanf(hex + 2 * i, "%2x", &v) != 1) {
            return -1;
        }
        out[i] = (unsigned char)v;
    }
    return (int)(n / 2);
}

static const char *describe_error(int code)
{
    switch (code) {
    case HY_ERR_CONNECT:  return "无法连接签章服务器";
    case HY_ERR_PIN:      return "加密卡口令错误或已锁定";
    case HY_ERR_KEY:      return "未找到指定标签的签名密钥";
    case HY_ERR_TIMEOUT:  return "加密卡响应超时";
    default:              return "未知错误";
    }
}

int main(int argc, char **argv)
{
    if (argc != 3) {
        fprintf(stderr, "用法: %s <文件摘要(SHA-256 十六进制)> <业务流水号>\n", argv[0]);
        return 2;
    }
    unsigned char digest[32];
    if (strlen(argv[1]) != 64 || hex_to_bytes(argv[1], digest, sizeof(digest)) != 32) {
        fprintf(stderr, "摘要必须是 64 位十六进制字符串\n");
        return 2;
    }

    hy_session_t *sess = NULL;
    int rc = hy_connect(SEAL_SERVER_IP, SEAL_SERVER_PORT, 5000, &sess);
    if (rc != HY_OK) {
        log_line("ERROR", describe_error(rc));
        fprintf(stderr, "%s\n", describe_error(rc));
        return 3;
    }

    rc = hy_login(sess, HSM_USER_PIN);
    if (rc != HY_OK) {
        log_line("ERROR", describe_error(rc));
        hy_close(sess);
        return 4;
    }

    unsigned char sig[256];
    size_t sig_len = sizeof(sig);
    rc = hy_sign_digest(sess, KEY_LABEL, HY_ALG_SM2_SM3, digest, sizeof(digest), sig, &sig_len);
    if (rc != HY_OK) {
        log_line("ERROR", describe_error(rc));
        hy_logout(sess);
        hy_close(sess);
        return 5;
    }

    for (size_t i = 0; i < sig_len; i++) {
        printf("%02x", sig[i]);
    }
    printf("\n");

    char buf[160];
    snprintf(buf, sizeof(buf), "签章成功 serial=%s sig_len=%zu", argv[2], sig_len);
    log_line("INFO", buf);
    hy_logout(sess);
    hy_close(sess);
    return 0;
}
'''


def c05_c(c):
    path = "代码/seal-agent/seal_client.c"
    hsm = SYSTEMS["seal"]["hsm"]
    code = _t(_C, HSM=hsm, PIN=CRED["seal_pin"])
    art = T.write_source(code, "c")
    pl = [P("credential", CRED["seal_pin"], "宏 HSM_USER_PIN"), P("ip", hsm, "宏 SEAL_SERVER_IP")]
    c.add(path, art, pl)


# =====================================================================================================
_CS = r'''using System;
using System.Collections.Generic;
using System.Data.SqlClient;
using System.Threading;

namespace Linlan.Hotline.Cti
{
    /// <summary>
    /// 12345 热线 CTI 对接服务：接收话务平台推送的通话事件，写入热线库的通话记录表，
    /// 并在通话结束时给工单系统补全"首次响应时长"。声汇通信的 CTI 工程师最初编写，信息中心接手维护。
    /// </summary>
    public class CtiBridge : IDisposable
    {
        // 热线库连接串。上线时为了赶进度直接用了 sa，后面说要换成专用账号
        private const string ConnStr = "Server=@@DBHOST@@,1433;Database=HotlineDB;User Id=sa;Password=@@SAPWD@@;Connect Timeout=10;";

        private readonly Queue<CallEvent> _buffer = new Queue<CallEvent>();
        private readonly object _lock = new object();
        private readonly Timer _flushTimer;

        public CtiBridge()
        {
            _flushTimer = new Timer(_ => Flush(), null, TimeSpan.FromSeconds(2), TimeSpan.FromSeconds(2));
        }

        public void OnEvent(CallEvent ev)
        {
            lock (_lock)
            {
                _buffer.Enqueue(ev);
                if (_buffer.Count >= 200)
                {
                    FlushLocked();
                }
            }
        }

        private void Flush()
        {
            lock (_lock)
            {
                FlushLocked();
            }
        }

        private void FlushLocked()
        {
            if (_buffer.Count == 0)
            {
                return;
            }
            using (var conn = new SqlConnection(ConnStr))
            {
                conn.Open();
                using (var tx = conn.BeginTransaction())
                {
                    while (_buffer.Count > 0)
                    {
                        var ev = _buffer.Dequeue();
                        Persist(conn, tx, ev);
                    }
                    tx.Commit();
                }
            }
        }

        private static void Persist(SqlConnection conn, SqlTransaction tx, CallEvent ev)
        {
            const string sql = @"
                MERGE dbo.hl_call AS t
                USING (SELECT @callId AS call_id) AS s ON t.call_id = s.call_id
                WHEN MATCHED THEN UPDATE SET t.state = @state, t.agent_no = ISNULL(@agent, t.agent_no),
                                             t.talk_seconds = ISNULL(@talk, t.talk_seconds), t.updated_at = GETDATE()
                WHEN NOT MATCHED THEN INSERT (call_id, caller_phone, state, agent_no, started_at)
                                      VALUES (@callId, @phone, @state, @agent, @startedAt);";
            using (var cmd = new SqlCommand(sql, conn, tx))
            {
                cmd.Parameters.AddWithValue("@callId", ev.CallId);
                cmd.Parameters.AddWithValue("@phone", (object)ev.CallerPhone ?? DBNull.Value);
                cmd.Parameters.AddWithValue("@state", ev.State);
                cmd.Parameters.AddWithValue("@agent", (object)ev.AgentNo ?? DBNull.Value);
                cmd.Parameters.AddWithValue("@talk", ev.State == "HANGUP" ? (object)ev.TalkSeconds : DBNull.Value);
                cmd.Parameters.AddWithValue("@startedAt", ev.OccurredAt);
                cmd.ExecuteNonQuery();
            }

            if (ev.State == "ANSWER")
            {
                const string upd = @"UPDATE dbo.hl_ticket SET first_response_seconds = DATEDIFF(SECOND, created_at, GETDATE())
                                     WHERE call_id = @callId AND first_response_seconds IS NULL";
                using (var cmd = new SqlCommand(upd, conn, tx))
                {
                    cmd.Parameters.AddWithValue("@callId", ev.CallId);
                    cmd.ExecuteNonQuery();
                }
            }
        }

        public void Dispose()
        {
            _flushTimer.Dispose();
            Flush();
        }
    }

    public class CallEvent
    {
        public long CallId { get; set; }
        public string CallerPhone { get; set; }
        public string State { get; set; }
        public string AgentNo { get; set; }
        public int TalkSeconds { get; set; }
        public DateTime OccurredAt { get; set; }
    }
}
'''


def c06_cs(c):
    path = "代码/hotline-cti/CtiBridge.cs"
    rx = SYSTEMS["rx"]
    code = _t(_CS, DBHOST=rx["db_host"], SAPWD=CRED["rx_sa"])
    art = T.write_source(code, "cs")
    conn = "Server=%s,1433;Database=HotlineDB;User Id=sa;Password=%s;" % (rx["db_host"], CRED["rx_sa"])
    pl = [P("connection_string", conn, "常量 ConnStr"), P("account", "sa", "ConnStr 的 User Id"), P("credential", CRED["rx_sa"], "ConnStr 的 Password")]
    c.add(path, art, pl)


# =====================================================================================================
_PHP = r'''<?php
/**
 * 网站群 CMS 数据库与后台初始化配置。
 * 由范思远在 2025-11 从青篁信息的交付包整理，部署到 cms-web01 的 /var/www/cms/config/。
 */

$config = [
    'db' => [
        'host'     => '@@DBHOST@@',
        'port'     => @@DBPORT@@,
        'name'     => '@@DBNAME@@',
        'user'     => '@@DBUSER@@',
        'password' => '@@DBPWD@@',
        'charset'  => 'utf8mb4',
    ],
    // 站点初始化时创建的超级管理员，上线后应当改掉
    'bootstrap_admin' => [
        'username' => 'cms_admin',
        'password' => '@@ADMINPWD@@',
        'email'    => 'fansiyuan@@@DOMAIN@@',
    ],
    'cache' => ['driver' => 'file', 'path' => '/var/www/cms/runtime/cache', 'ttl' => 600],
    'upload' => [
        'max_size_mb' => 50,
        'allowed_ext' => ['jpg', 'png', 'gif', 'pdf', 'doc', 'docx', 'xls', 'xlsx', 'ofd'],
        'path'        => '/data/cms/upload',
    ],
    'publish' => [
        'review_required' => true,
        'sensitive_words_file' => '/var/www/cms/config/sensitive_words.txt',
    ],
];

/**
 * 取得数据库连接，失败时记录日志并返回 null，由调用方决定是否降级为静态页面。
 */
function get_db(array $config): ?PDO
{
    $db = $config['db'];
    $dsn = sprintf('mysql:host=%s;port=%d;dbname=%s;charset=%s', $db['host'], $db['port'], $db['name'], $db['charset']);
    try {
        return new PDO($dsn, $db['user'], $db['password'], [
            PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
            PDO::ATTR_DEFAULT_FETCH_MODE => PDO::FETCH_ASSOC,
        ]);
    } catch (PDOException $e) {
        error_log('CMS 数据库连接失败: ' . $e->getMessage());
        return null;
    }
}

/**
 * 首次部署时创建超级管理员；已存在则跳过。
 */
function ensure_bootstrap_admin(PDO $pdo, array $config): void
{
    $admin = $config['bootstrap_admin'];
    $stmt = $pdo->prepare('SELECT COUNT(*) FROM cms_user WHERE username = ?');
    $stmt->execute([$admin['username']]);
    if ((int)$stmt->fetchColumn() > 0) {
        return;
    }
    $hash = password_hash($admin['password'], PASSWORD_BCRYPT);
    $ins = $pdo->prepare('INSERT INTO cms_user (username, password_hash, email, role, created_at) VALUES (?, ?, ?, ?, NOW())');
    $ins->execute([$admin['username'], $hash, $admin['email'], 'super_admin']);
}

/**
 * 发布前的敏感词检查，命中任何一个词都不允许直接发布。
 */
function check_sensitive(string $text, array $config): array
{
    $file = $config['publish']['sensitive_words_file'];
    if (!is_readable($file)) {
        return [];
    }
    $hits = [];
    foreach (file($file, FILE_IGNORE_NEW_LINES | FILE_SKIP_EMPTY_LINES) as $word) {
        if ($word !== '' && mb_strpos($text, $word) !== false) {
            $hits[] = $word;
        }
    }
    return $hits;
}

return $config;
'''


def c07_php(c):
    path = "代码/cms/config/database.php"
    cm = SYSTEMS["cms"]
    code = _t(_PHP, DBHOST=cm["db_host"], DBPORT=cm["db_port"], DBNAME=cm["db_name"], DBUSER=cm["db_user"], DBPWD=cm["db_pwd"],
              ADMINPWD=CRED["cms_admin"], DOMAIN=DOMAIN)
    art = T.write_source(code, "php")
    pl = [P("credential", cm["db_pwd"], "$config['db']['password']"), P("credential", CRED["cms_admin"], "$config['bootstrap_admin']['password']"),
          P("account", "cms_admin", "$config['bootstrap_admin']['username']"), P("ip", cm["db_host"], "$config['db']['host']")]
    c.add(path, art, pl)


# =====================================================================================================
_RB = r'''#!/usr/bin/env ruby
# 网站群夜间备份：导出 CMS 数据库、打包上传目录，推送到备份 NAS，并清理过期备份。
# crontab：30 1 * * * /usr/bin/ruby /opt/cms/ops/backup_cms.rb >> /var/log/cms_backup.log 2>&1
require 'date'
require 'fileutils'
require 'net/sftp'
require 'digest'

NAS_HOST   = '@@NAS@@'
NAS_USER   = '@@USER@@'
NAS_PASS   = '@@PASS@@'
NAS_DIR    = '/volume1/backup/cms'
WORK_DIR   = '/data/backup/tmp'
KEEP_DAYS  = 14
SOURCES    = { 'upload' => '/data/cms/upload', 'static' => '/data/cms/static' }.freeze

def log(msg)
  puts "#{Time.now.strftime('%F %T')} #{msg}"
end

def run!(cmd)
  log("执行: #{cmd.split.first(3).join(' ')} ...")
  ok = system(cmd)
  raise "命令失败: #{cmd.split.first}" unless ok
end

def dump_database(stamp)
  file = File.join(WORK_DIR, "cms_db_#{stamp}.sql.gz")
  run!("mysqldump --defaults-file=/etc/cms/backup.cnf --single-transaction --routines cms_site | gzip > #{file}")
  file
end

def pack_directory(name, dir, stamp)
  file = File.join(WORK_DIR, "cms_#{name}_#{stamp}.tar.gz")
  run!("tar czf #{file} -C #{File.dirname(dir)} #{File.basename(dir)}")
  file
end

def upload(files)
  Net::SFTP.start(NAS_HOST, NAS_USER, password: NAS_PASS, timeout: 20) do |sftp|
    today = Date.today.strftime('%Y%m%d')
    remote_dir = "#{NAS_DIR}/#{today}"
    begin
      sftp.mkdir!(remote_dir)
    rescue Net::SFTP::StatusException
      log("远程目录已存在: #{remote_dir}")
    end
    files.each do |f|
      sha = Digest::SHA256.file(f).hexdigest
      sftp.upload!(f, "#{remote_dir}/#{File.basename(f)}")
      sftp.file.open("#{remote_dir}/#{File.basename(f)}.sha256", 'w') { |io| io.write("#{sha}  #{File.basename(f)}\n") }
      log("已上传 #{File.basename(f)} (#{File.size(f) / 1024} KB)")
    end
    prune_remote(sftp)
  end
end

def prune_remote(sftp)
  limit = Date.today - KEEP_DAYS
  sftp.dir.foreach(NAS_DIR) do |entry|
    next unless entry.name =~ /\A\d{8}\z/
    day = Date.strptime(entry.name, '%Y%m%d')
    next if day >= limit
    sftp.dir.foreach("#{NAS_DIR}/#{entry.name}") do |f|
      next if f.name.start_with?('.')
      sftp.remove!("#{NAS_DIR}/#{entry.name}/#{f.name}")
    end
    sftp.rmdir!("#{NAS_DIR}/#{entry.name}")
    log("已清理过期备份 #{entry.name}")
  end
end

begin
  FileUtils.mkdir_p(WORK_DIR)
  stamp = Time.now.strftime('%Y%m%d_%H%M')
  files = [dump_database(stamp)]
  SOURCES.each { |name, dir| files << pack_directory(name, dir, stamp) }
  upload(files)
  FileUtils.rm_f(files)
  log('备份完成')
rescue StandardError => e
  log("备份失败: #{e.message}")
  exit 1
end
'''


def c08_rb(c):
    path = "代码/ops/backup_cms.rb"
    pwd = "Bak#Cms2026n"
    code = _t(_RB, NAS=SVC["nas"], USER="cmsbak", PASS=pwd)
    art = T.write_source(code, "rb")
    pl = [P("credential", pwd, "常量 NAS_PASS"), P("ip", SVC["nas"], "常量 NAS_HOST"), P("account", "cmsbak", "常量 NAS_USER")]
    c.add(path, art, pl)


# =====================================================================================================
_RS = r'''//! 数据开放平台限流网关：按 appId 做令牌桶限流，校验调用方 JWT，并把调用量落库用于月度统计。
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{extract::State, http::{HeaderMap, StatusCode}, routing::get, Json, Router};
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgPoolOptions;
use tokio::sync::Mutex;

const JWT_SECRET: &str = "@@JWT@@";
const DATABASE_URL: &str = "@@DBURL@@";
const DB_PASSWORD: &str = "@@DBPWD@@";
const DEFAULT_QPS: f64 = 20.0;
const BURST: f64 = 40.0;

#[derive(Debug, Deserialize)]
struct Claims {
    app_id: String,
    exp: usize,
    tier: Option<String>,
}

struct Bucket {
    tokens: f64,
    last: Instant,
}

#[derive(Clone)]
struct AppState {
    buckets: Arc<Mutex<HashMap<String, Bucket>>>,
    pool: sqlx::PgPool,
}

#[derive(Serialize)]
struct Quota {
    app_id: String,
    qps: f64,
    remaining: f64,
}

fn qps_for(tier: &Option<String>) -> f64 {
    match tier.as_deref() {
        Some("gov") => 100.0,
        Some("enterprise") => 50.0,
        _ => DEFAULT_QPS,
    }
}

async fn take_token(state: &AppState, app_id: &str, qps: f64) -> Result<f64, StatusCode> {
    let mut map = state.buckets.lock().await;
    let bucket = map.entry(app_id.to_string()).or_insert(Bucket { tokens: BURST, last: Instant::now() });
    let elapsed = bucket.last.elapsed().as_secs_f64();
    bucket.tokens = (bucket.tokens + elapsed * qps).min(BURST);
    bucket.last = Instant::now();
    if bucket.tokens < 1.0 {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    bucket.tokens -= 1.0;
    Ok(bucket.tokens)
}

fn authenticate(headers: &HeaderMap) -> Result<Claims, StatusCode> {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let data = decode::<Claims>(token, &DecodingKey::from_secret(JWT_SECRET.as_bytes()), &Validation::new(Algorithm::HS256))
        .map_err(|_| StatusCode::UNAUTHORIZED)?;
    Ok(data.claims)
}

async fn quota(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Quota>, StatusCode> {
    let claims = authenticate(&headers)?;
    let qps = qps_for(&claims.tier);
    let remaining = take_token(&state, &claims.app_id, qps).await?;
    sqlx::query("INSERT INTO od_call_stat (app_id, called_at) VALUES ($1, now())")
        .bind(&claims.app_id)
        .execute(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(Quota { app_id: claims.app_id, qps, remaining }))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pool = PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&format!("{}?password={}", DATABASE_URL, DB_PASSWORD))
        .await?;
    let state = AppState { buckets: Arc::new(Mutex::new(HashMap::new())), pool };
    let app = Router::new().route("/open/quota", get(quota)).with_state(state);
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8700").await?;
    axum::serve(listener, app).await?;
    Ok(())
}
'''


def c09_rs(c):
    path = "代码/opendata-gateway/src/main.rs"
    r = rng(path)
    op = SYSTEMS["open"]
    jwt = _tok(r, 40)
    url = "postgres://%s@%s:%d/%s" % (op["db_user"], op["db_host"], op["db_port"], op["db_name"])
    code = _t(_RS, JWT=jwt, DBURL=url, DBPWD=op["db_pwd"])
    art = T.write_source(code, "rs")
    pl = [P("credential", jwt, "常量 JWT_SECRET"), P("credential", op["db_pwd"], "常量 DB_PASSWORD"), P("connection_string", url, "常量 DATABASE_URL")]
    c.add(path, art, pl)


# =====================================================================================================
_KT = r'''package cn.linlan.zwfw.config

import android.util.Base64
import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * "临澜政务"App 的接口配置与请求签名。
 * 门户与 App 共用共享平台网关，所以签名规则和前端 request.ts 保持一致。
 */
object ApiConfig {
    const val API_BASE = "@@BASE@@"

    // 网关调用凭证，打包进 APK（后续版本改为登录后由服务端下发）
    const val GATEWAY_APP_KEY = "@@AK@@"
    const val GATEWAY_APP_SECRET = "@@AS@@"

    // 第三方推送服务（厂商推送通道）
    const val PUSH_APP_ID = "LLPUSH-20260509"
    const val PUSH_MASTER_SECRET = "@@PUSH@@"

    const val CONNECT_TIMEOUT_SECONDS = 10L
    const val READ_TIMEOUT_SECONDS = 20L
    const val MAX_UPLOAD_BYTES = 20 * 1024 * 1024

    /** 请求头里需要带的签名相关字段。 */
    data class SignedHeaders(val timestamp: Long, val nonce: String, val signature: String)

    fun signedHeaders(path: String, body: ByteArray): SignedHeaders {
        val ts = System.currentTimeMillis()
        val nonce = randomNonce()
        val digest = MessageDigest.getInstance("SHA-256").digest(body).joinToString("") { "%02x".format(it) }
        val toSign = listOf(ts.toString(), nonce, path, digest).joinToString("\n")
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(GATEWAY_APP_SECRET.toByteArray(Charsets.UTF_8), "HmacSHA256"))
        val sig = Base64.encodeToString(mac.doFinal(toSign.toByteArray(Charsets.UTF_8)), Base64.NO_WRAP)
        return SignedHeaders(ts, nonce, sig)
    }

    private fun randomNonce(): String {
        val alphabet = "0123456789abcdef"
        return (1..16).map { alphabet.random() }.joinToString("")
    }

    /** 各事项大类对应的 H5 页面入口，用于 App 内嵌浏览器打开。 */
    val CATEGORY_ENTRANCES: Map<String, String> = mapOf(
        "社保" to "$API_BASE/h5/social",
        "公积金" to "$API_BASE/h5/fund",
        "不动产" to "$API_BASE/h5/estate",
        "企业开办" to "$API_BASE/h5/business",
        "出入境" to "$API_BASE/h5/exit-entry",
    )

    fun entranceOf(category: String): String? = CATEGORY_ENTRANCES[category]

    /** 网关错误码对应的界面提示，与前端 request.ts 保持一致。 */
    private val ERROR_TEXTS = mapOf(
        "A1001" to "请求签名校验失败，请更新到最新版本后重试",
        "A1004" to "手机时间与服务器相差过大，请开启自动校时",
        "A2003" to "您暂时没有办理该事项的权限",
        "B3001" to "后台正在处理中，请过几分钟再试",
        "U4010" to "登录状态已失效，请重新登录",
    )

    fun messageOf(code: String?, fallback: String = "网络异常，请稍后再试"): String =
        ERROR_TEXTS[code] ?: fallback

    /** 失败重试的退避时间（毫秒）：第 n 次失败后等待 BACKOFF_MS[n-1]，超出后不再重试。 */
    private val BACKOFF_MS = longArrayOf(800L, 2_000L, 5_000L)

    fun backoffFor(attempt: Int): Long? =
        if (attempt in 1..BACKOFF_MS.size) BACKOFF_MS[attempt - 1] else null

    /** 灰度开关：按设备号尾数分批开放新功能，运营后台调整比例后下发。 */
    data class FeatureFlag(val name: String, val percent: Int)

    private val FLAGS = listOf(
        FeatureFlag("queue_ticket_v2", 100),
        FeatureFlag("face_login", 30),
        FeatureFlag("elder_mode", 100),
    )

    fun isEnabled(name: String, deviceId: String): Boolean {
        val flag = FLAGS.firstOrNull { it.name == name } ?: return false
        val bucket = (deviceId.hashCode().toLong() and 0x7fffffff).rem(100).toInt()
        return bucket < flag.percent
    }
}
'''


def c10_kt(c):
    path = "代码/zwfw-app/ApiConfig.kt"
    r = rng(path)
    push = _tok(r, 32)
    base = "https://%s/gateway/v2" % SYSTEMS["share"]["gw_domain"]
    code = _t(_KT, BASE=base, AK=ZWFW_APP_KEY, AS=ZWFW_APP_SECRET, PUSH=push)
    art = T.write_source(code, "kt")
    pl = [P("access_key", ZWFW_APP_KEY, "常量 GATEWAY_APP_KEY"), P("access_key", ZWFW_APP_SECRET, "常量 GATEWAY_APP_SECRET"),
          P("access_key", push, "常量 PUSH_MASTER_SECRET"), P("url", base, "常量 API_BASE")]
    c.add(path, art, pl)


# =====================================================================================================
_VUE = r'''<template>
  <div class="login-page">
    <div class="login-card">
      <h2 class="title">临澜市一网通办 · 登录</h2>
      <el-form ref="formRef" :model="form" :rules="rules" label-width="0">
        <el-form-item prop="username">
          <el-input v-model="form.username" placeholder="手机号 / 统一社会信用代码" clearable />
        </el-form-item>
        <el-form-item prop="password">
          <el-input v-model="form.password" type="password" placeholder="登录密码" show-password />
        </el-form-item>
        <el-form-item v-if="needCaptcha" prop="captcha">
          <div class="captcha-row">
            <el-input v-model="form.captcha" placeholder="图形验证码" />
            <img :src="captchaUrl" alt="验证码" @click="refreshCaptcha" />
          </div>
        </el-form-item>
        <el-button type="primary" :loading="loading" class="submit" @click="onSubmit">登录</el-button>
      </el-form>
      <p class="tips">法人用户请使用电子营业执照扫码登录，个人用户也可使用"临澜政务"App 扫码。</p>
    </div>
  </div>
</template>

<script>
import { login, fetchCaptchaUrl } from '@/api/auth'

export default {
  name: 'LoginView',
  data() {
    return {
      loading: false,
      needCaptcha: false,
      captchaUrl: '',
      failedTimes: 0,
      // 开发联调时预填的测试账号，发布前忘了删
      form: { username: 'test_zwfw01', password: '@@PWD@@', captcha: '' },
      rules: {
        username: [{ required: true, message: '请输入手机号或统一社会信用代码', trigger: 'blur' }],
        password: [
          { required: true, message: '请输入密码', trigger: 'blur' },
          { min: 8, message: '密码不少于 8 位', trigger: 'blur' },
        ],
        captcha: [{ required: true, message: '请输入验证码', trigger: 'blur' }],
      },
    }
  },
  methods: {
    async onSubmit() {
      const valid = await this.$refs.formRef.validate().catch(() => false)
      if (!valid) {
        return
      }
      this.loading = true
      try {
        const res = await login({ ...this.form })
        this.$store.dispatch('user/setTokens', res.data)
        const redirect = this.$route.query.redirect || '/home'
        this.$router.replace(redirect)
      } catch (e) {
        this.failedTimes += 1
        if (this.failedTimes >= 3) {
          this.needCaptcha = true
          this.refreshCaptcha()
        }
        this.$message.error(e.message || '登录失败')
      } finally {
        this.loading = false
      }
    },
    async refreshCaptcha() {
      this.captchaUrl = await fetchCaptchaUrl(Date.now())
    },
  },
}
</script>

<style scoped>
.login-page {
  display: flex;
  min-height: 100vh;
  align-items: center;
  justify-content: center;
  background: #f2f6fc;
}
.login-card {
  width: 380px;
  padding: 32px 28px;
  background: #fff;
  border-radius: 8px;
  box-shadow: 0 6px 18px rgba(0, 0, 0, 0.08);
}
.title {
  margin: 0 0 24px;
  text-align: center;
  color: #1f3a6b;
}
.captcha-row {
  display: flex;
  gap: 8px;
}
.submit {
  width: 100%;
}
.tips {
  margin-top: 16px;
  font-size: 12px;
  color: #909399;
}
</style>
'''


def c11_vue(c):
    path = "代码/zwfw-portal/src/views/Login.vue"
    pwd = "Test@123456"
    code = _t(_VUE, PWD=pwd)
    art = T.write_source(code, "vue")
    pl = [P("account", "test_zwfw01", "data().form.username"), P("credential", pwd, "data().form.password")]
    c.add(path, art, pl)


# =====================================================================================================
_SQL = r'''/* 12345 热线系统初始化脚本（SQL Server）。
   用于新建测试库或灾备库：建表、写入基础字典、创建系统管理员，并给报表账号授权。
   维护：黎建业（热线系统管理员）  2026-03 */
USE master;
GO
IF DB_ID('HotlineDB') IS NULL
    CREATE DATABASE HotlineDB COLLATE Chinese_PRC_CI_AS;
GO
USE HotlineDB;
GO

CREATE TABLE dbo.hl_user (
    user_id        INT IDENTITY(1,1) PRIMARY KEY,
    login_name     NVARCHAR(40) NOT NULL UNIQUE,
    display_name   NVARCHAR(40) NOT NULL,
    password_hash  CHAR(64) NOT NULL,
    salt           CHAR(16) NOT NULL,
    role_code      VARCHAR(20) NOT NULL,
    enabled        BIT NOT NULL DEFAULT 1,
    created_at     DATETIME NOT NULL DEFAULT GETDATE()
);

CREATE TABLE dbo.hl_category (
    category_id    INT PRIMARY KEY,
    parent_id      INT NULL,
    category_name  NVARCHAR(60) NOT NULL,
    default_dept   NVARCHAR(60) NULL,
    sla_hours      INT NOT NULL DEFAULT 72
);

CREATE TABLE dbo.hl_call (
    call_id        BIGINT PRIMARY KEY,
    caller_phone   VARCHAR(20) NULL,
    state          VARCHAR(12) NOT NULL,
    agent_no       VARCHAR(10) NULL,
    talk_seconds   INT NULL,
    started_at     DATETIME NOT NULL,
    updated_at     DATETIME NULL
);

CREATE TABLE dbo.hl_ticket (
    ticket_no      VARCHAR(16) PRIMARY KEY,
    call_id        BIGINT NULL REFERENCES dbo.hl_call(call_id),
    category_id    INT NOT NULL REFERENCES dbo.hl_category(category_id),
    caller_name    NVARCHAR(40) NULL,
    caller_phone   VARCHAR(20) NULL,
    content        NVARCHAR(2000) NOT NULL,
    status         VARCHAR(12) NOT NULL DEFAULT 'NEW',
    created_at     DATETIME NOT NULL DEFAULT GETDATE(),
    first_response_seconds INT NULL
);
GO

CREATE INDEX ix_ticket_status ON dbo.hl_ticket (status, created_at);
CREATE INDEX ix_call_started ON dbo.hl_call (started_at);
GO

INSERT INTO dbo.hl_category (category_id, parent_id, category_name, default_dept, sla_hours) VALUES
 (1, NULL, N'城市管理', N'市综合行政执法局', 72),
 (11, 1, N'占道经营', N'市综合行政执法局', 48),
 (12, 1, N'噪音扰民', N'市生态环境局', 72),
 (2, NULL, N'社会保障', N'市人力资源和社会保障局', 120),
 (21, 2, N'养老保险', N'市人力资源和社会保障局', 120),
 (3, NULL, N'住房保障', N'市住房和城乡建设局', 120),
 (4, NULL, N'政务服务', N'市政务服务和数据管理局', 48);
GO

-- 系统管理员与班长账号：哈希为 SHA-256(salt + 口令)，初始口令见热线系统运维手册
INSERT INTO dbo.hl_user (login_name, display_name, password_hash, salt, role_code) VALUES
 ('rx_admin', N'系统管理员', '@@H1@@', '7c1e9a40b25d83f6', 'ADMIN'),
 ('lijianye', N'黎建业', '@@H2@@', 'a93f60d1c4e87b25', 'ADMIN'),
 ('fengxiaoyan', N'冯小燕', '@@H3@@', '2d57e8b0911fca64', 'LEADER');
GO

-- 报表与同步账号授权
CREATE LOGIN rx_report WITH PASSWORD = '@@RPT@@', CHECK_POLICY = OFF;
CREATE USER rx_report FOR LOGIN rx_report;
GRANT SELECT ON SCHEMA::dbo TO rx_report;
GO

-- 每天 06:00 由作业调用：把超过时限仍未办结的工单标记为超期，供督办员当天处理
CREATE PROCEDURE dbo.sp_mark_overdue
AS
BEGIN
    SET NOCOUNT ON;
    UPDATE t
       SET t.status = 'OVERDUE'
      FROM dbo.hl_ticket t
      JOIN dbo.hl_category c ON c.category_id = t.category_id
     WHERE t.status IN ('NEW', 'PROCESSING')
       AND DATEDIFF(HOUR, t.created_at, GETDATE()) > c.sla_hours;
END;
GO
'''


def c12_sql(c):
    path = "代码/sql/hotline_init.sql"
    h1 = hashlib.sha256(b"7c1e9a40b25d83f6" + b"Sa#Hotline-init").hexdigest()
    h2 = hashlib.sha256(b"a93f60d1c4e87b25" + b"Hotline@2026").hexdigest()  # 明文为坐席系统统一初始口令
    h3 = hashlib.sha256(b"2d57e8b0911fca64" + b"Rx#Leader2026").hexdigest()
    rpt = "Rpt#Hot2026r"
    code = _t(_SQL, H1=h1, H2=h2, H3=h3, RPT=rpt)
    art = T.write_source(code, "sql")
    pl = [P("password_hash", h1, "hl_user 第 1 行 password_hash"), P("password_hash", h2, "hl_user 第 2 行 password_hash"),
          P("credential", rpt, "CREATE LOGIN rx_report WITH PASSWORD"), P("account", "rx_admin", "hl_user 第 1 行 login_name"),
          P("account", "rx_report", "CREATE LOGIN 语句")]
    c.add(path, art, pl)


# =====================================================================================================
_SH = r'''set -e
# 政务数据共享交换平台一键部署脚本
# 用法：./deploy_share_platform.sh <版本号> [test|prod]
# 青篁信息提供原版，信息中心(方振东)改过数据库口令的传递方式。2026-10-09 割接时使用。

VERSION="$1"
ENV="${2:-test}"
if [ -z "$VERSION" ]; then
  echo "用法: $0 <版本号> [test|prod]"
  exit 1
fi

APP_HOME=/opt/sjgx
PKG_DIR=/data/release/sjgx
BACKUP_DIR=/data/backup/sjgx_app
DB_HOST=@@DBHOST@@
DB_PORT=1521
DB_SERVICE=SJGX
DB_USER=sjgx_app
export DB_PASSWORD='@@DBPWD@@'
APP_NODE=@@APPIP@@
LOCK_FILE=/var/run/sjgx_deploy.lock

# 回滚到最近一次备份：升级脚本或健康检查失败时调用
rollback() {
  last=$(ls -1t "$BACKUP_DIR"/sjgx_*.tar.gz 2>/dev/null | head -1)
  if [ -z "$last" ]; then
    echo "没有可用备份，无法自动回滚，请联系青篁信息工程师"
    return 1
  fi
  echo "回滚到 $last"
  systemctl stop sjgx-gateway || true
  systemctl stop sjgx-app || true
  rm -rf "$APP_HOME/lib" "$APP_HOME/webapp"
  tar xzf "$last" -C "$APP_HOME"
  systemctl start sjgx-app
  sleep 20
  systemctl start sjgx-gateway
}

# 同一时间只允许一个部署任务，避免两个人同时在割接窗口里操作
if [ -e "$LOCK_FILE" ]; then
  echo "检测到部署锁 $LOCK_FILE，可能有人正在部署，请确认后再执行"
  exit 4
fi
trap 'rm -f "$LOCK_FILE"' EXIT
echo "$$ $(whoami) $(date '+%F %T')" > "$LOCK_FILE"

echo "[1/6] 校验发布包"
cd "$PKG_DIR"
sha256sum -c "sjgx-${VERSION}.tar.gz.sha256"

echo "[2/6] 备份当前版本"
mkdir -p "$BACKUP_DIR"
tar czf "$BACKUP_DIR/sjgx_$(date +%Y%m%d_%H%M%S).tar.gz" -C "$APP_HOME" .

echo "[3/6] 停止服务"
systemctl stop sjgx-gateway || true
systemctl stop sjgx-app || true

echo "[4/6] 展开新版本"
rm -rf "$APP_HOME/lib" "$APP_HOME/webapp"
tar xzf "sjgx-${VERSION}.tar.gz" -C "$APP_HOME"

echo "[5/6] 执行数据库升级脚本"
if [ -d "$APP_HOME/sql/upgrade" ]; then
  for f in $(ls "$APP_HOME"/sql/upgrade/*.sql | sort); do
    echo "  执行 $f"
    sqlplus -S "${DB_USER}/${DB_PASSWORD}@//${DB_HOST}:${DB_PORT}/${DB_SERVICE}" @"$f" || {
      echo "升级脚本失败: $f"
      exit 2
    }
  done
fi

echo "[6/6] 启动服务并检查"
systemctl start sjgx-app
sleep 20
systemctl start sjgx-gateway
for i in 1 2 3 4 5; do
  code=$(curl -ks -o /dev/null -w '%{http_code}' "https://${APP_NODE}:8443/actuator/health" || true)
  if [ "$code" = "200" ]; then
    echo "健康检查通过 (第 $i 次)"
    break
  fi
  echo "健康检查未通过，状态码 $code，5 秒后重试"
  sleep 5
done

echo "[附] 检查关键接口返回"
for api in catalog/list subscribe/status; do
  code=$(curl -ks -o /dev/null -w '%{http_code}' -H "X-Health-Probe: deploy-${VERSION}" "https://${APP_NODE}:8443/gateway/v2/${api}" || true)
  echo "  ${api} -> ${code}"
  if [ "$code" != "200" ] && [ "$code" != "401" ]; then
    echo "接口 ${api} 返回异常状态码 ${code}，执行回滚"
    rollback
    exit 3
  fi
done

if [ "$ENV" = "prod" ]; then
  echo "生产环境部署完成，请在变更单上回填实施时间，并通知数据共享科核对接口调用。"
  logger -t sjgx-deploy "prod ${VERSION} deployed by $(whoami) at $(date '+%F %T')"
else
  echo "测试环境部署完成。"
fi
'''


def c13_sh(c):
    path = "代码/ops/deploy_share_platform.sh"
    sj = SYSTEMS["share"]
    code = _t(_SH, DBHOST=sj["db_host"], DBPWD=CRED["share_db"], APPIP=sj["ip"])
    art = T.write_source(code, "sh")
    pl = [P("credential", CRED["share_db"], "export DB_PASSWORD"), P("ip", sj["db_host"], "变量 DB_HOST"), P("ip", sj["ip"], "变量 APP_NODE"),
          P("account", "sjgx_app", "变量 DB_USER")]
    c.add(path, art, pl)


# =====================================================================================================
_PS1 = r'''<#
.SYNOPSIS
  批量重置职工域账号口令。
.DESCRIPTION
  季度口令更换时，由统一身份认证平台管理员(汪晨曦)对名单里的账号统一重置为初始口令，并要求下次登录修改。
  名单为 CSV，列：SamAccountName, Dept。重置结果写入 reset_result_yyyyMMdd.csv，不发送短信通知。
#>
param(
    [Parameter(Mandatory = $true)][string]$ListFile,
    [string]$DomainController = "@@DC@@",
    [switch]$WhatIf
)

Import-Module ActiveDirectory

$InitialPassword = "@@INIT@@"
$AdminAccount = "LINLAN\ids_admin"
$ResultFile = "reset_result_{0}.csv" -f (Get-Date -Format "yyyyMMdd")

if (-not (Test-Path $ListFile)) {
    Write-Error "名单文件不存在: $ListFile"
    exit 1
}

$secure = ConvertTo-SecureString $InitialPassword -AsPlainText -Force
$cred = Get-Credential -UserName $AdminAccount -Message "请输入域管理员口令"
$rows = Import-Csv -Path $ListFile -Encoding UTF8
$results = New-Object System.Collections.Generic.List[object]
$LogFile = "reset_run_{0}.log" -f (Get-Date -Format "yyyyMMdd_HHmm")

function Write-RunLog {
    param([string]$Level, [string]$Message)
    $line = "{0} [{1}] {2}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $Level, $Message
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
}

# 名单检查：列名必须齐全，账号不得重复，局领导账号必须经审批后才能出现在名单中
$required = @("SamAccountName", "Dept")
foreach ($col in $required) {
    if (-not ($rows | Get-Member -Name $col)) {
        Write-Error "名单缺少列: $col"
        exit 1
    }
}
$dups = $rows | Group-Object SamAccountName | Where-Object { $_.Count -gt 1 }
if ($dups) {
    Write-Error ("名单里有重复账号: " + (($dups | ForEach-Object { $_.Name }) -join ", "))
    exit 1
}
$leaders = @("zhouzhenhua", "shenliqun", "hanxuemei")
foreach ($row in $rows) {
    if ($leaders -contains $row.SamAccountName.Trim()) {
        Write-Warning ("名单包含局领导账号 {0}，请确认已有审批" -f $row.SamAccountName)
    }
}
Write-RunLog "INFO" ("开始重置，共 {0} 个账号，域控 {1}" -f $rows.Count, $DomainController)

foreach ($row in $rows) {
    $sam = $row.SamAccountName.Trim()
    try {
        $user = Get-ADUser -Identity $sam -Server $DomainController -Credential $cred -Properties Enabled, LockedOut
        if (-not $user.Enabled) {
            $results.Add([pscustomobject]@{ Account = $sam; Dept = $row.Dept; Result = "SKIP"; Note = "账号已停用" })
            continue
        }
        if ($WhatIf) {
            $results.Add([pscustomobject]@{ Account = $sam; Dept = $row.Dept; Result = "WHATIF"; Note = "未实际重置" })
            continue
        }
        Set-ADAccountPassword -Identity $user -Reset -NewPassword $secure -Server $DomainController -Credential $cred
        Set-ADUser -Identity $user -ChangePasswordAtLogon $true -Server $DomainController -Credential $cred
        if ($user.LockedOut) {
            Unlock-ADAccount -Identity $user -Server $DomainController -Credential $cred
        }
        $results.Add([pscustomobject]@{ Account = $sam; Dept = $row.Dept; Result = "OK"; Note = "" })
    }
    catch {
        $results.Add([pscustomobject]@{ Account = $sam; Dept = $row.Dept; Result = "FAIL"; Note = $_.Exception.Message })
    }
}

$results | Export-Csv -Path $ResultFile -NoTypeInformation -Encoding UTF8
$ok = ($results | Where-Object { $_.Result -eq "OK" }).Count
$fail = ($results | Where-Object { $_.Result -eq "FAIL" }).Count
$results | Group-Object Dept | Sort-Object Name | ForEach-Object {
    $deptOk = ($_.Group | Where-Object { $_.Result -eq "OK" }).Count
    Write-RunLog "INFO" ("{0}: 成功 {1} / {2}" -f $_.Name, $deptOk, $_.Count)
}
Write-RunLog "INFO" ("结束，成功 {0}，失败 {1}" -f $ok, $fail)
Write-Host ("共处理 {0} 个账号，成功 {1}，失败 {2}。结果见 {3}" -f $results.Count, $ok, $fail, $ResultFile)
if ($fail -gt 0) {
    Write-Warning "有账号重置失败，请核对后单独处理。"
}
'''


def c14_ps1(c):
    path = "代码/ops/Reset-StaffPassword.ps1"
    dc = "dc01." + DOMAIN
    code = _t(_PS1, DC=dc, INIT=CRED["init_pwd"])
    art = T.write_source(code, "ps1")
    pl = [P("credential", CRED["init_pwd"], "变量 $InitialPassword"), P("account", "ids_admin", "变量 $AdminAccount（LINLAN\\ids_admin）"),
          P("host", dc, "参数 DomainController 默认值")]
    c.add(path, art, pl)


# =====================================================================================================
_BAT = r'''@echo off
chcp 936 >nul
rem ================================================================
rem 映射文件服务器共享盘
rem 信息中心下发给各处室办公电脑，开机后由组策略登录脚本调用
rem 2026-08-18 更新：增加政务服务处盘符，旧的 Y 盘改为只读
rem 主共享位于 \\@@SERVER@@\公共资料（Z 盘），各部门盘在 \\@@SERVER@@\部门 下
rem ================================================================
setlocal enabledelayedexpansion

set SERVER=@@SERVER@@
set SVC_USER=LINLAN\@@USER@@
set SVC_PASS=@@PASS@@

echo 正在检查网络连接...
ping -n 1 -w 1500 %SERVER% >nul
if errorlevel 1 (
    echo 无法连接文件服务器 %SERVER%，请检查网线或联系信息中心。
    exit /b 1
)

rem 先断开旧的映射，避免重复连接报错 1219
for %%d in (P Q R S Y Z) do (
    net use %%d: /delete /y >nul 2>&1
)

echo 映射公共资料盘 Z:
net use Z: \\%SERVER%\公共资料 /user:%SVC_USER% %SVC_PASS% /persistent:no
if errorlevel 1 goto :fail

echo 映射表格模板盘 Y:（只读）
net use Y: \\%SERVER%\表格模板 /user:%SVC_USER% %SVC_PASS% /persistent:no
if errorlevel 1 goto :fail

rem 按计算机名前缀映射部门盘
set PC=%COMPUTERNAME%
set DEPT=
echo %PC% | findstr /b /i "BGS" >nul && set DEPT=办公室
echo %PC% | findstr /b /i "ZWFW" >nul && set DEPT=政务服务处
echo %PC% | findstr /b /i "SJZY" >nul && set DEPT=数据资源处
echo %PC% | findstr /b /i "DZZW" >nul && set DEPT=电子政务处
echo %PC% | findstr /b /i "WLAQ" >nul && set DEPT=网络安全科
echo %PC% | findstr /b /i "JCZX" >nul && set DEPT=信息中心

if "%DEPT%"=="" (
    echo 未识别的计算机名前缀 %PC%，仅映射公共盘。
    goto :done
)

echo 映射部门盘 P:（%DEPT%）
net use P: \\%SERVER%\部门\%DEPT% /user:%SVC_USER% %SVC_PASS% /persistent:no
if errorlevel 1 (
    echo 部门盘映射失败，可能尚未开通权限，请联系信息中心。
)

if /i "%DEPT%"=="网络安全科" (
    echo 映射安全审计盘 S:
    net use S: \\%SERVER%\安全审计 /user:%SVC_USER% %SVC_PASS% /persistent:no
)

rem 政务服务处与办公室的电脑额外添加共享打印机
if /i "%DEPT%"=="政务服务处" (
    echo 添加窗口回执打印机...
    rundll32 printui.dll,PrintUIEntry /in /n "\\%SERVER%\ZW-HP-04" /q
    rundll32 printui.dll,PrintUIEntry /y /n "\\%SERVER%\ZW-HP-04" /q
)
if /i "%DEPT%"=="办公室" (
    echo 添加文印室打印机...
    rundll32 printui.dll,PrintUIEntry /in /n "\\%SERVER%\BGS-RICOH-02" /q
)

:done
rem 记录本次映射结果，便于信息中心排查，日志保留在用户临时目录
set LOGDIR=%TEMP%\mapdrive
if not exist "%LOGDIR%" mkdir "%LOGDIR%"
echo %date% %time% %COMPUTERNAME% %USERNAME% dept=%DEPT% done >> "%LOGDIR%\mapdrive.log"
echo.
echo 映射完成：
net use
echo 如有问题请拨打信息中心服务台 内线 8008。
endlocal
exit /b 0

:fail
echo 映射失败，错误码 %errorlevel%。请确认电脑已加入 linlan-data.example 域。
endlocal
exit /b 2
'''


def c15_bat(c):
    path = "代码/ops/映射共享盘.bat"
    svc = "svc_mapdrive"
    pwd = "Svc#Map2026k"
    code = _t(_BAT, SERVER=PF.FS01, USER=svc, PASS=pwd)
    art = T.write_source(code, "bat", encoding="gbk")
    unc = "\\\\%s\\公共资料" % PF.FS01
    pl = [P("credential", pwd, "变量 SVC_PASS"), P("account", "LINLAN\\" + svc, "变量 SVC_USER"), P("url", unc, "net use Z: 的共享路径")]
    c.add(path, art, pl)


# =====================================================================================================
_VBS = r'''' 热线机房值班电脑上的数据库连通性巡检脚本
' 每 10 分钟由计划任务调用一次：检查热线库能否连接、当天工单量是否异常偏低、最近一次通话写入时间是否超过 15 分钟。
' 结果追加写入 D:\hotline_check\check.log，异常时弹出提示并写入 alert.flag 供值班人员处理。
Option Explicit

Const LOG_DIR = "D:\hotline_check\"
Const ODBC_CONN = "Driver={SQL Server};Server=@@HOST@@,1433;Database=HotlineDB;Uid=rx_app;Pwd=@@PWD@@;"
Const MIN_TICKETS_BY_NOON = 150
Const MAX_CALL_GAP_MINUTES = 15

Dim fso, conn, rs, logFile, hasAlert
Set fso = CreateObject("Scripting.FileSystemObject")
hasAlert = False

Sub WriteLog(msg)
    Dim f
    If Not fso.FolderExists(LOG_DIR) Then fso.CreateFolder LOG_DIR
    Set f = fso.OpenTextFile(LOG_DIR & "check.log", 8, True)
    f.WriteLine Now & " " & msg
    f.Close
End Sub

Sub Alert(msg)
    Dim f
    hasAlert = True
    WriteLog "[告警] " & msg
    Set f = fso.CreateTextFile(LOG_DIR & "alert.flag", True)
    f.WriteLine Now & " " & msg
    f.Close
End Sub

Function QueryScalar(sql)
    Set rs = conn.Execute(sql)
    If rs.EOF Then
        QueryScalar = Null
    Else
        QueryScalar = rs.Fields(0).Value
    End If
    rs.Close
End Function

On Error Resume Next
Set conn = CreateObject("ADODB.Connection")
conn.ConnectionTimeout = 8
conn.Open ODBC_CONN
If Err.Number <> 0 Then
    Alert "无法连接热线库：" & Err.Description
    WScript.Quit 1
End If
On Error GoTo 0

Dim ticketCount, lastCall, gap
ticketCount = QueryScalar("SELECT COUNT(*) FROM dbo.hl_ticket WHERE created_at >= CONVERT(date, GETDATE())")
If Hour(Now) >= 12 And ticketCount < MIN_TICKETS_BY_NOON Then
    Alert "今日工单量偏低：" & ticketCount & " 条（中午应不少于 " & MIN_TICKETS_BY_NOON & " 条）"
End If

lastCall = QueryScalar("SELECT MAX(started_at) FROM dbo.hl_call")
If IsNull(lastCall) Then
    Alert "通话记录表为空"
Else
    gap = DateDiff("n", lastCall, Now)
    If gap > MAX_CALL_GAP_MINUTES And Hour(Now) >= 8 And Hour(Now) < 18 Then
        Alert "最近一次通话写入已过 " & gap & " 分钟，请检查 CTI 对接服务"
    End If
End If

' 最近 30 分钟有通话的坐席数：工作时间内低于 3 个说明大面积坐席掉线
Dim activeAgents, lastHangup
activeAgents = QueryScalar("SELECT COUNT(DISTINCT agent_no) FROM dbo.hl_call WHERE started_at >= DATEADD(minute, -30, GETDATE())")
If Hour(Now) >= 9 And Hour(Now) < 17 And Not IsNull(activeAgents) Then
    If activeAgents < 3 Then
        Alert "最近 30 分钟只有 " & activeAgents & " 个坐席有通话，请检查坐席客户端与话务平台"
    End If
End If

' 挂机事件的回写时间：超过 20 分钟没有回写，通常是 CTI 对接服务卡住
lastHangup = QueryScalar("SELECT MAX(updated_at) FROM dbo.hl_call WHERE state = 'HANGUP'")
If Not IsNull(lastHangup) Then
    If DateDiff("n", lastHangup, Now) > 20 And Hour(Now) >= 8 And Hour(Now) < 18 Then
        Alert "挂机事件已 " & DateDiff("n", lastHangup, Now) & " 分钟没有回写"
    End If
End If

' 日志超过 5 MB 时改名归档，只保留最近一份
If fso.FileExists(LOG_DIR & "check.log") Then
    If fso.GetFile(LOG_DIR & "check.log").Size > 5 * 1024 * 1024 Then
        If fso.FileExists(LOG_DIR & "check.old.log") Then fso.DeleteFile LOG_DIR & "check.old.log"
        fso.MoveFile LOG_DIR & "check.log", LOG_DIR & "check.old.log"
    End If
End If

If Not hasAlert Then
    WriteLog "[正常] 今日工单 " & ticketCount & " 条，最近通话 " & lastCall
    If fso.FileExists(LOG_DIR & "alert.flag") Then fso.DeleteFile LOG_DIR & "alert.flag"
End If
conn.Close
WScript.Quit 0
'''


def c16_vbs(c):
    path = "代码/ops/check_hotline_db.vbs"
    rx = SYSTEMS["rx"]
    code = _t(_VBS, HOST=rx["db_host"], PWD=rx["db_pwd"])
    art = T.write_source(code, "vbs", encoding="gbk")
    conn = "Driver={SQL Server};Server=%s,1433;Database=HotlineDB;Uid=rx_app;Pwd=%s;" % (rx["db_host"], rx["db_pwd"])
    pl = [P("connection_string", conn, "常量 ODBC_CONN"), P("credential", rx["db_pwd"], "常量 ODBC_CONN 的 Pwd"), P("ip", rx["db_host"], "常量 ODBC_CONN 的 Server")]
    c.add(path, art, pl)


def run(c):
    for fn in (c01_java, c02_py, c03_ts, c04_go, c05_c, c06_cs, c07_php, c08_rb, c09_rs, c10_kt, c11_vue, c12_sql,
               c13_sh, c14_ps1, c15_bat, c16_vbs):
        fn(c)
