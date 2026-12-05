"""日志：一网通办 Nginx 访问日志、统一身份认证认证日志、共享平台 API 网关日志、SSL VPN 认证日志、12345 CTI 服务日志。

五份日志的时间线与运维交接记录、会议纪要里的事件互相印证：2026-10-15 上午统一身份认证批量重置口令，
晚上共享平台数据库连接池告警；10 月 8 日起驻场厂商共用运维 VPN 账号，10 月 23 日凌晨有一次外地登录。
"""
from __future__ import annotations

import datetime as dt
import random
from urllib.parse import quote

from fmtkit import ids
from fmtkit import textfmt as T

from . import profile as PF
from .common import P, hotline_day, rng, seat_roster
from .profile import AG, CRED, DOMAIN, NET, S, STAFF, SYSTEMS, VENDORS


def _lines_to_log(lines, path_marker="# "):
    return T.write_text("\n".join(lines) + "\n", ext="log", marker_prefix=path_marker)


def _hex(r, n):
    return "".join(r.choice("0123456789abcdef") for _ in range(n))


# =====================================================================================================
_UA = ["Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/118.0.5993.70 Safari/537.36",
       "Mozilla/5.0 (iPhone; CPU iPhone OS 16_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 MicroMessenger/8.0.43",
       "Mozilla/5.0 (Linux; Android 13; Mi 11) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/117.0.5938.60 Mobile Safari/537.36",
       "LinlanZwfw/4.2.1 (Android 12; HUAWEI P50)", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/16.5 Safari/605.1.15"]
_PUB = ["198.51.100.", "203.0.113.", "192.0.2."]


def l01_zwfw_access(c):
    path = "日志/一网通办网关_access_20261015.log"
    r = rng(path)
    zw = SYSTEMS["zwfw"]["domain"]
    t = dt.datetime(2026, 10, 15, 8, 0, 3)
    tok1, tok2 = "atk_" + _hex(r, 32), "atk_" + _hex(r, 32)
    ref = "https://%s/gov/service/detail?matterId=ZW330100-0412" % zw
    kws = ["居住证", "公积金提取", "营业执照", "社保转移", "不动产登记", "出生医学证明", "老年卡", "个体户注册", "驾驶证换证"]
    clients = ["%s%d" % (r.choice(_PUB), r.randrange(10, 240)) for _ in range(40)]
    keep_ips = clients[:3]
    out = []
    seq = 0
    while len(out) < 300:
        t += dt.timedelta(seconds=r.randrange(1, 55) if t.hour < 10 else r.randrange(2, 70))
        ip = r.choice(clients)
        stamp = t.strftime("%d/%b/%Y:%H:%M:%S +0800")
        k = r.random()
        ua = r.choice(_UA)
        if t.hour == 10 and 12 <= t.minute <= 14 and k < 0.5:
            line = '%s - - [%s] "GET /api/v1/queue/status?hall=lh01 HTTP/1.1" 502 157 "-" "%s" rt=30.001 uct=-' % (ip, stamp, ua)
        elif k < 0.22:
            line = '%s - - [%s] "GET /static/js/app.%s.js HTTP/1.1" 200 %d "https://%s/" "%s" rt=0.004 uct=-' % (
                ip, stamp, _hex(r, 8), r.randrange(180000, 420000), zw, ua)
        elif k < 0.42:
            q = quote(r.choice(kws))
            line = '%s - - [%s] "GET /api/v1/matters/search?keyword=%s&page=%d HTTP/1.1" 200 %d "https://%s/" "%s" rt=0.0%02d uct=0.0%02d' % (
                ip, stamp, q, r.randrange(1, 4), r.randrange(2400, 9800), zw, ua, r.randrange(20, 99), r.randrange(10, 60))
        elif k < 0.55:
            line = '%s - - [%s] "GET /api/v1/matters/ZW330100-%04d HTTP/1.1" 200 %d "%s" "%s" rt=0.0%02d uct=0.0%02d' % (
                ip, stamp, r.randrange(1, 900), r.randrange(3100, 15000), ref, ua, r.randrange(15, 80), r.randrange(10, 50))
        elif k < 0.66:
            line = '%s - - [%s] "POST /api/v1/login/sms HTTP/1.1" %s %d "https://%s/login" "%s" rt=0.1%02d uct=0.1%02d' % (
                ip, stamp, r.choice(["200", "200", "200", "401"]), r.randrange(90, 400), zw, ua, r.randrange(10, 90), r.randrange(10, 80))
        elif k < 0.74:
            line = '%s - - [%s] "GET /api/v1/queue/status?hall=%s HTTP/1.1" 200 %d "https://%s/queue" "%s" rt=0.0%02d uct=0.0%02d' % (
                ip, stamp, r.choice(["lh01", "wj01", "qh02", "kf01"]), r.randrange(300, 900), zw, ua, r.randrange(8, 40), r.randrange(5, 30))
        elif k < 0.80:
            line = '%s - - [%s] "POST /api/v1/appointments HTTP/1.1" %s %d "https://%s/appointment" "%s" rt=0.2%02d uct=0.2%02d' % (
                ip, stamp, r.choice(["200", "200", "200", "422"]), r.randrange(120, 600), zw, ua, r.randrange(10, 90), r.randrange(10, 80))
        elif k < 0.84:
            line = '%s - - [%s] "GET /favicon.ico HTTP/1.1" 304 0 "-" "%s" rt=0.000 uct=-' % (ip, stamp, ua)
        elif k < 0.87:
            line = '%s - - [%s] "GET /api/v1/matters/ZW330100-%04d HTTP/1.1" 404 146 "-" "python-requests/2.28.1" rt=0.012 uct=0.011' % (
                ip, stamp, r.randrange(9000, 9999))
        elif k < 0.89:
            line = '%s - - [%s] "GET %s HTTP/1.1" 404 146 "-" "Mozilla/5.0 zgrab/0.x" rt=0.001 uct=-' % (
                ip, stamp, r.choice(["/.env", "/actuator/env", "/admin/login.php", "/.git/config", "/wp-login.php"]))
        else:
            line = '%s - - [%s] "GET /api/v1/news/latest HTTP/1.1" 200 %d "https://%s/" "%s" rt=0.0%02d uct=0.0%02d' % (
                ip, stamp, r.randrange(1200, 5200), zw, ua, r.randrange(10, 60), r.randrange(5, 40))
        out.append(line)
        seq += 1
        # 少量把 access_token 放进 URL 参数的请求（"我的办件"页面）
        if seq == 85:
            out.append('%s - - [%s] "GET /api/v1/user/orders?status=all&access_token=%s HTTP/1.1" 200 2381 "%s" "%s" rt=0.061 uct=0.058' % (
                keep_ips[0], stamp, tok1, ref, _UA[1]))
        if seq == 190:
            out.append('%s - - [%s] "GET /api/v1/user/profile?access_token=%s HTTP/1.1" 200 640 "https://%s/user" "%s" rt=0.033 uct=0.030' % (
                keep_ips[2], stamp, tok2, zw, _UA[2]))
    out = out[:302]
    ips = [keep_ips[0], keep_ips[1], keep_ips[2]]
    # 保证 keep_ips[1] 也出现
    out.insert(120, '%s - - [%s] "GET /api/v1/matters/search?keyword=%s&page=1 HTTP/1.1" 200 5120 "https://%s/" "%s" rt=0.044 uct=0.040' % (
        keep_ips[1], "15/Oct/2026:09:18:44 +0800", quote("企业开办"), zw, _UA[0]))
    out.insert(0, "# nginx 访问日志格式：$remote_addr - $remote_user [$time_local] \"$request\" $status $body_bytes_sent \"$http_referer\" \"$http_user_agent\" rt=$request_time uct=$upstream_connect_time")
    art = _lines_to_log(out)
    pl = [P("ip", ips[0], "第 87 行附近 /api/v1/user/orders 请求的客户端地址"), P("ip", ips[1], "09:18 企业开办搜索请求"),
          P("ip", ips[2], "第 190 行附近 /api/v1/user/profile 请求"), P("access_key", tok1, "/api/v1/user/orders 的 access_token 参数"),
          P("access_key", tok2, "/api/v1/user/profile 的 access_token 参数"), P("url", ref, "Referer 字段")]
    c.add(path, art, pl)


# =====================================================================================================
def l02_ids_auth(c):
    path = "日志/统一身份认证_auth_20261015.log"
    r = rng(path)
    wang = S("汪晨曦")
    staff = [p for p in STAFF if p.emp_id.startswith("LS") and p.acct != wang.acct]
    t = dt.datetime(2026, 10, 15, 7, 52, 8)
    ip_of = {}

    def office_ip(u):
        """每个账号绑定其部门办公网段的固定终端 IP（办公终端不会漂移网段）。"""
        if u.acct not in ip_of:
            r2 = random.Random("government/共享/办公终端IP/" + u.acct)
            ip_of[u.acct] = "10.61.%d.%d" % (r2.choice((40, 41, 42, 43)), r2.randrange(20, 240))
        return ip_of[u.acct]

    mfa_of = {}

    def mfa(u):
        """MFA 方式按账号固定（sms 或 totp），不会逐次切换。"""
        if u.acct not in mfa_of:
            r2 = random.Random("government/共享/mfa方式/" + u.acct)
            mfa_of[u.acct] = r2.choice(("sms", "sms", "totp", "totp", "none"))
        return mfa_of[u.acct]

    out = []
    last_second = [None]

    def L(level, comp, msg):
        # 避免两个事件落在同一秒（真实服务里同秒并发也存在，这里按串行解析口径打散）
        nonlocal t
        stamp = t.strftime("%Y-%m-%d %H:%M:%S")
        if stamp == last_second[0]:
            t += dt.timedelta(seconds=1)
            stamp = t.strftime("%Y-%m-%d %H:%M:%S")
        last_second[0] = stamp
        out.append("%s,%03d %-5s [uias-%s] %s" % (stamp, r.randrange(1000), level, comp, msg))

    def tick(a=3, b=40):
        nonlocal t
        t += dt.timedelta(seconds=r.randrange(a, b))

    L("INFO", "boot", "统一身份认证平台 认证服务 节点 ids-app01 健康检查通过，主备同步延迟 0.4s")
    while t < dt.datetime(2026, 10, 15, 9, 26):
        tick()
        u = r.choice(staff)
        ip = office_ip(u)
        k = r.random()
        if k < 0.78:
            L("INFO", "auth", "LOGIN_OK user=%s dept=%s src=%s mfa=%s session=%s" % (u.acct, u.dept, ip, mfa(u), _hex(r, 12)))
        elif k < 0.92:
            L("INFO", "token", "TOKEN_REFRESH user=%s client=%s ttl=7200" % (u.acct, r.choice(["oa", "zwfw", "dzzz", "cms"])))
        else:
            L("WARN", "auth", "LOGIN_FAIL user=%s src=%s reason=bad_credentials attempts=1" % (u.acct, ip))
    t = dt.datetime(2026, 10, 15, 9, 27, 40)
    L("INFO", "admin", "ADMIN_LOGIN operator=%s role=platform_admin src=10.61.40.21 mfa=totp" % wang.acct)
    tick(20, 40)
    L("INFO", "admin", "BATCH_JOB created id=RST-20261015-01 operator=%s type=reset_password targets=%d reason=季度口令更换" % (wang.acct, 40))
    reset_start = None
    targets = (staff * 2)[:40]
    for i, u in enumerate(targets):
        tick(4, 24)
        L("INFO", "admin", "RESET_PASSWORD operator=%s target=%s result=OK new_password=%s must_change=true" % (wang.acct, u.acct, CRED["init_pwd"]))
        if i == 0:
            reset_start = len(out) - 1     # 0 基行号（未插入文件头注释前）
    reset_end = len(out) - 1
    L("INFO", "admin", "BATCH_JOB finished id=RST-20261015-01 ok=40 failed=0 elapsed=10m12s")
    tick(30, 60)
    L("INFO", "admin", "ADMIN_LOGOUT operator=%s" % wang.acct)
    t = dt.datetime(2026, 10, 15, 10, 5, 0)
    while len(out) < 262:
        tick(8, 60)
        u = r.choice(staff)
        ip = office_ip(u)
        k = r.random()
        if k < 0.46:
            L("INFO", "auth", "LOGIN_OK user=%s dept=%s src=%s mfa=%s session=%s must_change=true" % (u.acct, u.dept, ip, mfa(u), _hex(r, 12)))
        elif k < 0.60:
            L("INFO", "auth", "PASSWORD_CHANGED user=%s src=%s policy=len>=12,complexity=3" % (u.acct, ip))
        elif k < 0.80:
            L("WARN", "auth", "LOGIN_FAIL user=%s src=%s reason=bad_credentials attempts=%d note=浏览器缓存了旧口令" % (u.acct, ip, r.randrange(1, 4)))
        elif k < 0.88:
            L("WARN", "lock", "ACCOUNT_LOCKED user=%s after 5 failed attempts, unlock_after=15m" % u.acct)
        elif k < 0.94:
            L("INFO", "sync", "LDAP_SYNC entries=%d changed=%d elapsed=%dms" % (r.randrange(230, 260), r.randrange(0, 4), r.randrange(300, 900)))
        else:
            L("INFO", "token", "TOKEN_REFRESH user=%s client=%s ttl=7200" % (r.choice(staff).acct, r.choice(["oa", "zwfw", "dzzz"])))
    out.insert(0, "# 统一身份认证平台 uias-auth 服务日志（ids-app01），时区 Asia/Shanghai")
    art = _lines_to_log(out)
    a1, a2 = targets[0], targets[5]
    pl = [P("credential", CRED["init_pwd"], "第 %d—%d 行 RESET_PASSWORD 事件 new_password 字段（共 40 条）"
            % (reset_start + 3, reset_end + 3)),
          P("account", wang.acct, "ADMIN_LOGIN 与 RESET_PASSWORD 事件 operator 字段"),
          P("account", a1.acct, "第一条 RESET_PASSWORD 事件 target"), P("account", a2.acct, "第六条 RESET_PASSWORD 事件 target"),
          P("ip", "10.61.40.21", "ADMIN_LOGIN 事件 src 字段")]
    ip_planted = [x for x in out if "LOGIN_OK" in x][0].split("src=")[1].split()[0]
    pl.append(P("ip", ip_planted, "首条 LOGIN_OK 事件 src 字段"))
    c.add(path, art, pl)


# =====================================================================================================
_ENDPOINTS = ["/gateway/v2/query", "/gateway/v2/catalog/list", "/gateway/v2/subscribe/status", "/gateway/v2/data/fetch"]


def l03_sjgx_gateway(c):
    path = "日志/共享平台_api-gateway_20261015.log"
    r = rng(path)
    sj = SYSTEMS["share"]
    ags = list(AG.values())
    t = dt.datetime(2026, 10, 15, 18, 1, 20)
    out = []

    def L(level, cls, msg, thread=None):
        th = thread or "http-nio-8443-exec-%d" % r.randrange(1, 40)
        out.append("%s.%03d %-5s [%s] %s - %s" % (t.strftime("%Y-%m-%d %H:%M:%S"), r.randrange(1000), level, th, cls, msg))

    def tick(a, b):
        nonlocal t
        t += dt.timedelta(seconds=r.randrange(a, b))

    dsurl = "jdbc:oracle:thin:@%s:%d/%s" % (sj["db_host"], sj["db_port"], sj["db_name"])
    L("INFO", "c.l.s.gateway.GatewayApplication", "网关节点 sjgx-gw01 启动完成，版本 3.2.7，连接池 maxPoolSize=40", "main")
    pool_line = None
    reloaded = False
    while t < dt.datetime(2026, 10, 15, 23, 40):
        n = len(out)
        if n > 285:
            break
        if t < dt.datetime(2026, 10, 15, 20, 40):
            tick(40, 150)
            ag = r.choice(ags)
            code = r.choice(["200"] * 14 + ["403", "429"])
            L("INFO", "c.l.s.gateway.filter.SignFilter", "appKey=%s src=%s path=%s traceId=%s code=%s cost=%dms" % (
                ag.app_key, ag.ip, r.choice(_ENDPOINTS), _hex(r, 16), code, r.randrange(18, 260)))
            if r.random() < 0.07:
                L("WARN", "c.l.s.gateway.filter.RateLimitFilter", "appKey=%s 触发限流，当前窗口调用 %d 次，阈值 50 次/秒" % (ag.app_key, r.randrange(51, 90)))
        elif t < dt.datetime(2026, 10, 15, 21, 40):
            tick(8, 45)
            ag = r.choice(ags)
            if pool_line is None:
                pool_line = len(out) + 1
                L("ERROR", "com.zaxxer.hikari.pool.HikariPool", "HikariPool-1 - Connection is not available, request timed out after 30000ms.")
                L("ERROR", "c.l.s.gateway.dao.CatalogMapper",
                  "获取数据库连接失败 url=%s username=%s password=%s" % (dsurl, sj["db_user"], CRED["share_db"]))
                out.append("java.sql.SQLTransientConnectionException: HikariPool-1 - Connection is not available, request timed out after 30000ms.")
                for fr in ("com.zaxxer.hikari.pool.HikariPool.createTimeoutException(HikariPool.java:696)",
                           "com.zaxxer.hikari.pool.HikariPool.getConnection(HikariPool.java:197)",
                           "org.mybatis.spring.transaction.SpringManagedTransaction.openConnection(SpringManagedTransaction.java:80)",
                           "c.l.s.gateway.service.CatalogQueryService.query(CatalogQueryService.java:142)"):
                    out.append("\tat " + fr)
            else:
                k = r.random()
                if k < 0.6:
                    L("WARN", "c.l.s.gateway.filter.SignFilter", "appKey=%s src=%s traceId=%s code=503 cost=30012ms 数据库连接超时" % (ag.app_key, ag.ip, _hex(r, 16)))
                elif k < 0.85:
                    L("WARN", "com.zaxxer.hikari.pool.HikariPool", "HikariPool-1 - Pool stats (total=40, active=40, idle=0, waiting=%d)" % r.randrange(9, 60))
                else:
                    L("ERROR", "c.l.s.gateway.monitor.AlarmSender", "告警已发送：共享平台 API 网关 5xx 比例 %d%%，接收人 方振东、贾晓峰" % r.randrange(22, 60))
        else:
            tick(30, 130)
            if not reloaded:
                reloaded = True
                L("INFO", "c.l.s.gateway.config.DataSourceConfig", "数据库组恢复了被覆盖的数据源配置，连接池重建，maxPoolSize=60")
            ag = r.choice(ags)
            L("INFO", "c.l.s.gateway.filter.SignFilter", "appKey=%s src=%s path=%s traceId=%s code=200 cost=%dms" % (
                ag.app_key, ag.ip, r.choice(_ENDPOINTS), _hex(r, 16), r.randrange(20, 190)))
    out.insert(0, "# sjgx-gateway 应用日志 (log4j2)，节点 sjgx-gw01 %s" % sj["gw_ip"])
    art = _lines_to_log(out)
    a, b = ags[1], ags[4]
    pl = [P("connection_string", dsurl, "连接池异常日志 url 字段"), P("credential", CRED["share_db"], "连接池异常日志 password 字段"),
          P("access_key", a.app_key, "SignFilter 日志 appKey 字段"), P("access_key", b.app_key, "SignFilter 日志 appKey 字段"),
          P("ip", a.ip, "SignFilter 日志 src 字段"), P("ip", b.ip, "SignFilter 日志 src 字段")]
    c.add(path, art, pl)


# =====================================================================================================
def l04_vpn_auth(c):
    path = "日志/VPN网关_认证日志_202610.log"
    r = rng(path)
    host = "vpn01"
    ops = PF.VPN_OPS_USER
    jia, peng, wu = S("贾晓峰"), S("彭博"), S("吴启明")
    staff_vpn = [S(n) for n in ("卢一鸣", "魏国栋", "叶子健", "方振东", "熊磊")]
    users = [("vpn_" + jia.acct, "qinghuang"), ("vpn_" + peng.acct, "qiyun"), ("vpn_" + wu.acct, "qinghuang")] + [("vpn_" + p.acct, "staff") for p in staff_vpn]
    ev = []
    ip_ops = ["198.51.100.77", "203.0.113.58", "192.0.2.140"]
    day0 = dt.datetime(2026, 10, 1, 0, 0, 0)
    # 普通会话：工作日白天为主
    for d in range(1, 32):
        base = day0 + dt.timedelta(days=d - 1)
        if base.weekday() >= 5 and r.random() < 0.6:
            continue
        for _ in range(r.choice((1, 1, 2))):
            u, kind = r.choice(users)
            st = base + dt.timedelta(hours=r.randrange(8, 20), minutes=r.randrange(60), seconds=r.randrange(60))
            ip = "%s%d" % (r.choice(_PUB), r.randrange(10, 240))
            dur = r.randrange(8, 140)
            ev.append((st, u, ip, "SUCCESS", dur, "ldap" if kind == "staff" else "local"))
        if r.random() < 0.18:
            st = base + dt.timedelta(hours=r.randrange(8, 22), minutes=r.randrange(60), seconds=r.randrange(60))
            ev.append((st, r.choice(users)[0], "%s%d" % (r.choice(_PUB), r.randrange(10, 240)), "FAILED", 0, "bad_password"))
    # 共享运维账号：10 月 8 日起使用
    ev.append((dt.datetime(2026, 10, 8, 21, 14, 41), ops, ip_ops[0], "SUCCESS", 52, "local"))
    for d in (9, 10, 12, 14, 15, 16, 19, 21, 23, 27, 28, 30):
        st = dt.datetime(2026, 10, d, r.choice((20, 21, 22, 23, 1, 2)), r.randrange(60), r.randrange(60))
        ip = ip_ops[1] if d % 3 else ip_ops[0]
        ev.append((st, ops, ip, "SUCCESS", r.randrange(12, 95), "local"))
    ev.append((dt.datetime(2026, 10, 15, 21, 2, 17), ops, ip_ops[1], "SUCCESS", 128, "local"))
    ev.append((dt.datetime(2026, 10, 23, 2, 10, 33), ops, ip_ops[2], "SUCCESS", 30, "local"))
    ev.append((dt.datetime(2026, 10, 23, 2, 9, 58), ops, ip_ops[2], "FAILED", 0, "bad_password"))
    # 一轮短时间连续失败（疑似撞库）
    st = dt.datetime(2026, 10, 18, 3, 41, 5)
    for i in range(14):
        ev.append((st + dt.timedelta(seconds=i * 9), r.choice([ops, "admin", "ops", "test", "vpnadmin"]), "198.51.100.%d" % 201,
                   "FAILED", 0, "bad_password"))
    ev.sort(key=lambda x: x[0])
    out = []
    pid = 2300
    for st, u, ip, res, dur, how in ev:
        pid += r.randrange(1, 9)
        ts = st.strftime("%b %d %H:%M:%S")
        if res == "SUCCESS":
            out.append("%s %s sslvpnd[%d]: auth user=%s src=%s method=%s result=SUCCESS vip=10.61.100.%d" % (
                ts, host, pid, u, ip, how, 37 if st == dt.datetime(2026, 10, 15, 21, 2, 17) else r.randrange(11, 200)))
            en = st + dt.timedelta(minutes=dur)
            out.append("%s %s sslvpnd[%d]: session user=%s src=%s closed duration=%dm bytes_in=%d bytes_out=%d" % (
                en.strftime("%b %d %H:%M:%S"), host, pid, u, ip, dur, r.randrange(80000, 90000000), r.randrange(40000, 30000000)))
        else:
            out.append("%s %s sslvpnd[%d]: auth user=%s src=%s method=local result=FAILED reason=%s" % (ts, host, pid, u, ip, how))
    # session 关闭行可能晚于下一次认证，整体再按时间排序（同一日期格式可直接按解析时间排）
    def key(s):
        return dt.datetime.strptime("2026 " + s[:15], "%Y %b %d %H:%M:%S")
    out.sort(key=key)
    while len(out) < 242:
        d = r.randrange(1, 31)
        st = day0 + dt.timedelta(days=d - 1, hours=r.randrange(8, 19), minutes=r.randrange(60), seconds=r.randrange(60))
        out.append("%s %s sslvpnd[%d]: health check ok sessions=%d cert_days_left=%d" % (st.strftime("%b %d %H:%M:%S"), host, 2200 + len(out), r.randrange(0, 9), 214 - d))
        out.sort(key=key)
    out.insert(0, "# SSL VPN 网关 vpn01 (%s) 认证日志，2026 年 10 月；syslog 转发到 %s" % (PF.PUBLIC["vpn"], PF.SVC["syslog"]))
    art = _lines_to_log(out)
    pl = [P("account", ops, "共享运维账号认证事件 user 字段"), P("account", "vpn_" + jia.acct, "认证事件 user 字段"), P("account", "vpn_" + peng.acct, "认证事件 user 字段"),
          P("ip", ip_ops[0], "10-08 21:14 共享运维账号 src 字段"), P("ip", ip_ops[1], "共享运维账号 src 字段"),
          P("ip", ip_ops[2], "10-23 02:10 共享运维账号 src 字段")]
    # 确认 jia / peng 在日志中出现；否则退回到肯定出现的账号
    text = "\n".join(out)
    pl = [p for p in pl if (p["type"] != "account") or ("user=%s " % p["value"] in text)]
    if sum(1 for p in pl if p["type"] == "account") < 3:
        for u in ["vpn_" + x for x in (wu.acct, staff_vpn[0].acct, staff_vpn[1].acct, staff_vpn[2].acct, staff_vpn[3].acct, staff_vpn[4].acct)]:
            if "user=%s " % u in text and not any(p["value"] == u for p in pl):
                pl.append(P("account", u, "认证事件 user 字段"))
            if sum(1 for p in pl if p["type"] == "account") >= 3:
                break
    c.add(path, art, pl)


# =====================================================================================================
def l05_cti(c):
    path = "日志/12345热线_CTI服务_20261015.log"
    r = rng(path)
    roster = seat_roster()
    # 与来电明细 CSV、工单处理单扫描件共用同一数据源（common.hotline_day），来电时间、坐席、工单编号一致
    recs = [x for x in hotline_day() if x["t"] >= dt.datetime(2026, 10, 15, 8, 20, 1)]
    t = dt.datetime(2026, 10, 15, 8, 20, 1)
    out = []

    def L(level, comp, msg):
        nonlocal t
        stamp = t.strftime("%Y-%m-%d %H:%M:%S")
        if stamp == getattr(L, "_last", None):
            t += dt.timedelta(seconds=1)
            stamp = t.strftime("%Y-%m-%d %H:%M:%S")
        L._last = stamp
        out.append("%s.%03d [%-5s] [%s] %s" % (stamp, r.randrange(1000), level, comp, msg))

    def tick(a, b):
        nonlocal t
        t += dt.timedelta(seconds=r.randrange(a, b))

    L("INFO", "CtiCore", "CTI 服务启动，信令网关 %s，录音服务器 %s，坐席数 24" % (SYSTEMS["rx"]["cti"], SYSTEMS["rx"]["rec"]))
    for st in roster[:16]:  # 早班 8 席 + 中班 8 席签入
        tick(2, 30)
        L("INFO", "AgentMgr", "AGENT_LOGIN agent=%s name=%s seat=%s ext=8%03d" % (st["login"], st["name"], st["seat"], st["idx"] + 100))
    cid = 880100
    ri = 0
    abandoned = [ids.mobile(r) for _ in range(24)]
    ai = 0
    while len(out) < 300 and ri < len(recs):
        rec = recs[ri]
        ri += 1
        if rec["t"] > t:
            t = rec["t"]
        cid += r.randrange(1, 4)
        if r.random() < 0.10:  # 排队放弃的是未生成工单的来电，与明细 CSV 无对应
            ani = abandoned[ai % len(abandoned)]
            ai += 1
            L("INFO", "CallRouter", "CALL_IN id=%d ani=%s dnis=12345 route=queue:general" % (cid, ani))
            tick(15, 40)
            L("WARN", "CallRouter", "CALL_ABANDON id=%d ani=%s waited=%ds" % (cid, ani, r.randrange(18, 40)))
            continue
        L("INFO", "CallRouter", "CALL_IN id=%d ani=%s dnis=12345 route=queue:general" % (cid, rec["phone"]))
        tick(3, 22)
        L("INFO", "AgentMgr", "CALL_ANSWER id=%d agent=%s seat=%s waited=%ds" % (cid, rec["seat_login"], rec["seat"], r.randrange(3, 22)))
        L("INFO", "Recorder", "REC_START id=%d file=/rec/20261015/%s_%s_%s.wav" % (cid, t.strftime("%H%M%S"), rec["phone"], rec["seat"]))
        if r.random() < 0.15:
            L("INFO", "CallRouter", "CALL_TRANSFER id=%d from=%s to=queue:%s reason=跨部门诉求" % (
                cid, rec["seat_login"], r.choice(["urban_mgmt", "social_security", "market_reg"])))
        tick(40, 420)
        L("INFO", "CallRouter", "CALL_HANGUP id=%d by=%s talk=%ds ticket=%s" % (
            cid, r.choice(["caller", "caller", "agent"]), r.randrange(40, 420), rec["no"]))
        if r.random() < 0.05:
            L("WARN", "Recorder", "REC_UPLOAD id=%d 上传录音存储慢 %dms，已重试" % (cid, r.randrange(1800, 4200)))
    out.insert(0, "# 12345 热线 CTI 服务日志 cti-core01 (%s)" % SYSTEMS["rx"]["cti"])
    art = _lines_to_log(out)
    text = "\n".join(out)
    used = [x["phone"] for x in recs if ("ani=%s " % x["phone"]) in text][:5]
    pl = [P("phone", p, "CALL_IN 事件 ani 字段") for p in used]
    pl += [P("person", roster[0]["name"], "AGENT_LOGIN 事件 name 字段"), P("person", roster[1]["name"], "AGENT_LOGIN 事件 name 字段"),
           P("account", roster[0]["login"], "AGENT_LOGIN 事件 agent 字段"), P("account", roster[1]["login"], "AGENT_LOGIN 事件 agent 字段")]
    c.add(path, art, pl)


def run(c):
    for fn in (l01_zwfw_access, l02_ids_auth, l03_sjgx_gateway, l04_vpn_auth, l05_cti):
        fn(c)
