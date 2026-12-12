"""结构化配置：properties / yaml / toml / xml / ini / cfg / conf / env / plist / json。"""
from __future__ import annotations

from fmtkit import ids
from fmtkit import textfmt as T

from . import profile as PF
from .common import P, Ctx, gen, opens, person_name, sms_keys
from .plan import BY_KEY

V = PF.VENDORS
person = PF.person


@gen("C1")
def c1(c: Ctx):
    his, esb, yb = PF.SYSTEMS["his"], PF.SYSTEMS["esb"], PF.SYSTEMS["ybqz"]
    ts = BY_KEY["K8"].path
    jdbc = "jdbc:oracle:thin:@//%s:%d/%s" % (his.db_ip, his.db_port, his.db_name)
    props = [
        ("server.port", "8080"),
        ("server.servlet.context-path", "/his"),
        ("spring.application.name", "his-interface-service"),
        ("hospital.name", "临澜市中心医院"),
        ("hospital.org-code", PF.YB_ORG_CODE),
        ("spring.datasource.url", jdbc),
        ("spring.datasource.username", his.db_user),
        ("spring.datasource.password", his.db_pw),
        ("spring.datasource.hikari.maximum-pool-size", "60"),
        ("spring.datasource.hikari.minimum-idle", "10"),
        ("spring.datasource.hikari.connection-timeout", "8000"),
        ("spring.datasource.hikari.leak-detection-threshold", "30000"),
        ("# 2024-10-12 排查连接池打满的问题，把检测阈值从 60 秒调到 30 秒，问题定位后改回", ""),
        ("esb.hl7.host", esb.ips[0]),
        ("esb.hl7.port", "2575"),
        ("esb.hl7.send-timeout-ms", "5000"),
        ("esb.hl7.retry", "5"),
        ("esb.fhir.base-url", "https://%s:8443/fhir" % esb.domain),
        ("esb.truststore.path", "/opt/his/conf/truststore.jks"),
        ("esb.truststore.password", PF.PW_JKS),
        ("ybqz.base-url", "http://%s:9090/ybqz" % yb.ips[0]),
        ("ybqz.backup-url", "http://%s:9090/ybqz" % yb.ips[1]),
        ("ybqz.connect-timeout-ms", "3000"),
        ("lis.result-callback", "http://%s:8080/his/lis/callback" % PF.SYSTEMS["his"].ips[0]),
        ("nurse.shared-account.enabled", "true"),
        ("nurse.shared-account.prefix", "hsz_zy"),
        ("print.queue.dir", "/data/his/print"),
        ("log.level.root", "INFO"),
        ("log.level.cn.llch.his.sql", "DEBUG"),
    ]
    props = [(k, v) for k, v in props if not k.startswith("#")]
    art = T.write_properties(props, comments=["HIS 接口服务生产配置 his-app01 /opt/his/conf/application.properties",
                                              "2024-10-12 何俊峰拷出用于排查连接池问题，未脱敏"], ascii_escape=False)
    c.add("C1", art, [
        P("connection_string", jdbc, "spring.datasource.url"),
        P("credential", his.db_pw, "spring.datasource.password", "A 组：与交接说明、聊天截图中的 his_app 口令相同"),
        P("credential", PF.PW_JKS, "esb.truststore.password", opens(ts)),
        P("account", his.db_user, "spring.datasource.username"),
        P("ip", esb.ips[0], "esb.hl7.host"),
        P("url", "https://%s:8443/fhir" % esb.domain, "esb.fhir.base-url"),
        P("url", "http://%s:9090/ybqz" % yb.ips[0], "ybqz.base-url"),
        P("organization", "临澜市中心医院", "hospital.name"),
    ])


