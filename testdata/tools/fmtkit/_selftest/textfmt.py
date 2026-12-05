"""textfmt / opsfmt 自测：为每种编码与每种配置格式各生成一个虚构样本并登记 manifest。

    from fmtkit._selftest import textfmt as st
    st.run(mb, random.Random(20240520))

所有内容均为虚构：域名 *.example.com / *.example / *.test，地址 192.0.2.0/24、198.51.100.0/24、
203.0.113.0/24 与 RFC1918 内网段，口令为虚构的测试口令。
"""
from __future__ import annotations

import datetime as _dt
import random

from .. import textfmt as T
from ..common import TEST_MARKER_LINE
from ..manifest import planted as P

DT = _dt.datetime(2024, 5, 20, 9, 30, 0)


def _cred(art, field_prefix: str) -> dict:
    for c in art.meta.get("credentials", []):
        if c["field"].startswith(field_prefix):
            return c
    raise KeyError(field_prefix)


def run(mb, rng: random.Random) -> None:
    """生成全部样本（路径 textfmt/...）。rng 决定所有盐、随机密钥与虚构密文。"""
    _encodings(mb, rng)
    _common_formats(mb, rng)
    _vpn_remote(mb, rng)
    _network(mb, rng)
    _windows_apple(mb, rng)
    _dev(mb, rng)
    _clients(mb, rng)


# ---------------------------------------------------------------------------
def _encodings(mb, rng):
    body = ("澜川商业银行股份有限公司 运维交接记录\n"
            "服务器：app01.corp.example.com（10.20.1.15）\n"
            "账号：ops_admin  口令：Zx!Test-2024#01\n"
            "联系人：张三 13800138000\n")
    cases = [
        ("enc_utf8.txt", "utf-8", False, ["PLAIN_TEXT"], "UTF-8 无 BOM、LF"),
        ("enc_utf8_bom.txt", "utf-8-sig", False, ["PLAIN_TEXT", "BOM"], "UTF-8 带 BOM、LF"),
        ("enc_gbk.txt", "gbk", True, ["PLAIN_TEXT", "ENCODING_GBK", "CRLF"], "GBK、CRLF"),
        ("enc_gb18030.txt", "gb18030", True, ["PLAIN_TEXT", "ENCODING_GBK", "CRLF"],
         "GB18030（含 GBK 之外的扩展汉字 𠮷）、CRLF"),
        ("enc_utf16le.txt", "utf-16-le", True, ["PLAIN_TEXT", "ENCODING_UTF16", "BOM", "CRLF"],
         "UTF-16LE 带 BOM、CRLF（记事本 Unicode）"),
        ("enc_utf16be.txt", "utf-16-be", False, ["PLAIN_TEXT", "ENCODING_UTF16", "BOM"], "UTF-16BE 带 BOM、LF"),
    ]
    for name, enc, crlf, feats, title in cases:
        text = body + ("备注：吉祥物“𠮷”字需 GB18030\n" if enc == "gb18030" else "")
        art = T.write_text(text, encoding=enc, crlf=crlf)
        mb.add("textfmt/" + name, art, format="txt", title="编码样本：" + title, features=feats,
               risks=["PASSWORD", "PERSONAL_INFO", "PHONE"],
               planted=[P("PASSWORD", "Zx!Test-2024#01", location="第 3 行", entity="PASSWORD"),
                        P("PHONE", "13800138000", location="第 4 行", entity="PHONE"),
                        P("PERSONAL_INFO", "张三", location="第 4 行", entity="PERSON")],
               notes="encoding=%s bom=%s newline=%s" % (art.meta["encoding"], art.meta["bom"], art.meta["newline"]))


