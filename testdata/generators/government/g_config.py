"""结构化配置：Spring Boot / Kubernetes / properties / .env / TOML / nginx / redis / INI（GBK）/ XML / JSON / plist / cfg。"""
from __future__ import annotations

from fmtkit import textfmt as T

from . import profile as PF
from .common import P, rng
from .profile import AG, CRED, DOMAIN, NET, S, SVC, SYSTEMS, VENDORS


def _hex(r, n):
    return "".join(r.choice("0123456789abcdef") for _ in range(n))


def _tok(r, n):
    return "".join(r.choice("ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789") for _ in range(n))


# =====================================================================================================
def f01_sjgx_application_yml(c):
    path = "配置/sjgx-gateway/application.yml"
    r = rng(path)
    sj = SYSTEMS["share"]
    sign_key = _tok(r, 40)
    redis_pwd = "Sjgx#Redis2026n"
    url = "jdbc:oracle:thin:@%s:%d/%s" % (sj["db_host"], sj["db_port"], sj["db_name"])
    obj = {
        "server": {"port": 8443, "ssl": {"enabled": True, "key-store": "/opt/sjgx/conf/gateway.p12", "key-store-type": "PKCS12"},
                   "tomcat": {"threads": {"max": 200}, "accept-count": 100}},
        "spring": {
            "application": {"name": "sjgx-gateway"},
            "datasource": {"url": url, "username": sj["db_user"], "password": CRED["share_db"],
                           "driver-class-name": "oracle.jdbc.OracleDriver",
                           "hikari": {"maximum-pool-size": 40, "minimum-idle": 10, "connection-timeout": 30000, "max-lifetime": 1500000}},
            "redis": {"host": "10.61.21.26", "port": 6379, "password": redis_pwd, "timeout": "3s"},
        },
        "gateway": {
            "sign": {"algorithm": "HmacSHA256", "secret-key": sign_key, "allowed-skew-seconds": 300},
            "rate-limit": {"per-app-qps": 50, "burst": 80},
            "upstream": {"catalog-service": "http://10.61.21.15:9101", "fetch-service": "http://10.61.21.15:9102"},
            "audit": {"sink": "kafka", "topic": "sjgx-call-audit", "brokers": ["10.61.21.27:9092"]},
        },
        "logging": {"level": {"root": "INFO", "c.l.s.gateway": "INFO"}, "file": {"name": "/data/logs/sjgx-gateway/app.log"}},
    }
    art = T.write_yaml(obj, comments=["共享平台网关生产配置，由青篁信息部署时生成；改动请走变更单。", "2026-10-09 割接后连接池上限由 20 调为 40"])
    pl = [P("credential", CRED["share_db"], "spring.datasource.password"), P("connection_string", url, "spring.datasource.url"),
          P("access_key", sign_key, "gateway.sign.secret-key"), P("ip", "10.61.21.26", "spring.redis.host"),
          P("credential", redis_pwd, "spring.redis.password")]
    c.add(path, art, pl)


def f02_k8s_secret(c):
    path = "配置/sjgx-gateway/k8s-secret.yaml"
    r = rng(path)
    jwt = _tok(r, 44)
    obj = {"apiVersion": "v1", "kind": "Secret",
           "metadata": {"name": "sjgx-gateway-secret", "namespace": "sjgx-prod", "labels": {"app": "sjgx-gateway", "env": "prod"}},
           "type": "Opaque",
           "stringData": {"REPORT_DB_USER": "sjgx_report", "REPORT_DB_PASSWORD": "Rpt#Sjgx2026k", "MQ_USER": "sjgx_mq",
                          "MQ_PASSWORD": "Mq#Sjgx2026k", "JWT_SIGN_KEY": jwt, "TZ": "Asia/Shanghai"}}
    art = T.write_yaml(obj, comments=["容器版共享平台（报表与订阅服务）的密钥，部署在政务云二期容器集群 sjgx-prod 命名空间", "原文由 kubectl create secret 生成后落盘，应改用 sealed-secrets"])
    pl = [P("credential", "Rpt#Sjgx2026k", "stringData.REPORT_DB_PASSWORD"), P("credential", "Mq#Sjgx2026k", "stringData.MQ_PASSWORD"),
          P("access_key", jwt, "stringData.JWT_SIGN_KEY")]
    c.add(path, art, pl)