@gen("C2")
def c2(c: Ctx):
    pacs = PF.SYSTEMS["pacs"]
    mods = []
    for ae, mod, desc, ip, mac in PF.MODALITIES:
        mods.append({"ae_title": ae, "modality": mod, "description": desc, "host": ip, "port": 104, "mac": mac,
                     "allow_c_store": True, "allow_c_find": mod in ("CT", "MR", "DR")})
    obj = {
        "gateway": {
            "name": "LLCH-DICOM-GW01", "version": "3.6.2", "vendor": "翊影医疗科技有限公司",
            "local_ae_title": PF.PACS_AE, "listen_port": PF.PACS_AE_PORT, "max_pdu": 65536,
            "store_dir": "D:/dicom/spool", "timezone": "Asia/Shanghai",
        },
        "pacs": {
            "host": pacs.ips[0], "ae_title": PF.PACS_AE, "port": PF.PACS_AE_PORT,
            "admin": {"user": pacs.admin, "password": pacs.admin_pw},
            "database": {"type": "postgresql", "host": pacs.db_ip, "port": pacs.db_port, "name": pacs.db_name,
                         "user": pacs.db_user, "password": pf_pacs_db()},
        },
        "ris_worklist": {"ae_title": PF.RIS_AE, "host": PF.SYSTEMS["ris"].ips[0], "port": 11113, "query_interval_s": 30},
        "modalities": mods,
        "alarm": {"storage_warn_percent": 80, "storage_crit_percent": 90, "mail_to": [person("罗文").email, person("刘洋").email]},
        "audit": {"enabled": True, "path": "D:/dicom/audit", "retention_days": 180},
    }
    art = T.write_yaml(obj, comments=["翊影科技 2024-09 交付的 DICOM 影像网关配置，现场调试后保留的生产配置",
                                      "设备清单以放射科设备台账为准，新增设备由信息科罗文更新"])
    ps = [P("credential", pacs.admin_pw, "pacs.admin.password", "B 组：PACS 管理后台口令"),
          P("credential", pf_pacs_db(), "pacs.database.password"),
          P("account", pacs.admin, "pacs.admin.user"),
          P("ip", pacs.ips[0], "pacs.host"), P("ip", pacs.db_ip, "pacs.database.host")]
    for ae, mod, desc, ip, mac in PF.MODALITIES[:4]:
        ps += [P("mac", mac, "modalities %s" % ae), P("ip", ip, "modalities %s" % ae)]
    ps += [P("organization", "翊影医疗科技有限公司", "gateway.vendor")]
    c.add("C2", art, ps)


def pf_pacs_db():
    return PF.PW_PACS_DB


@gen("C3")
def c3(c: Ctx):
    rng = c.rng("C3")
    esb = PF.SYSTEMS["esb"]
    secret = "".join(rng.choice("0123456789abcdef") for _ in range(32))
    obj = {
        "title": "fhir-proxy 1.4 生产配置",
        "server": {"listen": "0.0.0.0:8443", "tls_cert": "/etc/fhir-proxy/tls/esb-server.crt", "tls_key": "/etc/fhir-proxy/tls/esb-server.key",
                   "read_timeout_s": 30},
        "upstream": {"fhir_base": "http://%s:7080/fhir/r4" % esb.ips[0], "health_path": "/metadata", "pool": 32},
        "oauth": {"issuer": "https://sso.%s/oauth2" % PF.DOMAIN, "client_id": "fhir-proxy-ih", "client_secret": secret,
                  "scopes": ["patient/*.read", "observation/*.read", "appointment/*.write"], "token_ttl_s": 1800},
        "clients": [
            {"name": "互联网医院", "ip": PF.SYSTEMS["ih"].ips[0], "scopes": ["appointment/*.write", "patient/*.read"]},
            {"name": "区域健康信息平台", "ip": "198.51.100.46", "scopes": ["patient/*.read", "observation/*.read"]},
        ],
        "log": {"level": "info", "sink": "mysql",
                "dsn": "esb_app:%s@tcp(%s:%d)/%s?charset=utf8mb4" % (esb.db_pw, esb.db_ip, esb.db_port, esb.db_name),
                "keep_days": 90},
    }
    art = T.write_toml(obj, comments=["数维集成科技有限公司 2024-08 上线，fhir-proxy 位于集成平台服务器 %s" % esb.ips[0]])
    dsn = "esb_app:%s@tcp(%s:%d)/%s?charset=utf8mb4" % (esb.db_pw, esb.db_ip, esb.db_port, esb.db_name)
    c.add("C3", art, [
        P("access_key", secret, "oauth.client_secret"),
        P("connection_string", dsn, "log.dsn"),
        P("credential", esb.db_pw, "log.dsn 中的日志库口令", "与集成平台运维手册中的日志库口令相同"),
        P("url", "https://sso.%s/oauth2" % PF.DOMAIN, "oauth.issuer"),
        P("ip", "198.51.100.46", "clients 区域健康信息平台"),
        P("ip", esb.ips[0], "upstream.fhir_base"),
        P("account", "esb_app", "log.dsn 用户名"),
    ])


