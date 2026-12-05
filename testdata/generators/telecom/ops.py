"""运维类文件：网络设备配置、运维连接配置、远程工具会话、密钥与证书、开发工具导出、注册表、口令库、本地库、网页。

口令在文件里以各工具自己的方式保存（哈希、可逆编码、加密串），埋设值取工具返回的
meta["credentials"][i]["stored"]，保证与文件内容逐字一致。
"""
from __future__ import annotations

import datetime as _dt
import json

from fmtkit import crypto, ids, kdbx as K, mail as M, sqlitefmt
from fmtkit import images as I
from fmtkit import opsfmt as O
from fmtkit import textfmt as T

from ._util import MARK, P, dt
from .text import APP_TOKEN

# 其他模块（mailarc）需要引用的路径与口令
P12_PATH = "证书/sslvpn/sslvpn-gateway.p12"
P12_PW = "JyVpnP12#2026"
PFX_PATH = "证书/tms/tms-portal-iis.pfx"
PFX_PW = "TmsPfx#2025q"
JKS_PATH = "证书/rnv/rnv-tomcat.jks"
JKS_PW = "changeit"
KDBX_PATH = "网络安全/口令库/网络安全部运维口令库.kdbx"
KDBX_PW = "JyKeePass#2026sec"

BEGIN_RSA = "-----BEGIN RSA PRIVATE KEY-----"
BEGIN_OSSH = "-----BEGIN OPENSSH PRIVATE KEY-----"
BEGIN_OVPN = "-----BEGIN OpenVPN Static key V1-----"


def _stored(art, prefix):
    for cr in art.meta.get("credentials", []):
        if cr["field"].startswith(prefix):
            return cr["stored"]
    raise KeyError(prefix)


def _cred_plants(art, where_prefix=""):
    """工具返回的 credentials → planted：明文存的记 credential，其余记 password_hash（note 写明文）。"""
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
    # 内部根 CA 全行业只有一把：先在此创建，证书目录与 .ovpn 内嵌 <ca> 都引用它
    ca_rng = c.rng("证书/ca/九域通信内部根CA.crt")
    ca_cn = "Jiuyu Telecom Canglan Internal Root CA"
    ca_mail = "pki@" + ctx.D
    ca = crypto.ca_certificate(ca_rng, subject=crypto.make_name(ca_cn, o=ctx.ORG["en"],
                                                               ou="Network Security Dept", email=ca_mail))
    _netdev(c, ctx)
    _opsconn(c, ctx, ca)
    _remote(c, ctx)
    _keys(c, ctx, ca, ca_cn, ca_mail)
    _devtools(c, ctx)
    _misc(c, ctx)