def f03_zwfw_properties(c):
    path = "配置/zwfw/application-prod.properties"
    r = rng(path)
    z = SYSTEMS["zwfw"]
    sms_key = "SMS" + _hex(r, 16).upper()
    url = "jdbc:mysql://%s:%d/%s?useSSL=false&characterEncoding=utf8&serverTimezone=Asia/Shanghai" % (z["db_host"], z["db_port"], z["db_name"])
    props = [("server.port", "8080"), ("spring.application.name", "zwfw-portal-service"),
             ("spring.datasource.url", url), ("spring.datasource.username", z["db_user"]), ("spring.datasource.password", z["db_pwd"]),
             ("spring.datasource.hikari.maximum-pool-size", "60"),
             ("spring.redis.host", "10.61.20.15"), ("spring.redis.port", "6379"),
             ("zwfw.queue.refresh-seconds", "15"), ("zwfw.upload.max-file-size", "20MB"),
             ("zwfw.sms.gateway", "https://sms.%s/send" % DOMAIN), ("zwfw.sms.access-key", sms_key),
             ("zwfw.sms.sign-name", "临澜政务服务"), ("zwfw.sso.login-url", "https://%s/sso/login" % SYSTEMS["ids"]["domain"]),
             ("zwfw.hall.names", "澜湖区政务服务中心,望江区政务服务中心,经开区政务服务中心"),
             ("logging.config", "classpath:logback-prod.xml")]
    art = T.write_properties(props, comments=["一网通办后端服务生产配置（2026-08 上线版本）"])
    pl = [P("credential", z["db_pwd"], "spring.datasource.password"), P("access_key", sms_key, "zwfw.sms.access-key"),
          P("connection_string", "jdbc:mysql://%s:%d/%s" % (z["db_host"], z["db_port"], z["db_name"]), "spring.datasource.url")]
    c.add(path, art, pl)


def f04_ids_env(c):
    path = "配置/ids/.env"
    r = rng(path)
    i = SYSTEMS["ids"]
    jwt = _tok(r, 48)
    ldap_pwd = "Ldap#Svc2026b"
    env = [("IDS_PORT", "9000"), ("IDS_DB_HOST", i["db_host"]), ("IDS_DB_NAME", i["db_name"]), ("IDS_DB_USER", i["db_user"]),
           ("IDS_DB_PASSWORD", i["db_pwd"]), ("LDAP_URL", "ldap://%s:389" % i["ldap"]),
           ("LDAP_BIND_DN", "cn=svc_ids,ou=services,dc=linlan-data,dc=example"), ("LDAP_BIND_PASSWORD", ldap_pwd),
           ("JWT_SECRET", jwt), ("JWT_TTL_SECONDS", "7200"), ("SMS_MFA_ENABLED", "true"), ("SESSION_REDIS", "redis://10.61.23.18:6379/2")]
    art = T.write_env(env, comments=["统一身份认证平台容器化部署环境变量，docker-compose 通过 env_file 读取"])
    pl = [P("credential", i["db_pwd"], "IDS_DB_PASSWORD"), P("credential", ldap_pwd, "LDAP_BIND_PASSWORD"),
          P("account", "svc_ids", "LDAP_BIND_DN 的 cn"), P("access_key", jwt, "JWT_SECRET")]
    c.add(path, art, pl)


def f05_ioc_toml(c):
    path = "配置/ioc/collector.toml"
    io = SYSTEMS["ioc"]
    obj = {
        "collector": {"name": "ioc-collector-01", "workers": 8, "flush_interval_ms": 500},
        "kafka": {"brokers": ["%s:9092" % io["kafka"]], "group_id": "ioc-collector", "sasl_mechanism": "SCRAM-SHA-256",
                  "sasl_username": "ioc_collector", "sasl_password": CRED["ioc_kafka"],
                  "topics": ["agency.traffic", "agency.environment", "agency.emergency"]},
        "redis": {"addr": "%s:6379" % io["redis"], "password": CRED["ioc_redis"], "db": 3, "key_prefix": "ioc:metric:"},
        "rules": {"drop_older_than_seconds": 120, "max_batch": 2000},
    }
    art = T.write_toml(obj, comments=["城市运行指挥中心采集器配置，运行在 ioc-app01，指标来自交通、环保、应急等委办局"])
    pl = [P("credential", CRED["ioc_kafka"], "[kafka] sasl_password"), P("credential", CRED["ioc_redis"], "[redis] password"),
          P("ip", io["kafka"], "[kafka] brokers"), P("ip", io["redis"], "[redis] addr")]
    c.add(path, art, pl)