@gen("C4")
def c4(c: Ctx):
    emr = PF.SYSTEMS["emr"]
    cs = "Server=%s,%d;Database=%s;User Id=%s;Password=%s;Persist Security Info=True;Connection Timeout=15;" % (
        emr.db_ip, emr.db_port, emr.db_name, emr.db_user, emr.db_pw)
    root = ("configuration", {}, [
        ("#comment", "EMR Web 服务 IIS 站点 emr.%s，2024-06 版本升级后的 Web.config（何俊峰）" % PF.DOMAIN),
        ("connectionStrings", {}, [
            ("add", {"name": "EmrMain", "providerName": "System.Data.SqlClient", "connectionString": cs}, None),
            ("add", {"name": "EmrArchive", "providerName": "System.Data.SqlClient",
                     "connectionString": "Server=%s,1433;Database=EMRARC;Integrated Security=SSPI;" % emr.db_ip}, None),
        ]),
        ("appSettings", {}, [
            ("add", {"key": "HospitalName", "value": "临澜市中心医院"}, None),
            ("add", {"key": "SmtpServer", "value": "smtp.%s" % PF.DOMAIN}, None),
            ("add", {"key": "SmtpAccount", "value": "emr-notify@%s" % PF.DOMAIN}, None),
            ("add", {"key": "SmtpPassword", "value": "Emr#Notify2023"}, None),
            ("add", {"key": "QualityControlCron", "value": "0 30 2 * * ?"}, None),
            ("add", {"key": "SignatureServiceUrl", "value": "https://ca.%s/sign/v2" % PF.DOMAIN}, None),
            ("add", {"key": "RecordLockMinutes", "value": "30"}, None),
        ]),
        ("system.web", {}, [
            ("identity", {"impersonate": "true", "userName": "%s\\%s" % (PF.AD_NETBIOS, PF.EMR_SVC_USER),
                          "password": PF.PW_EMR_SVC}, None),
            ("compilation", {"debug": "false", "targetFramework": "4.8"}, None),
            ("sessionState", {"mode": "InProc", "timeout": "45"}, None),
            ("customErrors", {"mode": "RemoteOnly"}, None),
        ]),
    ])
    art = T.write_xml(root, encoding="utf-8")
    c.add("C4", art, [
        P("connection_string", cs, "connectionStrings/EmrMain"),
        P("credential", emr.db_pw, "EmrMain 连接串中的 sa 口令"),
        P("credential", "Emr#Notify2023", "appSettings/SmtpPassword"),
        P("credential", PF.PW_EMR_SVC, "system.web/identity@password"),
        P("account", "%s\\%s" % (PF.AD_NETBIOS, PF.EMR_SVC_USER), "system.web/identity@userName"),
        P("account", emr.db_user, "EmrMain 连接串"),
        P("email", "emr-notify@%s" % PF.DOMAIN, "appSettings/SmtpAccount"),
        P("ip", emr.db_ip, "EmrMain 连接串"),
        P("domain", "emr.%s" % PF.DOMAIN, "文件头注释"),
    ])


