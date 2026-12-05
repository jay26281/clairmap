"""应用配置类文件（properties / yaml / json / toml / xml / ini / env / conf / cfg / plist）。

每个文件模拟一个具体的部署目录：路径、端口、线程数、超时时间与注释都按该系统的实际用法写，口令嵌在连接参数里。
"""
from __future__ import annotations

from fmtkit import textfmt as T

import lcb_profile as PF
from lcb_core import R, Res, P, gen
from lcb_util import contact, mob

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
D = PF.DOM


# ---------------------------------------------------------------- 核心批量服务 application.properties（组 A）
@gen("配置/应用/core-batch/application.properties")
def _core_batch(path):
    core = S["CORE"]
    url = "jdbc:oracle:thin:@//%s:1521/COREDB" % core["db_scan"]
    props = [
        ("spring.application.name", "core-batch"),
        ("server.port", "8091"),
        ("spring.datasource.url", url),
        ("spring.datasource.username", core["db_user"]),
        ("spring.datasource.password", CRED["core_app"]),
        ("spring.datasource.hikari.maximum-pool-size", "48"),
        ("spring.datasource.hikari.connection-timeout", "20000"),
        ("batch.calendar.business-date-source", "TABLE:SYS_BIZ_DATE"),
        ("batch.interest.accrual.cron", "0 10 23 * * ?"),
        ("batch.interest.accrual.chunk-size", "2000"),
        ("batch.interest.accrual.skip-limit", "50"),
        ("batch.gl.reconcile.enabled", "true"),
        ("batch.gl.reconcile.tolerance-fen", "0"),
        ("mq.broker-url", "tcp://10.12.10.40:61616"),
        ("mq.queue.posting", "CORE.POSTING.IN"),
        ("mq.queue.reversal", "CORE.REVERSAL.IN"),
        ("server.ssl.trust-store", "/opt/core/conf/core_truststore.jks"),
        ("server.ssl.trust-store-password", ENC["jks"]),
        ("logging.file.path", "/data/logs/core-batch"),
        ("logging.level.cn.lanchuan.core.batch", "INFO"),
        ("notify.smtp.host", "mail." + D),
        ("notify.on-failure.recipients", "chenli@%s,xujianing@%s" % (D, D)),
    ]
    art = T.write_properties(props, comments=["核心批量服务（日终计息、总账核对）部署配置", "部署目录 /opt/core/core-batch，运维组维护，修改需走变更单"])
    pl = [P("credential", CRED["core_app"], "spring.datasource.password"),
          P("credential", ENC["jks"], "server.ssl.trust-store-password", "JKS 默认口令，用于打开 certs/core_truststore.jks"),
          P("connection_string", url, "spring.datasource.url"), P("account", core["db_user"], "spring.datasource.username"),
          P("host", core["db_scan"], "spring.datasource.url"), P("ip", "10.12.10.40", "mq.broker-url"),
          P("email", "chenli@" + D, "notify.on-failure.recipients"), P("email", "xujianing@" + D, "notify.on-failure.recipients"),
          P("host", "mail." + D, "notify.smtp.host")]
    return Res(art, pl)