def f06_cms_nginx(c):
    path = "配置/cms/nginx.conf"
    r = rng(path)
    cms = SYSTEMS["cms"]
    tok = "gw-" + _hex(r, 36)
    text = f"""# 网站群前置 Nginx（proxy-www01 上的站点配置，TLS 在本机终止），负责 www.{DOMAIN} 及各部门子站
# 后端为 cms-web01/cms-web02 的 8080 端口；域名与证书部署对应交接文档第六节《域名与证书清单》
# 2026-09-12 范思远调整：启用 gzip、增加静态资源缓存，后端令牌由网关签发
worker_processes  4;
events {{ worker_connections  4096; }}

http {{
    include       mime.types;
    default_type  application/octet-stream;
    sendfile      on;
    keepalive_timeout  65;
    client_max_body_size 50m;
    log_format  main  '$remote_addr [$time_local] "$request" $status $body_bytes_sent "$http_referer" rt=$request_time';
    access_log  /var/log/nginx/cms_access.log  main;

    upstream cms_backend {{
        server {cms["ip"]}:8080 weight=3;
        server {cms["ip2"]}:8080 weight=2;
        keepalive 32;
    }}

    server {{
        listen 80;
        server_name www.{DOMAIN} {DOMAIN};
        return 301 https://www.{DOMAIN}$request_uri;
    }}

    server {{
        listen 443 ssl;
        server_name www.{DOMAIN};
        ssl_certificate     /etc/nginx/ssl/www.{DOMAIN}.crt;
        ssl_certificate_key /etc/nginx/ssl/www.{DOMAIN}.key;
        ssl_protocols       TLSv1.2 TLSv1.3;

        location /static/ {{
            alias /data/cms/static/;
            expires 7d;
        }}

        location /api/publish {{
            proxy_pass http://cms_backend;
            proxy_set_header Host $host;
            proxy_set_header X-Real-IP $remote_addr;
            proxy_set_header X-Gateway-Token "{tok}";
            proxy_read_timeout 60s;
        }}

        location / {{
            proxy_pass http://cms_backend;
            proxy_set_header Host $host;
            proxy_set_header X-Real-IP $remote_addr;
            proxy_set_header X-Gateway-Token "{tok}";
        }}

        location = /healthz {{
            access_log off;
            return 200 "ok";
        }}
    }}
}}
"""
    art = T.write_text(text, ext="conf", marker_prefix="# ")
    pl = [P("access_key", tok, "proxy_set_header X-Gateway-Token"), P("ip", cms["ip"], "upstream cms_backend"),
          P("ip", cms["ip2"], "upstream cms_backend"), P("domain", "www." + DOMAIN, "server_name")]
    c.add(path, art, pl)


def f07_ioc_redis(c):
    path = "配置/ioc/redis.conf"
    io = SYSTEMS["ioc"]
    pairs = [("bind", "127.0.0.1 %s" % io["redis"]), ("port", 6379), ("daemonize", "yes"), ("requirepass", CRED["ioc_redis"]),
             ("maxmemory", "8gb"), ("maxmemory-policy", "volatile-lru"), ("appendonly", "yes"), ("appendfsync", "everysec"),
             ("save", ["900 1", "300 100"]), ("dir", "/data/redis/ioc"), ("logfile", "/var/log/redis/ioc.log"),
             ("rename-command", ['FLUSHALL ""', 'CONFIG "IOC_CONFIG_9f2"'])]
    art = T.write_conf(pairs, sep=" ", comments=["城市运行指挥中心指标缓存 Redis，单实例；2026-07 调整内存上限到 8GB"])
    pl = [P("credential", CRED["ioc_redis"], "requirepass"), P("ip", io["redis"], "bind")]
    c.add(path, art, pl)


