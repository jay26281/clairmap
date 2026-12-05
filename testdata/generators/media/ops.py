"""运维类文件（泱声传媒）：网络设备配置、运维连接、远程工具会话、密钥证书、开发工具导出、注册表、口令库、本地库、网页。

口令在文件里以各工具自己的方式保存（哈希、可逆编码、加密串），埋设值取工具返回的
meta["credentials"][i]["stored"]，与文件内容逐字一致。
"""
from __future__ import annotations

import datetime as _dt

from fmtkit import crypto, ids, kdbx as K, mail as M, sqlitefmt
from fmtkit import images as I
from fmtkit import opsfmt as O
from fmtkit import textfmt as T

from ._util import MARK, P, dt, push_url

P12_PATH = "证书/live/push-live.p12"
P12_PW = "PushP12#2026"
PFX_PATH = "证书/cms/cms-iis.pfx"
PFX_PW = "CmsPfx#2025"
JKS_PATH = "证书/mam/mam-keystore.jks"
JKS_PW = "changeit"
KDBX_PATH = "技术中心/运维口令库/技术中心运维口令库.kdbx"
KDBX_PW = "YsKeePass#2026m"

BEGIN_RSA = "-----BEGIN RSA PRIVATE KEY-----"
BEGIN_OSSH = "-----BEGIN OPENSSH PRIVATE KEY-----"
BEGIN_OVPN = "-----BEGIN OpenVPN Static key V1-----"


def _stored(art, prefix):
    for cr in art.meta.get("credentials", []):
        if cr["field"].startswith(prefix):
            return cr["stored"]
    raise KeyError(prefix)


def _cred_plants(art, where_prefix=""):
    out = []
    for cr in art.meta.get("credentials", []):
        where = (where_prefix + cr["field"]).strip()
        if cr["stored"] == cr["plaintext"]:
            out.append(P("credential", cr["stored"], where))
        else:
            out.append(P("password_hash", cr["stored"], where, "明文 %s（%s）" % (cr["plaintext"], cr["algorithm"])))
        if cr.get("account") and cr["account"] not in ("enable", "super"):
            out.append(P("account", cr["account"], where))
    seen, uniq = set(), []
    for p in out:
        k = (p["type"], p["value"])
        if k not in seen:
            seen.add(k)
            uniq.append(p)
    return uniq


def build(c, ctx):
    _netdev(c, ctx)
    _opsconn(c, ctx)
    _remote(c, ctx)
    _keys(c, ctx)
    _devtools(c, ctx)
    _misc(c, ctx)