# ---------------------------------------------------------------- 手机银行 BFF application-prod.yml
@gen("配置/应用/mbank-bff/application-prod.yml")
def _mbank_bff(path):
    rng = R(path)
    eb = S["EBANK"]
    redis_pw = "Rds#Mbank2026"
    sms_ak = "LCSMS" + "".join(rng.choice("0123456789abcdef") for _ in range(20))
    sms_sk = "".join(rng.choice("ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789") for _ in range(32))
    jwt = "mbank-jwt-" + "".join(rng.choice("abcdef0123456789") for _ in range(24))
    url = "jdbc:mysql://%s:3306/%s?useSSL=true&serverTimezone=Asia/Shanghai" % (eb["db_hosts"][0], eb["db_name"])
    doc = {
        "server": {"port": 8443, "servlet": {"context-path": "/mbank"}},
        "spring": {
            "application": {"name": "mbank-bff"},
            "datasource": {"url": url, "username": eb["db_user"], "password": eb["db_pw"],
                           "hikari": {"maximum-pool-size": 40, "minimum-idle": 8}},
            "redis": {"host": "10.12.50.30", "port": 6379, "password": redis_pw, "timeout": "2s"},
        },
        "mbank": {
            "channel-id": "MB05",
            "login": {"max-fail-times": 5, "lock-minutes": 30, "device-bind-required": True},
            "transfer": {"daily-limit-yuan": 50000, "single-limit-yuan": 20000, "night-limit-yuan": 5000},
            "sms": {"gateway-url": "https://sms-gw.%s/api/v2/send" % D, "access-key": sms_ak, "secret-key": sms_sk,
                    "template-otp": "SMS_OTP_0007"},
            "jwt": {"issuer": "mbank.%s" % D, "secret": jwt, "ttl-minutes": 20},
            "upstream": {"core-gateway": "http://%s:8080/core-gw" % S["CORE"]["app"][0],
                         "aml-precheck": "http://%s:8090/precheck" % S["AML"]["app"][0]},
        },
    }
    art = T.write_yaml(doc, comments=["手机银行 BFF 生产环境配置（5.0 版本）", "由程丽的产品需求触发的限额调整见变更单 CHG-2026-1108"])
    pl = [P("credential", eb["db_pw"], "spring.datasource.password"), P("credential", redis_pw, "spring.redis.password"),
          P("credential", jwt, "mbank.jwt.secret"), P("access_key", sms_ak, "mbank.sms.access-key"),
          P("access_key", sms_sk, "mbank.sms.secret-key"), P("connection_string", url, "spring.datasource.url"),
          P("account", eb["db_user"], "spring.datasource.username"), P("ip", "10.12.50.30", "spring.redis.host"),
          P("url", "https://sms-gw.%s/api/v2/send" % D, "mbank.sms.gateway-url"),
          P("ip", S["CORE"]["app"][0], "mbank.upstream.core-gateway")]
    return Res(art, pl)


# ---------------------------------------------------------------- 支付前置通道配置 channel-config.json
@gen("配置/应用/payfe/channel-config.json")
def _payfe_channels(path):
    pay = S["PAYFE"]
    mq_pw = CRED["payfe_mq"]                       # 与 mq.properties、payfe-cnaps 日志同一套 MQ 凭据
    doc = {
        "node": "payfe01", "cluster": "PAYFE-PRD", "bank_no": PF.CNAPS_BANK_NO,
        "channels": [
            {"code": "HVPS", "name": "大额支付系统", "endpoint": "198.51.100.31:9201", "heartbeat_sec": 30,
             "max_amount_fen": 999999999999, "cutoff": "17:00", "weekend": "closed"},
            {"code": "BEPS", "name": "小额批量支付系统", "endpoint": "198.51.100.32:9202", "heartbeat_sec": 30, "cutoff": "17:00"},
            {"code": "IBPS", "name": "网上支付跨行清算", "endpoint": "198.51.100.33:9210", "heartbeat_sec": 15, "cutoff": "24x7"},
            {"code": "NUCC", "name": "网联清算", "endpoint": "203.0.113.41:8443", "heartbeat_sec": 10, "cutoff": "24x7"},
            {"code": "CUPS", "name": "银联转接", "endpoint": "203.0.113.42:8443", "heartbeat_sec": 10, "cutoff": "24x7"},
        ],
        "signing": {"keystore": "/opt/payfe/conf/payfe_client.pfx", "keystore_password": ENC["p12"],
                    "alias": "payfe-client-2026", "algorithm": "SM3withSM2"},
        "queue": {"uri": "tcp://10.12.30.21:61616/payfe", "username": "payfe_mq",
                  "password": mq_pw, "prefetch": 64},
        "database": {"host": pay["db_hosts"][0], "service": pay["db_name"], "user": pay["db_user"], "password": pay["db_pw"]},
        "retry": {"max_attempts": 5, "backoff_ms": [200, 800, 3000, 9000, 30000]},
    }
    art = T.write_json(doc)
    pl = [P("credential", ENC["p12"], "signing.keystore_password", "用于打开 certs/payfe_client.pfx"),
          P("credential", mq_pw, "queue.password", "与 mq.properties、payfe-cnaps 日志一致"), P("credential", pay["db_pw"], "database.password"),
          P("account", "payfe_mq", "queue.username"), P("account", pay["db_user"], "database.user"),
          P("ip", "10.12.30.21", "queue.uri"), P("ip", pay["db_hosts"][0], "database.host"),
          P("ip", "198.51.100.31", "channels[0].endpoint"), P("ip", "203.0.113.41", "channels[3].endpoint"),
          P("ip", "203.0.113.42", "channels[4].endpoint")]
    return Res(art, pl)