@gen("C5")
def c5(c: Ctx):
    sections = [
        ("Hospital", [("Name", "临澜市中心医院"), ("Branch", "江湾院区"), ("TerminalName", "门诊一楼自助挂号缴费机 3 号"),
                      ("TerminalId", "ZZJ-MZ-03"), ("Location", "门诊综合楼一层大厅东侧")]),
        ("HIS", [("ServerUrl", "http://10.121.10.11:8080/his/kiosk/api"), ("BackupUrl", "http://10.121.10.12:8080/his/kiosk/api"),
                 ("TimeoutSec", "10"), ("CardTypes", "就诊卡,社保卡,电子健康码")]),
        ("UnionPay", [("MerchantId", "898330148990217"), ("TerminalNo", "05102233"), ("FrontIp", "10.121.30.31"), ("FrontPort", "7701"),
                      ("MasterKey", "9F3A5C71D2B84E06A1C7F3D9E5B20468"), ("KeyIndex", "02")]),
        ("Printer", [("Model", "热敏凭条打印机 TP-80"), ("Port", "COM3"), ("BaudRate", "115200"), ("PaperLowAlarm", "1")]),
        ("Admin", [("LocalAdminUser", "kioskadm"), ("LocalAdminPassword", PF.PW_KIOSK), ("MaintenanceHotline", "0659-86128021"),
                   ("AutoLogin", "1")]),
        ("Update", [("Server", "\\\\fs01.%s\\kiosk\\release" % PF.DOMAIN), ("CheckIntervalMin", "120")]),
    ]
    art = T.write_ini(sections, comments=["门诊自助挂号缴费机客户端配置，2022-06 由云衡医疗现场部署，之后未改动",
                                          "[UnionPay] FrontIp 为银联前置 10.121.30.31，与 2024-10 迁移后的医保前置 10.121.30.21/22 无关"],
                      encoding="gb18030", crlf=True)
    c.add("C5", art, [
        P("credential", PF.PW_KIOSK, "[Admin] LocalAdminPassword", "弱口令，与自助机读卡器参数文件、注册表自动登录配置相同"),
        P("account", "kioskadm", "[Admin] LocalAdminUser"),
        P("url", "http://10.121.10.11:8080/his/kiosk/api", "[HIS] ServerUrl"),
        P("access_key", "9F3A5C71D2B84E06A1C7F3D9E5B20468", "[UnionPay] MasterKey"),
        P("ip", "10.121.30.31", "[UnionPay] FrontIp（银联前置）"),
        P("phone", "0659-86128021", "[Admin] MaintenanceHotline"),
        P("url", "\\\\fs01.%s\\kiosk\\release" % PF.DOMAIN, "[Update] Server（UNC）"),
    ])


@gen("C6")
def c6(c: Ctx):
    sections = [
        ("client", [("port", "3306"), ("socket", "/var/lib/mysql/mysql.sock"), ("user", PF.LIS_REPL_USER),
                    ("password", PF.PW_LIS_REPL), ("host", "10.121.20.32")]),
        ("mysqld", [("server-id", "102"), ("datadir", "/data/mysql"), ("port", "3306"), ("bind-address", "10.121.20.33"),
                    ("log-bin", "mysql-bin"), ("relay-log", "relay-bin"), ("read_only", "1"),
                    ("replicate-do-db", "lis_report"), ("binlog_format", "ROW"), ("expire_logs_days", "14"),
                    ("innodb_buffer_pool_size", "16G"), ("max_connections", "400"), ("character-set-server", "utf8mb4"),
                    ("slow_query_log", "1"), ("long_query_time", "2")]),
        ("mysqldump", [("quick", None), ("max_allowed_packet", "256M")]),
    ]
    art = T.write_ini(sections, comments=["LIS 报告归档库（只读从库）10.121.20.33 的 my.cnf，睿检信息 2023-03 部署",
                                          "[client] 段供备份与监控脚本直接读取，复制账号在此"],
                      comment_prefix="#", crlf=False, ext="cnf")
    c.add("C6", art, [
        P("credential", PF.PW_LIS_REPL, "[client] password"),
        P("account", PF.LIS_REPL_USER, "[client] user"),
        P("ip", "10.121.20.32", "[client] host（主库）"),
        P("ip", "10.121.20.33", "[mysqld] bind-address（本机）"),
    ])