# ============================================================================ 网络设备
def _netdev(c, ctx):
    S, PW, DV = ctx.SYS, ctx.PW, ctx.DEVICES
    acl = [{"action": "permit", "protocol": "tcp", "src": "10.91.1.20/32", "dst": "any", "dst_port": 22,
            "remark": "仅运维堡垒机"},
           {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]

    # ---- Cisco 风格：传输网 IPTV 组播出口路由器
    rel = "网络设备/传输网/YS-TRANS-RTR01_running-config.cfg"
    tr = DV["trans_rtr"]
    art = O.write_cisco_ios(
        hostname=tr["name"], domain="trans.yangsheng-media.example",
        users=[{"name": "netops", "password": PW["net"], "type": 5},
               {"name": "xingheng_ws", "password": "Xh#Maint2024", "type": 7}],
        enable_secret="Trans#En2023", enable_secret_type=9,
        interfaces=[{"name": "GigabitEthernet0/0", "description": "TO-YZCABLE-IPTV", "address": tr["wan"] + "/29"},
                    {"name": "GigabitEthernet0/1", "description": "TO-IPTV-HEADEND", "address": tr["ip"] + "/24"}],
        acls=[{"name": "VTY-IN", "rules": acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "RO"}],
        vty_password="Vty#Trans2023", vty_acl="VTY-IN",
        tacacs={"address": "10.91.1.25", "key": "Tac#Ys2023"},
        ntp_servers=["10.91.1.10"], logging_hosts=["10.91.1.60"],
        banner="YS-TRANS-RTR01 / 泱州有线 IPTV 对接出口 / 改配置先在传输部工单登记", dt=dt(9, 15, 14, 20), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:cisco"],
          scenario="9 月 30 日夜里组播出口切到泱州有线备用链路前，传输部包建国执行 show running-config 存档的配置，星衡驻场账号是可逆的 type 7，SNMP 只读团体名仍为 public",
          planted=_cred_plants(art) + [P("host", tr["name"], "hostname"), P("ip", tr["wan"], "Gi0/0 地址"),
                                       P("ip", tr["ip"], "Gi0/1 地址"), P("ip", "10.91.1.20", "VTY ACL")],
          risks=["privileged_account_exposure", "default_or_weak_password", "plaintext_credential"])

    # ---- 华为风格：核心交换机
    rel = "网络设备/核心交换/YS-CORE-SW01_display-current.cfg"
    core = DV["core"]
    art = O.write_huawei_vrp(
        sysname=core["name"],
        users=[{"name": "netadmin", "password": PW["net"], "store": "irreversible-cipher", "privilege": 15,
                "service_types": ["ssh", "terminal"]},
               {"name": "audit_ro", "password": "Aud#YsCore24", "store": "cipher", "privilege": 1,
                "service_types": ["ssh"]}],
        super_password="Core#YsSup21",
        interfaces=[{"name": "Vlanif1", "description": "CORE-SVC", "address": "10.91.1.1/24"},
                    {"name": "Vlanif20", "description": "APP-ZONE", "address": "10.91.20.1/24"},
                    {"name": "Vlanif30", "description": "NLE-NET", "address": "10.91.30.1/24"},
                    {"name": "Vlanif40", "description": "IPTV-HEADEND", "address": "10.91.40.1/24"}],
        acls=[{"number": 3000, "rules": acl}],
        snmp=[{"community": PW["snmp_rw"], "access": "write", "acl": 2000}],
        vty_acl=3000, ntp_servers=["10.91.1.10"], dt=dt(8, 26, 10, 5), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:huawei"],
          scenario="非编网和 IPTV 头端网关都挂在核心交换机上，柏青 8 月 26 日给季度检查取证时整段复制的 display current-configuration，SNMP 写团体名只靠 ACL 2000 限制",
          planted=_cred_plants(art) + [P("host", core["name"], "sysname"), P("ip", "10.91.30.1", "Vlanif30 地址"),
                                       P("ip", "10.91.1.10", "NTP 服务器")],
          risks=["privileged_account_exposure"])

    # ---- H3C 风格：播出网交换机（simple 明文）
    rel = "网络设备/播出网/YS-PLAY-SW01.cfg"
    ps = DV["play_sw"]
    art = O.write_h3c_comware(
        sysname=ps["name"],
        users=[{"name": "admin", "password": "Play#Sw2019"},
               {"name": "netops", "password": PW["net"], "store": "simple", "role": "network-admin",
                "service_types": ["ssh", "terminal"]}],
        super_password="H3cSup#Ys2019",
        interfaces=[{"name": "Vlan-interface10", "address": ps["ip"] + "/24"},
                    {"name": "Vlan-interface11", "address": "10.91.11.1/24"}],
        acls=[{"number": 3001, "rules": acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "read"}, {"community": PW["snmp_rw"], "access": "write"}],
        comware=7, rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:h3c"],
          scenario="播出网 Vlan11 监看口丢包，凌波广电工程师 6 月替换播控服务器前把交换机配置拷给技术中心分析，local-user netops 一行是 simple 方式的明文口令",
          planted=_cred_plants(art) + [P("host", ps["name"], "sysname"), P("ip", ps["ip"], "Vlan10 地址"),
                                       P("ip", "10.91.11.1", "Vlan11 地址")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # ---- FortiGate 风格：互联网边界防火墙
    rel = "网络设备/互联网边界/YS-FW-EDGE01_full-config.conf"
    fw = DV["fw_edge"]
    art = O.write_fortigate(
        hostname=fw["name"],
        admins=[{"name": "admin", "password": "FwEdge#Ys2024", "trusthosts": ["10.91.1.20/32"]},
                {"name": "yunzhan_support", "password": "Yunzhan@2024", "profile": "prof_admin",
                 "trusthosts": ["10.91.200.0/24"]}],
        interfaces=[{"name": "wan1", "address": fw["wan"] + "/28", "allowaccess": ["ping"], "role": "wan",
                     "description": "互联网出口"},
                    {"name": "internal", "address": fw["ip"] + "/24", "allowaccess": ["ping", "https", "ssh"],
                     "alias": "YS-CORE", "description": "核心服务区"}],
        acls=[{"name": "LAN-OUT", "srcintf": "internal", "dstintf": "wan1", "rules": acl}],
        snmp=[{"community": "Ys-FW-ro2024", "hosts": ["10.91.1.60"]}],
        ipsec=[{"name": "TO-YUNZHAN-CDN", "interface": "wan1", "remote_gw": "198.51.100.120", "psk": "Yz#Ipsec2025"}],
        ldap=[{"name": "YANGSHENG-AD", "server": S["dc"]["ip"], "dn": "dc=corp,dc=yangsheng-media,dc=example",
               "username": "CN=svc_fwldap,OU=Service,DC=corp,DC=yangsheng-media,DC=example", "password": "FwLdap#Ys2024"}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:fortigate"],
          scenario="8 月为云栈视讯回源专线开通 TO-YUNZHAN-CDN 隧道后，柏青导出的 FortiOS 整机备份，phase1 的 psk 和给 SSL VPN 认证用的 svc_fwldap 绑定账号都在文件里",
          planted=_cred_plants(art) + [P("host", fw["name"], "hostname"), P("ip", fw["wan"], "wan1 地址"),
                                       P("ip", "198.51.100.120", "IPsec remote-gw"), P("ip", S["dc"]["ip"], "LDAP 服务器"),
                                       P("organization", "YUNZHAN", "IPsec 隧道名")],
          risks=["privileged_account_exposure", "plaintext_credential"])


# ============================================================================ 运维连接
def _opsconn(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "远程运维/RDP/播控主服务器.rdp"
    art = O.write_rdp(full_address="%s:3389" % S["play"]["ip"], username=S["play"]["admin"], domain="YS-PLAY-SRV01",
                      password=PW["play"], gateway="rdgw." + D, description="播控主服务器（凌波播控 6.2）", rng=c.rng(rel))
    blob = _stored(art, "password 51")
    c.add(rel, art, fmt="rdp", features=["non_utf8_encoding"],
          scenario="卜振华国庆在家备班时用的播控主服务器 .rdp 快捷方式，从办公电脑拷到 U 盘带回家，勾了“记住凭据”，走 rdgw 网关进播出网",
          planted=[P("password_hash", blob[:96], "password 51:b（DPAPI blob 开头）", "明文 %s（DPAPI 可逆保护，非哈希）" % PW["play"]),
                   P("ip", S["play"]["ip"], "full address"), P("account", S["play"]["admin"], "username"),
                   P("host", "rdgw." + D, "gatewayhostname")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/VPN/泱声传媒厂家远程维护.ovpn"
    # 内嵌真实证书链：CA 与 _keys 用同一个种子重新生成（确定性一致），客户端证书由内部根 CA 签发
    from fmtkit.opsfmt import openvpn_static_key
    r_ca = c.rng("证书/ca/泱声传媒内部根CA.crt")
    ca_cn = "Yangsheng Media Internal Root CA"
    ca2 = crypto.ca_certificate(r_ca, subject=crypto.make_name(ca_cn, o=ctx.ORG["en"], ou="Technology Center",
                                                               email="pki-admin@" + D),
                                not_before=_dt.datetime(2025, 3, 5, 10, 0, 0), days=1825)
    r_cli = c.rng(rel + "#client")
    cli_key = crypto.gen_rsa_key(r_cli, 2048)
    cli_cert = crypto.certificate(subject={"CN": "lingbo-wqm", "O": "Lingbo Broadcast Systems Co., Ltd.",
                                           "emailAddress": "wu.qiming@lingbo-bcs.example"},
                                  key=cli_key, issuer=ca2, not_before=dt(6, 10, 9), days=90, rng=r_cli)
    ca_pem = "\n".join(ln for ln in ca2.data.decode("utf-8").split("\n") if not ln.startswith("#"))
    cert_pem = "\n".join(ln for ln in cli_cert.data.decode("utf-8").split("\n") if not ln.startswith("#"))
    key_pem = crypto.private_key(cli_key, format="pkcs8").data.decode("utf-8")
    key_pem = "\n".join(ln for ln in key_pem.split("\n") if not ln.startswith("#"))
    r_ov = c.rng(rel)
    tls_body = openvpn_static_key(r_ov)
    art = O.write_ovpn(remote=ctx.DEVICES["vpn"]["host"], port=1194, proto="udp",
                       ca=ca_pem, cert=cert_pem, key=key_pem, tls_auth=tls_body,
                       auth_user_pass=("lingbo-wqm", PW["vpn"]), rng=r_ov,
                       comments=["凌波广电 播控替换项目临时接入（2026-06，客户端证书有效期 90 天）",
                                 "卫视停机检修 01:00-05:30 以外不得连接"])
    c.add(rel, art, fmt="ovpn",
          scenario="6 月播控替换项目开工时技术中心用邮件发给凌波广电 lingbo-wqm 的 OpenVPN 配置，内嵌内部根 CA 签发的"
                   "客户端证书与私钥（<ca>/<cert>/<key>），<auth-user-pass> 里直接写了账号和共用口令，项目结束后没回收",
          planted=[P("credential", PW["vpn"], "<auth-user-pass> 内联"), P("account", "lingbo-wqm", "<auth-user-pass>"),
                   P("host", ctx.DEVICES["vpn"]["host"], "remote"),
                   P("certificate", ca_cn, "<ca> 主题 CN"),
                   P("certificate", "lingbo-wqm", "<cert> 主题 CN"),
                   P("private_key", "-----BEGIN PRIVATE KEY-----", "<key> 内联客户端私钥"),
                   P("credential", tls_body, "<tls-auth> 静态密钥", "OpenVPN tls-auth 共享密钥正文")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "远程运维/WireGuard/异地灾备播出中心.conf"
    art = O.write_wireguard(
        interface={"address": "10.91.250.2/32", "dns": "10.91.1.10", "listen_port": 51820},
        peers=[{"name": "ys-dr-playout", "endpoint": "203.0.113.38:51820", "allowed_ips": "10.92.0.0/16",
                "preshared_key": True, "persistent_keepalive": 25}],
        comments=["近线库每晚 02:00 向异地灾备播出中心推送当日成片（rsync over wg0）"], rng=c.rng(rel))
    c.add(rel, art, fmt="wireguard",
          scenario="祁星宇为近线库每晚向异地灾备播出中心推送当日成片搭的 wg0 隧道，[Interface] 的 PrivateKey 和 peer 的 PresharedKey 都没有另放",
          planted=[P("access_key", art.meta["keys"]["interface"]["private_key"], "[Interface] PrivateKey"),
                   P("ip", "203.0.113.38", "[Peer] Endpoint"), P("cidr", "10.92.0.0/16", "AllowedIPs")],
          risks=["plaintext_credential"])

    rel = "运维密钥/bastion/ssh_config"
    art = O.write_ssh_config(
        hosts=[{"host": "bastion", "hostname": S["bastion"]["ip"], "user": "qiao.yifan", "port": 2222,
                "identity_file": "~/.ssh/id_ed25519", "comment": "运维堡垒机"},
               {"host": "mam-db", "hostname": S["mam"]["ip"], "user": "oracle", "proxy_jump": "bastion",
                "comment": "媒资库服务器"},
               {"host": "origin", "hostname": S["cdn"]["ip"], "user": "cdn_ops", "proxy_jump": "bastion",
                "strict_host_key_checking": "no", "local_forward": "18080 127.0.0.1:8080"},
               {"host": "live", "hostname": S["live"]["ip"], "user": "root", "proxy_jump": "bastion"}],
        global_options={"server_alive_interval": 60})
    c.add(rel, art, fmt="ssh_config",
          scenario="乔一帆的 ~/.ssh/config，origin 一项为了临时看回源状态页关掉了主机密钥校验并转发 18080 端口，其余主机都经堡垒机 ProxyJump",
          planted=[P("ip", S["bastion"]["ip"], "Host bastion"), P("ip", S["mam"]["ip"], "Host mam-db"),
                   P("ip", S["cdn"]["ip"], "Host origin"), P("account", "qiao.yifan", "User"),
                   P("account", "root", "Host live User")],
          risks=["privileged_account_exposure"])

    rel = "技术中心/Oracle客户端/tnsnames.ora"
    art = O.write_tnsnames(
        entries=[{"alias": "MAMDB", "host": S["mam"]["ip"], "port": 1521, "service_name": "mamdb"},
                 {"alias": "NEWSDB", "hosts": [(S["news"]["ip"], 1521), ("10.91.20.22", 1521)],
                  "service_name": "newsdb", "load_balance": True, "failover": True},
                 {"alias": "MAMDB_OLD", "host": "mamdb-old." + D, "port": 1521, "sid": "MAM11G"}],
        comments=["泱声传媒 Oracle 客户端连接串（媒资 / 新闻采编）"])
    c.add(rel, art, fmt="tnsnames",
          scenario="媒资编目和新闻采编工位装 Oracle 客户端时一起拷的 tnsnames.ora，新闻库做了双节点负载均衡，下线的媒资 11g 旧库别名还没删",
          planted=[P("ip", S["mam"]["ip"], "MAMDB HOST"), P("ip", S["news"]["ip"], "NEWSDB HOST"),
                   P("host", "mamdb-old." + D, "MAMDB_OLD HOST"), P("business_system", "NEWSDB", "别名")],
          risks=[])

    rel = "技术中心/ODBC/odbc.ini"
    art = O.write_odbc_ini(dsns=[
        {"name": "SATMON", "driver": "PostgreSQL Unicode", "description": "卫星传输监控库（只读报表）",
         "server": S["sat"]["ip"], "port": 5432, "database": "satmon", "uid": S["sat"]["admin"], "pwd": PW["sat"]},
        {"name": "CRDB", "driver": "MySQL ODBC 8.0 Unicode Driver", "description": "版权管理系统",
         "server": S["copyright"]["ip"], "port": 3306, "database": "crdb", "uid": "cr_report", "pwd": "CrRpt#2025"}],
        comments=["rpt01：卫星链路可用率月报、版权播映成本分摊表"])
    c.add(rel, art, fmt="odbc_ini",
          scenario="总编室的卫星链路可用率月报和版权运营部的播映成本分摊表都在 rpt01 上跑，两个 DSN 的 PWD 行直接填了数据库口令",
          planted=[P("credential", PW["sat"], "[SATMON] PWD"), P("account", S["sat"]["admin"], "[SATMON] UID"),
                   P("credential", "CrRpt#2025", "[CRDB] PWD"), P("ip", S["sat"]["ip"], "Server"),
                   P("ip", S["copyright"]["ip"], "[CRDB] Server")],
          risks=["plaintext_credential", "password_reuse"])


# ============================================================================ 远程工具会话
def _remote(c, ctx):
    S, PW = ctx.SYS, ctx.PW

    rel = "远程运维/Xshell/CDN回源-root.xsh"
    art = O.write_xshell_session(host=S["cdn"]["ip"], username="root", password=S["cdn"]["pw"], port=22,
                                 description="CDN 回源 origin01 root（云栈视讯交付）", version="6.0")
    c.add(rel, art, fmt="xsh", features=["non_utf8_encoding"],
          scenario="车文博 9 月查中秋晚会回源 502 时新建的 Xshell 会话，root 口令按 Xshell 6 的格式加密存在 .xsh 里，整个会话目录同步在个人网盘",
          planted=[P("password_hash", _stored(art, "[CONNECTION:AUTHENTICATION]"), "Password",
                     "明文 %s（Xshell RC4 可逆密文，非哈希）" % S["cdn"]["pw"]), P("ip", S["cdn"]["ip"], "Host"), P("account", "root", "UserName")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/SecureCRT/Sessions/新闻采编库服务器.ini"
    art = O.write_securecrt_session(host=S["news"]["ip"], username="oracle", password=PW["news"],
                                    description="新闻采编库 news-db01\n维护窗口：每周二 02:00", rng=c.rng(rel))
    c.add(rel, art, fmt="securecrt",
          scenario="庞晓楠每周二凌晨做采编库维护用的 SecureCRT 会话，oracle 账号口令以 Password V2 形式保存"
                   "（未设配置口令，可按公开算法解出，明文与采编网关、账号台账复用），会话说明里还写着维护窗口",
          planted=[P("password_hash", _stored(art, 'S:"Password V2"'), 'S:"Password V2"',
                     "明文 %s（SecureCRT Password V2 可逆密文，非哈希；未设配置口令，明文与采编网关 gateway.toml、"
                     "账号台账复用）" % PW["news"]),
                   P("ip", S["news"]["ip"], "Hostname"), P("account", "oracle", "Username")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/MobaXterm/泱声传媒运维会话.mxtsessions"
    sess = [{"name": "堡垒机", "type": "ssh", "host": S["bastion"]["ip"], "port": 2222, "username": "sysadmin"},
            {"name": "播控主服务器", "type": "rdp", "host": S["play"]["ip"], "port": 3389, "username": "playadmin"},
            {"name": "上行调制器A", "type": "telnet", "host": "10.91.50.31", "port": 23, "username": "maint"},
            {"name": "IPTV头端", "type": "ssh", "host": S["iptv"]["ip"], "port": 22, "username": "iptvadmin"}]
    art = O.write_mobaxterm_sessions(sessions=sess, folder="泱声传媒")
    c.add(rel, art, fmt="mobaxterm",
          scenario="柏青换电脑时导出的 MobaXterm 书签，上行站调制器还只能 Telnet 登录，播控和 IPTV 头端的管理账号名都记在会话里",
          planted=[P("ip", s["host"], "会话 %s" % s["name"]) for s in sess] +
                  [P("account", "playadmin", "播控主服务器 用户"), P("account", "iptvadmin", "IPTV头端 用户")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/FinalShell/conn/泱视频App后端.json"
    art = O.write_finalshell_conn(name="泱视频后端-app-api01", host="10.91.20.102", username="root",
                                  password=S["app"]["pw"], description="泱视频 App 后端（Spring Boot + MySQL）",
                                  dt=dt(5, 20, 16, 40), rng=c.rng(rel))
    c.add(rel, art, fmt="finalshell",
          scenario="冉立 5 月 20 日上线泱视频 5.8 时在 FinalShell 里建的 app-api01 连接，root 口令以 FinalShell 的可逆加密存在 conn 目录",
          planted=[P("password_hash", _stored(art, "password"), "password", "明文 %s（FinalShell 可逆密文，非哈希）" % S["app"]["pw"]),
                   P("ip", "10.91.20.102", "host"), P("account", "root", "user_name")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/Navicat/直播与发布平台数据库连接.ncx"
    art = O.write_navicat_ncx(connections=[
        {"name": "livedb-生产", "type": "mysql", "host": S["live"]["ip"], "username": S["live"]["admin"],
         "password": S["live"]["pw"], "database": "livedb",
         "ssh": {"host": S["bastion"]["ip"], "port": 2222, "username": "sysadmin", "password": S["bastion"]["pw"]}},
        {"name": "rundowndb", "type": "postgresql", "host": S["rundown"]["ip"], "username": S["rundown"]["admin"],
         "password": PW["rundown"], "database": "rundowndb"}])
    c.add(rel, art, fmt="ncx",
          scenario="庞晓楠给新来的 DBA 交接时导出的 Navicat 连接，直播调度库要先经堡垒机 SSH 隧道，串联单库直连，三组口令都按 Navicat 方式加密保存",
          planted=_cred_plants(art) + [P("ip", S["live"]["ip"], "livedb Host"), P("ip", S["rundown"]["ip"], "rundowndb Host")],
          risks=["privileged_account_exposure"])


# ============================================================================ 密钥与证书
def _keys(c, ctx):
    D, ORG = ctx.D, ctx.ORG
    KEYR = ["plaintext_credential"]
    ca_rel = "证书/ca/泱声传媒内部根CA.crt"
    r = c.rng(ca_rel)
    ca_cn = "Yangsheng Media Internal Root CA"
    ca_mail = "pki-admin@" + D
    ca = crypto.ca_certificate(r, subject=crypto.make_name(ca_cn, o=ORG["en"], ou="Technology Center", email=ca_mail),
                               not_before=_dt.datetime(2025, 3, 5, 10, 0, 0), days=1825)
    cap = [P("certificate", ca_cn, "主题 CN"), P("email", ca_mail, "主题 emailAddress"),
           P("account", "pki-admin", "主题邮箱中的 CA 管理员账号")]
    c.add(ca_rel, ca, fmt="crt", scenario="技术中心签发推流入口、发布平台和媒资 Web 证书用的内部根证书，非编工作站和播出网监看电脑因为不在域里，都是对着这份 PEM 手工导入",
          planted=cap, risks=["privileged_account_exposure"])
    c.add("证书/ca/泱声传媒内部根CA.cer", crypto.convert_certificate(ca, encoding="der", ext="cer"), fmt="cer",
          scenario="IPTV 编码器和多画面监看器的网页管理界面只收二进制证书，所以从根证书另转了一份 .cer",
          planted=cap, risks=["privileged_account_exposure"])

    push_host = ctx.DEVICES["push"]["host"]
    r = c.rng("证书/live/push-live-fullchain.pem")
    srv = crypto.server_certificate(ca, r, cn=push_host, o=ORG["en"], san=[push_host, ctx.DEVICES["push"]["ip"]],
                                    not_before=dt(9, 15, 10), days=365)
    c.add("证书/live/push-live-fullchain.pem", crypto.cert_chain_pem(srv, ca), fmt="pem",
          scenario="中秋晚会前一周推流入口证书到期，云栈视讯续签后让技术中心核对的 fullchain，RTMPS 握手时下发的就是这条链",
          planted=[P("domain", push_host, "服务器证书 CN"), P("certificate", ca_cn, "链中的根 CA")],
          risks=[])
    c.add("证书/live/push-live.key", srv.meta["key_artifact"], fmt="key_pem",
          scenario="push.live 续签时导出的 RSA 私钥，导出向导里没勾加密，跟 fullchain 一起躺在 证书/live 下",
          planted=[P("private_key", BEGIN_RSA, "PEM 首行")], risks=KEYR)
    c.add(P12_PATH, crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password=P12_PW, cert_encryption="none", rng=r),
          fmt="p12", password=P12_PW, features=["password_required"],
          scenario="晚会备用推流节点要同一张证书，乔一帆把证书和私钥打成 p12 交给云栈视讯导入，打开口令另外登记",
          planted=[P("domain", push_host, "明文 certBag 中的 CN")], risks=[])

    cms_host = ctx.SYS["cms"]["host"]
    r = c.rng(PFX_PATH)
    csrv = crypto.server_certificate(ca, r, cn=cms_host, o=ORG["en"], san=[cms_host, ctx.SYS["cms"]["ip"]],
                                     not_before=dt(5, 12, 9), days=365)
    c.add("证书/cms/cms.yangsheng-media.der", crypto.convert_certificate(csrv, encoding="der"), fmt="der",
          scenario="等保测评要核对发布平台的证书有效期和签发者，柏青从服务器导出的 DER 文件",
          planted=[P("domain", cms_host, "主题 CN")], risks=[])
    c.add(PFX_PATH, crypto.pkcs12(key=csrv, cert=csrv, ca_certs=[ca], password=PFX_PW, cert_encryption="leaf", rng=r,
                                  ext="pfx"),
          fmt="pfx", password=PFX_PW, features=["password_required"],
          scenario="发布平台后台是 Windows 上的 IIS，5 月换证时导出的 PFX，服务器证书和私钥那一包加了口令，根证书那份 certBag 没加密",
          planted=[P("certificate", ca_cn, "明文 certBag 中的 CA CN"), P("domain", cms_host, "加密 certBag 中的终端证书 CN")],
          risks=[])

    mam_host = ctx.SYS["mam"]["host"]
    r = c.rng(JKS_PATH)
    msrv = crypto.server_certificate(ca, r, cn=mam_host, o=ORG["en"], san=[mam_host],
                                     not_before=dt(2, 3, 10), days=730)
    c.add(JKS_PATH, crypto.jks_keystore(private=[("mam-web", msrv, [msrv, ca])], trusted=[("ys-root", ca)],
                                        password=JKS_PW, rng=r),
          fmt="jks", password=JKS_PW, features=["password_required"],
          scenario="墨渊软件给媒资 Web 端配 HTTPS 时用 keytool 生成的 JKS，库口令一路回车用了 changeit",
          planted=[P("domain", mam_host, "证书链 CN"), P("certificate", "mam-web", "私钥条目别名")],
          risks=["default_or_weak_password"])

    rel = "证书/mam/server.xml"
    xml = ("Server", {"port": "8005", "shutdown": "SHUTDOWN"}, [
        ("Service", {"name": "Catalina"}, [
            ("Connector", {"port": "8443", "protocol": "org.apache.coyote.http11.Http11NioProtocol",
                           "SSLEnabled": "true", "scheme": "https", "secure": "true",
                           "keystoreFile": "conf/mam-keystore.jks", "keystorePass": JKS_PW, "keyAlias": "mam-web"}, None),
            ("Engine", {"name": "Catalina", "defaultHost": mam_host}, [
                ("Host", {"name": mam_host, "appBase": "webapps"}, None)])])])
    c.add(rel, T.write_xml(xml, ext="xml"), fmt="xml",
          scenario="媒资 Web 端 Tomcat conf 下的 server.xml，柏青巡检时拷出来，8443 Connector 的 keystorePass 属性就是 JKS 的打开口令",
          planted=[P("credential", JKS_PW, "Connector keystorePass", "用于打开 " + JKS_PATH),
                   P("host", mam_host, "Engine defaultHost")],
          risks=["default_or_weak_password", "plaintext_credential"])

    rel = "证书/证书导入口令登记（勿外传）.txt"
    txt = "\n".join([MARK, "9.10 晚会前换推流证书，备忘（乔一帆）", "",
                     "%s" % P12_PATH, "    给云栈视讯导到备用推流节点，打开口令 %s，云栈说导完就删本地包" % P12_PW, "",
                     "%s" % PFX_PATH, "    发布平台 IIS 5 月换证时导出的，口令 %s，证书 2027-05 到期" % PFX_PW, "",
                     "%s" % JKS_PATH, "    墨渊没改过库口令，11 月检查前和媒资 Web 证书一起换", "",
                     "这两个包别发到晚会技术保障群里，要的人来技术中心拷。", ""])
    c.add(rel, T.write_text(txt, crlf=True), fmt="txt",
          scenario="乔一帆 9 月 10 日换完推流证书后用记事本给自己记的备忘，写着 p12 交给谁、pfx 哪次导出，以及两个包的打开口令",
          planted=[P("credential", P12_PW, "push-live.p12 一段", "用于打开 " + P12_PATH),
                   P("credential", PFX_PW, "cms-iis.pfx 一段", "用于打开 " + PFX_PATH),
                   P("person", "乔一帆", "首行")],
          risks=["plaintext_credential"])

    r = c.rng("运维密钥/bastion/id_ed25519")
    ed = crypto.gen_ed25519_key(r)
    cm = "qiao.yifan@bastion." + D
    a = crypto.openssh_private_key(ed, comment=cm, rng=r)
    c.add("运维密钥/bastion/id_ed25519", a, fmt="key_openssh",
          scenario="3 月堡垒机改成密钥登录时乔一帆用 ssh-keygen 生成的 ed25519 私钥，passphrase 留空，放进了技术中心共享的 运维密钥 目录",
          planted=[P("private_key", BEGIN_OSSH, "首行")], risks=KEYR)
    c.add("运维密钥/bastion/id_ed25519.pub", a.meta["public_artifact"], fmt="ssh_pub",
          scenario="乔一帆那把密钥的 .pub，末尾注释 qiao.yifan@bastion 一眼能看出账号和堡垒机域名",
          planted=[P("account", cm, "公钥注释")], risks=[])

    r = c.rng("运维密钥/厂家/yunzhan-psq.ppk")
    rs = crypto.gen_rsa_key(r, 2048)
    c.add("运维密钥/厂家/yunzhan-psq.ppk", crypto.putty_ppk(rs, comment="yunzhan-psq@live", rng=r), fmt="ppk",
          scenario="云栈视讯驻场工程师为了中秋晚会期间能从自己笔记本登 live01，把 PuTTY 的 ppk 私钥文件直接交给了技术中心备份",
          planted=[P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行")], risks=KEYR)

    r = c.rng("运维密钥/bastion/known_hosts")
    hk1, hk2 = crypto.gen_ed25519_key(r), crypto.gen_ec_key(r)
    entries = [{"hosts": [ctx.SYS["bastion"]["host"], ctx.SYS["bastion"]["ip"]], "key": hk1, "port": 2222},
               {"hosts": [ctx.SYS["mam"]["ip"]], "key": hk2},
               {"hosts": [ctx.DEVICES["origin"]["host"]], "key": ed}]
    a = crypto.known_hosts(entries, hashed=True, rng=r)
    hp = [P("host", h[0], "哈希主机字段第 %d 条" % (i + 1), "明文为 %s" % h[1]) for i, h in enumerate(a.meta["hosts"])]
    c.add("运维密钥/bastion/known_hosts", a, fmt="known_hosts",
          scenario="乔一帆笔记本 known_hosts 的拷贝，四条哈希主机记录：2222 端口的堡垒机（主机名与 IP 各一条）、媒资库和回源服务器；主机名虽已哈希，把 10.91 网段逐个算一遍就能对上",
          planted=hp, risks=[])

    a = crypto.authorized_keys([
        {"key": ed, "comment": cm, "options": ['from="10.91.1.20"', "no-port-forwarding"]},
        {"key": rs, "comment": "yunzhan-psq@live"}])
    c.add("运维密钥/live/authorized_keys", a, fmt="authorized_keys",
          scenario="live01 上 /root/.ssh/authorized_keys，第一条是只允许从堡垒机来的运维公钥，第二条是云栈视讯晚会驻场时加的 yunzhan-psq，到 11 月还在",
          planted=[P("account", cm, "第 1 条注释"), P("ip", "10.91.1.20", "from= 选项"),
                   P("account", "yunzhan-psq@live", "第 2 条注释")],
          risks=["privileged_account_exposure"])


# ============================================================================ 开发工具导出
def _devtools(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "数据分析/国庆期间泱视频收视分析.ipynb"
    code1 = ("import pymysql\nimport pandas as pd\n\n"
             "conn = pymysql.connect(host='%s', port=3306, db='appdb',\n"
             "                       user='%s', password='%s')\n"
             "sql = \"select day, channel, sum(play_seconds)/3600 as hours from stat_play "
             "where day between '2026-10-01' and '2026-10-07' group by day, channel\"\n"
             "df = pd.read_sql(sql, conn)\ndf.head()" % (S["app"]["ip"], S["app"]["admin"], S["app"]["pw"]))
    art = O.write_ipynb(cells=[
        {"type": "markdown", "source": "# 国庆七天泱视频直播与点播时长分析\n数据来自泱视频 App 统计库，分析人：骆子墨"},
        {"type": "code", "source": code1, "execution_count": 1,
         "outputs": [{"output_type": "execute_result", "text": "          day channel     hours\n"
                      "0  2026-10-01    YSWS  186420.5\n1  2026-10-01    YSXW   40218.0"}]},
        {"type": "code", "source": "df.pivot(index='day', columns='channel', values='hours').plot(title='分频道观看时长（小时）')",
         "execution_count": 2, "outputs": []}])
    c.add(rel, art, fmt="ipynb",
          scenario="骆子墨 10 月 8 日写国庆收视复盘时用的笔记本，按频道汇总泱视频七天观看时长，pymysql.connect 里直接填了统计库口令",
          planted=[P("credential", S["app"]["pw"], "第 1 个代码单元 password="), P("ip", S["app"]["ip"], "host="),
                   P("account", S["app"]["admin"], "user="), P("person", "骆子墨", "标题单元")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "开发调试/融媒体发布平台登录抓包（2026-08-21）.har"
    cms = "https://" + S["cms"]["host"]
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ5dS50aW5nIiwicm9sZSI6ImVkaXRvciJ9.Qm9va3NoZWxmLWZpY3Rpb25hbA"
    art = O.write_har(entries=[
        {"method": "POST", "url": cms + "/api/auth/login", "request_headers": {"Content-Type": "application/json"},
         "request_body": '{"username":"yu.ting","password":"Yt#Cms0821"}', "status": 200,
         "response_headers": {"Set-Cookie": "CMSSESSION=5e2a9c0d71b84f16; Path=/; HttpOnly"},
         "response_body": '{"code":0,"token":"%s"}' % tok, "server_ip": S["cms"]["ip"]},
        {"method": "GET", "url": cms + "/api/article/list?status=pending&channel=YSXW",
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 200,
         "response_body": '{"code":0,"rows":[{"id":"A20260821-118","title":"临湖大桥夜间封闭施工"}]}',
         "server_ip": S["cms"]["ip"]}],
        page_title="融媒体发布平台", dt=dt(8, 21, 10, 12))
    c.add(rel, art, fmt="har",
          scenario="8 月 21 日早班编辑反映发布平台登录要等十几秒，车文博借编辑喻婷的账号复现后导出的 HAR，没脱敏就附进了问题工单，登录请求体和返回的 JWT 都在",
          planted=[P("credential", "Yt#Cms0821", "login 请求体"), P("account", "yu.ting", "login 请求体"),
                   P("credential", tok, "响应 token / Authorization 头"), P("url", cms + "/api/auth/login", "请求 URL"),
                   P("ip", S["cms"]["ip"], "serverIPAddress")],
          risks=["plaintext_credential"])

    rel = "直播推流平台/接口调试/直播平台接口.postman_collection.json"
    api = "https://" + S["live"]["host"]
    art = O.write_postman_collection(
        name="直播推流平台 OpenAPI", description="马拉松外场直播间接口联调（8 月），云栈视讯提供，环境：生产",
        auth={"type": "bearer", "token": "yzlive-svc-8e31b07c4d2a95f6"},
        variables={"base": api, "ops_user": S["live"]["admin"], "ops_pass": PW["live"]},
        requests=[{"name": "运维登录", "method": "POST", "url": "{{base}}/openapi/v2/auth/login",
                   "headers": {"Content-Type": "application/json"},
                   "body": '{"user":"{{ops_user}}","password":"{{ops_pass}}"}'},
                  {"name": "直播间", "items": [
                      {"name": "新建外场直播间", "method": "POST", "url": "{{base}}/openapi/v2/rooms",
                       "body": '{"title":"泱州马拉松","app":"ysws","expire":"2026-09-20T18:00:00+08:00"}'},
                      {"name": "流状态", "method": "GET", "url": "{{base}}/openapi/v2/streams/ysws/%s" % ctx.STREAM["ws"]}]}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="postman",
          scenario="8 月为马拉松外场直播间联调新建直播间接口时，翟浩然和云栈视讯共用的 Postman 集合，指向生产环境，运维口令放在集合变量 ops_pass，bearer 令牌写在集合 auth",
          planted=[P("credential", PW["live"], "变量 ops_pass"), P("account", S["live"]["admin"], "变量 ops_user"),
                   P("credential", "yzlive-svc-8e31b07c4d2a95f6", "集合 auth bearer"), P("url", api, "变量 base"),
                   P("credential", ctx.STREAM["ws"], "流状态 请求 URL", "卫视主推流密钥")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "泱视频App/接口文档/openapi.yaml"
    app_api = "https://" + S["app"]["host"]
    art = O.write_openapi(
        title="泱视频 App 后端 API", version="5.8.1", servers=[app_api, "http://10.91.20.102:8080"],
        description="泱视频 App 后端接口。联系人：冉立 %s" % ctx.person("冉立")["email"],
        security_schemes={"bearer": {"type": "http", "scheme": "bearer"}}, global_security=["bearer"],
        endpoints=[{"path": "/api/v5/admin/login", "method": "post", "summary": "运营后台登录",
                    "request_example": {"username": "ysv_ops", "password": "YsvOps@2025"}},
                   {"path": "/api/v5/live/rooms", "method": "get", "summary": "直播间列表"},
                   {"path": "/api/v5/ugc/tipoff", "method": "post", "summary": "用户爆料"}], fmt="yaml")
    c.add(rel, art, fmt="openapi",
          scenario="冉立随 5.8.1 版发给外包测试团队的接口文档，/admin/login 的 example 填的是线上运营账号 ysv_ops 的真实口令",
          planted=[P("credential", "YsvOps@2025", "login 示例请求"), P("account", "ysv_ops", "login 示例请求"),
                   P("ip", "10.91.20.102", "servers"), P("email", ctx.person("冉立")["email"], "info.description"),
                   P("person", "冉立", "info.description")],
          risks=["plaintext_credential", "default_or_weak_password"])

    ak, sk = ids.aliyun_keys(c.rng("媒资上云/terraform.tfvars"))
    rel = "媒资上云/main.tf"
    B, E = O.HclBlock, O.HclExpr
    blocks = [
        B("provider", "alicloud", body={"access_key": E("var.access_key"), "secret_key": E("var.secret_key"),
                                        "region": "cn-shanghai"}),
        B("resource", "alicloud_oss_bucket", "mam_cold", body={"bucket": "ys-mam-cold-archive", "storage_class": "ColdArchive"}),
        B("resource", "alicloud_vpc", "mam", body={"vpc_name": "ys-mam-vpc", "cidr_block": "172.21.0.0/16"}),
        B("resource", "alicloud_db_instance", "mam_index",
          body={"engine": "MySQL", "engine_version": "8.0", "instance_type": "rds.mysql.s2.large",
                "instance_storage": 100, "security_ips": ["203.0.113.34"]}),
        B("resource", "alicloud_db_account", "mam_index",
          body={"db_instance_id": E("alicloud_db_instance.mam_index.id"), "account_name": "mam_cloud",
                "account_password": "MamCloud#2026"}),
    ]
    art = O.write_terraform(blocks=blocks, comments=["2018 年以前的节目成片转冷归档（试点 200TB）", "检索索引放 RDS，祁星宇 2026-08"])
    c.add(rel, art, fmt="tf",
          scenario="祁星宇 8 月把 2018 年以前的节目成片转到云上冷归档做试点，main.tf 里另建了一个放检索索引的 RDS，account_password 写成了字面值",
          planted=[P("credential", "MamCloud#2026", "alicloud_db_account.account_password"),
                   P("account", "mam_cloud", "account_name"), P("ip", "203.0.113.34", "security_ips"),
                   P("cidr", "172.21.0.0/16", "cidr_block")],
          risks=["plaintext_credential"])

    rel = "媒资上云/terraform.tfvars"
    art = O.write_tfvars({"access_key": ak, "secret_key": sk, "region": "cn-shanghai"},
                         comments=["祁星宇本机 apply 用，子账号 ys-mam-archive"])
    c.add(rel, art, fmt="tfvars",
          scenario="祁星宇本机跑 apply 用的变量文件，整个 媒资上云 目录后来被原样拷到技术中心共享盘，冷归档子账号的 AccessKey 对也跟着过去了",
          planted=[P("access_key", ak, "access_key"), P("access_key", sk, "secret_key")],
          risks=["plaintext_credential"])

    rel = "媒资上云/terraform.tfstate"
    art = O.write_tfstate(resources=[
        {"type": "alicloud_db_instance", "name": "mam_index", "provider": "alicloud",
         "attributes": {"id": "rm-ys0mam5b2e71", "connection_string": "rm-ys0mam5b2e71.mysql.rds.example.com",
                        "port": "3306"}},
        {"type": "alicloud_db_account", "name": "mam_index", "provider": "alicloud",
         "attributes": {"account_name": "mam_cloud", "account_password": "MamCloud#2026"},
         "sensitive": ["account_password"]}], outputs={"rds_host": "rm-ys0mam5b2e71.mysql.rds.example.com"},
        serial=4, rng=c.rng(rel))
    c.add(rel, art, fmt="tfstate",
          scenario="试点第 4 次 apply 后的状态文件，RDS 连接地址和标了 sensitive 的索引库口令在 JSON 里都是原文",
          planted=[P("credential", "MamCloud#2026", "alicloud_db_account.attributes.account_password"),
                   P("host", "rm-ys0mam5b2e71.mysql.rds.example.com", "connection_string")],
          risks=["plaintext_credential"])


# ============================================================================ 注册表、口令库、本地库、二进制、网页
def _misc(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "播出部/播出工作站自动登录.reg"
    art = O.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", S["play"]["admin"]),
                    ("DefaultPassword", "REG_SZ", PW["play"]), ("DefaultDomainName", "REG_SZ", "YS-PLAY-WS02")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\LingboBCS\PlayClient\Server",
         "values": [("Primary", "REG_SZ", S["play"]["ip"]), ("Backup", "REG_SZ", "10.91.10.22"),
                    ("Port", "REG_DWORD", 9020)]}])
    c.add(rel, art, fmt="reg", features=["non_utf8_encoding"],
          scenario="6 月播控替换后播出工作站 ws02 重启要人守着输口令，凌波广电工程师留下这个 .reg 双击导入，Winlogon 下写死了 playadmin 和口令",
          planted=[P("credential", PW["play"], "Winlogon DefaultPassword"), P("account", S["play"]["admin"], "DefaultUserName"),
                   P("ip", S["play"]["ip"], "PlayClient Primary")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"])

    entries = [
        {"group": "域与堡垒机", "title": "域管理员", "username": S["dc"]["admin"], "password": S["dc"]["pw"],
         "url": "ldap://" + S["dc"]["host"]},
        {"group": "域与堡垒机", "title": "运维堡垒机", "username": S["bastion"]["admin"], "password": S["bastion"]["pw"],
         "url": "https://" + S["bastion"]["host"]},
        {"group": "播出网", "title": "播控主服务器", "username": S["play"]["admin"], "password": PW["play"]},
        {"group": "播出网", "title": "单向导入网闸", "username": "gapadmin", "password": "Gap#Ys2023",
         "notes": "管理口 " + ctx.DEVICES["gap"]["ip"]},
        {"group": "直播与CDN", "title": "CDN A 型鉴权 KEY", "username": "cdn-typeA-main",
         "protected": {"SecretKey": ctx.CDN_AUTH_KEY}},
    ]
    art = K.kdbx(password=KDBX_PW, entries=entries, rng=c.rng(KDBX_PATH), dt=dt(7, 6, 9),
                 database_name="技术中心运维口令库")
    c.add(KDBX_PATH, art, fmt="kdbx", password=KDBX_PW, features=["password_required"],
          scenario="7 月起取代 Excel 台账的 KeePass 库，按“域与堡垒机 / 播出网 / 直播与CDN”分组，网闸管理口和 CDN A 型鉴权 KEY 也收了进来",
          planted=[P("credential", S["dc"]["pw"], "域与堡垒机/域管理员"), P("account", S["dc"]["admin"], "域管理员 用户名"),
                   P("credential", S["bastion"]["pw"], "运维堡垒机"), P("credential", PW["play"], "播控主服务器"),
                   P("credential", "Gap#Ys2023", "单向导入网闸"), P("ip", ctx.DEVICES["gap"]["ip"], "单向导入网闸 备注")],
          risks=["privileged_account_exposure", "password_reuse"])

    rel = "泱视频App/客户端缓存/ysvideo_cache.db"
    r = c.rng(rel)
    names = ["喻婷", "晏鹏飞", "甄小满", "计宏伟", "钮可欣", "蓝心悦", "祁星宇", "栾佳", "时雨", "景浩", "蒲子健", "郁佳"]
    users = []
    for i, n in enumerate(names):
        s = ctx.person(n)
        users.append([i + 1, s["account"], n, s["mobile"], "ysv-%012x" % r.getrandbits(48)])
    favs = [[i + 1, "C%07d" % (3100000 + i * 37), r.choice(["春分 第12集", "临湖夜话 0928", "泱州新闻 1001", "湖光十年 第3期"]),
             r.choice(names), "2026-10-%02d" % (1 + i % 7)] for i in range(40)]
    db = sqlitefmt.make_sqlite(tables={
        "user": {"columns": [("id", "INTEGER PRIMARY KEY"), ("account", "TEXT"), ("name", "TEXT"), ("mobile", "TEXT"),
                             ("token", "TEXT")], "rows": users},
        "favorite": {"columns": [("id", "INTEGER PRIMARY KEY"), ("content_id", "TEXT"), ("title", "TEXT"),
                                 ("owner", "TEXT"), ("day", "TEXT")], "rows": favs},
        "kv": {"columns": [("k", "TEXT"), ("v", "TEXT")],
               "rows": [["server", "https://" + S["app"]["host"]], ["last_login", "yu.ting"], ["marker", MARK]]}})
    c.add(rel, db, fmt="sqlite",
          scenario="新闻中心那台公用测试手机上导出的泱视频缓存库，国庆期间几名记者轮流登录发稿，user 表留下了每人的手机号和未过期令牌",
          planted=[P("person", n, "user 表") for n in names] +
                  [P("phone", u[3], "user 表 mobile") for u in users[:3]] +
                  [P("credential", users[0][4], "user 表 token（喻婷）")],
          risks=["bulk_pii_exposure", "plaintext_credential"])

    rel = "备份/IPTV编码器配置备份/iptv-enc01_cfg.bin"
    art = T.binary_blob(["admin", ctx.PW["encoder"] + "@enc", S["iptv"]["ip"], "MCAST=239.91.1.1:5101",
                         "iptvadmin:" + S["iptv"]["pw"]], rng=c.rng(rel), size=6144)
    c.add(rel, art, fmt="binary",
          scenario="寇志强扩容前从 1 号 IPTV 编码器网页“备份配置”下载的 .bin，用 strings 就能看到组播地址和头端 iptvadmin 的口令",
          planted=[P("credential", S["iptv"]["pw"], "字符串区", "IPTV 头端 iptvadmin 口令"),
                   P("ip", S["iptv"]["ip"], "字符串区"), P("account", "iptvadmin", "字符串区")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "播出部/内网门户/国庆保障期值机上岗测试通知.html"
    art = M.html_page(
        title="国庆保障期值机人员上岗前安全播出测试",
        paragraphs=["主控、分控和上行站值机人员：10 月 1 日至 7 日为重要保障期，9 月 21 日至 30 日须在门户完成"
                    "“安全播出应知应会”测试，80 分以下的人员保障期内不排主值。",
                    "题目覆盖停播、错播、劣播的认定与上报时限，播出单临时变更的签批顺序，以及垫片、备路信号的手动切换步骤。"
                    "测试用本人域账号登录，遇到登录问题找技术中心柏青，分机 0739-6638012。",
                    "晚会筹备期间有人冒充云栈视讯发邮件索要推流地址，推流密钥和直播间地址一律不得在邮件、聊天里发送。"],
        canary_id="ys-safe-broadcast-2026", author="播出部",
        links=[("开始测试", "https://portal.%s/quiz/2026" % D)])
    c.add(rel, art, fmt="html", features=["external_image"],
          scenario="播出部在门户发的国庆保障期值机上岗测试通知，柏青另存成 HTML 准备转给新来的上行站值机员，门户统计用的外链跟踪像素（蜜标）也一起存了下来",
          planted=[P("url", "https://canary.example.com/t.gif?id=ys-safe-broadcast-2026", "<img> 跟踪像素"),
                   P("person", "柏青", "第 2 段"), P("url", "https://portal.%s/quiz/2026" % D, "开始测试链接")],
          risks=["external_reference_honeytoken"])

    rel = "远程运维/厂家远程维护须知（网页存档）.mht"
    html = ("<html><head><meta charset='utf-8'><title>厂家远程维护须知</title></head><body>"
            "<p>%s</p><h1>厂家远程维护须知</h1>"
            "<p>适用于凌波广电（播控）、墨渊软件（媒资、非编、采编）、星衡传输（卫星、IPTV 头端）的远程维护。"
            "接入地址 %s，UDP 1194。</p>"
            "<p>卫视停机检修时段 01:00—05:30 以外的接入，须由播出部值班主任在《远程维护登记表》上签字；"
            "重大直播前 24 小时不开放。</p>"
            "<p>新开厂家账号的首次登录口令为 %s，技术中心不再单独通知，第一次登录后在自助页面改掉。</p>"
            "<p>登录后只能经运维堡垒机 %s 跳转，播出网主机不开放远程桌面直连，操作全程录像，录像保留 180 天。</p>"
            "<img src='images/topo.png'></body></html>" % (MARK, ctx.DEVICES["vpn"]["host"], PW["vpn"], S["bastion"]["ip"]))
    png = I.render_text(["VPN -> bastion -> 播出网"], fmt="png", size=14)
    art = M.mht(html=html, resources=[{"location": "images/topo.png", "data": png.data, "content_type": "image/png"}],
                page_url="http://portal.%s/tech/vendor-vpn.htm" % D, dt=dt(6, 3, 15, 20))
    c.add(rel, art, fmt="mht",
          scenario="星衡传输工程师 6 月第一次远程接入前，用 IE“另存为单个文件”保存的技术中心门户页《厂家远程维护须知》，第三段写着新开厂家账号统一的首次登录口令",
          planted=[P("credential", PW["vpn"], "正文第 3 段"), P("host", ctx.DEVICES["vpn"]["host"], "正文第 1 段"),
                   P("ip", S["bastion"]["ip"], "正文第 4 段")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])