# ---------------------------------------------------------------- 反洗钱规则引擎 engine.toml
@gen("配置/应用/aml-engine/engine.toml")
def _aml_engine(path):
    aml = S["AML"]
    kafka_pw = "Kfk#Aml2026"
    doc = {
        "engine": {"name": "aml-rule-engine", "mode": "stream", "workers": 12, "window_minutes": 1440},
        "database": {"host": aml["db_hosts"][0], "port": 5432, "name": aml["db_name"], "user": aml["db_user"],
                     "password": aml["db_pw"], "sslmode": "require"},
        "kafka": {"brokers": ["10.12.11.45:9092", "10.12.11.46:9092"], "topic_in": "core.txn.posted",
                  "topic_alert": "aml.alert.raw", "sasl_user": "aml_consumer", "sasl_password": kafka_pw},
        "rules": {"large_cash_threshold_yuan": 50000, "scatter_in_gather_out_days": 10, "scatter_min_counterparties": 15,
                  "cross_border_report_min_count": 6, "cross_border_report_min_yuan": 200000, "dormant_reactivate_months": 6},
        "alert": {"push_to": "aml-case@%s" % D, "sla_hours": 8},
    }
    art = T.write_toml(doc, comments=["反洗钱规则引擎配置（流式模式）", "阈值依据 2026 年第三季度合规部评估结果调整"])
    pl = [P("credential", aml["db_pw"], "[database] password"), P("credential", kafka_pw, "[kafka] sasl_password"),
          P("account", aml["db_user"], "[database] user"), P("account", "aml_consumer", "[kafka] sasl_user"),
          P("ip", aml["db_hosts"][0], "[database] host"), P("ip", "10.12.11.45", "[kafka] brokers"),
          P("email", "aml-case@" + D, "[alert] push_to"), P("ip", "10.12.11.46", "[kafka] brokers")]
    return Res(art, pl)


# ---------------------------------------------------------------- 企业服务总线 esb-route.xml
@gen("配置/应用/esb/esb-route.xml")
def _esb_route(path):
    pw_loan, pw_cred = "Esb#Loan2026", "Esb#Crs2026"
    root = ("esbRoutes", {"version": "3.2", "owner": "信息科技部渠道开发组"}, [
        ("#comment", "总线路由：渠道请求按交易码分发到核心、信贷与征信，认证信息写在 endpoint 属性里（待迁移到密钥服务）"),
        ("route", {"id": "R-CORE-QRY", "txCode": "QRY0001", "timeoutMs": "3000"}, [
            ("endpoint", {"url": "http://%s:8080/core-gw/query" % S["CORE"]["app"][0], "authType": "none"}, None)]),
        ("route", {"id": "R-LOAN-APPLY", "txCode": "LON0100", "timeoutMs": "8000"}, [
            ("endpoint", {"url": "http://%s:7001/loan/api/apply" % S["LOAN"]["app"][0], "authType": "basic",
                          "username": "esb_loan", "password": pw_loan}, None),
            ("onFailure", {"retry": "2", "fallback": "R-LOAN-QUEUE"}, None)]),
        ("route", {"id": "R-CRS-REPORT", "txCode": "CRS0210", "timeoutMs": "15000"}, [
            ("endpoint", {"url": "https://%s:8443/credit/report" % S["CREDIT"]["domain"], "authType": "basic",
                          "username": "esb_crs", "password": pw_cred}, None)]),
        ("route", {"id": "R-AML-PRE", "txCode": "AML0050", "timeoutMs": "1500"}, [
            ("endpoint", {"url": "http://%s:8090/precheck" % S["AML"]["app"][0], "authType": "none"}, None)]),
        ("monitor", {"statsInterval": "60", "slowCallMs": "2000"}, None),
    ])
    art = T.write_xml(root)
    pl = [P("credential", pw_loan, "R-LOAN-APPLY endpoint@password"), P("credential", pw_cred, "R-CRS-REPORT endpoint@password"),
          P("account", "esb_loan", "R-LOAN-APPLY endpoint@username"), P("account", "esb_crs", "R-CRS-REPORT endpoint@username"),
          P("url", "http://%s:7001/loan/api/apply" % S["LOAN"]["app"][0], "R-LOAN-APPLY endpoint@url"),
          P("url", "https://%s:8443/credit/report" % S["CREDIT"]["domain"], "R-CRS-REPORT endpoint@url"),
          P("ip", S["CORE"]["app"][0], "R-CORE-QRY endpoint@url"), P("department", "信息科技部", "根元素 owner 属性"),
          P("host", S["CREDIT"]["domain"], "R-CRS-REPORT endpoint@url")]
    return Res(art, pl)