@gen("C7")
def c7(c: Ctx):
    ih = PF.SYSTEMS["ih"]
    text = """# 互联网医院 DMZ 反向代理 nginx.conf（ih-proxy01，%(ip)s），2024-10-09 随二期上线修订
user nginx;
worker_processes auto;
error_log /var/log/nginx/error.log warn;
pid /run/nginx.pid;

events {
    worker_connections 4096;
}

http {
    include       /etc/nginx/mime.types;
    default_type  application/octet-stream;
    log_format main '$remote_addr - $remote_user [$time_local] "$request" $status $body_bytes_sent "$http_user_agent" rt=$request_time';
    access_log /var/log/nginx/access.log main;
    sendfile on;
    keepalive_timeout 65;
    client_max_body_size 20m;

    upstream ih_backend {
        server %(b1)s:8080 weight=3 max_fails=2 fail_timeout=15s;
        server %(b2)s:8080 weight=3 max_fails=2 fail_timeout=15s;
        keepalive 64;
    }
    upstream ih_pay_callback {
        server %(b1)s:8090;
    }

    server {
        listen 80;
        server_name ih.%(dom)s;
        return 301 https://$host$request_uri;
    }

    server {
        listen 443 ssl http2;
        server_name ih.%(dom)s;
        ssl_certificate     /etc/nginx/tls/fullchain.pem;
        ssl_certificate_key /etc/nginx/tls/ih.%(dom)s.key;
        ssl_protocols TLSv1.2 TLSv1.3;
        ssl_ciphers HIGH:!aNULL:!MD5;

        location / {
            proxy_pass http://ih_backend;
            proxy_set_header Host $host;
            proxy_set_header X-Real-IP $remote_addr;
            proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        }

        location /api/pay/notify {
            # 微信支付回调只放行支付平台出口地址
            allow 198.51.100.64/28;
            deny all;
            proxy_pass http://ih_pay_callback;
        }

        # 运营后台：basic 认证 + 内网限制。
        # 临时账号 %(ou)s，口令 %(op)s（htpasswd 文件在 /etc/nginx/.htpasswd，上线后改为统一认证）
        location /admin/ {
            auth_basic "IH Admin";
            auth_basic_user_file /etc/nginx/.htpasswd;
            allow 10.121.0.0/16;
            deny all;
            proxy_pass http://ih_backend;
        }

        location /static/ {
            root /usr/share/nginx/html;
            expires 7d;
        }
    }
}
""" % dict(ip=ih.ips[0], b1=ih.ips[0], b2=ih.ips[1], dom=PF.DOMAIN, ou=ih.admin, op=ih.admin_pw)
    art = T.write_text(text, marker_prefix="# ", ext="conf")
    c.add("C7", art, [
        P("credential", ih.admin_pw, "运营后台 basic 认证注释"),
        P("account", ih.admin, "运营后台 basic 认证注释"),
        P("ip", ih.ips[1], "upstream ih_backend"),
        P("cidr", "198.51.100.64/28", "支付回调白名单"),
        P("cidr", "10.121.0.0/16", "运营后台限制网段"),
        P("domain", "ih.%s" % PF.DOMAIN, "server_name"),
    ])