# ---------------------------------------------------------------------------
def _common_formats(mb, rng):
    header = ["工号", "姓名", "部门", "手机", "邮箱", "VPN账号", "初始口令"]
    rows = [["E1001", "张三", "信息中心", "13800138000", "zhangsan@corp.example.com", "zhangsan", "Init@2024a"],
            ["E1002", "李四, 王五组", "财务部", "13900139000", "lisi@corp.example.com", "lisi", "P\"wd,2024"],
            ["E1003", "赵六", "运维部", "13700137000", "zhaoliu@corp.example.com", "zhaoliu", "Init@2024c"]]
    art = T.write_csv(rows, header=header)
    mb.add("textfmt/staff_accounts.csv", art, format="csv", title="员工 VPN 账号清单（CSV，UTF-8 BOM，含需引号的单元格）",
           features=["TABLE", "BOM", "CRLF"], risks=["PASSWORD", "PERSONAL_INFO", "PHONE"],
           planted=[P("PASSWORD", "Init@2024a", location="第 1 行 初始口令", entity="PASSWORD"),
                    P("PHONE", "13900139000", location="第 2 行 手机", entity="PHONE")])

    art = T.write_tsv([["10.20.1.15", "app01", "root", "Root#Tsv2024"], ["10.20.1.16", "db01", "oracle", "Ora#Tsv2024"]],
                      header=["ip", "host", "user", "password"])
    mb.add("textfmt/host_list.tsv", art, format="tsv", title="主机口令表（TSV）", features=["TABLE"],
           risks=["PASSWORD", "INTERNAL_TOPOLOGY"],
           planted=[P("PASSWORD", "Ora#Tsv2024", location="第 2 行", entity="PASSWORD"),
                    P("INTERNAL_TOPOLOGY", "10.20.1.16", location="第 2 行", entity="IP")])

    cfg = {"app": {"name": "示例结算系统", "env": "prod"},
           "datasource": {"url": "jdbc:mysql://db01.corp.example.com:3306/settle?useSSL=false",
                          "username": "settle_app", "password": "Settle#Json2024"},
           "oss": {"endpoint": "https://oss.example.com", "access_key_id": "LTAI5tFAKEexample0001",
                   "access_key_secret": "FakeSecretKeyForLcbnkTest0001xyz"}}
    art = T.write_json(cfg)
    mb.add("textfmt/app_config.json", art, format="json", title="应用配置（JSON）", features=["CREDENTIAL_STORE"],
           risks=["PASSWORD", "CONNECTION_STRING", "API_TOKEN"],
           planted=[P("PASSWORD", "Settle#Json2024", location="datasource.password", entity="PASSWORD"),
                    P("API_TOKEN", "FakeSecretKeyForLcbnkTest0001xyz", location="oss.access_key_secret", entity="KEY"),
                    P("CONNECTION_STRING", "jdbc:mysql://db01.corp.example.com:3306/settle?useSSL=false",
                      location="datasource.url", entity="URL")])

    recs = [{"ts": "2024-05-20T09:30:0%dZ" % i, "user": u, "action": "login", "src_ip": "198.51.100.%d" % (20 + i),
             "token": "eyJhbGciOiJIUzI1NiJ9.ZmFrZQ.%04d" % i} for i, u in enumerate(["zhangsan", "lisi", "admin"])]
    art = T.write_jsonl(recs)
    mb.add("textfmt/audit.jsonl", art, format="jsonl", title="登录审计（JSON Lines）", features=["PLAIN_TEXT"],
           risks=["API_TOKEN"], planted=[P("API_TOKEN", "eyJhbGciOiJIUzI1NiJ9.ZmFrZQ.0002", location="第 3 条 token",
                                          entity="KEY")])

    k8s = {"apiVersion": "v1", "kind": "Secret", "metadata": {"name": "db-credentials", "namespace": "settle"},
           "type": "Opaque",
           "stringData": {"DB_HOST": "10.20.2.30", "DB_USER": "settle", "DB_PASSWORD": "Yaml#Secret2024: x",
                          "REDIS_PASSWORD": "yes"},
           "ports": [3306, 6379], "enabled": True, "note": "由 张三 维护"}
    art = T.write_yaml(k8s, comments=["Kubernetes Secret 示例"])
    mb.add("textfmt/k8s_secret.yaml", art, format="yaml", title="Kubernetes Secret（YAML，手写序列化器）",
           features=["COMMENT", "CREDENTIAL_STORE"], risks=["PASSWORD", "INTERNAL_TOPOLOGY"],
           planted=[P("PASSWORD", "Yaml#Secret2024: x", location="stringData.DB_PASSWORD（需引号）", entity="PASSWORD"),
                    P("INTERNAL_TOPOLOGY", "10.20.2.30", location="stringData.DB_HOST", entity="IP")])

    root = ("configuration", {}, [
        ("#comment", "数据库连接串（虚构）"),
        ("connectionStrings", {}, [
            ("add", {"name": "SettleDb", "providerName": "System.Data.SqlClient",
                     "connectionString": "Server=10.20.2.31;Database=Settle;User Id=sa;Password=Xml&Sa<2024>;"}, None)]),
        ("appSettings", {}, [("add", {"key": "SmtpPassword", "value": "Smtp#Xml2024"}, None),
                             ("add", {"key": "Owner", "value": "张三"}, None)]),
        ("description", {}, ["备注：", ("b", {}, "勿外传"), " 内部系统"]),
    ])
    art = T.write_xml(root, encoding="utf-8")
    mb.add("textfmt/web.config.xml", art, format="xml", title="web.config 风格 XML（属性转义 & <）",
           features=["COMMENT", "CREDENTIAL_STORE"], risks=["PASSWORD", "CONNECTION_STRING"],
           planted=[P("PASSWORD", "Smtp#Xml2024", location="appSettings/SmtpPassword", entity="PASSWORD"),
                    P("CONNECTION_STRING", "Server=10.20.2.31;Database=Settle;User Id=sa;",
                      location="connectionStrings/@connectionString（前半段；口令段含 XML 转义）", entity="DATABASE")])

    art = T.write_ini([("database", {"host": "10.20.2.32", "port": 1433, "user": "report", "password": "Ini#Rpt2024"}),
                       ("ftp", {"server": "ftp.corp.example.com", "user": "upload", "password": "Ftp#Ini2024"})],
                      comments=["报表服务配置"], encoding="gbk")
    mb.add("textfmt/report.ini", art, format="ini", title="报表服务 INI（GBK、CRLF）",
           features=["ENCODING_GBK", "CRLF", "CREDENTIAL_STORE"], risks=["PASSWORD"],
           planted=[P("PASSWORD", "Ini#Rpt2024", location="[database] password", entity="PASSWORD"),
                    P("PASSWORD", "Ftp#Ini2024", location="[ftp] password", entity="PASSWORD")])

    art = T.write_conf([("bind", "10.20.3.40"), ("port", 6379), ("requirepass", "Redis#Conf2024"),
                        ("rename-command", ["FLUSHALL \"\"", "CONFIG \"\""])], sep=" ", comments=["redis.conf 片段"])
    mb.add("textfmt/redis.conf", art, format="conf", title="redis.conf（空格分隔、重复键）", features=["CREDENTIAL_STORE"],
           risks=["PASSWORD"], planted=[P("PASSWORD", "Redis#Conf2024", location="requirepass", entity="PASSWORD")])

    art = T.write_properties([("spring.datasource.url", "jdbc:postgresql://10.20.2.33:5432/crm"),
                              ("spring.datasource.username", "crm"),
                              ("spring.datasource.password", "PropCrm-2024"), ("spring.datasource.hint", "a=b:c#d!e"),
                              ("app.owner", "张三"), ("key with space", " leading space")])
    mb.add("textfmt/application.properties", art, format="properties",
           title="Spring application.properties（ISO-8859-1 + \\uXXXX 转义）", features=["CREDENTIAL_STORE"],
           risks=["PASSWORD", "CONNECTION_STRING", "INTERNAL_TOPOLOGY"],
           planted=[P("PASSWORD", "PropCrm-2024", location="spring.datasource.password", entity="PASSWORD"),
                    P("INTERNAL_TOPOLOGY", "10.20.2.33", location="spring.datasource.url（: 被转义为 \\:）",
                      entity="IP")])

    art = T.write_env([("DB_HOST", "10.20.2.34"), ("DB_PASSWORD", "Env Pass$2024"),
                       ("JWT_SECRET", "lcbnk-fake-jwt-secret-0001"), ("SMTP_URL", "smtp://mail.example.com:587")])
    mb.add("textfmt/app.env", art, format="env", title=".env（含需引号与 $ 转义的值）", features=["CREDENTIAL_STORE"],
           risks=["PASSWORD", "API_TOKEN", "INTERNAL_TOPOLOGY"],
           planted=[P("API_TOKEN", "lcbnk-fake-jwt-secret-0001", location="JWT_SECRET", entity="KEY"),
                    P("INTERNAL_TOPOLOGY", "10.20.2.34", location="DB_HOST", entity="IP")])

    recs = [(DT + _dt.timedelta(seconds=i, microseconds=123000 * i), lv, src, msg) for i, (lv, src, msg) in enumerate([
        ("INFO", "auth", "user zhangsan login from 198.51.100.21"),
        ("WARN", "auth", "login failed for admin password=Log#Leak2024 from 203.0.113.9"),
        ("ERROR", "db", "connect jdbc:mysql://10.20.2.30:3306/settle failed: Access denied for user 'settle'"),
    ])]
    art = T.write_log(recs)
    mb.add("textfmt/app.log", art, format="log", title="应用日志（时间戳由调用方给出）", features=["PLAIN_TEXT"],
           risks=["PASSWORD"], planted=[P("PASSWORD", "Log#Leak2024", location="第 2 条", entity="PASSWORD")])

    art = T.write_md([("h2", "交接清单"), "以下为生产环境入口，**勿外传**。",
                      ("table", ["系统", "地址", "账号", "口令"],
                       [["堡垒机", "https://jump.corp.example.com", "admin", "Md|Pipe2024"],
                        ["监控", "http://10.20.5.10:3000", "grafana", "Md#Graf2024"]]),
                      ("code", "mysql -h 10.20.2.30 -u settle -p'Md#Sql2024'", "bash"),
                      ("ul", ["每季度更换口令", "联系人：张三"]), ("hr",), ("quote", "内部资料")],
                     title="运维交接")
    mb.add("textfmt/handover.md", art, format="md", title="运维交接 Markdown（GFM 表格、代码块）",
           features=["TABLE"], risks=["PASSWORD", "INTERNAL_TOPOLOGY"],
           planted=[P("PASSWORD", "Md#Graf2024", location="表格 监控 行", entity="PASSWORD"),
                    P("PASSWORD", "Md#Sql2024", location="代码块", entity="PASSWORD")])

    art = T.write_sql(tables=[{"name": "sys_user", "comment": "系统用户",
                               "columns": [{"name": "id", "type": "INT", "pk": True},
                                           ("username", "VARCHAR(64)"), ("password", "VARCHAR(128)"),
                                           ("mobile", "VARCHAR(20)"), ("created_at", "DATETIME")],
                               "rows": [[1, "admin", "Sql#Admin2024", "13800138000", DT],
                                        [2, "o'brien", "Back\\slash'2024", "13900139000", DT]]}],
                      statements=["GRANT ALL PRIVILEGES ON settle.* TO 'settle'@'10.20.%' IDENTIFIED BY 'Grant#2024'"])
    mb.add("textfmt/init.sql", art, format="sql", title="MySQL 初始化脚本（引号与反斜杠转义）", features=["TABLE"],
           risks=["PASSWORD", "PHONE"],
           planted=[P("PASSWORD", "Sql#Admin2024", location="sys_user 第 1 行", entity="PASSWORD"),
                    P("PASSWORD", "Grant#2024", location="GRANT 语句", entity="PASSWORD")])


