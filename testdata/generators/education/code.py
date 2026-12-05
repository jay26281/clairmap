"""源代码与脚本：每种附录 B 代码类一份，都是学校自研或外包单位交付的业务程序片段。

代码正文里的 @@名字@@ 由 _fill() 填入画像里的地址与口令（不用花括号占位，免得和 Java、Go、C 的语法打架）。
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


def _add(c, rel, lang, code, scenario, planted, risks, encoding="utf-8", crlf=None, fmt=None, extra=()):
    art = T.write_source(code, lang, encoding=encoding, crlf=crlf)
    n = sum(1 for ln in art.data.decode(encoding if encoding != "gbk" else "gb18030").splitlines() if ln.strip())
    assert n >= 80, "%s 只有 %d 行" % (rel, n)
    feats = ["non_utf8_encoding"] if encoding not in ("utf-8", "ascii") else []
    feats += list(extra)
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
JAVA = r'''package cn.edu.lut.learn.jwsync;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;
import java.util.ArrayList;
import java.util.List;
import java.util.logging.Logger;

/**
 * 在线课程平台向教务管理系统回写平时成绩。
 * 正常走教务开放接口；接口不可用时（选课高峰限流）退回到直连教务库只读视图核对。
 * 维护：信息化办公室 冯晓楠
 */
public class JwGradeSyncClient {

    private static final Logger LOG = Logger.getLogger(JwGradeSyncClient.class.getName());

    private static final String OPENAPI_BASE = "https://@@JWHOST@@/openapi/v2/";
    private static final String SYNC_TOKEN = "@@TOKEN@@";

    // 兜底直连：只读视图 V_CJ，夜间核对用
    private static final String JDBC_URL = "jdbc:oracle:thin:@10.111.20.12:1521/JWDB";
    private static final String JDBC_USER = "@@JWUSER@@";
    private static final String JDBC_PASS = "@@JWPASS@@";

    private static final int BATCH = 500;

    public static class Grade {
        public final String xh;
        public final String kch;
        public final String jxbh;
        public final double score;

        public Grade(String xh, String kch, String jxbh, double score) {
            this.xh = xh;
            this.kch = kch;
            this.jxbh = jxbh;
            this.score = score;
        }

        String toJson() {
            return String.format("{\"xh\":\"%s\",\"kch\":\"%s\",\"jxbh\":\"%s\",\"pscj\":%.1f}", xh, kch, jxbh, score);
        }
    }

    public int push(String batchId, List<Grade> grades) throws IOException {
        int sent = 0;
        for (int i = 0; i < grades.size(); i += BATCH) {
            List<Grade> part = grades.subList(i, Math.min(grades.size(), i + BATCH));
            StringBuilder body = new StringBuilder("{\"batch\":\"").append(batchId).append("\",\"items\":[");
            for (int k = 0; k < part.size(); k++) {
                if (k > 0) {
                    body.append(',');
                }
                body.append(part.get(k).toJson());
            }
            body.append("]}");
            int code = post("grades/usual", body.toString());
            if (code == 429) {
                LOG.warning("教务接口限流，暂停 60 秒后重试批次 " + batchId);
                sleep(60_000);
                i -= BATCH;
                continue;
            }
            if (code != 200) {
                throw new IOException("回写失败 HTTP " + code + " batch=" + batchId);
            }
            sent += part.size();
        }
        return sent;
    }

    private int post(String path, String json) throws IOException {
        HttpURLConnection conn = (HttpURLConnection) new URL(OPENAPI_BASE + path).openConnection();
        conn.setRequestMethod("POST");
        conn.setConnectTimeout(5000);
        conn.setReadTimeout(20000);
        conn.setDoOutput(true);
        conn.setRequestProperty("Content-Type", "application/json; charset=utf-8");
        conn.setRequestProperty("X-Jw-Token", SYNC_TOKEN);
        try (OutputStream out = conn.getOutputStream()) {
            out.write(json.getBytes(StandardCharsets.UTF_8));
        }
        int code = conn.getResponseCode();
        if (code >= 400) {
            try (BufferedReader r = new BufferedReader(new InputStreamReader(conn.getErrorStream(), StandardCharsets.UTF_8))) {
                String line;
                while ((line = r.readLine()) != null) {
                    LOG.fine(line);
                }
            }
        }
        return code;
    }

    /** 夜间核对：比较课程平台批次与教务库中已入库的平时成绩。 */
    public List<String> verify(String jxbh, List<Grade> local) throws SQLException {
        List<String> diff = new ArrayList<>();
        try (Connection db = DriverManager.getConnection(JDBC_URL, JDBC_USER, JDBC_PASS);
             PreparedStatement ps = db.prepareStatement("SELECT XH, PSCJ FROM V_CJ WHERE JXBH = ?")) {
            ps.setString(1, jxbh);
            try (ResultSet rs = ps.executeQuery()) {
                while (rs.next()) {
                    String xh = rs.getString(1);
                    double v = rs.getDouble(2);
                    for (Grade g : local) {
                        if (g.xh.equals(xh) && Math.abs(g.score - v) > 0.05) {
                            diff.add(xh + " 平台 " + g.score + " 教务 " + v);
                        }
                    }
                }
            }
        }
        return diff;
    }

    private static void sleep(long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }
}
'''


def _java(c, ctx, S):
    rel = "信息化办公室/在线课程平台/learn-server/src/main/java/cn/edu/lut/learn/jwsync/JwGradeSyncClient.java"
    J = S["jwxt"]
    tok = "jw-sync-2026-e47b19f2c6"
    code = _fill(JAVA, JWHOST=J["host"], TOKEN=tok, JWUSER=J["admin"], JWPASS=J["pw"])
    _add(c, rel, "java", code,
         "在线课程平台回写平时成绩的 Java 客户端，冯晓楠把教务同步令牌和教务库只读账号口令都写成了常量",
         [P("credential", J["pw"], "JDBC_PASS 常量", "教务库 jw_app 口令"), P("credential", tok, "SYNC_TOKEN 常量", "教务同步令牌"),
          P("account", J["admin"], "JDBC_USER 常量"), P("url", "https://%s/openapi/v2/" % J["host"], "OPENAPI_BASE 常量"),
          P("ip", "10.111.20.12", "JDBC_URL 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Python
PY = r'''"""新生统一身份认证账号批量开通。