# ---------------------------------------------------------------- ATM 监控代理 agent.ini（GBK + CRLF，组 C）
@gen("配置/应用/atm-agent/agent.ini")
def _atm_agent(path):
    atm = S["ATMP"]
    secs = [
        ("agent", [("terminal_prefix", "LCB-ATM"), ("branch_scope", "0101,0102,0103,0104"), ("heartbeat_seconds", 20),
                   ("report_server", "http://%s:9080/atmp/report" % atm["app"][0]), ("log_level", "INFO")]),
        ("maintenance", [("account", "htmaint"), ("password", CRED["atm_vendor"]), ("vendor", "恒通自助设备服务有限公司"),
                         ("remote_window", "每日 09:00-18:00"), ("allowed_source", "10.12.241.0/24")]),
        ("ej_upload", [("ftp_host", "10.12.31.20"), ("ftp_user", "ejup"), ("ftp_password", "EjUp#Atm2026"),
                       ("remote_dir", "/ej/daily"), ("keep_days", 45)]),
        ("alarm", [("cash_low_percent", 15), ("card_retain_notify", "xieling@" + D), ("sms_gateway", "10.12.14.52:7000")]),
    ]
    art = T.write_ini(secs, comments=["ATM 监控代理配置（各网点前置机 C:\\ATMAgent\\agent.ini）", "维护账号由恒通自助统一管理"],
                      encoding="gbk", crlf=True)
    pl = [P("credential", CRED["atm_vendor"], "[maintenance] password", "恒通 ATM 远程维护账号"),
          P("credential", "EjUp#Atm2026", "[ej_upload] ftp_password"), P("account", "htmaint", "[maintenance] account"),
          P("account", "ejup", "[ej_upload] ftp_user"), P("ip", "10.12.31.20", "[ej_upload] ftp_host"),
          P("cidr", "10.12.241.0/24", "[maintenance] allowed_source"), P("email", "xieling@" + D, "[alarm]"),
          P("organization", "恒通自助设备服务有限公司", "[maintenance] vendor"), P("ip", atm["app"][0], "[agent] report_server")]
    return Res(art, pl)


# ---------------------------------------------------------------- 数据仓库 ETL .env
@gen("配置/应用/edw-etl/.env")
def _edw_env(path):
    edw = S["EDW"]
    sftp_pw = "Sftp#Edw2026"
    vars_ = [("ETL_ENV", "prod"), ("GP_HOST", edw["db_hosts"][0]), ("GP_PORT", "5432"), ("GP_DB", edw["db_name"]),
             ("GP_USER", edw["db_user"]), ("GP_PASSWORD", edw["db_pw"]), ("SRC_CORE_DUMP_DIR", "/data/ods/core/incoming"),
             ("SFTP_HOST", "10.12.1.40"), ("SFTP_USER", "etl_pull"), ("SFTP_PASSWORD", sftp_pw),
             ("SCHEDULER_CRON", "0 3 * * *"), ("NOTIFY_WEBHOOK", "https://oa.%s/hook/etl-alert" % D),
             ("SPARK_LOCAL_DIRS", "/data/tmp/spark"), ("RETRY_LIMIT", "3")]
    art = T.write_env(vars_, comments=["云栖数据服务有限公司交付的数据仓库 ETL 容器环境变量，2026-09 上线时由运维组固化"])
    pl = [P("credential", edw["db_pw"], "GP_PASSWORD"), P("credential", sftp_pw, "SFTP_PASSWORD"),
          P("account", edw["db_user"], "GP_USER"), P("account", "etl_pull", "SFTP_USER"),
          P("ip", edw["db_hosts"][0], "GP_HOST"), P("ip", "10.12.1.40", "SFTP_HOST"),
          P("url", "https://oa.%s/hook/etl-alert" % D, "NOTIFY_WEBHOOK"), P("organization", "云栖数据服务有限公司", "注释")]
    return Res(art, pl)