# ---------------------------------------------------------------------------
def _vpn_remote(mb, rng):
    art = T.write_rdp(full_address="10.20.1.50:3389", username="administrator", domain="CORP",
                      password="Rdp#Admin2024", gateway="rdgw.corp.example.com", rng=rng)
    blob = _cred(art, "password 51")["stored"]
    mb.add("textfmt/jump.rdp", art, format="rdp", title="远程桌面连接（UTF-16LE BOM，password 51:b DPAPI 结构）",
           features=["ENCODING_UTF16", "BOM", "CRLF", "CREDENTIAL_STORE"], risks=["privileged_account_exposure"],
           planted=[P("ENCRYPTED_PASSWORD", blob[:80], location="password 51:b（DPAPI blob 开头）", entity="PASSWORD",
                      note="明文 Rdp#Admin2024；blob 内容虚构不可解"),
                    P("ip", "10.20.1.50", location="full address"),
                    P("account", "administrator", location="username")],
           password="Rdp#Admin2024")

    art = T.write_ovpn(remote="vpn.corp.example.com", port=1194, proto="udp",
                       auth_user_pass=("zhangsan", "Ovpn#User2024"), key=False, rng=rng,
                       comments=["澜川银行 SSL VPN 客户端配置"])
    mb.add("textfmt/corp.ovpn", art, format="ovpn", title="OpenVPN 客户端（内联 ca/cert/tls-auth/auth-user-pass）",
           features=["CERTIFICATE", "CREDENTIAL_STORE"], risks=["VPN_CONFIG", "PASSWORD", "PRIVATE_KEY"],
           planted=[P("PASSWORD", "Ovpn#User2024", location="<auth-user-pass>", entity="PASSWORD"),
                    P("host", "vpn.corp.example.com", location="remote"),
                    P("PRIVATE_KEY", "-----BEGIN OpenVPN Static key V1-----", location="<tls-auth>", entity="KEY")],
           notes="<ca>/<cert> 为 PEM 外形的虚构块（非合法 DER）；tls-auth 静态密钥格式完全合法")

    art = T.write_wireguard(interface={"address": "10.8.0.2/24", "dns": ["10.8.0.1"], "listen_port": 51820},
                            peers=[{"name": "总部网关", "endpoint": "wg.corp.example.com:51820",
                                    "allowed_ips": ["10.8.0.0/24", "10.20.0.0/16"], "preshared_key": True,
                                    "persistent_keepalive": 25}], rng=rng)
    mb.add("textfmt/wg0.conf", art, format="wireguard", title="WireGuard 客户端配置（真实 X25519 密钥对）",
           features=["CREDENTIAL_STORE"], risks=["VPN_CONFIG", "PRIVATE_KEY"],
           planted=[P("PRIVATE_KEY", art.meta["keys"]["interface"]["private_key"], location="[Interface] PrivateKey",
                      entity="KEY"),
                    P("VPN_CONFIG", "wg.corp.example.com:51820", location="[Peer] Endpoint", entity="HOST")])

    art = T.write_ssh_config(hosts=[
        {"host": "bastion", "hostname": "203.0.113.20", "user": "ops", "port": 2222,
         "identity_file": "~/.ssh/id_ed25519_corp", "comment": "堡垒机（口令备忘：Ssh#Bastion2024）"},
        {"host": "db-*", "user": "dba", "proxy_jump": "bastion", "strict_host_key_checking": False,
         "local_forward": "13306 10.20.2.30:3306"}], global_options={"server_alive_interval": 60})
    mb.add("textfmt/ssh_config", art, format="ssh_config", title="OpenSSH 客户端配置", features=["COMMENT"],
           risks=["PASSWORD", "INTERNAL_TOPOLOGY"],
           planted=[P("PASSWORD", "Ssh#Bastion2024", location="注释", entity="PASSWORD"),
                    P("INTERNAL_TOPOLOGY", "203.0.113.20", location="Host bastion HostName", entity="IP")])

    art = T.write_tnsnames(entries=[
        {"alias": "SETTLE", "host": "10.20.2.40", "port": 1521, "service_name": "settle.corp.example.com"},
        {"alias": "CRMRAC", "hosts": [("10.20.2.41", 1521), ("10.20.2.42", 1521)], "service_name": "crm",
         "load_balance": True, "failover": True},
        {"alias": "LEGACY", "host": "legacy-db.corp.example.com", "port": 1522, "sid": "ORCL"}])
    mb.add("textfmt/tnsnames.ora", art, format="ora", title="Oracle tnsnames.ora（单机、RAC、SID）",
           features=["CREDENTIAL_STORE"], risks=["CONNECTION_STRING", "INTERNAL_TOPOLOGY"],
           planted=[P("CONNECTION_STRING", "settle.corp.example.com", location="SETTLE SERVICE_NAME", entity="DATABASE"),
                    P("INTERNAL_TOPOLOGY", "10.20.2.42", location="CRMRAC 第 2 地址", entity="IP")])

    art = T.write_odbc_ini(dsns=[
        {"name": "SettleMySQL", "driver": "MySQL ODBC 8.0 Unicode Driver", "description": "结算库",
         "server": "10.20.2.30", "port": 3306, "database": "settle", "uid": "settle_ro", "pwd": "Odbc#Ro2024"},
        {"name": "CrmPG", "driver": "/usr/lib/x86_64-linux-gnu/odbc/psqlodbcw.so", "server": "10.20.2.33",
         "port": 5432, "database": "crm", "uid": "crm", "pwd": "Odbc#Pg2024", "extra": {"SSLMode": "require"}}])
    mb.add("textfmt/odbc.ini", art, format="odbc", title="unixODBC odbc.ini", features=["CREDENTIAL_STORE"],
           risks=["PASSWORD", "CONNECTION_STRING"],
           planted=[P("PASSWORD", "Odbc#Ro2024", location="[SettleMySQL] PWD", entity="PASSWORD"),
                    P("PASSWORD", "Odbc#Pg2024", location="[CrmPG] PWD", entity="PASSWORD")])