# ============================================================================ 网络设备
def _netdev(c, ctx):
    S, PW, DV, N = ctx.SYS, ctx.PW, ctx.DEVICES, ctx.NET
    vty = [{"action": "permit", "protocol": "tcp", "src": "10.131.10.20/32", "dst": "any", "dst_port": 22,
            "remark": "仅堡垒机可登录"},
           {"action": "permit", "protocol": "tcp", "src": "172.22.10.0/24", "dst": "any", "dst_port": 22,
            "remark": "OMC 网管"},
           {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]

    # ---- Cisco 风格：城域网出口路由器（BGP 对接省干）
    rel = "网络设备/城域网出口/CL-CR-01_running-config.cfg"
    cr = DV["cr"]
    bgp = ["router bgp %d" % ctx.ORG["asn"],
           " bgp log-neighbor-changes",
           " neighbor %s remote-as %d" % (cr["peer"], cr["peer_as"]),
           " neighbor %s description TO-PROVINCE-BACKBONE" % cr["peer"],
           " neighbor %s password Bgp#Prov2020" % cr["peer"],
           " neighbor 203.0.113.122 remote-as 64601",
           " neighbor 203.0.113.122 description BEISHU-CLOUD-10G",
           " neighbor 203.0.113.122 maximum-prefix 32",
           " address-family ipv4",
           "  network %s mask 255.255.255.0" % N["bras_pool"].split("/")[0],
           "  network 203.0.113.64 mask 255.255.255.192",
           " exit-address-family",
           "ip route 198.51.100.0 255.255.255.0 Null0"]
    art = O.write_cisco_ios(
        hostname=cr["name"], domain=ctx.MGMT,
        users=[{"name": "netops", "password": PW["net"], "type": 5},
               {"name": "chengfeng_ts", "password": "Cf#Tac2022", "type": 7}],
        enable_secret="Cr#En2020", enable_secret_type=9,
        interfaces=[{"name": "TenGigabitEthernet0/0/0", "description": "TO-PROVINCE-BACKBONE", "address": cr["wan"] + "/30"},
                    {"name": "TenGigabitEthernet0/0/1", "description": "TO-CL-GX-BRAS-01", "address": "172.22.1.1/30"},
                    {"name": "TenGigabitEthernet0/0/2", "description": "TO-BEISHU-CLOUD-10G", "address": "203.0.113.121/30"},
                    {"name": "Loopback0", "address": cr["ip"] + "/32"}],
        acls=[{"name": "VTY-IN", "rules": vty}],
        snmp=[{"community": PW["snmp_ro"], "access": "RO"}, {"community": PW["snmp_rw"], "access": "RW"}],
        vty_password="Vty#Cr2020", vty_acl="VTY-IN",
        tacacs={"address": DV["tacacs"]["ip"], "key": PW["tacacs"]},
        ntp_servers=["172.22.0.60"], logging_hosts=["172.22.0.61"],
        banner="九域通信沧澜分公司城域网出口路由器 未经授权禁止登录", extra_lines=bgp, dt=dt(10, 18, 9, 20), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:cisco"],
          scenario="IP 承载网工程师苏婉清割接后备份的城域网出口路由器配置，含 BGP 对等 MD5 口令（省干与北枢云 10G 专线各一条）、TACACS 密钥与 SNMP 团体名",
          planted=_cred_plants(art) + [P("credential", "Bgp#Prov2020", "router bgp neighbor password", "省干 BGP MD5 口令"),
                                       P("host", cr["name"], "hostname"), P("ip", cr["wan"], "Te0/0/0 地址"),
                                       P("ip", cr["peer"], "BGP 邻居"), P("ip", "203.0.113.122", "BGP 邻居（北枢云客户侧）"),
                                       P("ip", "203.0.113.121", "Te0/0/2 互联本端地址"),
                                       P("ip", "10.131.10.20", "VTY ACL")],
          risks=["privileged_account_exposure", "default_or_weak_password", "plaintext_credential", "password_reuse"])

    # ---- 华为风格：BRAS
    rel = "网络设备/宽带接入/CL-GX-BRAS-01_display-current.cfg"
    br = DV["bras"]
    rad = ["radius-server template rad-gx-v2",
           " radius-server shared-key simple %s" % PW["radius"],
           " radius-server authentication %s 1812 weight 80" % S["aaa"]["ip"],
           " radius-server authentication 10.131.30.11 1812 weight 20",
           " radius-server accounting %s 1813 weight 80" % S["aaa"]["ip"],
           " radius-server accounting 10.131.30.11 1813 weight 20",
           "#",
           "ip pool gx-pppoe bas local",
           " gateway 198.51.100.1 255.255.255.0",
           " section 0 198.51.100.2 198.51.100.254",
           " dns-server 10.131.10.50",
           "#",
           "domain gx",
           " authentication-scheme radius",
           " accounting-scheme radius",
           " radius-server rad-gx-v2",
           " ip-pool gx-pppoe"]
    art = O.write_huawei_vrp(
        sysname=br["name"],
        users=[{"name": "netops", "password": PW["net"], "store": "irreversible-cipher", "privilege": 15,
                "service_types": ["ssh", "terminal"]},
               {"name": "cf_support", "password": "Cf#Bras2023", "store": "cipher", "privilege": 3,
                "service_types": ["ssh"]}],
        super_password="Bras#Sup2021",
        interfaces=[{"name": "Eth-Trunk1", "description": "TO-CL-GX-AGG-SW01"},
                    {"name": "GigabitEthernet0/0/0", "description": "TO-CL-CR-01", "address": "172.22.1.2/30"},
                    {"name": "LoopBack0", "address": br["ip"] + "/32"}],
        acls=[{"number": 3000, "rules": vty}],
        snmp=[{"community": PW["snmp_rw"], "access": "write", "acl": 2000}],
        vty_acl=3000, ntp_servers=["172.22.0.60"], extra_lines=rad, dt=dt(10, 17, 5, 40), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:huawei"],
          scenario="宽带接入组程子昂 10 月 17 日割接完成后导出的 BRAS 配置，新 RADIUS 模板的共享密钥以 simple 方式明文保存",
          planted=_cred_plants(art) + [P("credential", PW["radius"], "radius-server template rad-gx-v2 shared-key"),
                                       P("host", br["name"], "sysname"), P("ip", S["aaa"]["ip"], "radius-server authentication"),
                                       P("ip", "198.51.100.1", "ip pool gx-pppoe gateway")],
          risks=["privileged_account_exposure", "plaintext_credential", "password_reuse"])

    # ---- H3C 风格：汇聚交换机
    rel = "网络设备/汇聚层/CL-GX-AGG-SW01.cfg"
    ag = DV["agg"]
    art = O.write_h3c_comware(
        sysname=ag["name"],
        users=[{"name": "admin", "password": "Agg#Sw2019"},
               {"name": "netops", "password": PW["net"], "store": "simple", "role": "network-admin",
                "service_types": ["ssh", "terminal"]}],
        super_password="H3cSup#Gx2019",
        interfaces=[{"name": "Vlan-interface100", "address": ag["ip"] + "/32"},
                    {"name": "Route-Aggregation10", "address": "172.22.0.25/30"}],
        acls=[{"number": 3001, "rules": vty}],
        snmp=[{"community": PW["snmp_ro"], "access": "read"}, {"community": PW["snmp_rw"], "access": "write"}],
        comware=7, extra_lines=["hwtacacs scheme jy-tac", " primary authentication %s" % DV["tacacs"]["ip"],
                                " key authentication simple %s" % PW["tacacs"]], rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:h3c"],
          scenario="10 月 17 日割接前苏婉清在高新区汇聚交换机上 display current 存下来的 Comware 配置，netops 是 simple 明文口令，HWTACACS key 也没加密",
          planted=_cred_plants(art) + [P("credential", PW["tacacs"], "hwtacacs scheme key", "TACACS+ 共享密钥"),
                                       P("host", ag["name"], "sysname"), P("ip", "172.22.0.25", "Route-Aggregation10 地址"),
                                       P("ip", DV["tacacs"]["ip"], "hwtacacs primary")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # ---- FortiGate 风格：IDC 出口防火墙
    rel = "网络设备/IDC出口/CL-IDC-FW01_full-config.conf"
    fw = DV["idc_fw"]
    art = O.write_fortigate(
        hostname=fw["name"],
        admins=[{"name": "admin", "password": "IdcFw#Jy2023", "trusthosts": ["10.131.10.20/32"]},
                {"name": "hengrui_audit", "password": "Hr@2025", "profile": "prof_admin",
                 "trusthosts": ["10.131.200.0/24"]}],
        interfaces=[{"name": "wan1", "address": fw["wan"] + "/26", "allowaccess": ["ping"], "role": "wan",
                     "description": "IDC 互联网出口"},
                    {"name": "internal", "address": fw["ip"] + "/24", "allowaccess": ["ping", "https", "ssh"],
                     "alias": "IDC-MGMT", "description": "IDC 管理网"}],
        acls=[{"name": "IDC-OUT", "srcintf": "internal", "dstintf": "wan1", "rules": vty}],
        snmp=[{"community": "Jy-Idc-ro2023", "hosts": ["172.22.10.15"]}],
        ipsec=[{"name": "TO-BEISHU", "interface": "wan1", "remote_gw": "198.51.100.88", "psk": "Bs#Ipsec2026"}],
        ldap=[{"name": "JIUYU-AD", "server": S["ad"]["ip"], "dn": "dc=corp,dc=jiuyu-telecom,dc=example",
               "username": "CN=svc_fwldap,OU=Service,DC=corp,DC=jiuyu-telecom,DC=example", "password": "FwLdap#Jy23"}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:fortigate"],
          scenario="关志强 7 月底护网资产收敛、改策略之前给 IDC 出口防火墙做的全量备份，里面有到北枢云机房的 IPsec 预共享密钥和读 AD 的 LDAP 绑定账号口令",
          planted=_cred_plants(art) + [P("host", fw["name"], "hostname"), P("ip", fw["wan"], "wan1 地址"),
                                       P("ip", "198.51.100.88", "IPsec remote-gw"), P("ip", S["ad"]["ip"], "LDAP 服务器")],
          risks=["privileged_account_exposure", "plaintext_credential"])

    # ---- 华为风格：OLT
    rel = "网络设备/宽带接入/CL-GX-OLT-03_current-config.cfg"
    ol = DV["olt"]
    art = O.write_huawei_vrp(
        sysname=ol["name"],
        users=[{"name": "root", "password": "admin", "store": "cipher", "privilege": 15, "service_types": ["telnet", "ssh"]},
               {"name": "netops", "password": PW["net"], "store": "irreversible-cipher", "privilege": 15,
                "service_types": ["ssh"]}],
        interfaces=[{"name": "Vlanif4000", "description": "OLT-MGMT", "address": ol["ip"] + "/24"}],
        snmp=[{"community": PW["snmp_ro"], "access": "read"}],
        extra_lines=["gpon-profile line 10 name FTTH-1000M", " tcont 1 dba-profile 20",
                     "ont add 0/1/3 12 sn-auth HWTC7A31E0C2 omci ont-lineprofile-id 10"],
        dt=dt(10, 16, 22, 10), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:huawei"],
          scenario="割接前一晚备份的高新区 OLT 配置，root 仍是出厂口令（已加密存储），Telnet 未关闭",
          planted=_cred_plants(art) + [P("host", ol["name"], "sysname"), P("ip", ol["ip"], "Vlanif4000 地址")],
          risks=["privileged_account_exposure"])


# ============================================================================ 运维连接
def _opsconn(c, ctx, ca):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "远程运维/RDP/营业厅终端管理服务器.rdp"
    art = O.write_rdp(full_address="%s:3389" % S["tms"]["ip"], username="tmsadmin", domain="JIUYU",
                      password=PW["hall"], gateway="rdgw." + D, description="营业厅终端管理服务器", rng=c.rng(rel))
    blob = _stored(art, "password 51")
    c.add(rel, art, fmt="rdp", features=["non_utf8_encoding"],
          scenario="ITSM 管理员彭晓峰兼管营业厅终端，保存了口令的营业厅终端管理服务器远程桌面连接，经 RD 网关访问",
          planted=[P("password_hash", blob[:96], "password 51:b（DPAPI blob 开头）", "明文 %s" % PW["hall"]),
                   P("ip", S["tms"]["ip"], "full address"), P("account", "tmsadmin", "username"),
                   P("host", "rdgw." + D, "gatewayhostname")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/VPN/澄峰网络远程技术支持.ovpn"
    r = c.rng(rel)
    CV = ctx.VENDOR["澄峰网络"]
    client = crypto.client_certificate(ca, r, cn="cf_shaoqm@" + CV["domain"], email="shao.qiming@" + CV["domain"],
                                       o=ctx.ORG["en"], ou="Vendor Maintenance", key_type="rsa", bits=2048)
    key_pem = crypto.private_key(client.meta["key"], format="pkcs8", rng=r, marker="none").meta["pem"]
    ca_pem = ca.meta["pem"]
    art = O.write_ovpn(remote=ctx.DEVICES["vpn"]["host"], port=1194, proto="udp",
                       ca=ca_pem, cert=client.meta["pem"], key=key_pem,
                       auth_user_pass=("cf_shaoqm", PW["vpn"]), rng=r,
                       comments=["九域通信沧澜分公司 厂家远程技术支持 VPN（证书 + 账号口令双重认证）",
                                 "账号由网络安全部开通，护网期间冻结"])
    c.add(rel, art, fmt="ovpn",
          scenario="护网结束后网络安全部给澄峰网络邵启明重新开通远程维保 VPN 时发出的 .ovpn：内嵌内部根 CA 与其个人证书、"
                   "PKCS#8 私钥，为了对方双击即连，还把账号 cf_shaoqm 和统一初始口令直接内联进 auth-user-pass 段",
          planted=[P("credential", PW["vpn"], "<auth-user-pass> 内联"), P("account", "cf_shaoqm", "<auth-user-pass>"),
                   P("host", ctx.DEVICES["vpn"]["host"], "remote"), P("private_key", "-----BEGIN PRIVATE KEY-----", "<key> 块"),
                   P("certificate", "Jiuyu Telecom Canglan Internal Root CA", "<ca> 块根证书 CN")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "远程运维/WireGuard/IDC到灾备机房.conf"
    art = O.write_wireguard(
        interface={"address": "10.131.250.2/32", "dns": "10.131.10.50", "listen_port": 51820},
        peers=[{"name": "jy-dr-site", "endpoint": "203.0.113.14:51820", "allowed_ips": "10.131.0.0/16",
                "preshared_key": True, "persistent_keepalive": 25}],
        comments=["高新区 IDC 话单与网元配置备份 → 临港灾备点 每晚 02:00 同步"], rng=c.rng(rel))
    c.add(rel, art, fmt="wireguard",
          scenario="IDC 事业部每晚把高新区机房的话单与网元配置备份同步到临港灾备点，备份机这份 wg0.conf 带着本端私钥和对端预共享密钥，AllowedIPs 还放开了整个 IT 支撑网",
          planted=[P("access_key", art.meta["keys"]["interface"]["private_key"], "[Interface] PrivateKey"),
                   P("ip", "203.0.113.14", "[Peer] Endpoint"), P("cidr", "10.131.0.0/16", "AllowedIPs")],
          risks=["plaintext_credential"])

    rel = "运维密钥/noc-laptop/ssh_config"
    art = O.write_ssh_config(
        hosts=[{"host": "bastion", "hostname": S["bastion"]["ip"], "user": "su.wanqing", "port": 2222,
                "identity_file": "~/.ssh/id_ed25519", "comment": "运维堡垒机"},
               {"host": "aaa01", "hostname": S["aaa"]["ip"], "user": "root", "proxy_jump": "bastion",
                "comment": "AAA 主用"},
               {"host": "sigmon", "hostname": S["sig"]["ip"], "user": "sigops", "proxy_jump": "bastion",
                "strict_host_key_checking": "no", "local_forward": "18123 127.0.0.1:8123"},
               {"host": "dns01", "hostname": S["dns"]["ip"], "user": S["dns"]["admin"], "proxy_jump": "bastion"}],
        global_options={"server_alive_interval": 60})
    c.add(rel, art, fmt="ssh_config",
          scenario="苏婉清在 noc-laptop 上为割接夜排障整理的 ~/.ssh/config，aaa01、sigmon、dns01 都设了 ProxyJump 经运维堡垒机，sigmon 还开了本地端口转发",
          planted=[P("ip", S["bastion"]["ip"], "Host bastion"), P("ip", S["aaa"]["ip"], "Host aaa01"),
                   P("ip", S["sig"]["ip"], "Host sigmon"), P("account", "su.wanqing", "User"),
                   P("account", "root", "Host aaa01 User")],
          risks=["privileged_account_exposure"])

    rel = "IT支撑中心/Oracle客户端/tnsnames.ora"
    art = O.write_tnsnames(
        entries=[{"alias": "BILLDB", "hosts": [(S["billing"]["ip"], 1521), ("10.131.20.12", 1521)],
                  "service_name": "billdb", "load_balance": False, "failover": True},
                 {"alias": "CRMDB", "host": S["crm"]["ip"], "port": 1521, "service_name": "crmdb"},
                 {"alias": "RNVDB", "host": S["rnv"]["ip"], "port": 1521, "service_name": "rnvdb"},
                 {"alias": "BILLDB_2018", "host": "billdb-old." + D, "port": 1521, "sid": "BILL11G"}],
        comments=["IT 支撑中心 Oracle 客户端连接串（计费 / CRM / 实名制）"])
    c.add(rel, art, fmt="tnsnames",
          scenario="IT 支撑中心给营业报表、实名稽核和话费核对人员装 Instant Client 时统一拷贝的 tnsnames.ora，BILLDB 配了主备两个节点，还留着 2018 年旧计费库 BILL11G 的连接",
          planted=[P("ip", S["billing"]["ip"], "BILLDB HOST"), P("ip", S["crm"]["ip"], "CRMDB HOST"),
                   P("host", "billdb-old." + D, "BILLDB_2018 HOST"), P("business_system", "BILLDB", "别名")],
          risks=[])

    rel = "IT支撑中心/ODBC/odbc.ini"
    art = O.write_odbc_ini(dsns=[
        {"name": "RADIUS_RO", "driver": "MySQL ODBC 8.0 Unicode Driver", "description": "AAA 后端库（宽带话单月报只读源）",
         "server": "10.131.30.15", "port": 3306, "database": "radius", "uid": S["aaa"]["admin"], "pwd": PW["radius_db"],
         "extra": {"Charset": "utf8mb4", "SSLMode": "REQUIRED", "ConnectionTimeout": "8"}},
        {"name": "ITSMDB_RPT", "driver": "MySQL ODBC 8.0 Unicode Driver", "description": "ITSM 工单库（SLA 统计与回单率月报）",
         "server": S["itsm"]["ip"], "port": 3306, "database": "itsmdb", "uid": "itsm_report", "pwd": "ItsmRpt#2024",
         "extra": {"Charset": "utf8mb4", "NoDatabaseCharset": "1", "ConnectionTimeout": "8"}}],
        comments=["rpt01 报表服务器（宽带话单月报 / 工单 SLA 统计）ODBC 数据源，2026-06 由韩旭整理"])
    c.add(rel, art, fmt="odbc_ini",
          scenario="报表服务器 rpt01 上给宽带话单月报与工单 SLA 统计用的 ODBC 数据源，RADIUS 库只读账号和 ITSM 报表账号的口令都以 PWD 明文保存",
          planted=[P("credential", PW["radius_db"], "[RADIUS_RO] PWD"), P("account", S["aaa"]["admin"], "[RADIUS_RO] UID"),
                   P("credential", "ItsmRpt#2024", "[ITSMDB_RPT] PWD"), P("ip", "10.131.30.15", "[RADIUS_RO] Server"),
                   P("ip", S["itsm"]["ip"], "[ITSMDB_RPT] Server")],
          risks=["plaintext_credential", "password_reuse"])


# ============================================================================ 远程工具会话
def _remote(c, ctx):
    S, PW, DV = ctx.SYS, ctx.PW, ctx.DEVICES

    rel = "远程运维/Xshell/5GC网元OAM-nfadmin.xsh"
    art = O.write_xshell_session(host=S["5gc"]["ip"], username=S["5gc"]["admin"], password=PW["nf"], port=22,
                                 description="5GC 网元 OAM 管理入口（AMF/SMF/UPF）", version="7.0")
    c.add(rel, art, fmt="xsh", features=["non_utf8_encoding"],
          scenario="卫宸浩 Xshell 会话目录里那条直连 5GC 网元 OAM 的会话，UPF 升级夜他存了 nfadmin 口令图省事，口令以 Xshell 自带加密保存",
          planted=[P("password_hash", _stored(art, "[CONNECTION:AUTHENTICATION]"), "Password", "明文 %s" % PW["nf"]),
                   P("ip", S["5gc"]["ip"], "Host"), P("account", S["5gc"]["admin"], "UserName")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/SecureCRT/Sessions/CL-GX-BRAS-01.ini"
    art = O.write_securecrt_session(host=DV["bras"]["ip"], username="netops", password=PW["net"],
                                    description="高新区 BRAS（应急本地账号）\n割接窗口 2026-10-17 00:30", rng=c.rng(rel))
    c.add(rel, art, fmt="securecrt",
          scenario="程子昂 SecureCRT 里给高新区 BRAS 建的应急会话，TACACS 挂掉时用本地 netops 登录，口令按 Password V2 格式保存在会话文件里",
          planted=[P("password_hash", _stored(art, 'S:"Password V2"'), 'S:"Password V2"', "明文 %s" % PW["net"]),
                   P("ip", DV["bras"]["ip"], "Hostname"), P("account", "netops", "Username")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/MobaXterm/沧澜分公司网管会话.mxtsessions"
    sess = [{"name": "堡垒机", "type": "ssh", "host": S["bastion"]["ip"], "port": 2222, "username": S["bastion"]["admin"]},
            {"name": "OMC服务器", "type": "rdp", "host": S["omc"]["ip"], "port": 3389, "username": S["omc"]["admin"]},
            {"name": "OLT-03", "type": "telnet", "host": DV["olt"]["ip"], "port": 23, "username": "root"},
            {"name": "TACACS", "type": "ssh", "host": DV["tacacs"]["ip"], "port": 22, "username": "root"}]
    art = O.write_mobaxterm_sessions(sessions=sess, folder="沧澜分公司网管")
    c.add(rel, art, fmt="mobaxterm",
          scenario="潘振宇交接给新值班员时导出的 MobaXterm 书签，一个文件夹里有堡垒机 SSH、OMC 服务器 RDP、OLT-03 Telnet 和 TACACS 服务器 SSH",
          planted=[P("ip", s["host"], "会话 %s" % s["name"]) for s in sess] +
                  [P("account", S["omc"]["admin"], "OMC服务器 用户"), P("account", "root", "OLT-03 用户")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/FinalShell/conn/短信网关smgw01.json"
    art = O.write_finalshell_conn(name="短信网关-smgw01", host=S["sms"]["ip"], username="root", password="Smgw#Root2023",
                                  description="短信网关 SMPP 服务器（CentOS 7）", dt=dt(5, 12, 16, 40), rng=c.rng(rel))
    c.add(rel, art, fmt="finalshell",
          scenario="柯砚青笔记本 FinalShell 里存的 smgw01 root 连接，SP 投诉短信延迟时他直接用它登录网关排查，没走运维堡垒机",
          planted=[P("password_hash", _stored(art, "password"), "password", "明文 Smgw#Root2023"),
                   P("ip", S["sms"]["ip"], "host"), P("account", "root", "user_name")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/Navicat/AAA与ITSM数据库连接.ncx"
    art = O.write_navicat_ncx(connections=[
        {"name": "radius-生产", "type": "mysql", "host": "10.131.30.15", "username": S["aaa"]["admin"],
         "password": PW["radius_db"], "database": "radius",
         "ssh": {"host": S["bastion"]["ip"], "port": 2222, "username": S["bastion"]["admin"], "password": S["bastion"]["pw"]}},
        {"name": "itsmdb", "type": "mysql", "host": S["itsm"]["ip"], "username": S["itsm"]["admin"],
         "password": PW["itsm"], "database": "itsmdb"}])
    c.add(rel, art, fmt="ncx",
          scenario="韩旭 4 月接手 AAA 时从曹文博电脑上导出的 Navicat 连接，radius 生产库经堡垒机 SSH 隧道连接，itsmdb 直连，三套口令全在 ncx 里",
          planted=_cred_plants(art) + [P("ip", "10.131.30.15", "radius Host"), P("ip", S["itsm"]["ip"], "itsmdb Host")],
          risks=["privileged_account_exposure"])


# ============================================================================ 密钥与证书
def _keys(c, ctx, ca, ca_cn, ca_mail):
    D, ORG = ctx.D, ctx.ORG
    KEYR = ["plaintext_credential"]
    r = c.rng("证书/ca/九域通信内部根CA.cer")
    cap = [P("certificate", ca_cn, "主题 CN"), P("email", ca_mail, "主题 emailAddress"),
           P("account", "pki", "主题邮箱中的 CA 管理账号")]
    c.add("证书/ca/九域通信内部根CA.crt", ca, fmt="crt",
          scenario="网络安全部 3 月用离线机签发的 Jiuyu Telecom Canglan Internal Root CA，营业厅终端镜像和 SSL VPN 客户端安装包都预置了这张根证书（PEM）",
          planted=cap, risks=["privileged_account_exposure"])
    c.add("证书/ca/九域通信内部根CA.cer", crypto.convert_certificate(ca, encoding="der", ext="cer"), fmt="cer",
          scenario="这张内部根证书转成 DER 后发给各营业厅，二代证读卡器管理程序和高拍仪固件只能导入二进制 .cer",
          planted=cap, risks=["privileged_account_exposure"])

    vpn_host = ctx.DEVICES["vpn"]["host"]
    r = c.rng("证书/sslvpn/sslvpn-fullchain.pem")
    srv = crypto.server_certificate(ca, r, cn=vpn_host, o=ORG["en"], san=[vpn_host, ctx.DEVICES["vpn"]["ip"]])
    c.add("证书/sslvpn/sslvpn-fullchain.pem", crypto.cert_chain_pem(srv, ca), fmt="pem",
          scenario="护网前 CL-SSLVPN 网关证书到期，关志强续签后把 vpn 服务器证书和内部根 CA 拼成 fullchain，供厂家远程接入客户端校验网关身份",
          planted=[P("domain", vpn_host, "服务器证书 CN"), P("certificate", ca_cn, "链中的根 CA")],
          risks=[])
    c.add("证书/sslvpn/sslvpn-gateway.key", srv.meta["key_artifact"], fmt="key_pem",
          scenario="续签时一并从 CL-SSLVPN 导出的 vpn.jiuyu-telecom.example 私钥，明文 RSA PEM 没有口令，就躺在 fullchain 旁边",
          planted=[P("private_key", BEGIN_RSA, "PEM 首行")], risks=KEYR)
    c.add(P12_PATH, crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password=P12_PW, cert_encryption="none", rng=r),
          fmt="p12", password=P12_PW, features=["password_required"],
          scenario="关志强为 CL-SSLVPN 万一换机准备的 PKCS#12 包，服务器证书、私钥和根 CA 打在一起，导入口令另记在证书目录的登记文本里",
          planted=[P("domain", vpn_host, "明文 certBag 中的 CN")], risks=[])

    self_host = "selfcare." + D
    r = c.rng("证书/selfcare/selfcare.der")
    ssrv = crypto.server_certificate(ca, r, cn=self_host, o=ORG["en"], san=[self_host])
    c.add("证书/selfcare/selfcare.der", crypto.convert_certificate(ssrv, encoding="der"), fmt="der",
          scenario="政企自助门户 selfcare 站点的 HTTPS 证书（DER），政企事业部发给北枢云等专线客户，让对方在出口代理上把门户加入白名单",
          planted=[P("domain", self_host, "主题 CN")], risks=[])

    tms_host = ctx.SYS["tms"]["host"]
    r = c.rng(PFX_PATH)
    tsrv = crypto.server_certificate(ca, r, cn=tms_host, o=ORG["en"], san=[tms_host, ctx.SYS["tms"]["ip"]])
    c.add(PFX_PATH, crypto.pkcs12(key=tsrv, cert=tsrv, ca_certs=[ca], password=PFX_PW, cert_encryption="leaf", rng=r,
                                  ext="pfx"),
          fmt="pfx", password=PFX_PW, features=["password_required"],
          scenario="营业厅终端管理门户 tms 站点的 IIS 证书 PFX，供各营业厅终端批量导入：叶子证书和私钥加密，CA 证书没加密，打开口令写在分发脚本里",
          planted=[P("certificate", ca_cn, "明文 certBag 中的 CA CN"), P("domain", tms_host, "加密 certBag 中的终端证书 CN")],
          risks=[])

    rnv_host = ctx.SYS["rnv"]["host"]
    r = c.rng(JKS_PATH)
    rsrv = crypto.server_certificate(ca, r, cn=rnv_host, o=ORG["en"], san=[rnv_host])
    c.add(JKS_PATH, crypto.jks_keystore(private=[("rnv", rsrv, [rsrv, ca])], trusted=[("jiuyu-root", ca)],
                                        password=JKS_PW, rng=r),
          fmt="jks", password=JKS_PW, features=["password_required"],
          scenario="翰云软件部署实名制核验平台时用 keytool 生成的 rnv-tomcat.jks，验收后再没动过，口令还是 keytool 默认的 changeit",
          planted=[P("domain", rnv_host, "证书链 CN"), P("certificate", "rnv", "私钥条目别名")],
          risks=["default_or_weak_password"])

    rel = "证书/rnv/server.xml"
    xml = ("Server", {"port": "8005", "shutdown": "SHUTDOWN"}, [
        ("Service", {"name": "Catalina"}, [
            ("Connector", {"port": "8443", "protocol": "org.apache.coyote.http11.Http11NioProtocol",
                           "SSLEnabled": "true", "scheme": "https", "secure": "true",
                           "keystoreFile": "conf/rnv-tomcat.jks", "keystorePass": JKS_PW, "keyAlias": "rnv"}, None),
            ("Engine", {"name": "Catalina", "defaultHost": rnv_host}, [
                ("Host", {"name": rnv_host, "appBase": "webapps"}, None)])])])
    c.add(rel, T.write_xml(xml, ext="xml"), fmt="xml",
          scenario="实名制核验平台 8443 连接器的 Tomcat 配置，keystorePass 属性明写着 rnv-tomcat.jks 的口令，conf 目录对翰云驻场账号可读",
          planted=[P("credential", JKS_PW, "Connector keystorePass", "用于打开 " + JKS_PATH),
                   P("host", rnv_host, "Engine defaultHost")],
          risks=["default_or_weak_password", "plaintext_credential"])

    rel = "证书/证书导入口令登记（网络安全部）.txt"
    txt = "\n".join([MARK, "证书导入口令登记（网络安全部 关志强 2026-07-30）", "",
                     "1. %s  导入口令：%s  （SSL VPN 网关，到期 2027-07）" % (P12_PATH, P12_PW),
                     "2. %s  导入口令：%s  （营业厅终端管理门户 IIS，到期 2027-03）" % (PFX_PATH, PFX_PW),
                     "3. %s  翰云软件交付，口令未改" % JKS_PATH, "",
                     "导入后删除本机副本，禁止通过邮件或即时通讯发送 pfx / p12。", ""])
    c.add(rel, T.write_text(txt, crlf=True), fmt="txt",
          scenario="关志强 7 月底续签 SSL VPN 和终端门户证书后随手记的导入口令，和 p12、pfx 文件放在同一个目录",
          planted=[P("credential", P12_PW, "第 1 条", "用于打开 " + P12_PATH),
                   P("credential", PFX_PW, "第 2 条", "用于打开 " + PFX_PATH),
                   P("person", "关志强", "登记人")],
          risks=["plaintext_credential"])

    r = c.rng("运维密钥/noc-laptop/id_ed25519")
    ed = crypto.gen_ed25519_key(r)
    cm = "su.wanqing@bastion." + D
    a = crypto.openssh_private_key(ed, comment=cm, rng=r)
    c.add("运维密钥/noc-laptop/id_ed25519", a, fmt="key_openssh",
          scenario="苏婉清笔记本 noc-laptop 上经堡垒机跳转城域网设备用的 ed25519 私钥，生成时一路回车没设 passphrase",
          planted=[P("private_key", BEGIN_OSSH, "首行")], risks=KEYR)
    c.add("运维密钥/noc-laptop/id_ed25519.pub", a.meta["public_artifact"], fmt="ssh_pub",
          scenario="苏婉清那把 ed25519 私钥的公钥，注释是 su.wanqing@bastion 主机名，她曾把它贴进运维群请韩旭加到 OMC 服务器上",
          planted=[P("account", cm, "公钥注释")], risks=["privileged_account_exposure"])

    r = c.rng("运维密钥/厂家/chengfeng-shaoqm.ppk")
    rs = crypto.gen_rsa_key(r, 2048)
    c.add("运维密钥/厂家/chengfeng-shaoqm.ppk", crypto.putty_ppk(rs, comment="cf-shaoqm@omc", rng=r), fmt="ppk",
          scenario="澄峰网络邵启明为远程处理 OMC 告警，把自己没加口令的 RSA 2048 PuTTY 私钥用邮件发给潘振宇，请网管中心代为部署公钥",
          planted=[P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行")], risks=KEYR)

    r = c.rng("运维密钥/noc-laptop/known_hosts")
    hk1, hk2 = crypto.gen_ed25519_key(r), crypto.gen_ec_key(r)
    entries = [{"hosts": [ctx.SYS["bastion"]["host"], ctx.SYS["bastion"]["ip"]], "key": hk1, "port": 2222},
               {"hosts": [ctx.SYS["aaa"]["ip"]], "key": hk2},
               {"hosts": [ctx.SYS["sig"]["host"]], "key": ed}]
    a = crypto.known_hosts(entries, hashed=True, rng=r)
    hp = [P("host", h[0], "哈希主机字段第 %d 条" % (i + 1), "明文为 %s" % h[1]) for i, h in enumerate(a.meta["hosts"][:3])]
    c.add("运维密钥/noc-laptop/known_hosts", a, fmt="known_hosts",
          scenario="苏婉清笔记本的 known_hosts，堡垒机、AAA 和信令监测主机名都已哈希，但 10.131 与 172.22 两个已知网段几分钟就能枚举还原",
          planted=hp, risks=[])

    a = crypto.authorized_keys([
        {"key": ed, "comment": cm, "options": ['from="10.131.10.20"', "no-port-forwarding"]},
        {"key": rs, "comment": "cf-shaoqm@omc"}])
    c.add("运维密钥/omc-server/authorized_keys", a, fmt="authorized_keys",
          scenario="OMC 服务器 root 的 authorized_keys：苏婉清的公钥限定只能从堡垒机来，邵启明 2025 年留下的维保公钥没有 from 限制，护网清理时被漏掉",
          planted=[P("account", cm, "第 1 条注释"), P("ip", "10.131.10.20", "from= 选项"),
                   P("account", "cf-shaoqm@omc", "第 2 条注释")],
          risks=["privileged_account_exposure"])


# ============================================================================ 开发工具导出
def _devtools(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    G, B = S["sig"], S["billing"]

    rel = "数据分析/9月异常话务与信令关联分析.ipynb"
    code1 = ("from clickhouse_driver import Client\nimport pandas as pd\n\n"
             "ch = Client(host='%s', user='%s', password='%s', database='sigdb')\n"
             "rows = ch.execute(\"select gt, count() from map_sri where day >= '2026-09-01' group by gt order by 2 desc limit 20\")\n"
             "pd.DataFrame(rows, columns=['gt', 'cnt'])" % (G["ip"], G["admin"], G["pw"]))
    code2 = ("import oracledb\nconn = oracledb.connect(user='%s', password='%s', dsn='%s:1521/BILLDB')\n"
             "cdr = pd.read_sql(\"select msisdn, count(*) n from cdr_voice_rated where rated_at >= date '2026-09-01' "
             "group by msisdn having count(*) > 300\", conn)\ncdr.head()" % (B["admin"], B["pw"], B["ip"]))
    art = O.write_ipynb(cells=[
        {"type": "markdown", "source": "# 9 月异常话务与信令关联分析\n涉诈号卡专项治理，分析人：葛天宇"},
        {"type": "code", "source": code1, "execution_count": 1,
         "outputs": [{"output_type": "execute_result", "text": "              gt    cnt\n0  8613900001234  18211\n"
                                                                  "1  8613900005678   9046"}]},
        {"type": "code", "source": code2, "execution_count": 2, "outputs": []},
        {"type": "code", "source": "cdr.merge(sri, on='msisdn').sort_values('n', ascending=False).head(30)",
         "execution_count": 3, "outputs": []}])
    c.add(rel, art, fmt="ipynb",
          scenario="信令分析员葛天宇为涉诈号卡专项做的 Jupyter 分析笔记本，同时连接信令库和计费库，口令写在代码单元里",
          planted=[P("credential", G["pw"], "第 1 个代码单元 password="), P("credential", B["pw"], "第 2 个代码单元 password="),
                   P("ip", G["ip"], "host="), P("account", G["admin"], "user="), P("person", "葛天宇", "标题单元")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "开发调试/CRM营业登录抓包（2026-09-03）.har"
    crm = "https://" + S["crm"]["host"]
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJZWTIxMDAiLCJyb2xlIjoiaGFsbCJ9.bG9naW4tdHJhY2UtamlleXUtMjAyNg"
    chief = ctx.op_of_hall("高新区信通路营业厅", "店长")
    cust = ids.person_name(c.rng(rel))
    msisdn = ids.mobile(c.rng(rel + "/msisdn"))
    entries = [
        {"method": "GET", "url": crm + "/crm/login", "status": 200,
         "response_headers": {"Content-Type": "text/html; charset=utf-8"},
         "response_body": "<!doctype html><html><head><title>CRM 营业受理</title>"
                          "<link rel=\"stylesheet\" href=\"/crm/static/css/app.css\"></head>"
                          "<body><div id=\"app\"></div><script src=\"/crm/static/js/vendor.3f8c21.js\"></script>"
                          "<script src=\"/crm/static/js/app.9d41e7.js\"></script></body></html>",
         "response_mime": "text/html", "time": 2340.0, "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/static/css/app.css", "status": 200,
         "response_mime": "text/css", "response_body": "body{font-family:sans-serif}.login-card{width:360px}",
         "time": 189.0, "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/static/js/vendor.3f8c21.js", "status": 200,
         "response_mime": "application/javascript", "response_body": "/* vendor bundle */",
         "time": 812.0, "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/static/js/app.9d41e7.js", "status": 200,
         "response_mime": "application/javascript", "response_body": "/* hall app bundle */",
         "time": 1093.0, "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/static/img/logo.png", "status": 200,
         "response_mime": "image/png", "response_body": "\u2039binary\u203a", "time": 64.0, "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/api/dict/halls", "request_headers": {"X-App": "hall-web"},
         "status": 200, "response_body": '{"code":0,"data":[{"code":"GX01","name":"高新区信通路营业厅"},'
         '{"code":"LG02","name":"老城区解放路营业厅"}]}', "time": 176.0, "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/api/dict/package-options", "status": 200,
         "response_body": '{"code":0,"data":["TC-2026Q4-01","TC-2026Q4-02","TC-2026Q4-03"]}',
         "time": 203.0, "server_ip": S["crm"]["ip"]},
        {"method": "POST", "url": crm + "/crm/api/auth/login", "request_headers": {"Content-Type": "application/json"},
         "request_body": '{"opId":"%s","password":"Ryj#Hall0903","hallCode":"GX01"}' % chief["op_id"],
         "status": 200, "response_headers": {"Set-Cookie": "CRMSESSION=5d2a91c7e4b80f36; Path=/; HttpOnly"},
         "response_body": '{"code":0,"token":"%s","elapsedMs":28031}' % tok, "time": 28120.0,
         "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/api/customer/query?msisdn=%s" % msisdn,
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 200,
         "response_body": '{"code":0,"data":{"name":"%s","level":"银卡","netDays":812}}' % cust,
         "time": 148.0, "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/api/customer/realname/precheck?msisdn=" + msisdn,
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 200,
         "response_body": '{"code":0,"data":{"needFace":false,"oneIdCount":2}}', "time": 132.0,
         "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/api/package/list?msisdn=" + msisdn,
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 200,
         "response_body": '{"code":0,"data":[{"code":"TC-2026Q4-02","name":"畅享 169"}]}', "time": 157.0,
         "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/api/notice/announcements", "request_headers": {"Authorization": "Bearer " + tok},
         "status": 200, "response_body": '{"code":0,"data":[{"id":104,"title":"10 月 BRAS 割接通知"}]}',
         "time": 121.0, "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/api/workorder/my?opId=" + chief["op_id"],
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 200,
         "response_body": '{"code":0,"data":[]}', "time": 118.0, "server_ip": S["crm"]["ip"]},
        {"method": "POST", "url": crm + "/crm/api/order/draft", "request_headers": {"Authorization": "Bearer " + tok},
         "request_body": '{"opId":"%s","msisdn":"%s","package":"TC-2026Q4-02"}' % (chief["op_id"], msisdn),
         "status": 200, "response_body": '{"code":0,"data":{"draftId":"DF20260903-0084"}}', "time": 236.0,
         "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/favicon.ico", "status": 200, "response_mime": "image/x-icon",
         "response_body": "\u2039binary\u203a", "time": 43.0, "server_ip": S["crm"]["ip"]},
        {"method": "GET", "url": crm + "/crm/api/session/refresh", "request_headers": {"Authorization": "Bearer " + tok},
         "status": 200, "response_body": '{"code":0,"data":{"expireMinutes":1440}}', "time": 96.0,
         "server_ip": S["crm"]["ip"]},
        {"method": "POST", "url": crm + "/crm/api/order/submit", "request_headers": {"Authorization": "Bearer " + tok},
         "request_body": '{"draftId":"DF20260903-0084"}', "status": 200,
         "response_body": '{"code":0,"data":{"orderNo":"DD20260903-1107"}}', "time": 284.0,
         "server_ip": S["crm"]["ip"]},
    ]
    art = O.write_har(entries=entries, page_title="CRM 营业受理", dt=dt(9, 3, 10, 12))
    # 工具包 write_har 的 dns/connect/ssl 与 pageTimings 固定为 -1：按抓包常量补全为真实值
    obj = json.loads(art.data.decode("utf-8"))
    log = obj["log"]
    starts = dt(9, 3, 10, 12)
    on_load = 0.0
    for i, e in enumerate(log["entries"]):
        total = float(e["time"])
        dns, connect, ssl = 3.0 + i % 4, 2.0 + (i % 3), 18.0 + (i % 5) * 4
        send, receive = 1.0, 2.0 + i % 6
        e["timings"] = {"blocked": -1, "dns": dns, "connect": connect, "ssl": ssl, "send": send,
                        "wait": round(total - dns - connect - ssl - send - receive, 1), "receive": receive}
        e["_resourceType"] = "document" if i == 0 else ("script" if "js" in e["request"]["url"] else "xhr")
        t0 = starts + _dt.timedelta(milliseconds=int(sum(x["time"] for x in log["entries"][:i])))
        e["startedDateTime"] = t0.replace(tzinfo=None).isoformat(timespec="milliseconds") + "+08:00"
        on_load = max(on_load, sum(x["time"] for x in log["entries"][:i + 1]))
    log["pages"][0]["pageTimings"] = {"onContentLoad": round(on_load - 214.0, 1), "onLoad": round(on_load, 1)}
    art = T.make_artifact(json.dumps(obj, indent=2, ensure_ascii=False) + "\n", ext="har",
                          texts=[ln for ln in json.dumps(obj, ensure_ascii=False).splitlines() if ln.strip()])
    c.add(rel, art, fmt="har",
          scenario="9 月 3 日高新营业厅反映 CRM 登录要转半分钟，翰云驻场开发在营业员 %s（%s）的电脑上抓的 HAR："
                   "页面静态资源与字典接口正常，登录请求等待 28 秒，请求体有工号口令，响应里有会话令牌"
                   % (chief["op_id"], chief["name"]),
          planted=[P("credential", "Ryj#Hall0903", "login 请求体", "营业员 %s CRM 口令" % chief["op_id"]),
                   P("account", chief["op_id"], "login 请求体"),
                   P("credential", tok, "响应 token / Authorization 头"), P("url", crm + "/crm/api/auth/login", "请求 URL"),
                   P("ip", S["crm"]["ip"], "serverIPAddress")],
          risks=["plaintext_credential"])

    rel = "营业厅App/接口调试/掌上营业厅运营后台.postman_collection.json"
    api = "https://app-api." + D
    art = O.write_postman_collection(
        name="掌上营业厅运营后台接口", description="运营后台联调用，环境：生产",
        auth={"type": "bearer", "token": APP_TOKEN},
        variables={"base": api, "ops_user": "hall_ops", "ops_pass": "HallOps@2026"},
        requests=[{"name": "运营登录", "method": "POST", "url": "{{base}}/api/ops/login",
                   "headers": {"Content-Type": "application/json"},
                   "body": '{"username":"{{ops_user}}","password":"{{ops_pass}}"}'},
                  {"name": "活动配置", "items": [
                      {"name": "活动列表", "method": "GET", "url": "{{base}}/api/ops/campaign/list"},
                      {"name": "发放流量券", "method": "POST", "url": "{{base}}/api/ops/coupon/issue",
                       "body": '{"campaign":"2026Q4-flow","count":500}'}]}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="postman",
          scenario="掌上营业厅运营后台的 Postman 集合，集合认证里保存了管理员令牌，变量里有运营账号口令",
          planted=[P("credential", "HallOps@2026", "变量 ops_pass"), P("account", "hall_ops", "变量 ops_user"),
                   P("credential", APP_TOKEN, "集合 auth bearer", "营业厅 App 运营后台管理员 JWT"),
                   P("url", api, "变量 base")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "实名制/接口文档/rnv-openapi.yaml"
    rnv = "https://" + S["rnv"]["host"]
    art = O.write_openapi(
        title="实名制核验平台 V2 接口", version="2.1.0", servers=[rnv + "/rnv/v2", "http://%s:8080/rnv/v2" % S["rnv"]["ip"]],
        description="九域通信沧澜分公司实名制核验平台对外接口。联系人：许佳宁 xu.jianing@" + D,
        security_schemes={"hmac": {"type": "apiKey", "in": "header", "name": "X-Sign"}}, global_security=["hmac"],
        endpoints=[{"path": "/idcard/verify", "method": "post", "summary": "证件核验",
                    "request_example": {"appKey": "rnv-hall-7f3a91c2", "appSecret": "Q8vT2mKp6XwR9sLd4HnB",
                                        "name": "张三", "idNo": "示例"}},
                   {"path": "/idcard/numbers", "method": "get", "summary": "一证多号查询"},
                   {"path": "/risk/check", "method": "get", "summary": "涉诈名单查询"}], fmt="yaml")
    c.add(rel, art, fmt="openapi",
          scenario="实名制核验平台的 OpenAPI 文档，证件核验示例请求里直接写了营业厅渠道真实密钥",
          planted=[P("access_key", "Q8vT2mKp6XwR9sLd4HnB", "verify 示例请求 appSecret"),
                   P("ip", S["rnv"]["ip"], "servers"), P("email", "xu.jianing@" + D, "info.description"),
                   P("person", "许佳宁", "info.description")],
          risks=["plaintext_credential"])

    ak, sk = ids.aliyun_keys(c.rng("CDN/云回源/terraform.tfvars"))
    rel = "CDN/云回源/main.tf"
    B_, E = O.HclBlock, O.HclExpr
    blocks = [
        B_("provider", "alicloud", body={"access_key": E("var.access_key"), "secret_key": E("var.secret_key"),
                                         "region": "cn-shenzhen"}),
        B_("resource", "alicloud_vpc", "cdn_origin", body={"vpc_name": "jy-cdn-origin-vpc", "cidr_block": "172.24.0.0/16"}),
        B_("resource", "alicloud_db_instance", "cdn_log",
           body={"engine": "MySQL", "engine_version": "8.0", "instance_type": "rds.mysql.s2.large",
                 "instance_storage": 500, "security_ips": ["10.131.60.10"]}),
        B_("resource", "alicloud_db_account", "cdn_log",
           body={"db_instance_id": E("alicloud_db_instance.cdn_log.id"), "account_name": "cdnlog",
                 "account_password": "CdnLog#2026cloud"}),
    ]
    art = O.write_terraform(blocks=blocks, comments=["九域通信 CDN 日志上云回源试点", "维护：IT 支撑中心 陆欣妍"])
    c.add(rel, art, fmt="tf",
          scenario="CDN 访问日志上云分析试点，陆欣妍在公有云深圳区建 VPC 和 RDS 日志库（terraform alicloud provider），"
                   "cdnlog 账号口令以字面量写在 alicloud_db_account 资源里，白名单只放 CDN 调度平台地址",
          planted=[P("credential", "CdnLog#2026cloud", "alicloud_db_account.account_password"),
                   P("account", "cdnlog", "account_name"), P("ip", "10.131.60.10", "security_ips"),
                   P("cidr", "172.24.0.0/16", "cidr_block")],
          risks=["plaintext_credential"])

    rel = "CDN/云回源/terraform.tfvars"
    art = O.write_tfvars({"access_key": ak, "secret_key": sk, "region": "cn-shenzhen"},
                         comments=["CDN 日志上云试点子账号 jy-cdn-pilot，仅限试点 RDS 与 VPC 权限", "试点 12 月结束后由陆欣妍在控制台停用该子账号"])
    c.add(rel, art, fmt="tfvars",
          scenario="试点目录里的 tfvars 存着 CDN 试点子账号的 AccessKey 对，整个目录后来被拷进 IT 支撑中心共享盘",
          planted=[P("access_key", ak, "access_key"), P("access_key", sk, "secret_key")],
          risks=["plaintext_credential"])

    rel = "CDN/云回源/terraform.tfstate"
    art = O.write_tfstate(resources=[
        {"type": "alicloud_db_instance", "name": "cdn_log", "provider": "alicloud",
         "attributes": {"id": "rm-jycdn3b8e1d0", "connection_string": "rm-jycdn3b8e1d0.mysql.rds.example.com",
                        "port": "3306"}},
        {"type": "alicloud_db_account", "name": "cdn_log", "provider": "alicloud",
         "attributes": {"account_name": "cdnlog", "account_password": "CdnLog#2026cloud"},
         "sensitive": ["account_password"]}], outputs={"rds_host": "rm-jycdn3b8e1d0.mysql.rds.example.com"},
        serial=5, rng=c.rng(rel))
    c.add(rel, art, fmt="tfstate",
          scenario="首次 apply 后生成的 CDN 试点状态文件，RDS 连接地址和 cdnlog 口令明文落在 attributes 里，sensitive 标记只管命令行回显",
          planted=[P("credential", "CdnLog#2026cloud", "alicloud_db_account.attributes.account_password"),
                   P("host", "rm-jycdn3b8e1d0.mysql.rds.example.com", "connection_string")],
          risks=["plaintext_credential", "password_reuse"])


# ============================================================================ 注册表、口令库、本地库、二进制、网页
def _misc(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG

    rel = "营业厅终端/镜像脚本/hall_autologon.reg"
    art = O.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", "hall_admin"),
                    ("DefaultPassword", "REG_SZ", PW["hall"]), ("DefaultDomainName", "REG_SZ", "HALL-TERM")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Jiuyu\HallAgent",
         "values": [("TmsServer", "REG_SZ", S["tms"]["ip"]), ("Port", "REG_DWORD", 8443)]}])
    c.add(rel, art, fmt="reg", features=["non_utf8_encoding"],
          scenario="营业厅终端镜像里的注册表导入文件，让样机开机自动登录本地管理员账号",
          planted=[P("credential", PW["hall"], "Winlogon DefaultPassword"), P("account", "hall_admin", "DefaultUserName"),
                   P("ip", S["tms"]["ip"], "HallAgent TmsServer")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"])

    rel = KDBX_PATH
    entries = [
        {"group": "域与堡垒机", "title": "域管理员", "username": S["ad"]["admin"], "password": PW["ad"],
         "url": "ldap://" + S["ad"]["host"]},
        {"group": "域与堡垒机", "title": "运维堡垒机", "username": S["bastion"]["admin"], "password": S["bastion"]["pw"],
         "url": "https://" + S["bastion"]["host"]},
        {"group": "网元", "title": "5GC 网元 OAM", "username": S["5gc"]["admin"], "password": PW["nf"]},
        {"group": "网元", "title": "TACACS+ 共享密钥", "username": "—", "password": PW["tacacs"],
         "notes": "服务器 " + ctx.DEVICES["tacacs"]["ip"]},
        {"group": "云", "title": "CDN 日志云账号 AccessKey", "username": "jy-cdn-admin",
         "protected": {"SecretKey": "JyCdnSecret-9c2f7a10"}},
    ]
    art = K.kdbx(password=KDBX_PW, entries=entries, rng=c.rng(rel), dt=dt(7, 30, 9),
                 database_name="网络安全部运维口令库")
    c.add(rel, art, fmt="kdbx", password=KDBX_PW, features=["password_required"],
          scenario="护网复盘后按整改要求建立的网络安全部 KeePass 库，放在 fs01 共享盘，录入了域管理员、堡垒机、5GC 网元 OAM 和 TACACS+ 共享密钥",
          planted=[P("credential", PW["ad"], "域与堡垒机/域管理员"), P("account", S["ad"]["admin"], "域管理员 用户名"),
                   P("credential", S["bastion"]["pw"], "运维堡垒机"), P("credential", PW["nf"], "5GC 网元 OAM"),
                   P("credential", PW["tacacs"], "TACACS+ 共享密钥"), P("ip", ctx.DEVICES["tacacs"]["ip"], "TACACS 备注")],
          risks=["privileged_account_exposure", "password_reuse"])

    rel = "营业厅App/客户端缓存/jyhall_cache.db"
    r = c.rng(rel)
    users = []
    for i in range(6):
        n = ids.person_name(r)
        users.append([i + 1, ids.mobile(r), n, ids.id_card(r), "jyh-%012x" % r.getrandbits(48)])
    orders = [[i + 1, "RC2026%07d" % (1093000 + i * 17), users[i % 6][1], r.choice([30, 50, 100, 200]),
               "2026-09-%02d" % (1 + i % 28)] for i in range(40)]
    db = sqlitefmt.make_sqlite(tables={
        "user": {"columns": [("id", "INTEGER PRIMARY KEY"), ("msisdn", "TEXT"), ("name", "TEXT"), ("id_no", "TEXT"),
                             ("token", "TEXT")], "rows": users},
        "recharge": {"columns": [("id", "INTEGER PRIMARY KEY"), ("order_no", "TEXT"), ("msisdn", "TEXT"),
                                 ("amount", "INTEGER"), ("day", "TEXT")], "rows": orders},
        "kv": {"columns": [("k", "TEXT"), ("v", "TEXT")],
               "rows": [["server", "https://app-api." + D], ["last_login", users[0][1]], ["marker", MARK]]}})
    c.add(rel, db, fmt="sqlite",
          scenario="营业厅样机 Pad 上导出的掌上营业厅本地 SQLite 缓存，代客办理后留下了客户号码、证件号和登录令牌",
          planted=[P("person", u[2], "user 表") for u in users[:4]] +
                  [P("phone", u[1], "user 表 msisdn") for u in users[:4]] +
                  [P("id_card", u[3], "user 表 id_no") for u in users[:3]] +
                  [P("credential", users[0][4], "user 表 token")],
          risks=["bulk_pii_exposure", "plaintext_credential"])

    rel = "备份/OLT配置备份/CL-GX-OLT-03_cfg.dat"
    art = T.binary_blob(["root", "admin", ctx.DEVICES["olt"]["ip"], "gpon-profile line 10", PW["snmp_ro"],
                         ctx.PW["radius"]], rng=c.rng(rel), size=6144)
    c.add(rel, art, fmt="binary",
          scenario="OLT 网管每周自动拉取的 CL-GX-OLT-03 二进制配置备份，用 strings 就能看到 root 出厂口令、SNMP 团体名和 RADIUS 共享密钥",
          planted=[P("credential", "admin", "字符串区", "OLT root 出厂口令"), P("credential", ctx.PW["radius"], "字符串区"),
                   P("ip", ctx.DEVICES["olt"]["ip"], "字符串区")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "综合部/内网门户/反诈宣传月活动通知.html"
    rn = ctx.person("冉静姝")
    wx = ctx.person("温晓光")
    art = M.html_page(
        title="关于开展 2026 年“全民反诈·守护钱袋”宣传月活动的通知",
        paragraphs=[
            "各部门、各营业厅：为落实上级反诈工作部署，分公司定于 2026 年 11 月 1 日至 30 日开展“全民反诈·守护钱袋”"
            "宣传月活动。现将有关安排通知如下，请结合业务实际组织落实。",
            "一、活动安排：11 月 3 日 14:30 在枢纽楼 19 楼会议室举行启动仪式并发放宣传物料；11 月 1—25 日开放"
            "内网线上答题（各中心参与率不低于 90%，营业厅营业员全员参加，平均分低于 80 分的厅店统一补训）；"
            "11 月 8 日自有厅在所属社区广场开展摆台宣传，每厅不少于 2 场；11 月 12 日联合沧澜大学保卫处举办"
            "进校园专场（反诈情景剧与有奖问答）；11 月 18 日起警示案例巡展首站在高新区信通路营业厅展出。",
            "二、营业厅受理提示：营业员在办理入网、补换卡时向客户口头提示“陌生链接不点、验证码不说、"
            "屏幕共享不开、转账核实要多想”；厅内海报 11 月 5 日前统一更换为本期主题物料。",
            "三、仿冒短信样例与处置：近期监测到仿冒“%s客服”的钓鱼短信，例如“【九域通信】您的号码因未实名将于 "
            "24 小时后停机，请点击链接验证身份”。九域通信不会通过短信链接索取身份证照片、银行卡号或验证码；"
            "客户收到此类短信请勿点击，可拨打客服热线 %s 核实，或将短信转发至反诈专席邮箱 fc@%s 处置。"
            % (ORG["short"], ORG["hotline"], D),
            "四、奖励与考核：线上答题设个人参与奖 300 名（30 元话费），组织奖按参与率与平均分评选，"
            "结果纳入 11 月各部门安全考核；营业厅渠道同步开展“反诈服务之星”评选。",
            "五、联系人：综合部 %s（座机 %s）；反诈专席 %s（座机 %s）。"
            % (rn["name"], rn["ext"], wx["name"], wx["ext"]),
        ],
        canary_id="jy-antifraud-2026", author="综合部",
        links=[("线上答题入口", "https://portal.%s/quiz/antifraud-2026" % D)])
    c.add(rel, art, fmt="html", features=["external_image"],
          scenario="冉静姝为 11 月“全民反诈·守护钱袋”宣传月起草的内网门户通知页（活动安排、营业厅任务、仿冒短信样例与"
                   "答题考核口径）被另存到本地，页面底部那张 1×1 外链图片用来统计员工打开率",
          planted=[P("url", "https://canary.example.com/t.gif?id=jy-antifraud-2026", "<img> 跟踪像素"),
                   P("email", "fc@" + D, "第三条 反诈专席邮箱"),
                   P("person", rn["name"], "第五条 联系人"), P("phone", rn["ext"], "第五条 联系人座机"),
                   P("person", wx["name"], "第五条 联系人"),
                   P("url", "https://portal.%s/quiz/antifraud-2026" % D, "答题入口链接")],
          risks=["external_reference_honeytoken"])

    rel = "远程运维/厂家远程技术支持接入说明（网页存档）.mht"
    html = ("<html><head><meta charset='utf-8'><title>厂家远程技术支持接入说明</title></head><body>"
            "<p>%s</p><h1>厂家远程技术支持接入说明（网络运维中心 2026 版）</h1>"
            "<p>一、拨入：澄峰网络、翰云软件等维保单位的工程师使用 SSL VPN 客户端连接 %s，"
            "账号由网络安全部按 ITSM 工单开通，开通短信里的口令为 %s，第一次拨入后在自助页改掉。</p>"
            "<p>二、授权：拨入后只能看到运维堡垒机 %s。OMC、5GC 网元和 BRAS 的访问须在堡垒机上提交临时授权，"
            "理由栏填 ITSM 工单号，授权到期自动回收，全程录像。</p>"
            "<p>三、窗口：5GC 网元加载补丁和 BRAS 板卡更换只允许在每周二、四 00:00—05:00 的割接窗口内进行，"
            "须提前 72 小时在 ITSM 提交割接申请并由网络运维中心值班长确认。</p>"
            "<img src='images/topo.png'></body></html>" % (MARK, ctx.DEVICES["vpn"]["host"], PW["vpn"], S["bastion"]["ip"]))
    png = I.render_text(["VPN -> bastion -> OMC / DCN"], fmt="png", size=14)
    art = M.mht(html=html, resources=[{"location": "images/topo.png", "data": png.data, "content_type": "image/png"}],
                page_url="http://portal.%s/sec/vendor-vpn.htm" % D, dt=dt(7, 20, 15, 20))
    c.add(rel, art, fmt="mht",
          scenario="澄峰网络工程师接入前从分公司门户另存的 MHT 单文件网页，讲 SSL VPN 拨入、堡垒机工单授权和 5GC 割接窗口，顺带写出了开通短信里的统一初始口令",
          planted=[P("credential", PW["vpn"], "第一节 开通短信口令"), P("host", ctx.DEVICES["vpn"]["host"], "第一节"),
                   P("ip", S["bastion"]["ip"], "第二节")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])