def f08_cti_ini(c):
    path = "配置/hotline/cti_client.ini"
    rx = SYSTEMS["rx"]
    cti_pwd = "Cti#Seat2026p"
    rec_pwd = "Rec#Play2026q"
    sections = [
        ("General", {"Language": "zh-CN", "AutoStart": 1, "LogLevel": "INFO", "Hall": "12345热线中心二楼坐席区"}),
        ("CTI", {"Server": rx["cti"], "Port": 5060, "Protocol": "UDP", "AgentLogin": "seat_common", "AgentPassword": cti_pwd,
                 "ReconnectSeconds": 5}),
        ("Recorder", {"Server": rx["rec"], "Port": 8090, "User": "recplay", "Password": rec_pwd, "PlaybackPath": "/rec/{date}/"}),
        ("Ticket", {"Url": "https://%s/ticket" % rx["domain"], "OpenOnAnswer": 1, "PopupWidth": 1180}),
    ]
    art = T.write_ini(sections, comments=["12345 坐席客户端配置（记事本保存，GBK）", "2026-09 更新坐席区 24 台终端时统一下发"],
                      encoding="gbk", crlf=True)
    pl = [P("credential", cti_pwd, "[CTI] AgentPassword"), P("credential", rec_pwd, "[Recorder] Password"),
          P("ip", rx["cti"], "[CTI] Server"), P("ip", rx["rec"], "[Recorder] Server"), P("account", "recplay", "[Recorder] User")]
    c.add(path, art, pl)


def f09_gwjh_xml(c):
    path = "配置/gwjh/exchange-client.xml"
    g = SYSTEMS["gwjh"]
    conn = "Data Source=%s:%d/%s;User Id=%s;" % (g["db_host"], g["db_port"], g["db_name"], g["db_user"])
    ks_pwd = "Gwks#2026ex"
    root = ("exchangeClient", {"version": "5.1"}, [
        ("#comment", "公文交换系统前置客户端（各处室机要收发电脑安装），由青篁信息交付"),
        ("node", {"code": "LLSJ-001", "name": "办公室机要收发"}, []),
        ("database", {}, [("connectionString", {}, conn + "Password=%s;" % g["db_pwd"]), ("poolSize", {}, "8")]),
        ("transport", {}, [("server", {}, "https://%s/exchange" % g["domain"]), ("retry", {"times": "3", "intervalSeconds": "20"}, []),
                           ("certificate", {"keystore": "D:\\GwExchange\\conf\\client.p12", "keystorePassword": ks_pwd}, [])]),
        ("receive", {}, [("pollSeconds", {}, "30"), ("saveDir", {}, "D:\\GwExchange\\inbox"), ("autoStamp", {}, "false")]),
    ])
    art = T.write_xml(root)
    pl = [P("connection_string", conn, "database/connectionString（前半段）"), P("credential", g["db_pwd"], "database/connectionString Password"),
          P("credential", ks_pwd, "transport/certificate 的 keystorePassword 属性")]
    c.add(path, art, pl)


def f10_dzzz_json(c):
    path = "配置/dzzz/license-service.json"
    r = rng(path)
    dz = SYSTEMS["dzzz"]
    ak, sk = "OSS" + _hex(r, 14).upper(), _tok(r, 40)
    key_pwd = "Lic#SignKey2026"
    obj = {"service": {"name": "license-issuer", "listen": "10.61.22.10:9443", "workers": 16},
           "signing": {"keyFile": "/opt/dzzz/conf/issuer_sm2.key", "keyPassword": key_pwd, "algorithm": "SM2-with-SM3",
                       "certChain": "/opt/dzzz/conf/issuer_chain.pem"},
           "objectStore": {"endpoint": "https://oss.cloud.%s" % DOMAIN, "bucket": "dzzz-license-files", "accessKeyId": ak,
                           "accessKeySecret": sk, "region": "linlan-1"},
           "database": {"host": dz["db_host"], "port": dz["db_port"], "name": dz["db_name"], "user": dz["db_user"]},
           "retention": {"fileYears": 10, "auditYears": 3}}
    art = T.write_json(obj)
    pl = [P("credential", key_pwd, "signing.keyPassword"), P("access_key", ak, "objectStore.accessKeyId"),
          P("access_key", sk, "objectStore.accessKeySecret"), P("url", "https://oss.cloud.%s" % DOMAIN, "objectStore.endpoint")]
    c.add(path, art, pl)