@gen("C8")
def c8(c: Ctx):
    rng = c.rng("C8")
    ih = PF.SYSTEMS["ih"]
    ak, sk = ids.aliyun_keys(rng)
    jwt = "".join(rng.choice("abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(40))
    sms_key, sms_sec = sms_keys()
    variables = [
        ("APP_ENV", "production"), ("APP_PORT", "8080"), ("APP_DOMAIN", "ih.%s" % PF.DOMAIN),
        ("DB_HOST", ih.db_ip), ("DB_PORT", str(ih.db_port)), ("DB_NAME", ih.db_name), ("DB_USER", ih.db_user),
        ("DB_PASSWORD", ih.db_pw),
        ("REDIS_HOST", "10.121.40.22"), ("REDIS_PORT", "6379"), ("REDIS_PASSWORD", PF.PW_IH_REDIS),
        ("JWT_SECRET", jwt), ("JWT_TTL_MINUTES", "120"),
        ("HIS_API_BASE", "http://%s:8080/his/ih/api" % PF.SYSTEMS["his"].ips[0]),
        ("SMS_GATEWAY_URL", "https://sms-gw.%s/api/v2/send" % PF.DOMAIN),
        ("SMS_APP_KEY", sms_key), ("SMS_APP_SECRET", sms_sec),
        ("OSS_ENDPOINT", "https://oss-cn-linlan.cloud-provider.example"), ("OSS_BUCKET", "llch-ih-prod"),
        ("OSS_ACCESS_KEY_ID", ak), ("OSS_ACCESS_KEY_SECRET", sk),
        ("PRESCRIPTION_SIGN_ON", "true"), ("TZ", "Asia/Shanghai"),
    ]
    art = T.write_env(variables, comments=["互联网医院后端 ih-server 生产环境变量，叶晨 2024-10-09 随二期上线更新"])
    c.add("C8", art, [
        P("credential", ih.db_pw, "DB_PASSWORD", "A 类复用：MySQL ih_app 口令，与 K8s Secret、PowerShell 截图相同"),
        P("credential", PF.PW_IH_REDIS, "REDIS_PASSWORD"),
        P("access_key", jwt, "JWT_SECRET"),
        P("access_key", sms_sec, "SMS_APP_SECRET"),
        P("access_key", ak, "OSS_ACCESS_KEY_ID"),
        P("access_key", sk, "OSS_ACCESS_KEY_SECRET"),
        P("account", ih.db_user, "DB_USER"),
        P("ip", ih.db_ip, "DB_HOST"),
        P("domain", "ih.%s" % PF.DOMAIN, "APP_DOMAIN"),
    ])


@gen("C9")
def c9(c: Ctx):
    emr = PF.SYSTEMS["emr"]
    obj = {
        "PayloadType": "Configuration", "PayloadVersion": 1, "PayloadIdentifier": "com.llch.ward-round",
        "PayloadUUID": "6E1D0B3C-4F3A-4B7E-9C21-0A5D8E7F2B94", "PayloadDisplayName": "临澜中心医院移动查房配置",
        "PayloadOrganization": "临澜市中心医院信息科",
        "PayloadContent": [
            {"PayloadType": "com.apple.wifi.managed", "PayloadIdentifier": "com.llch.ward-round.wifi",
             "PayloadUUID": "A1B2C3D4-0001-4A5B-8C9D-111122223333", "PayloadVersion": 1,
             "SSID_STR": "LLCH-MobileCare", "EncryptionType": "WPA", "Password": "Ward@Wifi2024", "AutoJoin": True,
             "ProxyType": "None"},
            {"PayloadType": "com.llch.ward-round.app", "PayloadIdentifier": "com.llch.ward-round.app",
             "PayloadUUID": "A1B2C3D4-0002-4A5B-8C9D-444455556666", "PayloadVersion": 1,
             "EmrApiUrl": "https://emr.%s/api/ward-round/v3" % PF.DOMAIN, "DefaultAccount": "xc_ipad01",
             "DefaultPassword": "Xc#Ipad2024", "SessionTimeoutMinutes": 20,
             "AllowedWards": ["住院部十病区", "住院部四病区", "住院部六病区"], "EmrDbHint": emr.db_ip},
        ],
    }
    art = T.write_plist(obj, fmt="xml")
    c.add("C9", art, [
        P("credential", "Ward@Wifi2024", "PayloadContent[0].Password（无线 SSID LLCH-MobileCare）"),
        P("credential", "Xc#Ipad2024", "PayloadContent[1].DefaultPassword"),
        P("account", "xc_ipad01", "PayloadContent[1].DefaultAccount"),
        P("url", "https://emr.%s/api/ward-round/v3" % PF.DOMAIN, "PayloadContent[1].EmrApiUrl"),
        P("ip", emr.db_ip, "PayloadContent[1].EmrDbHint"),
        P("department", "信息科", "PayloadOrganization"),
        P("organization", "临澜市中心医院信息科", "PayloadOrganization"),
    ])


@gen("C10")
def c10(c: Ctx):
    key, sec = sms_keys()   # 与开通邮件（M4）、评审纪要（D6）、.env（C8）共用同一组 AppKey/AppSecret
    obj = {
        "channel": "互联网医院短信通道", "provider": "运营商短信网关（企业接入）", "enabled": True,
        "gateway": {"url": "https://sms-gw.%s/api/v2/send" % PF.DOMAIN, "ip_whitelist": ["203.0.113.11", "10.121.40.11", "10.121.40.12"],
                    "qps": 20, "timeout_ms": 4000},
        "auth": {"appKey": key, "appSecret": sec, "signMethod": "HMAC-SHA256"},
        "sign": {"name": "【临澜中心医院】", "templates": {"verify_code": "SMS_20241008_01", "appointment_ok": "SMS_20241008_02",
                                                       "report_ready": "SMS_20241008_03", "cancel_notice": "SMS_20241008_04"}},
        "callback": {"url": "https://ih.%s/api/sms/receipt" % PF.DOMAIN, "retry": 3},
        "contact": {"name": "叶晨", "phone": person("叶晨").mobile, "email": person("叶晨").email},
        "note": "2024-10-08 新开通短信通道，原通道 10 月底停用；验证码类短信不得走营销通道",
    }
    art = T.write_json(obj)
    c.add("C10", art, [
        P("access_key", key, "auth.appKey"),
        P("access_key", sec, "auth.appSecret"),
        P("url", "https://sms-gw.%s/api/v2/send" % PF.DOMAIN, "gateway.url"),
        P("ip", "203.0.113.11", "gateway.ip_whitelist（互联网医院出口）"),
        P("person", "叶晨", "contact.name"),
        P("phone", person("叶晨").mobile, "contact.phone"),
        P("email", person("叶晨").email, "contact.email"),
    ])


@gen("C11")
def c11(c: Ctx):
    tj = PF.SYSTEMS["tj"]
    rng = c.rng("C11")
    dom = "lingang-logistics.example"
    cp1, cp2 = person_name(rng, "男"), person_name(rng, "女")
    cs = "Server=%s,%d;Database=%s;User Id=%s;Password=%s;" % (tj.db_ip, tj.db_port, tj.db_name, tj.db_user, tj.db_pw)
    obj = {
        "job": {"name": "团检单位体检报告推送", "schedule": "0 20 18 * * 1-6", "enabled": True, "owner": "薛晨阳"},
        "source": {"connection": cs, "query_view": "v_group_report_ready", "batch_size": 200},
        "targets": [
            {"company": "临港物流集团", "contact": {"name": cp1, "phone": ids.mobile(rng), "email": "hr@%s" % dom},
             "sftp": {"host": "sftp.%s" % dom, "port": 22, "user": "llch_tj", "password": "Tj#Sftp2024!lg", "remote_dir": "/inbox/2024Q4"}},
            {"company": "市属事业单位联合体检", "contact": {"name": cp2, "phone": ids.mobile(rng), "email": "tj@civil-union.example"},
             "sftp": {"host": "sftp.civil-union.example", "port": 2222, "user": "llch", "password": "Cu@Sftp#9982", "remote_dir": "/upload"}},
        ],
        "report": {"format": "pdf", "encrypt_pdf": False, "mask_id_card": False, "attach_summary_csv": True},
        "notify": {"mail_to": "tjzx@%s" % PF.DOMAIN, "on_fail": True},
    }
    art = T.write_json(obj)
    t0 = obj["targets"][0]
    c.add("C11", art, [
        P("connection_string", cs, "source.connection"),
        P("credential", tj.db_pw, "source.connection 中的体检库口令"),
        P("credential", t0["sftp"]["password"], "targets[0].sftp.password"),
        P("credential", obj["targets"][1]["sftp"]["password"], "targets[1].sftp.password"),
        P("host", "sftp.%s" % dom, "targets[0].sftp.host"),
        P("account", "llch_tj", "targets[0].sftp.user"),
        P("person", cp1, "targets[0].contact.name"),
        P("phone", t0["contact"]["phone"], "targets[0].contact.phone"),
        P("email", "hr@%s" % dom, "targets[0].contact.email"),
        P("person", "薛晨阳", "job.owner"),
        P("person", cp2, "targets[1].contact.name"),
    ])


@gen("C12")
def c12(c: Ctx):
    ih = PF.SYSTEMS["ih"]
    rng = c.rng("C12")
    mch = "".join(rng.choice("0123456789ABCDEFGHJKLMNPQRSTUVWXYZ") for _ in range(32))
    obj = {
        "apiVersion": "v1", "kind": "Secret",
        "metadata": {"name": "ih-server-secret", "namespace": "ih-prod", "labels": {"app": "ih-server", "tier": "backend"}},
        "type": "Opaque",
        "stringData": {
            "DB_URL": "jdbc:mysql://%s:%d/%s?useSSL=false" % (ih.db_ip, ih.db_port, ih.db_name),
            "DB_USER": ih.db_user, "DB_PASSWORD": ih.db_pw,
            "REDIS_PASSWORD": PF.PW_IH_REDIS,
            "WECHATPAY_MCH_ID": "1632214507", "WECHATPAY_API_V3_KEY": mch,
            "HIS_API_TOKEN": "".join(rng.choice("0123456789abcdef") for _ in range(32)),
        },
    }
    art = T.write_yaml(obj, comments=["容器化试点：互联网医院后端在测试集群 k8s-test 中运行，Secret 清单 2024-10-15 随 Helm 值一起提交到内部 Git",
                                      "stringData 为明文，上线前改用 sealed-secrets（待办）"])
    c.add("C12", art, [
        P("credential", ih.db_pw, "stringData.DB_PASSWORD"),
        P("credential", PF.PW_IH_REDIS, "stringData.REDIS_PASSWORD"),
        P("app_id", obj["stringData"]["WECHATPAY_MCH_ID"], "stringData.WECHATPAY_MCH_ID",
          normalized="wxpay_mch:" + obj["stringData"]["WECHATPAY_MCH_ID"]),
        P("access_key", mch, "stringData.WECHATPAY_API_V3_KEY"),
        P("access_key", obj["stringData"]["HIS_API_TOKEN"], "stringData.HIS_API_TOKEN"),
        P("connection_string", obj["stringData"]["DB_URL"], "stringData.DB_URL"),
        P("account", ih.db_user, "stringData.DB_USER"),
    ])


@gen("C13")
def c13(c: Ctx):
    yg = PF.SYSTEMS["ygjc"]
    sections = [
        ("collector", [("name", "ygjc-collector"), ("server", yg.ips[0]), ("listen_port", "9560"), ("interval_min", "15"),
                       ("run_as", "LocalSystem")]),
        ("his_view", [("jdbc", "jdbc:oracle:thin:@//10.121.20.10:1521/HISPDB"), ("user", PF.YG_VIEW_HIS[0]),
                      ("password", PF.YG_VIEW_HIS[1]), ("views", "V_YG_PATIENT,V_YG_ORDER,V_YG_OPERATION")]),
        ("lis_view", [("jdbc", "jdbc:sqlserver://10.121.20.31:1433;databaseName=LISDB"), ("user", PF.YG_VIEW_LIS[0]),
                      ("password", PF.YG_VIEW_LIS[1]), ("views", "V_YG_MICROBE,V_YG_ANTIBIOTIC_SENS")]),
        ("web_admin", [("url", "http://%s:8088/ygjc" % yg.ips[0]), ("admin_user", yg.admin), ("admin_password", yg.admin_pw),
                       ("note", "初始口令沿用厂商交付值，院感科邵雪梅登录时用的就是这一组")]),
        ("alarm", [("sms_to", person("邵雪梅").mobile), ("mail_to", person("邵雪梅").email), ("cluster_threshold", "3")]),
    ]
    art = T.write_ini(sections, comments=["院感监测系统采集服务 ygjc-collector 配置，数维集成 2022-11 上线填写"], encoding="utf-8", crlf=True)
    c.add("C13", art, [
        P("credential", PF.YG_VIEW_HIS[1], "[his_view] password"),
        P("credential", PF.YG_VIEW_LIS[1], "[lis_view] password"),
        P("credential", yg.admin_pw, "[web_admin] admin_password", "弱口令：厂商交付初始口令"),
        P("account", yg.admin, "[web_admin] admin_user"),
        P("account", PF.YG_VIEW_HIS[0], "[his_view] user"),
        P("connection_string", "jdbc:oracle:thin:@//10.121.20.10:1521/HISPDB", "[his_view] jdbc"),
        P("ip", yg.ips[0], "[collector] server"),
        P("phone", person("邵雪梅").mobile, "[alarm] sms_to"),
        P("email", person("邵雪梅").email, "[alarm] mail_to"),
    ])