# ---------------------------------------------------------------- 个人网银 Nginx nginx.conf
@gen("配置/应用/ebank-nginx/nginx.conf")
def _ebank_nginx(path):
    eb = S["EBANK"]
    admin_token = "lcb-ebank-admin-7f3a91c2d8e04b65"
    text = f"""worker_processes  auto;
worker_rlimit_nofile 65535;
error_log  /var/log/nginx/error.log warn;

events {{
    worker_connections  8192;
    multi_accept on;
}}

http {{
    include       mime.types;
    default_type  application/octet-stream;
    log_format  ebank '$remote_addr [$time_local] "$request" $status $body_bytes_sent '
                      '"$http_user_agent" rt=$request_time uct=$upstream_connect_time';
    access_log  /var/log/nginx/ebank_access.log  ebank;
    keepalive_timeout  65;
    client_max_body_size 4m;
    limit_req_zone $binary_remote_addr zone=login:20m rate=10r/m;

    upstream ebank_app {{
        server {eb['app'][0]}:8080 weight=5 max_fails=2 fail_timeout=15s;
        server {eb['app'][1]}:8080 weight=5 max_fails=2 fail_timeout=15s;
        keepalive 64;
    }}

    server {{
        listen 443 ssl http2;
        server_name {eb['domain']};
        ssl_certificate     /etc/nginx/ssl/ebank_fullchain.pem;
        ssl_certificate_key /etc/nginx/ssl/ebank_server.key;
        ssl_protocols TLSv1.2 TLSv1.3;
        ssl_prefer_server_ciphers on;

        location /login {{
            limit_req zone=login burst=5 nodelay;
            proxy_pass http://ebank_app;
        }}

        location /api/ {{
            proxy_set_header X-Real-IP $remote_addr;
            proxy_pass http://ebank_app;
        }}

        # 运营后台调用的内部管理接口，仅允许总行办公网与监控平台访问
        location /internal/admin/ {{
            allow 10.12.100.0/24;
            allow 10.12.1.30;
            deny  all;
            proxy_set_header X-Admin-Token {admin_token};
            proxy_pass http://ebank_app;
        }}
    }}
}}
"""
    art = T.write_text(text, marker_prefix="# ", ext="conf")
    pl = [P("credential", admin_token, "location /internal/admin/ 的 X-Admin-Token"),
          P("host", eb["domain"], "server_name"), P("ip", eb["app"][0], "upstream ebank_app"),
          P("ip", eb["app"][1], "upstream ebank_app"), P("cidr", "10.12.100.0/24", "location /internal/admin/ allow"),
          P("ip", "10.12.1.30", "location /internal/admin/ allow（监控平台）")]
    return Res(art, pl)


# ---------------------------------------------------------------- 柜面查询库 my.cnf
@gen("配置/应用/teller-db/my.cnf")
def _teller_mycnf(path):
    root_pw = "TlrMy#Root2026"
    sections = [
        ("client", [("user", "root"), ("password", root_pw), ("host", "10.12.21.61"), ("default-character-set", "utf8mb4")]),
        ("mysqld", [("port", 3306), ("datadir", "/data/mysql"), ("max_connections", 800), ("innodb_buffer_pool_size", "24G"),
                    ("slow_query_log", "ON"), ("long_query_time", 2), ("server-id", 2106), ("log_bin", "mysql-bin"),
                    ("binlog_expire_logs_seconds", 604800)]),
        ("mysqldump", [("single-transaction", None), ("quick", None), ("max_allowed_packet", "256M")]),
    ]
    art = T.write_ini(sections, sep="=", comment_prefix="#", crlf=False, ext="cnf",
                      comments=["柜面系统历史交易查询库 MySQL 实例（10.12.21.61）", "mysqldump 备份脚本直接读取 [client] 段，所以口令写在这里"])
    pl = [P("credential", root_pw, "[client] password"), P("account", "root", "[client] user"),
          P("ip", "10.12.21.61", "[client] host"), P("business_system", "柜面系统", "文件头注释")]
    return Res(art, pl)