读取迎新系统导出的新生名单（CSV：学号,姓名,学院,手机），在 OpenLDAP 中创建 uid=学号 的账号，
并把初始口令短信下发。2026 年起初始口令改为随机生成，本脚本保留旧规则作为“缓报到”学生的兜底。
维护：信息化办公室 杜文博
"""
import csv
import hashlib
import base64
import os
import secrets
import string
import sys
import time

from ldap3 import Server, Connection, MODIFY_REPLACE  # noqa: F401

LDAP_URL = "ldap://10.111.10.21"
BIND_DN = "@@BINDDN@@"
BIND_PW = "@@BINDPW@@"          # 迁移到只读绑定账号后删除（等保 H-01）
BASE = "ou=students,dc=linlan-ut,dc=example"

LEGACY_INITIAL = "@@INITPW@@"     # 缓报到学生统一初始口令，首次登录强制修改

SMS_API = "https://sms.@@DOMAIN@@/api/send"


def ssha(password):
    salt = secrets.token_bytes(4) if os.environ.get("LUT_REAL_SALT") else b"lut!"
    h = hashlib.sha1(password.encode("utf-8") + salt).digest()
    return "{SSHA}" + base64.b64encode(h + salt).decode("ascii")


def random_password(n=10):
    alphabet = string.ascii_letters + string.digits
    while True:
        pw = "".join(secrets.choice(alphabet) for _ in range(n))
        if any(ch.isdigit() for ch in pw) and any(ch.isupper() for ch in pw):
            return pw


def read_roster(path):
    with open(path, newline="", encoding="utf-8-sig") as f:
        for row in csv.DictReader(f):
            xh = row["学号"].strip()
            if len(xh) != 12 or not xh.isdigit():
                print("跳过学号格式错误的行：", row, file=sys.stderr)
                continue
            yield xh, row["姓名"].strip(), row["学院"].strip(), row.get("手机", "").strip()


def entry(xh, name, college, mobile, password):
    return {
        "objectClass": ["inetOrgPerson", "posixAccount", "shadowAccount"],
        "uid": xh,
        "cn": name,
        "sn": name[:1],
        "ou": college,
        "mobile": mobile,
        "mail": "%s@stu.@@DOMAIN@@" % xh,
        "uidNumber": str(200000 + int(xh[-6:])),
        "gidNumber": "20026",
        "homeDirectory": "/home/stu/%s" % xh,
        "userPassword": ssha(password),
        "shadowLastChange": "0",
    }


def main(path, legacy=False, dry_run=True):
    conn = Connection(Server(LDAP_URL), BIND_DN, BIND_PW, auto_bind=True)
    created, skipped = 0, 0
    sms = []
    for xh, name, college, mobile in read_roster(path):
        dn = "uid=%s,%s" % (xh, BASE)
        if conn.search(dn, "(objectClass=*)", attributes=["uid"]):
            skipped += 1
            continue
        pw = LEGACY_INITIAL if legacy else random_password()
        if dry_run:
            print("DRY", dn)
            continue
        if conn.add(dn, attributes=entry(xh, name, college, mobile, pw)):
            created += 1
            if mobile and not legacy:
                sms.append((mobile, "【临澜理工】%s 同学，统一身份认证账号 %s 已开通，初始口令 %s" % (name, xh, pw)))
        else:
            print("创建失败", dn, conn.result, file=sys.stderr)
        if created % 200 == 0:
            time.sleep(1)
    conn.unbind()
    print("新建 %d，已存在 %d，待发短信 %d" % (created, skipped, len(sms)))
    return sms


if __name__ == "__main__":
    if len(sys.argv) < 2:
        print("用法：provision_freshmen.py 名单.csv [--legacy] [--commit]")
        sys.exit(2)
    main(sys.argv[1], legacy="--legacy" in sys.argv, dry_run="--commit" not in sys.argv)
'''


def _py(c, ctx, S):
    rel = "信息化办公室/idm-scripts/provision_freshmen.py"
    C = S["cas"]
    code = _fill(PY, BINDDN=C["admin"], BINDPW=C["pw"], INITPW="Lut@2026", DOMAIN=ctx.D)
    _add(c, rel, "py", code,
         "统一身份认证管理员杜文博写的新生 LDAP 账号批量开通脚本，绑定用的是目录管理员 cn=Manager，缓报到学生的统一初始口令也写在常量里",
         [P("credential", C["pw"], "BIND_PW 常量", "LDAP cn=Manager 口令"),
          P("credential", "Lut@2026", "LEGACY_INITIAL 常量", "缓报到新生统一初始口令"),
          P("account", C["admin"], "BIND_DN 常量"), P("ip", "10.111.10.21", "LDAP_URL 常量"),
          P("url", "https://sms.%s/api/send" % ctx.D, "SMS_API 常量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure", "default_or_weak_password"])


# ---------------------------------------------------------------------- TypeScript
TS = r'''// 在线课程平台管理端：请求封装与教务接口代理
// 冯晓楠 2026-03；联调阶段用的服务令牌写死在这里，上线后改由网关注入
import axios, { AxiosInstance, AxiosRequestConfig, AxiosError } from "axios";

export const API_BASE = "https://@@LEARNHOST@@/api";
export const JW_PROXY = "https://@@JWHOST@@/openapi/v2";

// 课程平台服务账号令牌（learn_svc），网关上线前临时使用
const SERVICE_TOKEN = "@@SVCTOKEN@@";

export interface Course {
  kch: string;
  kcmc: string;
  jxbh: string;
  teacher: string;
  studentCount: number;
}

export interface UsualScore {
  xh: string;
  homework: number;
  quiz: number;
  discussion: number;
}

function createClient(base: string): AxiosInstance {
  const inst = axios.create({ baseURL: base, timeout: 15000 });
  inst.interceptors.request.use((cfg: AxiosRequestConfig) => {
    const t = window.localStorage.getItem("lut_learn_token") || SERVICE_TOKEN;
    cfg.headers = { ...(cfg.headers || {}), Authorization: "Bearer " + t };
    return cfg;
  });
  inst.interceptors.response.use(
    (r) => r,
    (err: AxiosError) => {
      if (err.response && err.response.status === 401) {
        window.location.href = "https://@@CASHOST@@/cas/login?service=" + encodeURIComponent(window.location.href);
      }
      return Promise.reject(err);
    }
  );
  return inst;
}

const api = createClient(API_BASE);
const jw = createClient(JW_PROXY);

export async function listMyCourses(term: string): Promise<Course[]> {
  const { data } = await api.get("/teacher/courses", { params: { term } });
  return data.items as Course[];
}

export async function loadUsualScores(jxbh: string): Promise<UsualScore[]> {
  const { data } = await api.get("/scores/usual/" + encodeURIComponent(jxbh));
  return data.items as UsualScore[];
}

export function weighted(s: UsualScore): number {
  const v = s.homework * 0.5 + s.quiz * 0.3 + s.discussion * 0.2;
  return Math.round(v * 10) / 10;
}

export async function submitToJw(jxbh: string, scores: UsualScore[]): Promise<number> {
  const items = scores.map((s) => ({ xh: s.xh, jxbh, pscj: weighted(s) }));
  let sent = 0;
  for (let i = 0; i < items.length; i += 200) {
    const part = items.slice(i, i + 200);
    try {
      await jw.post("/grades/usual", { batch: jxbh + "-" + Date.now(), items: part });
      sent += part.length;
    } catch (e) {
      const err = e as AxiosError;
      if (err.response && err.response.status === 429) {
        await new Promise((r) => setTimeout(r, 60000));
        i -= 200;
        continue;
      }
      throw e;
    }
  }
  return sent;
}

export async function exportRoster(jxbh: string): Promise<Blob> {
  const { data } = await api.get("/roster/export", { params: { jxbh, fields: "xh,xm,bj,sj" }, responseType: "blob" });
  return data as Blob;
}

export function formatTerm(year: number, semester: 1 | 2): string {
  return `${year}-${year + 1}-${semester}`;
}
'''


def _ts(c, ctx, S):
    rel = "信息化办公室/在线课程平台/learn-admin/src/api/client.ts"
    tok = "lut-learn-svc-7c2e5a91f04b"
    code = _fill(TS, LEARNHOST=S["learn"]["host"], JWHOST=S["jwxt"]["host"], SVCTOKEN=tok, CASHOST=S["cas"]["host"])
    _add(c, rel, "ts", code, "课程平台管理端的 axios 封装，冯晓楠 3 月对接教务开放接口时把 learn_svc 令牌写成常量 SERVICE_TOKEN，说好由网关注入却拖到期末没上线，令牌随管理端前端包一起分发",
         [P("credential", tok, "SERVICE_TOKEN 常量", "课程平台服务账号令牌"),
          P("url", "https://%s/api" % S["learn"]["host"], "API_BASE 常量"),
          P("url", "https://%s/openapi/v2" % S["jwxt"]["host"], "JW_PROXY 常量")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- Vue
VUE = r'''<template>
  <div class="yx-login">
    <header class="yx-login__head">
      <img src="/static/lut-logo.png" alt="临澜理工大学" />
      <h1>2026 级迎新系统 · 管理端</h1>
    </header>
    <form class="yx-login__form" @submit.prevent="onSubmit">
      <label>
        账号
        <input v-model.trim="form.username" autocomplete="username" placeholder="工号或管理员账号" />
      </label>
      <label>
        口令
        <input v-model="form.password" type="password" autocomplete="current-password" />
      </label>
      <label class="yx-login__remember">
        <input v-model="form.remember" type="checkbox" /> 记住我（7 天）
      </label>
      <p v-if="error" class="yx-login__error">{{ error }}</p>
      <button type="submit" :disabled="loading">{{ loading ? "登录中…" : "登录" }}</button>
      <a class="yx-login__cas" :href="casUrl">使用统一身份认证登录</a>
    </form>
    <footer>技术支持：澜数智校 @@VPHONE@@</footer>
  </div>
</template>

<script>
import axios from "axios";

const API = "https://@@YXHOST@@/admin/api";
const CAS = "https://@@CASHOST@@/cas/login";

// 迎新现场培训辅导员时自动填充，正式环境构建时 NODE_ENV=production 不会生效
const DEMO = { username: "yxadmin", password: "@@DEMOPW@@" };

export default {
  name: "YxLogin",
  data() {
    return {
      form: { username: "", password: "", remember: false },
      loading: false,
      error: "",
    };
  },
  computed: {
    casUrl() {
      return CAS + "?service=" + encodeURIComponent(window.location.origin + "/admin/");
    },
  },
  created() {
    if (process.env.NODE_ENV !== "production" || window.location.search.indexOf("demo=1") >= 0) {
      this.form.username = DEMO.username;
      this.form.password = DEMO.password;
    }
  },
  methods: {
    async onSubmit() {
      if (!this.form.username || !this.form.password) {
        this.error = "请输入账号和口令";
        return;
      }
      this.loading = true;
      this.error = "";
      try {
        const { data } = await axios.post(API + "/login", this.form);
        window.localStorage.setItem("yx_token", data.token);
        if (this.form.remember) {
          window.localStorage.setItem("yx_remember", JSON.stringify(this.form));
        }
        this.$router.push("/dashboard");
      } catch (e) {
        this.error = (e.response && e.response.data && e.response.data.message) || "登录失败";
      } finally {
        this.loading = false;
      }
    },
  },
};
</script>

<style scoped>
.yx-login {
  max-width: 420px;
  margin: 8vh auto;
  font-family: "PingFang SC", "Microsoft YaHei", sans-serif;
}
.yx-login__head {
  display: flex;
  align-items: center;
  gap: 12px;
}
.yx-login__form label {
  display: block;
  margin: 12px 0;
}
.yx-login__error {
  color: #c0392b;
}
.yx-login__cas {
  display: block;
  margin-top: 16px;
}
</style>
'''


def _vue(c, ctx, S):
    rel = "学生工作处/迎新系统/yx-admin/src/views/Login.vue"
    pw = "Yx@2026"
    code = _fill(VUE, VPHONE=ctx.VENDOR["澜数智校"]["mobile"], YXHOST=S["yx"]["host"], CASHOST=S["cas"]["host"], DEMOPW=pw)
    _add(c, rel, "vue", code,
         "迎新系统管理端登录页组件，澜数智校为给辅导员做培训在开发模式下自动填充管理员口令，加 demo=1 参数在正式环境也会生效",
         [P("credential", pw, "DEMO 常量", "迎新系统管理端 yxadmin 口令"), P("account", "yxadmin", "DEMO 常量"),
          P("url", "https://%s/admin/api" % S["yx"]["host"], "API 常量"),
          P("phone", ctx.VENDOR["澜数智校"]["mobile"], "页脚")],
         ["plaintext_credential", "default_or_weak_password", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Go
GO = r'''// portal-stat：统计宿舍网在线用户与认证失败账号，每天 8:00 推送到网络组工作群
// 周博文 2026-03；读 RADIUS 记账库 radacct（只读查询，勿在高峰期运行）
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
	"time"

	_ "github.com/go-sql-driver/mysql"
)

const (
	dsn        = "radius:@@RPW@@@tcp(10.111.1.43:3306)/radius?parseTime=true&loc=Local"
	webhookURL = "https://im.@@DOMAIN@@/hook/net-group?key=@@HOOKKEY@@"
	topN       = 20
)

type failRow struct {
	User  string
	Count int
	Bldg  string
}

type report struct {
	Date      string    `json:"date"`
	Online    int       `json:"online"`
	PeakEast  int       `json:"peak_east"`
	PeakWest  int       `json:"peak_west"`
	TopFailed []failRow `json:"top_failed"`
}

func queryOnline(db *sql.DB) (int, error) {
	var n int
	err := db.QueryRow("SELECT COUNT(*) FROM radacct WHERE acctstoptime IS NULL").Scan(&n)
	return n, err
}

func queryPeak(db *sql.DB, prefix string, day time.Time) (int, error) {
	var n int
	err := db.QueryRow(`SELECT IFNULL(MAX(c),0) FROM (
	    SELECT COUNT(*) c FROM radacct
	    WHERE framedipaddress LIKE ? AND acctstarttime BETWEEN ? AND ?
	    GROUP BY HOUR(acctstarttime)) t`,
		prefix+"%", day, day.Add(24*time.Hour)).Scan(&n)
	return n, err
}

func queryFailed(db *sql.DB, day time.Time) ([]failRow, error) {
	rows, err := db.Query(`SELECT username, COUNT(*), IFNULL(MAX(nasportid),'') FROM radpostauth
	    WHERE reply = 'Access-Reject' AND authdate BETWEEN ? AND ? GROUP BY username`, day, day.Add(24*time.Hour))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []failRow
	for rows.Next() {
		var r failRow
		if err := rows.Scan(&r.User, &r.Count, &r.Bldg); err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Count > out[j].Count })
	if len(out) > topN {
		out = out[:topN]
	}
	return out, rows.Err()
}

func push(r report) error {
	text := fmt.Sprintf("宿舍网日报 %s\n当前在线 %d，东区峰值 %d，西区峰值 %d", r.Date, r.Online, r.PeakEast, r.PeakWest)
	for i, f := range r.TopFailed {
		if i >= 5 {
			break
		}
		text += fmt.Sprintf("\n失败 TOP%d %s %d 次", i+1, f.User, f.Count)
	}
	body, _ := json.Marshal(map[string]interface{}{"msgtype": "text", "text": map[string]string{"content": text}})
	resp, err := http.Post(webhookURL, "application/json", bytes.NewReader(body))
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return fmt.Errorf("webhook HTTP %d", resp.StatusCode)
	}
	return nil
}

func main() {
	db, err := sql.Open("mysql", dsn)
	if err != nil {
		log.Fatal(err)
	}
	defer db.Close()
	day := time.Now().Truncate(24 * time.Hour).Add(-24 * time.Hour)
	var r report
	r.Date = day.Format("2006-01-02")
	if r.Online, err = queryOnline(db); err != nil {
		log.Fatal(err)
	}
	r.PeakEast, _ = queryPeak(db, "172.21.1", day)
	r.PeakWest, _ = queryPeak(db, "172.21.3", day)
	if r.TopFailed, err = queryFailed(db, day); err != nil {
		log.Println("查询失败账号出错：", err)
	}
	if os.Getenv("DRY") != "" {
		out, _ := json.MarshalIndent(r, "", "  ")
		fmt.Println(string(out))
		return
	}
	if err := push(r); err != nil {
		log.Fatal(err)
	}
}
'''


def _go(c, ctx, S):
    rel = "网络中心/tools/portal-stat/main.go"
    key = "6b1f0e2c-93ad-4c7e-b5d8-lutnet"
    code = _fill(GO, RPW=ctx.PW["radius"], DOMAIN=ctx.D, HOOKKEY=key)
    _add(c, rel, "go", code,
         "网络组组长周博文写的宿舍网日报小工具，直接用 radius 账号读记账库，数据库口令和群机器人密钥写在常量里",
         [P("credential", ctx.PW["radius"], "dsn 常量", "RADIUS 记账库 radius 口令"),
          P("connection_string", "radius:%s@tcp(10.111.1.43:3306)/radius?parseTime=true&loc=Local" % ctx.PW["radius"],
            "dsn 常量"),
          P("url", "https://im.%s/hook/net-group?key=%s" % (ctx.D, key), "webhookURL 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- C
C_SRC = r'''/*
 * ecard_pos_link.c —— 食堂 POS 终端与一卡通前置机之间的报文通讯模块
 * 卡联通达 V5 平台交付源码（2018 年版，2026 年食堂改造时重新编译）
 * 前置机：@@FEIP@@:9100   终端签到口令与 MAC 密钥写在下面的宏里
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <sys/socket.h>

#define FE_HOST        "@@FEIP@@"
#define FE_PORT        9100
#define POS_SIGNIN_PW  "@@SIGNPW@@"
#define MAC_KEY_HEX    "@@MACKEY@@"
#define MSG_MAX        512

typedef struct {
    char     term_id[9];
    char     merchant[16];
    uint32_t seq;
    int      sock;
} pos_ctx;

static uint16_t crc16(const unsigned char *p, size_t n)
{
    uint16_t crc = 0xFFFF;
    for (size_t i = 0; i < n; i++) {
        crc ^= p[i];
        for (int b = 0; b < 8; b++)
            crc = (crc & 1) ? (crc >> 1) ^ 0xA001 : crc >> 1;
    }
    return crc;
}

static int fe_connect(pos_ctx *ctx)
{
    struct sockaddr_in sa;
    ctx->sock = socket(AF_INET, SOCK_STREAM, 0);
    if (ctx->sock < 0)
        return -1;
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons(FE_PORT);
    inet_pton(AF_INET, FE_HOST, &sa.sin_addr);
    if (connect(ctx->sock, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        close(ctx->sock);
        ctx->sock = -1;
        return -2;
    }
    return 0;
}

static int send_frame(pos_ctx *ctx, char type, const char *body)
{
    unsigned char buf[MSG_MAX];
    size_t n = strlen(body);
    if (n + 8 > sizeof(buf))
        return -1;
    buf[0] = 0x02;
    buf[1] = (unsigned char)type;
    buf[2] = (unsigned char)((n >> 8) & 0xFF);
    buf[3] = (unsigned char)(n & 0xFF);
    memcpy(buf + 4, body, n);
    uint16_t crc = crc16(buf + 1, n + 3);
    buf[n + 4] = (unsigned char)(crc >> 8);
    buf[n + 5] = (unsigned char)(crc & 0xFF);
    buf[n + 6] = 0x03;
    ctx->seq++;
    return (int)send(ctx->sock, buf, n + 7, 0);
}

int pos_signin(pos_ctx *ctx)
{
    char body[128];
    snprintf(body, sizeof(body), "T=%s;M=%s;P=%s;K=%s", ctx->term_id, ctx->merchant, POS_SIGNIN_PW, MAC_KEY_HEX);
    return send_frame(ctx, 'S', body);
}

int pos_consume(pos_ctx *ctx, const char *card_no, int cents)
{
    char body[160];
    if (cents <= 0 || cents > 50000)
        return -3;
    snprintf(body, sizeof(body), "T=%s;C=%s;A=%d;N=%u", ctx->term_id, card_no, cents, ctx->seq);
    return send_frame(ctx, 'C', body);
}

int main(int argc, char **argv)
{
    pos_ctx ctx;
    memset(&ctx, 0, sizeof(ctx));
    strncpy(ctx.term_id, argc > 1 ? argv[1] : "BH010001", sizeof(ctx.term_id) - 1);
    strncpy(ctx.merchant, argc > 2 ? argv[2] : "BH-CANTEEN-01", sizeof(ctx.merchant) - 1);
    if (fe_connect(&ctx) != 0) {
        fprintf(stderr, "连接前置机 %s:%d 失败\n", FE_HOST, FE_PORT);
        return 1;
    }
    if (pos_signin(&ctx) < 0) {
        fprintf(stderr, "签到失败\n");
        return 2;
    }
    printf("终端 %s 已签到，流水号 %u\n", ctx.term_id, ctx.seq);
    close(ctx.sock);
    return 0;
}
'''


def _c(c, ctx, S):
    rel = "后勤保障处/一卡通POS/src/ecard_pos_link.c"
    mac = "3F7A91C2D04E58B6"
    code = _fill(C_SRC, FEIP="10.111.30.20", SIGNPW="Pos#Kl2018", MACKEY=mac)
    _add(c, rel, "c", code,
         "卡联通达交付的食堂 POS 终端通讯模块 C 源码，终端签到口令和报文 MAC 密钥编译进了宏定义",
         [P("credential", "Pos#Kl2018", "POS_SIGNIN_PW 宏", "POS 终端签到口令"),
          P("credential", mac, "MAC_KEY_HEX 宏", "POS 报文 MAC 密钥"), P("ip", "10.111.30.20", "FE_HOST 宏")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- C#
CS = r'''using System;
using System.Collections.Generic;
using System.Data;
using System.Data.SqlClient;
using System.Globalization;
using System.IO;
using System.Net;
using System.Text;

namespace Lut.Ecard.BankReconcile
{
    /// <summary>
    /// 一卡通圈存流水与澜江农商行前置对账文件比对。
    /// 每天 06:30 由计划任务执行；差异写入 ECARD.dbo.RECON_DIFF 并邮件通知结算员。
    /// 卡联通达 2021 年交付，后勤保障处孟庆华 2026 年修改了 FTP 目录
    /// </summary>
    internal static class Program
    {
        private const string EcardConn =
            "Server=@@EIP@@,1433;Database=ECARD;User Id=sa;Password=@@EPW@@;TrustServerCertificate=True";

        private const string BankFtp = "ftp://@@BANKFTP@@/recon/";
        private const string BankFtpUser = "lut_ecard";
        private const string BankFtpPass = "@@FTPPW@@";

        private sealed class Txn
        {
            public string Serial;
            public string CardNo;
            public decimal Amount;
            public DateTime Time;
        }

        private static int Main(string[] args)
        {
            DateTime day = args.Length > 0
                ? DateTime.ParseExact(args[0], "yyyyMMdd", CultureInfo.InvariantCulture)
                : DateTime.Today.AddDays(-1);
            var bank = DownloadBankFile(day);
            var local = LoadLocal(day);
            int diff = 0;
            foreach (var kv in local)
            {
                if (!bank.TryGetValue(kv.Key, out var b))
                {
                    SaveDiff(day, kv.Value, "银行无记录");
                    diff++;
                }
                else if (b.Amount != kv.Value.Amount)
                {
                    SaveDiff(day, kv.Value, "金额不符 银行 " + b.Amount.ToString("0.00"));
                    diff++;
                }
            }
            foreach (var kv in bank)
            {
                if (!local.ContainsKey(kv.Key))
                {
                    SaveDiff(day, kv.Value, "一卡通无记录");
                    diff++;
                }
            }
            Console.WriteLine("{0:yyyy-MM-dd} 本地 {1} 笔，银行 {2} 笔，差异 {3} 笔", day, local.Count, bank.Count, diff);
            return diff == 0 ? 0 : 3;
        }

        private static Dictionary<string, Txn> DownloadBankFile(DateTime day)
        {
            var result = new Dictionary<string, Txn>();
            var req = (FtpWebRequest)WebRequest.Create(BankFtp + "LUT_QC_" + day.ToString("yyyyMMdd") + ".txt");
            req.Method = WebRequestMethods.Ftp.DownloadFile;
            req.Credentials = new NetworkCredential(BankFtpUser, BankFtpPass);
            using (var resp = (FtpWebResponse)req.GetResponse())
            using (var reader = new StreamReader(resp.GetResponseStream(), Encoding.GetEncoding("GB18030")))
            {
                string line;
                while ((line = reader.ReadLine()) != null)
                {
                    var f = line.Split('|');
                    if (f.Length < 4) continue;
                    result[f[0]] = new Txn
                    {
                        Serial = f[0],
                        CardNo = f[1],
                        Amount = decimal.Parse(f[2], CultureInfo.InvariantCulture),
                        Time = DateTime.ParseExact(f[3], "yyyyMMddHHmmss", CultureInfo.InvariantCulture)
                    };
                }
            }
            return result;
        }

        private static Dictionary<string, Txn> LoadLocal(DateTime day)
        {
            var result = new Dictionary<string, Txn>();
            using (var conn = new SqlConnection(EcardConn))
            using (var cmd = new SqlCommand(
                "SELECT SERIAL, CARDNO, AMOUNT, TXTIME FROM dbo.QC_FLOW WHERE TXTIME >= @d AND TXTIME < @e", conn))
            {
                cmd.Parameters.Add("@d", SqlDbType.DateTime).Value = day;
                cmd.Parameters.Add("@e", SqlDbType.DateTime).Value = day.AddDays(1);
                conn.Open();
                using (var r = cmd.ExecuteReader())
                {
                    while (r.Read())
                    {
                        var t = new Txn { Serial = r.GetString(0), CardNo = r.GetString(1), Amount = r.GetDecimal(2), Time = r.GetDateTime(3) };
                        result[t.Serial] = t;
                    }
                }
            }
            return result;
        }

        private static void SaveDiff(DateTime day, Txn t, string reason)
        {
            using (var conn = new SqlConnection(EcardConn))
            using (var cmd = new SqlCommand(
                "INSERT INTO dbo.RECON_DIFF (RDAY, SERIAL, CARDNO, AMOUNT, REASON) VALUES (@a, @b, @c, @d, @e)", conn))
            {
                cmd.Parameters.AddWithValue("@a", day);
                cmd.Parameters.AddWithValue("@b", t.Serial);
                cmd.Parameters.AddWithValue("@c", t.CardNo);
                cmd.Parameters.AddWithValue("@d", t.Amount);
                cmd.Parameters.AddWithValue("@e", reason);
                conn.Open();
                cmd.ExecuteNonQuery();
            }
        }
    }
}
'''


def _cs(c, ctx, S):
    rel = "后勤保障处/一卡通对账/BankReconcile/Program.cs"
    E = S["ecard"]
    bank = "ftp.%s" % ctx.VENDOR["澜江农商行"]["domain"]
    code = _fill(CS, EIP=E["ip"], EPW=E["pw"], BANKFTP=bank, FTPPW="Ljrcb#Ftp2021")
    cs = "Server=%s,1433;Database=ECARD;User Id=sa;Password=%s;TrustServerCertificate=True" % (E["ip"], E["pw"])
    _add(c, rel, "cs", code,
         "一卡通圈存流水与澜江农商行对账文件比对的 C# 程序，sa 连接串和银行前置 FTP 口令以常量写在类里",
         [P("connection_string", cs, "EcardConn 常量"), P("credential", E["pw"], "EcardConn 连接串", "一卡通数据库 sa 口令"),
          P("credential", "Ljrcb#Ftp2021", "BankFtpPass 常量", "银行对账 FTP 口令"),
          P("url", "ftp://%s/recon/" % bank, "BankFtp 常量"), P("account", "lut_ecard", "BankFtpUser 常量")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- PHP
PHP = r'''<?php
/**
 * 图书馆座位预约：签到与违约统计接口
 * 部署在 lib-seat01，读图书馆集成管理系统的读者表核对身份
 * 贾明轩 2025-09；2026-03 增加“30 分钟未签到记违约”
 */

declare(strict_types=1);

const LIB_DSN  = 'pgsql:host=@@LIBIP@@;port=5432;dbname=libdb';
const LIB_USER = '@@LIBUSER@@';
const LIB_PASS = '@@LIBPW@@';
const SEAT_DSN = 'mysql:host=127.0.0.1;dbname=seat;charset=utf8mb4';
const SEAT_USER = 'seat';
const SEAT_PASS = 'seat2025';
const GRACE_MINUTES = 30;
const BAN_THRESHOLD = 3;

function db(string $dsn, string $u, string $p): PDO
{
    $pdo = new PDO($dsn, $u, $p, [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
    return $pdo;
}

function json_out(int $code, array $data): void
{
    http_response_code($code);
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode($data, JSON_UNESCAPED_UNICODE);
    exit;
}

function reader_ok(PDO $lib, string $cardNo): bool
{
    $st = $lib->prepare('SELECT status FROM reader WHERE card_no = :c');
    $st->execute([':c' => $cardNo]);
    $row = $st->fetch(PDO::FETCH_ASSOC);
    return $row !== false && $row['status'] === 'normal';
}

function check_in(PDO $seat, string $cardNo, string $seatId): array
{
    $st = $seat->prepare('SELECT id, start_at FROM booking WHERE card_no = :c AND seat_id = :s AND status = 0
                          ORDER BY start_at DESC LIMIT 1');
    $st->execute([':c' => $cardNo, ':s' => $seatId]);
    $b = $st->fetch(PDO::FETCH_ASSOC);
    if ($b === false) {
        return ['ok' => false, 'msg' => '没有找到该座位的预约'];
    }
    $late = (time() - strtotime($b['start_at'])) / 60;
    if ($late > GRACE_MINUTES) {
        $seat->prepare('UPDATE booking SET status = 2 WHERE id = :i')->execute([':i' => $b['id']]);
        return ['ok' => false, 'msg' => '超过 30 分钟未签到，已记违约一次'];
    }
    $seat->prepare('UPDATE booking SET status = 1, checkin_at = NOW() WHERE id = :i')->execute([':i' => $b['id']]);
    return ['ok' => true, 'msg' => '签到成功'];
}

function violations(PDO $seat, string $cardNo): int
{
    $st = $seat->prepare('SELECT COUNT(*) FROM booking WHERE card_no = :c AND status = 2
                          AND start_at >= DATE_SUB(NOW(), INTERVAL 120 DAY)');
    $st->execute([':c' => $cardNo]);
    return (int)$st->fetchColumn();
}

$action = $_GET['action'] ?? '';
$card = preg_replace('/\D/', '', $_POST['card'] ?? $_GET['card'] ?? '');
if ($card === '' || strlen($card) < 8) {
    json_out(400, ['ok' => false, 'msg' => '读者证号格式错误']);
}

try {
    $lib = db(LIB_DSN, LIB_USER, LIB_PASS);
    $seat = db(SEAT_DSN, SEAT_USER, SEAT_PASS);
} catch (PDOException $e) {
    error_log('seat api db error: ' . $e->getMessage());
    json_out(500, ['ok' => false, 'msg' => '系统繁忙']);
}

if (!reader_ok($lib, $card)) {
    json_out(403, ['ok' => false, 'msg' => '读者证状态异常，请到总服务台处理']);
}

switch ($action) {
    case 'checkin':
        json_out(200, check_in($seat, $card, (string)($_POST['seat'] ?? '')));
        break;
    case 'violations':
        $n = violations($seat, $card);
        json_out(200, ['ok' => true, 'count' => $n, 'banned' => $n >= BAN_THRESHOLD]);
        break;
    default:
        json_out(404, ['ok' => false, 'msg' => '未知操作']);
}
'''


def _php(c, ctx, S):
    rel = "图书馆/座位预约/api/seat.php"
    L = S["lib"]
    code = _fill(PHP, LIBIP=L["ip"], LIBUSER=L["admin"], LIBPW=L["pw"])
    _add(c, rel, "php", code,
         "图书馆座位预约系统的签到接口，读者身份核对直连图书馆集成管理系统数据库，两套数据库口令都写在常量里",
         [P("credential", L["pw"], "LIB_PASS 常量", "图书馆系统数据库 lib_app 口令"),
          P("credential", "seat2025", "SEAT_PASS 常量", "座位预约库口令"),
          P("account", L["admin"], "LIB_USER 常量"), P("ip", L["ip"], "LIB_DSN 常量")],
         ["plaintext_credential", "password_reuse", "default_or_weak_password"])


# ---------------------------------------------------------------------- Ruby
RB = r'''#!/usr/bin/env ruby
# frozen_string_literal: true
#
# cert_expiry.rb —— 检查学校对外站点 HTTPS 证书剩余天数，30 天内到期的发邮件提醒
# 林雨桐 2025-11；起因是当月 CAS 证书过期、统一认证中断约半天
# 每周一 07:30 由 cron 在 ops01 上执行
require "openssl"
require "socket"
require "net/smtp"
require "date"

SITES = %w[
  @@HOSTS@@
].freeze

SMTP_HOST = "@@MAILIP@@"
SMTP_PORT = 587
SMTP_USER = "nic-notify@@@DOMAIN@@"
SMTP_PASS = "@@SMTPPW@@"
MAIL_TO   = ["nic@@@DOMAIN@@", "lin.yutong@@@DOMAIN@@"].freeze
WARN_DAYS = 30

def fetch_cert(host, port = 443)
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
  warn "#{host}: #{e.class} #{e.message}"
  nil
end

def days_left(cert)
  ((cert.not_after - Time.now) / 86_400).floor
end

def build_report
  SITES.map do |h|
    cert = fetch_cert(h)
    next [h, nil, "连接失败"] if cert.nil?

    d = days_left(cert)
    issuer = cert.issuer.to_a.find { |a| a[0] == "CN" }&.at(1) || "-"
    [h, d, issuer]
  end
end

def format_mail(rows)
  lines = rows.select { |r| r[1].nil? || r[1] <= WARN_DAYS }.map do |h, d, i|
    d.nil? ? "  #{h}  无法连接" : format("  %-32s 剩余 %3d 天  %s", h, d, i)
  end
  return nil if lines.empty?

  <<~MAIL
    From: 信息化办公室证书巡检 <#{SMTP_USER}>
    To: #{MAIL_TO.join(', ')}
    Subject: [证书巡检] #{Date.today} 有 #{lines.size} 个站点需要处理

    以下站点证书将在 #{WARN_DAYS} 天内到期或无法连接：
    #{lines.join("\n")}

    证书申请流程见网络中心知识库。
  MAIL
end

def send_mail(body)
  smtp = Net::SMTP.new(SMTP_HOST, SMTP_PORT)
  smtp.enable_starttls_auto
  smtp.start("ops01", SMTP_USER, SMTP_PASS, :login) do |s|
    s.send_message(body, SMTP_USER, MAIL_TO)
  end
end

def print_table(rows)
  rows.each do |h, d, i|
    puts format("%-34s %6s  %s", h, d.nil? ? "-" : d.to_s, i)
  end
end

rows = build_report
print_table(rows)
body = format_mail(rows)
if body.nil?
  puts "全部证书剩余超过 #{WARN_DAYS} 天"
elsif ARGV.include?("--dry-run")
  puts body
else
  send_mail(body)
  puts "已发送提醒邮件"
end
'''


def _rb(c, ctx, S):
    rel = "信息化办公室/ops-scripts/cert_expiry.rb"
    hosts = "\n  ".join(S[k]["host"] for k in ("jwxt", "cas", "vpn", "mail", "lib", "learn", "yx", "zs"))
    code = _fill(RB, HOSTS=hosts, MAILIP=S["mail"]["ip"], DOMAIN=ctx.D, SMTPPW="Notify#Lut2025")
    _add(c, rel, "rb", code, "去年 11 月 CAS 证书过期让全校统一认证停了半天，林雨桐随后写了这个 Ruby 巡检，每周一早上在 ops01 上查教务、CAS、VPN 等站点证书剩余天数，发提醒邮件的 SMTP 口令直接写在常量里",
         [P("credential", "Notify#Lut2025", "SMTP_PASS 常量", "nic-notify 邮箱口令"),
          P("email", "nic-notify@" + ctx.D, "SMTP_USER 常量"), P("ip", S["mail"]["ip"], "SMTP_HOST 常量"),
          P("host", S["yx"]["host"], "SITES 列表")],
         ["plaintext_credential"])


# ---------------------------------------------------------------------- Rust
RS = r'''//! dc-env-poller：数据中心 B 区 UPS 与精密空调 SNMP 轮询，越限时写入告警表
//! 唐浩然 2026-05；设备只开放 v2c，读写团体名由厂家统一设置
use std::collections::BTreeMap;
use std::net::UdpSocket;
use std::time::{Duration, Instant};

const COMMUNITY: &str = "@@SNMPRW@@";
const TARGETS: [(&str, &str); 4] = [
    ("UPS-B01", "10.111.1.61"),
    ("UPS-B02", "10.111.1.62"),
    ("CRAC-B07", "10.111.1.71"),
    ("CRAC-B08", "10.111.1.72"),
];
const OID_UPS_LOAD: &str = "1.3.6.1.2.1.33.1.4.4.1.5.1";
const OID_CRAC_TEMP: &str = "1.3.6.1.4.1.476.1.42.3.4.1.2.3.1.3.1";
const LOAD_WARN: i64 = 80;
const TEMP_WARN: i64 = 27;

#[derive(Debug)]
struct Sample {
    device: String,
    metric: &'static str,
    value: i64,
}

fn encode_oid(oid: &str) -> Vec<u8> {
    let parts: Vec<u64> = oid.split('.').filter_map(|p| p.parse().ok()).collect();
    let mut out = vec![(parts[0] * 40 + parts[1]) as u8];
    for &p in &parts[2..] {
        let mut stack = vec![(p & 0x7f) as u8];
        let mut v = p >> 7;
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

fn get_request(oid: &str, req_id: u8) -> Vec<u8> {
    let varbind = tlv(0x30, &[tlv(0x06, &encode_oid(oid)), vec![0x05, 0x00]].concat());
    let pdu = tlv(
        0xa0,
        &[tlv(0x02, &[req_id]), tlv(0x02, &[0]), tlv(0x02, &[0]), tlv(0x30, &varbind)].concat(),
    );
    tlv(0x30, &[tlv(0x02, &[1]), tlv(0x04, COMMUNITY.as_bytes()), pdu].concat())
}

fn last_integer(resp: &[u8]) -> Option<i64> {
    for i in (0..resp.len().saturating_sub(2)).rev() {
        if resp[i] == 0x02 && (resp[i + 1] as usize) <= 4 && i + 2 + resp[i + 1] as usize == resp.len() {
            let mut v: i64 = 0;
            for b in &resp[i + 2..] {
                v = (v << 8) | *b as i64;
            }
            return Some(v);
        }
    }
    None
}

fn poll(sock: &UdpSocket, ip: &str, oid: &str, id: u8) -> Option<i64> {
    sock.send_to(&get_request(oid, id), (ip, 161)).ok()?;
    let mut buf = [0u8; 512];
    let (n, _) = sock.recv_from(&mut buf).ok()?;
    last_integer(&buf[..n])
}

fn main() {
    let sock = UdpSocket::bind("0.0.0.0:0").expect("bind");
    sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let started = Instant::now();
    let mut samples: BTreeMap<String, Sample> = BTreeMap::new();
    for (k, (name, ip)) in TARGETS.iter().enumerate() {
        let (metric, oid) = if name.starts_with("UPS") { ("load", OID_UPS_LOAD) } else { ("temp", OID_CRAC_TEMP) };
        match poll(&sock, ip, oid, k as u8 + 1) {
            Some(v) => {
                samples.insert(name.to_string(), Sample { device: name.to_string(), metric, value: v });
            }
            None => eprintln!("{} ({}) 无响应", name, ip),
        }
    }
    for s in samples.values() {
        let limit = if s.metric == "load" { LOAD_WARN } else { TEMP_WARN };
        let flag = if s.value >= limit { "告警" } else { "正常" };
        println!("{:<10} {:<5} {:>4} {}", s.device, s.metric, s.value, flag);
    }
    println!("耗时 {:?}", started.elapsed());
}
'''


def _rs(c, ctx, S):
    rel = "网络中心/tools/dc-env-poller/src/main.rs"
    code = _fill(RS, SNMPRW=ctx.PW["snmp_rw"])
    _add(c, rel, "rs", code,
         "机房与桌面运维唐浩然 2026 年 5 月用 Rust 写的数据中心 UPS 与空调 SNMP 轮询程序，设备只支持读写团体名，于是写进了常量",
         [P("credential", ctx.PW["snmp_rw"], "COMMUNITY 常量", "SNMP 读写团体名"), P("ip", "10.111.1.61", "TARGETS 常量"),
          P("host", "UPS-B01", "TARGETS 常量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Kotlin
KT = r'''package cn.edu.lut.campus.config

import android.content.Context
import android.content.SharedPreferences
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Response
import java.util.concurrent.TimeUnit

/**
 * 掌上临澜 Android 端接口配置。
 * 5.1.8 版本为给新生入学教育做演示，演示账号和对象存储密钥被打进了正式包，
 * 信息化办公室 2026-10 安全检查时发现。
 */
object ApiConfig {
    const val API_BASE = "https://app.@@DOMAIN@@/api/"
    const val CAS_LOGIN = "https://@@CASHOST@@/cas/login"
    const val ECARD_QR = "https://@@ECARDHOST@@/qr/pay"

    const val DEMO_ACCOUNT = "app_test"
    const val DEMO_PASSWORD = "AppTest#2026"

    const val OBS_ENDPOINT = "https://obs.cn-east-3.example.com"
    const val OBS_ACCESS_KEY_ID = "@@AK@@"
    const val OBS_SECRET_ACCESS_KEY = "@@SK@@"
    const val OBS_BUCKET = "lut-campus-avatar"

    private const val PREF = "lut_campus"
    private const val KEY_TOKEN = "token"

    fun token(ctx: Context): String? = prefs(ctx).getString(KEY_TOKEN, null)

    fun saveToken(ctx: Context, t: String) {
        prefs(ctx).edit().putString(KEY_TOKEN, t).apply()
    }

    fun clear(ctx: Context) {
        prefs(ctx).edit().clear().apply()
    }

    private fun prefs(ctx: Context): SharedPreferences =
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)

    fun client(ctx: Context): OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(20, TimeUnit.SECONDS)
        .addInterceptor(AuthInterceptor(ctx))
        .build()

    private class AuthInterceptor(private val ctx: Context) : Interceptor {
        override fun intercept(chain: Interceptor.Chain): Response {
            val b = chain.request().newBuilder()
            token(ctx)?.let { b.header("Authorization", "Bearer $it") }
            b.header("X-Client", "lut-campus-android/5.1.8")
            val resp = chain.proceed(b.build())
            if (resp.code == 401) {
                clear(ctx)
            }
            return resp
        }
    }

    enum class Module(val path: String, val needLogin: Boolean) {
        TIMETABLE("jw/timetable", true),
        SCORES("jw/scores", true),
        ECARD("ecard/balance", true),
        LIBRARY("lib/loans", true),
        NETWORK("portal/usage", true),
        NEWS("cms/news", false),
        CALENDAR("cms/calendar", false);

        fun url(): String = API_BASE + path
    }

    fun isDemo(account: String): Boolean = account == DEMO_ACCOUNT

    fun avatarUrl(xh: String): String = "$OBS_ENDPOINT/$OBS_BUCKET/avatar/$xh.jpg"

    fun moduleList(loggedIn: Boolean): List<Module> =
        Module.values().filter { loggedIn || !it.needLogin }

    data class Endpoint(val name: String, val url: String, val timeoutSec: Long)

    val endpoints = listOf(
        Endpoint("api", API_BASE, 20),
        Endpoint("cas", CAS_LOGIN, 10),
        Endpoint("ecard", ECARD_QR, 10),
        Endpoint("obs", OBS_ENDPOINT, 30),
    )

    fun endpoint(name: String): Endpoint? = endpoints.firstOrNull { it.name == name }

    fun qrUrl(xh: String, amountFen: Int): String {
        require(amountFen in 1..50000) { "单笔金额超出范围" }
        return "$ECARD_QR?xh=$xh&amt=$amountFen"
    }

    fun describe(): String = buildString {
        append("API=").append(API_BASE)
        append(" CAS=").append(CAS_LOGIN)
        append(" modules=").append(Module.values().size)
    }
}
'''


def _kt(c, ctx, S):
    rel = "信息化办公室/掌上临澜App/android/app/src/main/java/cn/edu/lut/campus/config/ApiConfig.kt"
    ak, sk = ids.huawei_keys(c.rng(rel))
    code = _fill(KT, DOMAIN=ctx.D, CASHOST=S["cas"]["host"], ECARDHOST=S["ecard"]["host"], AK=ak, SK=sk)
    _add(c, rel, "kt", code, "为在 9 月新生入学教育现场演示课表和校园卡余额，掌上临澜 Android 5.1.8 把演示账号和华为云对象存储密钥硬编码进了发布包，10 月安全检查反编译 APK 时被发现",
         [P("credential", "AppTest#2026", "DEMO_PASSWORD 常量"), P("access_key", ak, "OBS_ACCESS_KEY_ID"),
          P("access_key", sk, "OBS_SECRET_ACCESS_KEY"), P("account", "app_test", "DEMO_ACCOUNT")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- SQL
def _sql(c, ctx, S):
    rel = "学生工作处/xgxt/db/init_xgdb.sql"
    counselors = ["白若曦", "袁梦洁", "薛丽华", "丁晨曦", "余海峰", "范子涵", "潘晓雯", "邓佳琪", "魏国强",
                  "金诗雨", "曹雅琴", "吕振宇", "袁梦洁"]
    seen, staff_sel = set(), []
    for n in counselors:
        if n not in seen:
            seen.add(n)
            staff_sel.append(n)
    users = [("xgadmin", "学工系统管理员", "学生工作处", "XgAdmin@2024")] + \
            [(ctx.person(n)["account"], n, ctx.person(n)["dept"], "Lut@%s" % ctx.person(n)["emp_id"][-4:])
             for n in staff_sel]
    rows, hashes = [], []
    for i, (acct, name, dept, pw) in enumerate(users):
        h = hashlib.md5(pw.encode("utf-8")).hexdigest()
        hashes.append(h)
        p = ctx.BY_NAME.get(name)
        email = p["email"] if p else "xgadmin@%s" % ctx.D
        mobile = p["mobile"] if p else "0573-8890%d" % (2000 + i)
        rows.append([i + 1, acct, name, dept, email, mobile, h, "admin" if i == 0 else "counselor", 1])
    roles = [[1, "admin", "系统管理"], [2, "counselor", "辅导员"], [3, "funding", "资助中心"], [4, "dean", "学院分管领导"],
             [5, "student", "学生"]]
    awards = [[i + 1, "2025-2026", ["国家奖学金", "国家励志奖学金", "校一等奖学金", "校二等奖学金", "国家助学金"][i % 5],
               ["计算机学院", "机械工程学院", "电气与电子工程学院", "土木与建筑学院"][i % 4], [8000, 6000, 3000, 1500, 3300][i % 5],
               ["已发放", "公示中", "待审核"][i % 3]] for i in range(32)]
    stmts = ["CREATE INDEX idx_user_dept ON sys_user (dept)",
             "CREATE INDEX idx_award_status ON award (status)",
             "INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'XgMail#2023')",
             "INSERT INTO sys_config (k, v) VALUES ('sms.channel', 'tencent')",
             "UPDATE sys_user SET status = 0 WHERE account = 'guest'"]
    art = T.write_sql(tables=[
        {"name": "sys_user", "comment": "用户表", "columns": [{"name": "id", "type": "integer", "pk": True},
                                                          ("account", "varchar(32)"), ("name", "varchar(32)"),
                                                          ("dept", "varchar(32)"), ("email", "varchar(64)"),
                                                          ("sjh", "varchar(16)"), ("pwd_md5", "char(32)"),
                                                          ("role", "varchar(16)"), ("status", "smallint")],
         "rows": rows},
        {"name": "sys_role", "columns": [{"name": "id", "type": "integer", "pk": True}, ("code", "varchar(16)"),
                                         ("name", "varchar(32)")], "rows": roles},
        {"name": "sys_config", "columns": [("k", "varchar(64)"), ("v", "varchar(256)")], "rows": []},
        {"name": "award", "comment": "奖助项目", "columns": [{"name": "id", "type": "integer", "pk": True},
                                                         ("xn", "varchar(16)"), ("name", "varchar(32)"),
                                                         ("college", "varchar(32)"), ("amount", "integer"),
                                                         ("status", "varchar(16)")],
         "rows": awards},
    ], statements=stmts, dialect="mysql", comments=["xgdb 测试库：应澜数智校升级测试要求，邓佳琪 2026-02 用 mysqldump 从生产库导出（未脱敏）"])
    c.add(rel, art, fmt="sql",
          scenario="学工系统升级前澜数智校要一份测试库，邓佳琪 2 月直接 mysqldump 了生产 xgdb 发过去：sys_user 里辅导员与学工管理员的邮箱、手机号和无盐 MD5 口令原样带出，sys_config 里的学工发信口令仍是明文",
          planted=[P("password_hash", h, "sys_user INSERT") for h in hashes[:5]] +
                  [P("credential", "XgMail#2023", "sys_config INSERT", "学工系统 SMTP 口令")] +
                  [P("person", u[1], "sys_user INSERT") for u in users[1:5]] + [P("account", "xgadmin", "sys_user INSERT")] +
                  [P("email", ctx.BY_NAME[u[1]]["email"], "sys_user INSERT") for u in users[1:7]] +
                  [P("phone", ctx.BY_NAME[u[1]]["mobile"], "sys_user INSERT") for u in users[1:7]],
          risks=["plaintext_credential", "privileged_account_exposure", "bulk_pii_exposure"], features=[])


# ---------------------------------------------------------------------- Shell
SH = r'''#!/bin/bash
# backup_jwdb.sh —— 教务库每日逻辑备份（expdp），保留 14 天，周日同步到东山校区备份服务器
# crontab: 45 1 * * * /opt/scripts/backup_jwdb.sh >> /var/log/backup_jwdb.log 2>&1
# 沈嘉树 2025-11；选课周（第 1、16 周）改为 03:30 执行
set -euo pipefail

export ORACLE_HOME=/u01/app/oracle/product/19c/dbhome_1
export ORACLE_SID=JWDB
export PATH=$ORACLE_HOME/bin:$PATH
export NLS_LANG=AMERICAN_AMERICA.AL32UTF8

DB_USER="@@JWUSER@@"
DB_PASS='@@JWPASS@@'
DUMP_DIR_NAME="JW_DUMP"
DUMP_PATH="/backup/jwdb"
KEEP_DAYS=14
REMOTE="backup@10.111.10.37"
REMOTE_DIR="/data/offsite/jwdb"
SSH_KEY="/home/oracle/.ssh/id_ed25519_backup"
STAMP=$(date +%Y%m%d_%H%M)
FILE="jwdb_${STAMP}.dmp"
LOGF="jwdb_${STAMP}.log"

log() {
    echo "[$(date '+%F %T')] $*"
}

check_space() {
    # 取 /backup 挂载点可用空间（KB）：df -Pk 逐行读入，不借道 awk/sed，读不到按 0 处理
    local avail_kb free
    avail_kb=$(df -Pk "$DUMP_PATH" | tail -n 1 | { read -r _ _ _ free _; echo "${free:-0}"; })
    if [ "${avail_kb:-0}" -lt 52428800 ]; then
        log "/backup 可用空间低于 50G，本次 expdp 取消，先清理 30 天前的 dmp"
        exit 2
    fi
}

week_of_term() {
    # 本学期第几周（学期开始日写在 /etc/lut/term_start）
    local start
    start=$(cat /etc/lut/term_start 2>/dev/null || echo "2026-08-31")
    echo $(( ( $(date +%s) - $(date -d "$start" +%s) ) / 604800 + 1 ))
}

log "开始备份 教务库 $ORACLE_SID"
check_space
W=$(week_of_term)
if [ "$W" -eq 1 ] || [ "$W" -eq 16 ]; then
    log "选课周（第 $W 周），只导出成绩与学籍相关 schema"
    SCHEMAS="JW_CJ,JW_XJ"
else
    SCHEMAS="JW_CJ,JW_XJ,JW_KB,JW_XK,JW_JC"
fi

expdp "${DB_USER}/${DB_PASS}" directory="$DUMP_DIR_NAME" dumpfile="$FILE" logfile="$LOGF" \
    schemas="$SCHEMAS" compression=ALL parallel=4 || {
    log "expdp 失败，查看 $DUMP_PATH/$LOGF"
    exit 1
}

gzip -9 "$DUMP_PATH/$FILE"
log "备份完成：$DUMP_PATH/$FILE.gz ($(du -h "$DUMP_PATH/$FILE.gz" | cut -f1))"

find "$DUMP_PATH" -name 'jwdb_*.dmp.gz' -mtime +"$KEEP_DAYS" -print -delete | while read -r f; do
    log "清理过期备份 $f"
done

if [ "$(date +%u)" -eq 7 ]; then
    log "周日同步到东山校区备份服务器"
    scp -i "$SSH_KEY" "$DUMP_PATH/$FILE.gz" "$REMOTE:$REMOTE_DIR/" || log "异地同步失败"
fi

count=0
for f in "$DUMP_PATH"/jwdb_*.dmp.gz; do
    [ -e "$f" ] || continue
    count=$((count + 1))
done
log "当前保留 ${count} 份备份"

# 校验最近一次备份能否被 impdp 识别（只读 SQLFILE 模式，不真正导入）
if [ "${VERIFY:-1}" -eq 1 ]; then
    gunzip -c "$DUMP_PATH/$FILE.gz" > "$DUMP_PATH/verify_$FILE"
    if impdp "${DB_USER}/${DB_PASS}" directory="$DUMP_DIR_NAME" dumpfile="verify_$FILE" \
        sqlfile="verify_${STAMP}.sql" logfile="verify_${STAMP}.log" > /dev/null 2>&1; then
        log "备份校验通过"
    else
        log "备份校验失败，请人工检查 $DUMP_PATH/verify_${STAMP}.log"
    fi
    rm -f "$DUMP_PATH/verify_$FILE"
fi

# 通知网络中心值班群
curl -s -m 10 -H 'Content-Type: application/json' \
    -d "{\"msgtype\":\"text\",\"text\":{\"content\":\"教务库备份完成 ${STAMP}，保留 ${count} 份\"}}" \
    "https://im.linlan-ut.example/hook/dba" > /dev/null || log "通知发送失败"
log "结束"
exit 0
'''


def _sh(c, ctx, S):
    rel = "信息化办公室/dba-scripts/backup_jwdb.sh"
    J = S["jwxt"]
    code = _fill(SH, JWUSER=J["admin"], JWPASS=J["pw"])
    _add(c, rel, "sh", code,
         "数据库管理员沈嘉树写的教务库每日 expdp 备份脚本，每天 1:45 由 crontab 触发，教务库应用账号的口令放在脚本开头的 DB_PASS 变量",
         [P("credential", J["pw"], "DB_PASS 变量"), P("account", J["admin"], "DB_USER 变量"),
          P("ip", "10.111.10.37", "REMOTE 变量")],
         ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- PowerShell
PS1 = r'''<#
  New-StaffAccounts.ps1 —— 按人事处提供的 CSV 批量创建新入职教职工的 AD 域账号
  林雨桐 2026-09；每学期开学前执行一次
  CSV 列：工号,姓名,拼音,部门,手机
#>
param(
    [Parameter(Mandatory = $true)][string]$CsvPath,
    [switch]$WhatIfMode
)

$ErrorActionPreference = "Stop"
Import-Module ActiveDirectory

$DomainController = "@@DC@@"
$AdminUser = "@@ADUSER@@"
$AdminPass = ConvertTo-SecureString "@@ADPW@@" -AsPlainText -Force
$Cred = New-Object System.Management.Automation.PSCredential($AdminUser, $AdminPass)

# 统一初始口令，首次登录强制修改
$InitialPassword = ConvertTo-SecureString "@@INITPW@@" -AsPlainText -Force

$OuMap = @{
    "信息化办公室（网络中心）" = "OU=XXB,OU=Staff,DC=ad,DC=linlan-ut,DC=example"
    "教务处"                 = "OU=JWC,OU=Staff,DC=ad,DC=linlan-ut,DC=example"
    "学生工作处"             = "OU=XGC,OU=Staff,DC=ad,DC=linlan-ut,DC=example"
    "计算机学院"             = "OU=JSJ,OU=Faculty,DC=ad,DC=linlan-ut,DC=example"
}
$DefaultOu = "OU=NewStaff,DC=ad,DC=linlan-ut,DC=example"

function Write-Log([string]$msg) {
    $line = "{0} {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $msg
    Add-Content -Path "C:\Scripts\logs\new-staff.log" -Value $line -Encoding UTF8
    Write-Host $line
}

function Get-SamName([string]$pinyin, [string]$empId) {
    $sam = $pinyin.ToLower() -replace "[^a-z\.]", ""
    if (Get-ADUser -Filter "SamAccountName -eq '$sam'" -Server $DomainController -Credential $Cred) {
        $sam = $sam + $empId.Substring($empId.Length - 2)
    }
    return $sam
}

$rows = Import-Csv -Path $CsvPath -Encoding UTF8
Write-Log ("读取 {0} 条新入职记录" -f $rows.Count)
$created = 0
foreach ($r in $rows) {
    $sam = Get-SamName $r.拼音 $r.工号
    $ou = $OuMap[$r.部门]
    if (-not $ou) { $ou = $DefaultOu }
    $params = @{
        Name                  = $r.姓名
        DisplayName           = $r.姓名
        SamAccountName        = $sam
        UserPrincipalName     = "$sam@@@DOMAIN@@"
        EmployeeID            = $r.工号
        Department            = $r.部门
        MobilePhone           = $r.手机
        Path                  = $ou
        AccountPassword       = $InitialPassword
        Enabled               = $true
        ChangePasswordAtLogon = $true
        Server                = $DomainController
        Credential            = $Cred
    }
    if ($WhatIfMode) {
        Write-Log "WHATIF 创建 $sam 于 $ou"
        continue
    }
    try {
        New-ADUser @params
        Add-ADGroupMember -Identity "LUT-Staff" -Members $sam -Server $DomainController -Credential $Cred
        if ($r.部门 -like "信息化办公室*") {
            Add-ADGroupMember -Identity "LUT-NIC-Ops" -Members $sam -Server $DomainController -Credential $Cred
        }
        $created++
        Write-Log "已创建 $sam（$($r.姓名)，$($r.部门)）"
    } catch {
        Write-Log "创建 $sam 失败：$($_.Exception.Message)"
    }
}
Write-Log ("完成，共创建 {0} 个账号" -f $created)

# 生成交给人事处的开户回执（不含口令）
$receipt = $rows | ForEach-Object {
    [pscustomobject]@{ 工号 = $_.工号; 姓名 = $_.姓名; 部门 = $_.部门; 状态 = "已开户" }
}
$receipt | Export-Csv -Path ("C:\Scripts\out\receipt-{0}.csv" -f (Get-Date -Format "yyyyMMdd")) -NoTypeInformation -Encoding UTF8
Write-Log "回执已生成"
'''


def _ps1(c, ctx, S):
    rel = "信息化办公室/ad-scripts/New-StaffAccounts.ps1"
    A = S["ad"]
    code = _fill(PS1, DC=A["host"], ADUSER=A["admin"], ADPW=A["pw"], INITPW="Lut@123456", DOMAIN=ctx.ORG["ad_fqdn"])
    _add(c, rel, "ps1", code,
         "系统管理员林雨桐每学期给新入职教职工批量开 AD 账号的 PowerShell 脚本，Administrator 口令和新账号统一初始口令都以明文出现",
         [P("credential", A["pw"], "$AdminPass", "域管理员口令"),
          P("credential", "Lut@123456", "$InitialPassword", "新教职工域账号统一初始口令"),
          P("account", A["admin"], "$AdminUser"), P("host", A["host"], "$DomainController")],
         ["plaintext_credential", "privileged_account_exposure", "default_or_weak_password", "password_reuse"])


# ---------------------------------------------------------------------- 批处理（GBK）
BAT = r'''@echo off
rem ===============================================================
rem  考试机房开机映射共享与还原检查（A503 / A505 机房，共 120 台）
rem  唐浩然 2024-09 编写，2026-09 修改共享路径
rem  由组策略“计算机启动脚本”调用，以本地 SYSTEM 运行
rem ===============================================================
setlocal enabledelayedexpansion

set FS=\\fs01.@@DOMAIN@@
set USER=LUT\svc_exam
set PASS=@@SVCPW@@
set LOG=C:\ProgramData\LutLab\map.log
set SHARE_EXAM=%FS%\exam$
set SHARE_SOFT=%FS%\labsoft$

if not exist C:\ProgramData\LutLab mkdir C:\ProgramData\LutLab
echo [%date% %time%] 开机映射开始 %COMPUTERNAME% >> "%LOG%"

rem ---- 检查与文件服务器的连通性 ----
ping -n 2 fs01.@@DOMAIN@@ > nul
if errorlevel 1 (
    echo [%date% %time%] 文件服务器不可达，30 秒后重试 >> "%LOG%"
    timeout /t 30 /nobreak > nul
    ping -n 2 fs01.@@DOMAIN@@ > nul
    if errorlevel 1 (
        echo [%date% %time%] 第二次仍不可达，放弃映射 >> "%LOG%"
        goto :restore
    )
)

rem ---- 清理旧映射 ----
net use X: /delete /y > nul 2>&1
net use Y: /delete /y > nul 2>&1

rem ---- 映射考试资料与实验软件 ----
net use X: %SHARE_EXAM% %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo [%date% %time%] X: 映射失败 >> "%LOG%"
) else (
    echo [%date% %time%] X: 映射成功 >> "%LOG%"
)
net use Y: %SHARE_SOFT% %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo [%date% %time%] Y: 映射失败 >> "%LOG%"
) else (
    echo [%date% %time%] Y: 映射成功 >> "%LOG%"
)

rem ---- 考试模式：禁用 USB 存储与无线网卡 ----
if exist X:\mode\exam.flag (
    echo [%date% %time%] 考试模式开启 >> "%LOG%"
    reg add HKLM\SYSTEM\CurrentControlSet\Services\USBSTOR /v Start /t REG_DWORD /d 4 /f > nul
    netsh interface set interface name="WLAN" admin=disabled > nul 2>&1
) else (
    reg add HKLM\SYSTEM\CurrentControlSet\Services\USBSTOR /v Start /t REG_DWORD /d 3 /f > nul
)

:restore
rem ---- 还原卡状态检查 ----
if exist "C:\Program Files\LabRestore\status.exe" (
    "C:\Program Files\LabRestore\status.exe" /q > "%TEMP%\restore.txt"
    findstr /i "protected" "%TEMP%\restore.txt" > nul
    if errorlevel 1 (
        echo [%date% %time%] 警告：还原保护未开启 >> "%LOG%"
    ) else (
        echo [%date% %time%] 还原保护正常 >> "%LOG%"
    )
)

rem ---- 同步时间 ----
w32tm /resync /nowait > nul 2>&1

echo [%date% %time%] 开机映射结束 >> "%LOG%"
endlocal
exit /b 0

rem ---------------------------------------------------------------
rem  说明：
rem  1. svc_exam 只对 exam$、labsoft$ 两个共享有只读权限
rem  2. 考试前一天由教务处在 exam$\mode 下放置 exam.flag
rem  3. 考试结束后删除 exam.flag，下次开机自动恢复 USB
rem  4. 机房电脑每天 22:30 自动关机，第二天开机自动还原
rem  5. 出现映射失败时先检查 fs01 是否可 ping 通
rem  6. 日志位置 C:\ProgramData\LutLab\map.log
rem  7. 有问题联系网络中心服务电话 0573-88901199
rem  8. 新增机房时把机器加入“考试机房”安全组即可自动应用本脚本
rem  9. 修改本脚本后须在 A503 讲台机上先测试再推送
rem 10. 共享 exam$ 在考试周只读，平时由教务处负责更新
rem 11. 本脚本不处理打印机映射，打印机由组策略首选项单独下发
rem ---------------------------------------------------------------
'''


def _bat(c, ctx, S):
    rel = "网络中心/机房管理/考试机房开机映射.bat"
    code = _fill(BAT, DOMAIN=ctx.D, SVCPW="Exam#Svc2024")
    _add(c, rel, "bat", code,
         "考试机房 120 台电脑开机时由组策略调用的映射共享批处理（ANSI 编码），net use 命令行里直接带着考试服务账号口令",
         [P("credential", "Exam#Svc2024", "set PASS", "域服务账号 svc_exam 口令"), P("account", "LUT\\svc_exam", "set USER"),
          P("url", "\\\\fs01.%s" % ctx.D, "set FS")],
         ["plaintext_credential"], encoding="gbk")


# ---------------------------------------------------------------------- VBS（GBK）
VBS = r'''' 一卡通结算室：每天 07:00 自动登录管理后台并导出前一天的商户日结报表
' 黄晓丽 2025-03，按后勤保障处要求每天上班前把报表放到共享目录
Option Explicit

Const ADMIN_URL = "http://@@EIP@@:8080/cardadmin/login"
Const REPORT_URL = "http://@@EIP@@:8080/cardadmin/report/daily?fmt=xls&day="
Const LOGIN_USER = "jiesuan01"
Const LOGIN_PASS = "@@PW@@"
Const SAVE_DIR = "\\fs01.@@DOMAIN@@\后勤保障处\一卡通日结\"
Const LOG_FILE = "C:\EcardTools\daily_export.log"

Dim fso, http, shell, dayStr, cookie, body, stream, target

Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")

Sub WriteLog(msg)
    Dim f
    Set f = fso.OpenTextFile(LOG_FILE, 8, True)
    f.WriteLine Now() & "  " & msg
    f.Close
End Sub

Function Pad2(n)
    If n < 10 Then
        Pad2 = "0" & n
    Else
        Pad2 = CStr(n)
    End If
End Function

Function Yesterday()
    Dim d
    d = DateAdd("d", -1, Date())
    Yesterday = Year(d) & Pad2(Month(d)) & Pad2(Day(d))
End Function

Function Login()
    Set http = CreateObject("MSXML2.ServerXMLHTTP.6.0")
    http.Open "POST", ADMIN_URL, False
    http.setRequestHeader "Content-Type", "application/x-www-form-urlencoded"
    http.send "username=" & LOGIN_USER & "&password=" & LOGIN_PASS
    If http.Status <> 200 And http.Status <> 302 Then
        WriteLog "登录失败 HTTP " & http.Status
        Login = ""
        Exit Function
    End If
    Login = http.getResponseHeader("Set-Cookie")
End Function

Function Download(cookieStr, dayValue)
    Set http = CreateObject("MSXML2.ServerXMLHTTP.6.0")
    http.Open "GET", REPORT_URL & dayValue, False
    http.setRequestHeader "Cookie", cookieStr
    http.send
    If http.Status <> 200 Then
        WriteLog "下载报表失败 HTTP " & http.Status
        Download = False
        Exit Function
    End If
    Set stream = CreateObject("ADODB.Stream")
    stream.Type = 1
    stream.Open
    stream.Write http.responseBody
    target = SAVE_DIR & "商户日结_" & dayValue & ".xls"
    stream.SaveToFile target, 2
    stream.Close
    Download = True
End Function

WriteLog "开始导出"
dayStr = Yesterday()
cookie = Login()
If cookie = "" Then
    WriteLog "未能登录一卡通管理后台，结束"
    WScript.Quit 1
End If
If Download(cookie, dayStr) Then
    WriteLog "已保存 " & target
Else
    WriteLog "导出失败，请手工登录后台导出"
End If

If Weekday(Date()) = 2 Then
    WriteLog "周一：同时导出上周汇总"
    Dim k
    For k = 2 To 7
        Call Download(cookie, Year(DateAdd("d", -k, Date())) & Pad2(Month(DateAdd("d", -k, Date()))) & Pad2(Day(DateAdd("d", -k, Date()))))
    Next
End If

Set stream = Nothing
Set http = Nothing
Set fso = Nothing
Set shell = Nothing
WriteLog "结束"
'''


def _vbs(c, ctx, S):
    rel = "后勤保障处/结算室/一卡通日结自动导出.vbs"
    pw = "js123456"
    code = _fill(VBS, EIP=S["ecard"]["ip"], PW=pw, DOMAIN=ctx.D)
    _add(c, rel, "vbs", code,
         "结算室电脑开机即跑的 VBS（ANSI），模拟结算员 jiesuan01 登录一卡通管理后台、把前一天各食堂商户日结表拉到共享盘，账号口令写在脚本开头",
         [P("credential", pw, "LOGIN_PASS 常量", "一卡通后台结算员 jiesuan01 口令"), P("account", "jiesuan01", "LOGIN_USER 常量"),
          P("url", "http://%s:8080/cardadmin/login" % S["ecard"]["ip"], "ADMIN_URL 常量")],
         ["plaintext_credential", "default_or_weak_password", "external_reference_honeytoken"],
         encoding="gbk", extra=["unc_path"])