def f11_meeting_plist(c):
    path = "配置/vmeeting/MeetingClient.plist"
    v = SYSTEMS["vmeet"]
    room_pwd = "Room#Mgr2026v"
    obj = {"ServerAddress": v["ip"], "ServerPort": 5061, "DisplayName": "局领导会议室 Mac", "AutoJoinRoom": "LL-0001",
           "RoomAdminAccount": "roomadmin", "RoomAdminPassword": room_pwd, "PreferredCamera": "FaceTime HD Camera",
           "BandwidthKbps": 4096, "RecordLocalCopy": False, "LastUpdated": "2026-10-20"}
    art = T.write_plist(obj, fmt="xml")
    pl = [P("credential", room_pwd, "RoomAdminPassword"), P("account", "roomadmin", "RoomAdminAccount"), P("ip", v["ip"], "ServerAddress")]
    c.add(path, art, pl)


def f12_oa_ldap_json(c):
    path = "配置/oa/oa-ldap-sync.json"
    oa, ids = SYSTEMS["oa"], SYSTEMS["ids"]
    bind_pwd = "OaSync#Ldap26"
    obj = {"job": {"name": "oa-org-sync", "cron": "0 30 2 * * ?", "mode": "incremental"},
           "ldap": {"url": "ldap://%s:389" % ids["ldap"], "baseDn": "ou=人员,dc=linlan-data,dc=example",
                    "bindDn": "cn=oa_sync,ou=services,dc=linlan-data,dc=example", "bindPassword": bind_pwd, "pageSize": 500},
           "oa": {"endpoint": "https://%s/api/org/sync" % oa["domain"], "adminAccount": oa["admin"]},
           "mapping": {"deptNameAttr": "ou", "titleAttr": "title", "mobileAttr": "mobile", "ignoreDisabled": True},
           "notify": {"onFailure": ["gumingyuan@" + DOMAIN]}}
    art = T.write_json(obj)
    pl = [P("credential", bind_pwd, "ldap.bindPassword"), P("account", "oa_sync", "ldap.bindDn 的 cn"), P("ip", ids["ldap"], "ldap.url"),
          P("url", "https://%s/api/org/sync" % oa["domain"], "oa.endpoint")]
    c.add(path, art, pl)


def f13_opendata_cfg(c):
    path = "配置/opendata/etl_datasource.cfg"
    a1, a2 = AG["scjgj"], AG["mzj"]
    sections = [
        ("global", {"scheduler": "airflow-lite", "default_fetch_size": 5000, "retry": 3, "target": "postgresql://10.61.28.15:5432/opendata_stage"}),
        ("ds_scjgj", {"desc": "市场监督管理局前置库（市场主体登记）", "type": "oracle", "host": "10.61.181.31", "port": 1521, "service": "SCJGQZ",
                      "user": "od_reader", "password": "Odr#Scjgj2026", "schedule": "daily 01:30"}),
        ("ds_mzj", {"desc": "民政局前置库（社会组织登记）", "type": "mysql", "host": "10.61.182.18", "port": 3306, "db": "mz_front",
                    "user": "od_pull", "password": "Odp#Mzj2026x", "schedule": "daily 02:10"}),
        ("ds_jyj", {"desc": "教育局前置库（学校基本信息）", "type": "mysql", "host": "10.61.180.44", "port": 3306, "db": "edu_open",
                    "user": "od_pull", "password": "Odp#Jyj2026y", "schedule": "weekly sun 03:00"}),
    ]
    art = T.write_ini(sections, comments=["数据开放平台 ETL 数据源配置（梁子豪维护）", "各前置库只读账号由对应委办局开通，口令随开通单发送"], crlf=False)
    pl = [P("credential", "Odr#Scjgj2026", "[ds_scjgj] password"), P("credential", "Odp#Mzj2026x", "[ds_mzj] password"),
          P("account", "od_reader", "[ds_scjgj] user"), P("account", "od_pull", "[ds_mzj] user"),
          P("ip", "10.61.181.31", "[ds_scjgj] host"), P("ip", "10.61.182.18", "[ds_mzj] host")]
    c.add(path, art, pl)


def run(c):
    for fn in (f01_sjgx_application_yml, f02_k8s_secret, f03_zwfw_properties, f04_ids_env, f05_ioc_toml, f06_cms_nginx,
               f07_ioc_redis, f08_cti_ini, f09_gwjh_xml, f10_dzzz_json, f11_meeting_plist, f12_oa_ldap_json, f13_opendata_cfg):
        fn(c)