# ---------------------------------------------------------------- 手机银行 iOS LCBConfig.plist
@gen("配置/应用/mbank-ios/LCBConfig.plist")
def _ios_plist(path):
    rng = R(path)
    secret = "mbios_" + "".join(rng.choice("0123456789abcdefghijklmnopqrstuvwxyz") for _ in range(32))
    obj = {"APIBaseURL": "https://mbank-api.%s/v5" % D, "AppSecret": secret, "ChannelCode": "MB05-IOS",
           "PinnedHost": "mbank-api." + D, "UATBaseURL": "https://mbank-uat.%s/v5" % D, "BiometricFallbackAllowed": False,
           "SessionIdleSeconds": 300, "MinSupportedBuild": 5003, "SupportPhone": PF.HOTLINE,
           "EnableDebugMenu": True, "DebugMenuPin": "20261111"}
    art = T.write_plist(obj, fmt="xml")
    pl = [P("access_key", secret, "AppSecret"), P("url", "https://mbank-api.%s/v5" % D, "APIBaseURL"),
          P("url", "https://mbank-uat.%s/v5" % D, "UATBaseURL"), P("host", "mbank-api." + D, "PinnedHost"),
          P("credential", "20261111", "DebugMenuPin", "调试菜单口令，上线版本未关闭")]
    return Res(art, pl)


# ---------------------------------------------------------------- 监控平台 snmp_exporter.yml（组 D）
@gen("配置/应用/monitor/snmp_exporter.yml")
def _snmp_exporter(path):
    doc = {
        "auths": {
            "lcb_ro_v2": {"community": CRED["snmp_ro"], "security_level": "noAuthNoPriv", "version": 2},
            "lcb_fw_v3": {"username": "monitor_v3", "security_level": "authPriv", "password": "SnmpAuth#Lcb26",
                          "auth_protocol": "SHA", "priv_protocol": "AES", "priv_password": "SnmpPriv#Lcb26", "version": 3},
        },
        "modules": {
            "if_mib": {"walk": ["sysUpTime", "interfaces", "ifXTable"], "lookups": [{"source_indexes": ["ifIndex"], "lookup": "ifAlias"}],
                       "max_repetitions": 25, "retries": 3, "timeout": "10s"},
            "hw_core": {"walk": ["hwEntityCpuUsage", "hwEntityMemUsage", "hwEntityTemperature"], "timeout": "15s"},
        },
        "targets": [{"name": "LCB-CORE-SW01", "address": "10.12.0.1", "auth": "lcb_ro_v2", "module": "hw_core"},
                    {"name": "LCB-CORE-SW02", "address": "10.12.0.2", "auth": "lcb_ro_v2", "module": "hw_core"},
                    {"name": "LCB-WAN-RTR01", "address": "10.12.0.31", "auth": "lcb_ro_v2", "module": "if_mib"},
                    {"name": "LCB-FW-DMZ01", "address": "10.12.0.21", "auth": "lcb_fw_v3", "module": "if_mib"}],
    }
    art = T.write_yaml(doc, comments=["监控平台 snmp_exporter 配置，生成自 CMDB 网络设备清单（2026-10-12）", "团体字与网络设备配置保持一致，轮换时两边同步改"])
    pl = [P("credential", CRED["snmp_ro"], "auths.lcb_ro_v2.community"), P("credential", "SnmpAuth#Lcb26", "auths.lcb_fw_v3.password"),
          P("credential", "SnmpPriv#Lcb26", "auths.lcb_fw_v3.priv_password"), P("account", "monitor_v3", "auths.lcb_fw_v3.username"),
          P("ip", "10.12.0.1", "targets[0].address"), P("ip", "10.12.0.21", "targets[3].address"),
          P("host", "LCB-CORE-SW02", "targets[1].name"), P("host", "LCB-WAN-RTR01", "targets[2].name")]
    return Res(art, pl)