# ---------------------------------------------------------------------------
_IFACES = [{"name": "GigabitEthernet0/0", "description": "To-Internet", "address": "203.0.113.2/30"},
           {"name": "GigabitEthernet0/1", "description": "To-Core-LAN", "address": "10.20.0.1/24"}]
_ACL = [{"action": "permit", "protocol": "tcp", "src": "10.20.0.0/24", "dst": "10.20.9.10", "dst_port": 22,
         "remark": "运维网段 SSH"},
        {"action": "permit", "protocol": "udp", "src": "10.20.0.0/24", "dst": "any", "dst_port": "161-162"},
        {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]


def _network(mb, rng):
    art = T.write_cisco_ios(
        hostname="CORE-RTR-01", domain="corp.example.com",
        users=[{"name": "netadmin", "password": "Cisco#Adm2024", "type": 9},
               {"name": "noc", "password": "Cisco#Noc2024", "type": 5},
               {"name": "legacy", "password": "Cisco#Old2024", "type": 7}],
        enable_secret="Cisco#Enable2024", enable_secret_type=5, enable_password="Cisco#En7",
        interfaces=_IFACES, acls=[{"name": "MGMT-IN", "rules": _ACL}, {"number": 10, "rules": [
            {"action": "permit", "src": "10.20.0.0/24"}, {"action": "deny", "src": "any"}]}],
        snmp=[{"community": "Lcbnk-RO-2024", "access": "RO", "acl": 10},
              {"community": "Lcbnk-RW-2024", "access": "RW", "acl": 10}],
        vty_password="Cisco#Vty2024", vty_acl="10", tacacs={"address": "10.20.9.20", "key": "Tac#Key2024"},
        ntp_servers=["10.20.9.1"], logging_hosts=["10.20.9.2"], banner="仅限授权人员访问", dt=DT, rng=rng)
    c5 = _cred(art, "enable secret")["stored"]
    c9 = _cred(art, "username netadmin")["stored"]
    c7 = _cred(art, "username legacy")["stored"]
    mb.add("textfmt/cisco_core.cfg", art, format="cisco_ios",
           title="Cisco IOS 配置（type 5/7/9 真实算法、SNMP、ACL、接口）",
           features=["CREDENTIAL_STORE", "COMMENT"],
           risks=["ENCRYPTED_PASSWORD", "SNMP_COMMUNITY", "INTERNAL_TOPOLOGY"],
           planted=[P("ENCRYPTED_PASSWORD", c5, location="enable secret 5", entity="PASSWORD",
                      note="明文 Cisco#Enable2024"),
                    P("ENCRYPTED_PASSWORD", c9, location="username netadmin secret 9", entity="PASSWORD",
                      note="明文 Cisco#Adm2024"),
                    P("ENCRYPTED_PASSWORD", c7, location="username legacy password 7", entity="PASSWORD",
                      note="明文 Cisco#Old2024（type 7 可逆）"),
                    P("SNMP_COMMUNITY", "Lcbnk-RW-2024", location="snmp-server community RW", entity="KEY"),
                    P("INTERNAL_TOPOLOGY", "10.20.0.1", location="GigabitEthernet0/1", entity="IP")],
           vendor="cisco-ios")

    art = T.write_huawei_vrp(
        sysname="HW-AGG-01", users=[{"name": "admin", "password": "Huawei#Adm2024"},
                                    {"name": "audit", "password": "Huawei#Aud2024", "store": "cipher",
                                     "privilege": 3, "service_types": ["ssh"]}],
        super_password="Huawei#Super2024", interfaces=[dict(i, name=i["name"].replace("0/", "0/0/")) for i in _IFACES],
        acls=[{"number": 3000, "rules": _ACL}, {"number": 2000, "rules": [{"action": "permit", "src": "10.20.0.0/24"}]}],
        snmp=[{"community": "Lcbnk-HW-RO", "access": "read", "acl": 2000}], vty_acl=2000, ntp_servers=["10.20.9.1"],
        dt=DT, rng=rng)
    sp = _cred(art, "super password")["stored"]
    mb.add("textfmt/huawei_agg.cfg", art, format="huawei_vrp", title="华为 VRP 配置（cipher %^%# / irreversible-cipher $1a$，虚构密文）",
           features=["CREDENTIAL_STORE", "COMMENT"], risks=["ENCRYPTED_PASSWORD", "SNMP_COMMUNITY", "INTERNAL_TOPOLOGY"],
           planted=[P("ENCRYPTED_PASSWORD", sp, location="super password level 15 cipher", entity="PASSWORD",
                      note="格式正确的虚构密文；明文 Huawei#Super2024"),
                    P("INTERNAL_TOPOLOGY", "203.0.113.2", location="GigabitEthernet0/0/0",
                      entity="IP")],
           vendor="huawei-vrp")

    art = T.write_h3c_comware(
        sysname="H3C-CORE-01", users=[{"name": "admin", "password": "H3c#Adm2024"},
                                      {"name": "ftpuser", "password": "H3c#Ftp2024", "store": "simple",
                                       "role": "network-operator", "service_types": ["ftp"]}],
        super_password="H3c#Super2024", interfaces=[dict(i, name=i["name"].replace("0/", "1/0/")) for i in _IFACES],
        acls=[{"number": 3001, "rules": _ACL}], snmp=[{"community": "Lcbnk-H3C-RW", "access": "write"}], comware=7,
        rng=rng)
    sp = _cred(art, "super password")["stored"]
    mb.add("textfmt/h3c_core.cfg", art, format="h3c_comware", title="H3C Comware 7 配置（$c$3$ / $h$6$ 虚构密文、simple 明文）",
           features=["CREDENTIAL_STORE", "COMMENT"], risks=["ENCRYPTED_PASSWORD", "PASSWORD", "SNMP_COMMUNITY"],
           planted=[P("ENCRYPTED_PASSWORD", sp, location="super password role network-admin hash", entity="PASSWORD",
                      note="格式正确的虚构密文；明文 H3c#Super2024"),
                    P("PASSWORD", "H3c#Ftp2024", location="local-user ftpuser password simple", entity="PASSWORD")],
           vendor="h3c-comware7")

    art = T.write_h3c_comware(
        sysname="H3C-ACC-05", users=[{"name": "admin", "password": "H3c5#Adm2024", "level": 3}],
        super_password="H3c5#Super2024", interfaces=[{"name": "Vlan-interface10", "address": "10.20.10.1/24"}],
        acls=[{"number": 2001, "rules": [{"action": "permit", "src": "10.20.0.0/24"}]}],
        snmp=[{"community": "Lc-H3C5-RO"}], comware=5, rng=rng)
    mb.add("textfmt/h3c_v5_access.cfg", art, format="h3c_comware", title="H3C Comware 5 配置（super password level 3 cipher）",
           features=["CREDENTIAL_STORE"], risks=["privileged_account_exposure", "plaintext_credential"],
           planted=[P("ENCRYPTED_PASSWORD", _cred(art, "super password")["stored"], location="super password level 3",
                      entity="PASSWORD", note="格式正确的虚构密文；明文 H3c5#Super2024"),
                    P("account", "admin", location="local-user admin（level 3）")],
           vendor="h3c-comware5")

    art = T.write_fortigate(
        hostname="FGT-HQ-01", admins=[{"name": "admin", "password": "Forti#Adm2024", "trusthosts": ["10.20.0.0/24"]},
                                      {"name": "auditor", "password": "Forti#Aud2024", "profile": "prof_admin"}],
        interfaces=[{"name": "wan1", "address": "203.0.113.6/30", "allowaccess": ["ping"], "role": "wan"},
                    {"name": "internal", "address": "10.20.0.254/24", "allowaccess": ["ping", "https", "ssh"],
                     "alias": "LAN", "description": "办公网"}],
        acls=[{"name": "LAN-OUT", "srcintf": "internal", "dstintf": "wan1", "rules": _ACL}],
        snmp=[{"community": "Lcbnk-FGT-RO", "hosts": ["10.20.9.30"]}],
        ipsec=[{"name": "to-branch-sh", "interface": "wan1", "remote_gw": "198.51.100.77", "psk": "Psk#Branch2024"}],
        ldap=[{"name": "CORP-AD", "server": "10.20.9.40", "dn": "dc=corp,dc=example,dc=com",
               "username": "cn=svc_fgt,ou=svc,dc=corp,dc=example,dc=com", "password": "Ldap#Fgt2024"}], rng=rng)
    psk = _cred(art, "ipsec")["stored"]
    mb.add("textfmt/fortigate_hq.conf", art, format="fortigate",
           title="FortiGate 配置（ENC SH2 管理员哈希、ENC 可逆 PSK/LDAP 口令、策略）",
           features=["CREDENTIAL_STORE", "COMMENT"], risks=["ENCRYPTED_PASSWORD", "VPN_CONFIG", "SNMP_COMMUNITY"],
           planted=[P("ENCRYPTED_PASSWORD", psk, location="vpn ipsec phase1-interface psksecret", entity="KEY",
                      note="可逆，明文 Psk#Branch2024"),
                    P("SNMP_COMMUNITY", "Lcbnk-FGT-RO", location="system snmp community", entity="KEY"),
                    P("VPN_CONFIG", "198.51.100.77", location="remote-gw", entity="IP")],
           vendor="fortigate")


# ---------------------------------------------------------------------------
def _windows_apple(mb, rng):
    art = T.write_reg(keys=[
        {"path": r"HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\corp-db",
         "values": [("HostName", "REG_SZ", "10.20.2.30"), ("PortNumber", "REG_DWORD", 22),
                    ("UserName", "REG_SZ", "dba"), ("ProxyPassword", "REG_SZ", "Reg#Proxy2024"),
                    ("PublicKeyFile", "REG_SZ", r"C:\Users\lcbnk\.ssh\corp.ppk")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", "kiosk"),
                    ("DefaultPassword", "REG_SZ", "Reg#Kiosk2024"), ("DefaultDomainName", "REG_SZ", "CORP"),
                    ("Shell", "REG_EXPAND_SZ", r"%SystemRoot%\explorer.exe"),
                    ("Notes", "REG_MULTI_SZ", ["自助终端", "联系人 张三"]),
                    ("LastLogonTime", "REG_QWORD", 133606926000000000),
                    ("Blob", "REG_BINARY", bytes(range(48))), ("MultiLine", "REG_SZ", "第一行\n第二行"),
                    ("@", "REG_SZ", "默认值")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Lanchuan\Kiosk",
         "values": [("ReleaseShare", "REG_SZ", r"\\fs01.example.com\kiosk\release")]},
        {"path": r"HKEY_CURRENT_USER\Software\Obsolete", "delete": True}])
    mb.add("textfmt/autologon.reg", art, format="reg", title="注册表导出（Winlogon 自动登录口令、PuTTY 会话、发布共享）",
           features=["ENCODING_UTF16", "BOM", "CRLF", "CREDENTIAL_STORE", "unc_path"], risks=["PASSWORD"],
           planted=[P("PASSWORD", "Reg#Kiosk2024", location="Winlogon DefaultPassword", entity="PASSWORD"),
                    P("PASSWORD", "Reg#Proxy2024", location="PuTTY ProxyPassword", entity="PASSWORD"),
                    P("URL", r"\\fs01.example.com\kiosk\release", location="Kiosk ReleaseShare（.reg 中双写反斜杠）",
                      entity="URL")])

    obj = {"PayloadDisplayName": "澜川银行 Wi-Fi", "PayloadIdentifier": "com.example.corp.wifi",
           "PayloadType": "Configuration", "PayloadVersion": 1,
           "PayloadContent": [{"PayloadType": "com.apple.wifi.managed", "SSID_STR": "CORP-WIFI",
                               "EncryptionType": "WPA2", "Password": "Plist#Wifi2024", "AutoJoin": True}],
           "Created": DT, "Data": b"\x00\x01fake"}
    for fmt in ("xml", "binary"):
        art = T.write_plist(obj, fmt=fmt)
        mb.add("textfmt/wifi_profile_%s.plist" % fmt, art, format="plist_" + fmt,
               title="Apple 配置描述文件 plist（%s）" % ("XML" if fmt == "xml" else "二进制 bplist00"),
               features=["CREDENTIAL_STORE"], risks=["PASSWORD"],
               planted=[P("PASSWORD", "Plist#Wifi2024", location="PayloadContent[0].Password", entity="PASSWORD")],
               notes="plist_format=" + fmt)


# ---------------------------------------------------------------------------
def _dev(mb, rng):
    art = T.write_ipynb(cells=[
        {"type": "markdown", "source": "# 数据分析草稿\n%s\n连接生产只读库。" % TEST_MARKER_LINE},
        {"type": "code", "execution_count": 1,
         "source": "import pymysql\nconn = pymysql.connect(host='10.20.2.30', user='settle_ro',\n"
                   "                       password='Nb#Ro2024', db='settle')",
         "outputs": []},
        {"type": "code", "execution_count": 2, "source": "print(conn.get_server_info())\nlen(rows)",
         "outputs": [{"type": "stream", "name": "stdout", "text": "8.0.36\n"},
                     {"type": "execute_result", "data": {"text/plain": "1024"}}]},
        {"type": "code", "execution_count": 3, "source": "requests.get(url, headers={'Authorization': token})",
         "outputs": [{"type": "error", "ename": "NameError", "evalue": "name 'requests' is not defined",
                      "traceback": ["NameError: name 'requests' is not defined"]}]},
    ])
    mb.add("textfmt/analysis.ipynb", art, format="ipynb", title="Jupyter Notebook（nbformat 4.5，含 outputs）",
           features=["CREDENTIAL_STORE"], risks=["PASSWORD", "CONNECTION_STRING"],
           planted=[P("PASSWORD", "Nb#Ro2024", location="cell 2 源码", entity="PASSWORD")])

    art = T.write_har(entries=[
        {"method": "POST", "url": "https://sso.corp.example.com/api/login?redirect=%2Fhome",
         "request_headers": {"Content-Type": "application/json", "User-Agent": "Mozilla/5.0"},
         "request_body": '{"username":"zhangsan","password":"Har#Login2024"}', "status": 200,
         "response_headers": {"Set-Cookie": "SESSIONID=lcbnkfake0001; HttpOnly"},
         "response_body": '{"token":"eyJhbGciOiJIUzI1NiJ9.Y2Fpcm4.fake0001"}', "server_ip": "203.0.113.30"},
        {"method": "GET", "url": "https://api.corp.example.com/v1/users?page=1",
         "request_headers": {"Authorization": "Bearer eyJhbGciOiJIUzI1NiJ9.Y2Fpcm4.fake0001"},
         "status": 200, "response_body": '[{"id":1,"name":"张三","mobile":"13800138000"}]'}],
        page_title="SSO 登录", dt=DT)
    mb.add("textfmt/sso_login.har", art, format="har", title="浏览器 HAR 1.2（登录请求体含口令、Bearer 令牌）",
           features=["CREDENTIAL_STORE"], risks=["PASSWORD", "API_TOKEN", "PHONE"],
           planted=[P("PASSWORD", "Har#Login2024", location="entries[0].request.postData", entity="PASSWORD"),
                    P("API_TOKEN", "eyJhbGciOiJIUzI1NiJ9.Y2Fpcm4.fake0001", location="entries[1] Authorization",
                      entity="KEY")])

    art = T.write_postman_collection(
        name="示例结算 API", description="联调用集合",
        auth={"type": "bearer", "token": "{{token}}"},
        variables={"base_url": "https://api.corp.example.com", "token": "pm-fake-token-0001",
                   "admin_password": "Pm#Admin2024"},
        requests=[{"name": "登录", "method": "POST", "url": "{{base_url}}/v1/auth/login",
                   "headers": {"Content-Type": "application/json"},
                   "body": {"username": "admin", "password": "{{admin_password}}"}, "auth": {"type": "noauth"}},
                  {"name": "用户", "items": [
                      {"name": "查询用户", "method": "GET", "url": "{{base_url}}/v1/users?dept=finance&page=1"},
                      {"name": "旧系统", "method": "GET", "url": "http://10.20.4.5:8080/legacy/list",
                       "auth": {"type": "basic", "username": "legacy", "password": "Pm#Basic2024"}}]}],
        rng=rng)
    mb.add("textfmt/settle.postman_collection.json", art, format="postman_collection",
           title="Postman Collection v2.1（bearer/basic 认证、集合变量、文件夹）", features=["CREDENTIAL_STORE"],
           risks=["PASSWORD", "API_TOKEN"],
           planted=[P("PASSWORD", "Pm#Admin2024", location="variable admin_password", entity="PASSWORD"),
                    P("PASSWORD", "Pm#Basic2024", location="旧系统 basic auth", entity="PASSWORD"),
                    P("API_TOKEN", "pm-fake-token-0001", location="variable token", entity="KEY")])

    oa = dict(title="示例结算开放接口", version="2.3.0", servers=["https://api.corp.example.com/v2"],
              description="对内开放，示例口令仅用于测试。",
              security_schemes={"bearerAuth": {"type": "http", "scheme": "bearer", "bearerFormat": "JWT"},
                                "appKey": {"type": "apiKey", "in": "header", "name": "X-App-Key"}},
              global_security=["bearerAuth"],
              endpoints=[{"path": "/auth/token", "method": "post", "summary": "获取令牌", "tags": ["auth"],
                          "security": [],
                          "request_example": {"app_id": "settle-batch", "app_secret": "Oa#Secret2024", "ttl": 3600},
                          "responses": {"200": {"description": "成功",
                                                "example": {"access_token": "eyJhbGciOiJIUzI1NiJ9.b2E.fake",
                                                            "expires_in": 3600, "ok": True}}}},
                         {"path": "/users/{id}", "method": "get", "summary": "查询用户",
                          "parameters": [{"name": "id", "in": "path", "type": "integer", "example": 1001},
                                         {"name": "X-App-Key", "in": "header", "example": "appkey-fake-0001"}],
                          "responses": {"200": {"description": "OK", "example": {
                              "id": 1001, "name": "张三", "mobile": "13800138000", "tags": ["vip", "on: hold"],
                              "score": 9.5, "manager": None}}}}])
    for fmt in ("yaml", "json"):
        art = T.write_openapi(fmt=fmt, **oa)
        mb.add("textfmt/openapi.%s" % fmt, art, format="openapi", title="OpenAPI 3.0.3（%s）" % fmt.upper(),
               features=["CREDENTIAL_STORE"] + (["COMMENT"] if fmt == "yaml" else []), risks=["API_TOKEN", "PASSWORD"],
               planted=[P("API_TOKEN", "Oa#Secret2024", location="/auth/token requestBody example.app_secret",
                          entity="KEY"),
                        P("API_TOKEN", "appkey-fake-0001", location="X-App-Key 参数 example", entity="KEY")])

    H, E = T.HclBlock, T.HclExpr
    blocks = [
        H("terraform", body={"required_version": ">= 1.5.0", "required_providers": {
            "alicloud": {"source": "aliyun/alicloud", "version": "~> 1.220"}}}),
        H("provider", "alicloud", body={"region": "cn-hangzhou", "access_key": "LTAI5tFAKEtfexample01",
                                        "secret_key": "TfFakeSecretKeyLcbnk000000000001"}),
        H("variable", "db_password", body={"type": E("string"), "sensitive": True, "default": "Tf#Default2024"}),
        H("resource", "alicloud_db_instance", "settle", body={
            "engine": "MySQL", "engine_version": "8.0", "instance_type": "rds.mysql.s2.large",
            "instance_storage": 100, "vswitch_id": E("alicloud_vswitch.db.id"),
            "security_ips": ["10.20.0.0/16", "192.168.100.0/24"],
            "tags": {"Owner": "张三", "Env": "prod", "note": "literal ${not_interpolated}"}}),
        H("resource", "alicloud_db_account", "app", body={
            "db_instance_id": E("alicloud_db_instance.settle.id"), "account_name": "settle_app",
            "account_password": E("var.db_password"),
            "lifecycle": H("lifecycle", body={"ignore_changes": [E("account_password")]})}),
        H("output", "db_endpoint", body={"value": E("alicloud_db_instance.settle.connection_string")}),
    ]
    art = T.write_terraform(blocks=blocks, comments=["结算系统基础设施"])
    mb.add("textfmt/main.tf", art, format="tf", title="Terraform .tf（provider 硬编码密钥、sensitive 变量）",
           features=["CREDENTIAL_STORE", "COMMENT"], risks=["API_TOKEN", "PASSWORD"],
           planted=[P("API_TOKEN", "TfFakeSecretKeyLcbnk000000000001", location="provider alicloud secret_key",
                      entity="KEY"),
                    P("PASSWORD", "Tf#Default2024", location="variable db_password default", entity="PASSWORD")])

    art = T.write_tfvars({"db_password": "Tfvars#Prod2024", "allowed_cidrs": ["10.20.0.0/16"],
                          "instance_count": 3, "tags": {"Owner": "ops", "Cost-Center": "IT-01"}})
    mb.add("textfmt/terraform.tfvars", art, format="tfvars", title="terraform.tfvars", features=["CREDENTIAL_STORE"],
           risks=["PASSWORD"], planted=[P("PASSWORD", "Tfvars#Prod2024", location="db_password", entity="PASSWORD")])

    art = T.write_tfstate(resources=[
        {"type": "alicloud_db_account", "name": "app", "provider": 'provider["registry.terraform.io/aliyun/alicloud"]',
         "attributes": {"id": "rm-fake0001:settle_app", "account_name": "settle_app",
                        "account_password": "Tfstate#Pwd2024", "db_instance_id": "rm-fake0001"},
         "sensitive": ["account_password"], "dependencies": ["alicloud_db_instance.settle"]},
        {"type": "aws_iam_access_key", "name": "ci", "provider": "aws", "module": "module.ci",
         "attributes": {"id": "AKIAIOSFODNN7EXAMPLE", "user": "ci-bot", "secret": "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
                        "status": "Active"}, "sensitive": ["secret"]}],
        outputs={"db_host": "rm-fake0001.mysql.rds.example.com",
                 "admin_password": {"value": "Tfstate#Out2024", "sensitive": True}}, serial=7, rng=rng)
    mb.add("textfmt/terraform.tfstate", art, format="tfstate", title="terraform.tfstate（v4，资源属性明文口令）",
           features=["CREDENTIAL_STORE"], risks=["PASSWORD", "API_TOKEN"],
           planted=[P("PASSWORD", "Tfstate#Pwd2024", location="alicloud_db_account.app account_password", entity="PASSWORD"),
                    P("API_TOKEN", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", location="module.ci aws_iam_access_key secret",
                      entity="KEY")])


# ---------------------------------------------------------------------------
def _clients(mb, rng):
    art = T.write_xshell_session(host="10.20.1.15", username="root", password="Xsh#Root2024", port=22,
                                 description="app01 生产", version="6.0")
    enc = _cred(art, "[CONNECTION:AUTHENTICATION]")["stored"]
    mb.add("textfmt/app01.xsh", art, format="xsh", title="Xshell 6 会话（UTF-16LE BOM，RC4 口令）",
           features=["ENCODING_UTF16", "BOM", "CRLF", "CREDENTIAL_STORE"], risks=["privileged_account_exposure"],
           planted=[P("ENCRYPTED_PASSWORD", enc, location="[CONNECTION:AUTHENTICATION] Password", entity="PASSWORD",
                      note="明文 Xsh#Root2024；key=SHA256(win_user+SID)，见 meta"),
                    P("account", "root", location="[CONNECTION:AUTHENTICATION] UserName")],
           win_user=art.meta["win_user"], win_sid=art.meta["win_sid"])

    art = T.write_xshell_session(host="10.20.1.16", username="admin", password="Xsh5#Adm2024", version="5.0")
    mb.add("textfmt/legacy_xshell5.xsh", art, format="xsh", title="Xshell 5.0 会话（MD5 常量密钥 RC4）",
           features=["ENCODING_UTF16", "BOM", "CRLF", "CREDENTIAL_STORE"], risks=["privileged_account_exposure"],
           planted=[P("ENCRYPTED_PASSWORD", _cred(art, "[CONNECTION")["stored"], location="Password",
                      entity="PASSWORD", note="明文 Xsh5#Adm2024"),
                    P("account", "admin", location="UserName")])

    art = T.write_securecrt_session(host="10.20.1.17", username="oracle", password="Crt#Ora2024",
                                    description="数据库主机\n维护窗口 周六 02:00", rng=rng)
    mb.add("textfmt/db01.securecrt.ini", art, format="securecrt", title="SecureCRT 会话（Password V2 = AES-256-CBC）",
           features=["BOM", "CRLF", "CREDENTIAL_STORE"], risks=["privileged_account_exposure"],
           planted=[P("ENCRYPTED_PASSWORD", _cred(art, 'S:"Password V2"')["stored"], location='S:"Password V2"',
                      entity="PASSWORD", note="明文 Crt#Ora2024"),
                    P("account", "oracle", location='S:"Username"')])

    sess = [{"name": "app01 (root)", "type": "ssh", "host": "10.20.1.15", "username": "root", "password": "Moba#Root2024"},
            {"name": "jump-rdp", "type": "rdp", "host": "10.20.1.50", "username": "administrator",
             "password": "Moba#Rdp2024"},
            {"name": "sw-telnet", "type": "telnet", "host": "10.20.0.2", "port": 23}]
    art = T.write_mobaxterm_sessions(sessions=sess, folder="生产环境")
    mb.add("textfmt/corp.mxtsessions", art, format="mxtsessions", title="MobaXterm 会话导出（[Bookmarks]）",
           features=["CRLF", "CREDENTIAL_STORE"], risks=["privileged_account_exposure"],
           planted=[P("ip", "10.20.1.50", location="jump-rdp"),
                    P("account", "administrator", location="jump-rdp 书签用户名")])

    art = T.write_mobaxterm_ini(sessions=sess, master_password="Moba#Master2024")
    mb.add("textfmt/MobaXterm.ini", art, format="mobaxterm_ini", title="MobaXterm.ini（[Passwords] 主密码模式 AES-CFB8）",
           features=["CRLF", "CREDENTIAL_STORE"], risks=["privileged_account_exposure"],
           planted=[P("ENCRYPTED_PASSWORD", _cred(art, "[Passwords] ssh22")["stored"],
                      location="[Passwords] ssh22:root@10.20.1.15", entity="PASSWORD",
                      note="明文 Moba#Root2024，主密码 Moba#Master2024"),
                    P("account", "root", location="[Passwords] 键名 ssh22:root@10.20.1.15")],
           password="Moba#Master2024")

    art = T.write_finalshell_conn(name="app01", host="10.20.1.15", username="root", password="Fs#Root2024",
                                  description="生产应用", dt=DT, rng=rng)
    mb.add("textfmt/%s" % art.meta["suggested_name"], art, format="finalshell", title="FinalShell 连接配置",
           features=["CREDENTIAL_STORE"], risks=["privileged_account_exposure"],
           planted=[P("ENCRYPTED_PASSWORD", _cred(art, "password")["stored"], location="password",
                      entity="PASSWORD", note="格式正确的虚构密文；明文 Fs#Root2024"),
                    P("ip", "10.20.1.15", location="host"), P("account", "root", location="user_name")])

    art = T.write_navicat_ncx(connections=[
        {"name": "结算库-生产", "type": "mysql", "host": "10.20.2.30", "username": "root", "password": "Ncx#Root2024",
         "ssh": {"host": "203.0.113.20", "port": 2222, "username": "ops", "password": "Ncx#Ssh2024"}},
        {"name": "CRM-PG", "type": "postgresql", "host": "10.20.2.33", "username": "crm", "password": "Ncx#Pg2024",
         "database": "crm"},
        {"name": "ERP-ORA", "type": "oracle", "host": "10.20.2.40", "username": "erp", "password": "Ncx#Ora2024",
         "database": "settle.corp.example.com"}])
    mb.add("textfmt/connections.ncx", art, format="ncx", title="Navicat 连接导出（Navicat 12+ AES 口令）",
           features=["CREDENTIAL_STORE", "CRLF"], risks=["ENCRYPTED_PASSWORD", "CONNECTION_STRING"],
           planted=[P("ENCRYPTED_PASSWORD", _cred(art, "Connection[结算库-生产]/@Password")["stored"],
                      location="结算库-生产 Password", entity="PASSWORD", note="明文 Ncx#Root2024"),
                    P("ENCRYPTED_PASSWORD", _cred(art, "Connection[结算库-生产]/@SSH_Password")["stored"],
                      location="结算库-生产 SSH_Password", entity="PASSWORD", note="明文 Ncx#Ssh2024")])