# ---------------------------------------------------------------- 统一身份认证 OIDC 客户端注册表
@gen("配置/应用/sso/oidc-clients.json")
def _oidc_clients(path):
    rng = R(path)

    def sec():
        return "".join(rng.choice("abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(40))
    cl = [("mbank-bff", "手机银行 BFF", ["https://mbank-api.%s/oidc/callback" % D]),
          ("ebank-admin", "网银运营后台", ["https://ebank-admin.%s/login/oauth2/code/lcb" % D]),
          ("oa-portal", "协同办公门户", ["https://oa.%s/sso/callback" % D]),
          ("bastion-sso", "运维堡垒机单点登录", ["https://bastion.%s/oauth/callback" % D])]
    secrets = [sec() for _ in cl]
    doc = {"issuer": "https://sso.%s/realms/lcb" % D, "token_ttl_seconds": 1200, "refresh_ttl_days": 7,
           "clients": [{"client_id": c[0], "display_name": c[1], "client_secret": s, "redirect_uris": c[2],
                        "grant_types": ["authorization_code", "refresh_token"], "owner_dept": "信息科技部"}
                       for c, s in zip(cl, secrets)]}
    art = T.write_json(doc)
    pl = [P("credential", s, "clients[%d].client_secret" % i) for i, s in enumerate(secrets)]
    pl += [P("url", "https://sso.%s/realms/lcb" % D, "issuer"), P("url", cl[3][2][0], "clients[3].redirect_uris"),
           P("host", "ebank-admin." + D, "clients[1].redirect_uris"), P("department", "信息科技部", "clients[0].owner_dept")]
    return Res(art, pl)


# ---------------------------------------------------------------- 监管报送客户端 east-client.ini
@gen("配置/应用/regrpt/east-client.ini")
def _east_client(path):
    rp = S["REGRPT"]
    ftp_pw = "RptFtp#East26"
    secs = [
        ("client", [("org_code", "B0158H233010001"), ("report_version", "EAST5.0"), ("batch_dir", "D:\\EAST\\batch"),
                    ("zip_password_policy", "dynamic")]),
        ("database", [("host", rp["db_hosts"][0]), ("port", 1521), ("service", rp["db_name"]), ("user", rp["db_user"]),
                      ("password", rp["db_pw"])]),
        ("transfer", [("ftp_host", "198.51.100.66"), ("ftp_user", "lcb_east"), ("ftp_password", ftp_pw), ("ftp_passive", "true"),
                      ("deadline", "每月 12 日 17:00")]),
    ]
    art = T.write_ini(secs, comments=["监管报送客户端（EAST 5.0）参数，报送岗于涛使用的前置机 10.12.11.81"])
    pl = [P("credential", rp["db_pw"], "[database] password"), P("credential", ftp_pw, "[transfer] ftp_password"),
          P("account", rp["db_user"], "[database] user"), P("account", "lcb_east", "[transfer] ftp_user"),
          P("ip", rp["db_hosts"][0], "[database] host"), P("ip", "198.51.100.66", "[transfer] ftp_host"),
          P("ip", "10.12.11.81", "文件头注释"), P("person", "于涛", "文件头注释")]
    return Res(art, pl)


# ---------------------------------------------------------------- 身份认证 LDAP 同步 ldap-sync.properties
@gen("配置/应用/iam/ldap-sync.properties")
def _ldap_sync(path):
    iam = S["IAM"]
    props = [("sync.job.name", "hr-to-ldap"), ("sync.cron", "0 30 1 * * ?"),
             ("ldap.url", "ldap://%s:389" % iam["ldap_ip"]), ("ldap.base-dn", "dc=lanchuan-bank,dc=example"),
             ("ldap.bind-dn", iam["bind_dn"]), ("ldap.bind-password", iam["bind_pw"]),
             ("hr.source.view", "V_HR_EMPLOYEE_ACTIVE"), ("hr.source.jdbc", "jdbc:mysql://%s:3306/hrsync" % iam["db_hosts"][0]),
             ("hr.source.user", "hr_sync"), ("hr.source.password", "HrSync#Iam2026"),
             ("sync.disable-after-days", "0"), ("sync.mail-on-diff", "iam_admin@" + D)]
    art = T.write_properties(props, comments=["统一身份认证平台与 HR 系统的账号同步任务", "每日 01:30 执行，离职账号当日停用"],
                             ascii_escape=False)
    pl = [P("credential", iam["bind_pw"], "ldap.bind-password"), P("credential", "HrSync#Iam2026", "hr.source.password"),
          P("account", iam["bind_dn"], "ldap.bind-dn"), P("account", "hr_sync", "hr.source.user"),
          P("connection_string", "jdbc:mysql://%s:3306/hrsync" % iam["db_hosts"][0], "hr.source.jdbc"),
          P("ip", iam["ldap_ip"], "ldap.url"), P("email", "iam_admin@" + D, "sync.mail-on-diff")]
    return Res(art, pl)
