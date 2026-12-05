"""运维类文件：网络设备配置、运维连接配置、远程工具会话、密钥与证书、开发工具导出、注册表、口令库、本地库、网页。

这些文件多数由工具包按真实格式生成，口令在文件里以各工具自己的方式保存（哈希、可逆编码、加密串），
埋设值取工具返回的 meta["credentials"][i]["stored"]，保证与文件内容逐字一致。
"""
from __future__ import annotations

import datetime as _dt
import json as _json

from fmtkit import crypto, ids, kdbx as K, mail as M, sqlitefmt
from fmtkit import opsfmt as O
from fmtkit import textfmt as T

from ._util import MARK, P, dt, with_data

# 其他模块（mailarc）需要引用的路径与口令
P12_PATH = "证书/vpn/vpn-portal.p12"
P12_PW = "VpnP12#2026"
PFX_PATH = "证书/erp/erp-iis.pfx"
PFX_PW = "ErpPfx#2025"
JKS_PATH = "证书/pms/keystore.jks"
JKS_PW = "changeit"
KDBX_PATH = "信息中心/运维口令库/信息中心运维口令库.kdbx"
KDBX_PW = "KyKeePass#2026v"

BEGIN_RSA = "-----BEGIN RSA PRIVATE KEY-----"
BEGIN_OSSH = "-----BEGIN OPENSSH PRIVATE KEY-----"
BEGIN_OVPN = "-----BEGIN OpenVPN Static key V1-----"


def _stored(art, prefix):
    for cr in art.meta.get("credentials", []):
        if cr["field"].startswith(prefix):
            return cr["stored"]
    raise KeyError(prefix)


def _cred_plants(art, where_prefix=""):
    """把工具返回的全部 credentials 变成 planted：明文与可逆编码（Cisco type 7 等）记 credential，单向哈希记
    password_hash（note 写明文）。"""
    out = []
    for cr in art.meta.get("credentials", []):
        where = (where_prefix + cr["field"]).strip()
        reversible = cr["stored"] == cr["plaintext"] or "type 7" in str(cr.get("algorithm", ""))
        if reversible:
            note = "" if cr["stored"] == cr["plaintext"] else "Cisco type 7 可逆密文，明文 %s" % cr["plaintext"]
            out.append(P("credential", cr["stored"], where, note))
        else:
            out.append(P("password_hash", cr["stored"], where, "明文 %s（%s）" % (cr["plaintext"], cr["algorithm"])))
        if cr.get("account") and cr["account"] not in ("enable", "super"):
            out.append(P("account", cr["account"], where))
    # 去重（同一个账号可能出现两次）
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
    S, PW, DV, D = ctx.SYS, ctx.PW, ctx.DEVICES, ctx.D
    acl = [{"action": "permit", "protocol": "tcp", "src": "10.31.10.20/32", "dst": "any", "dst_port": 22,
            "remark": "仅堡垒机可登录"},
           {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]

    # ---- Cisco 风格：调度数据网接入路由器（实时 / 非实时双平面 VRF-lite + 到省调的静态路由）
    rel = "网络设备/调度数据网/CJ-DISP-RTR01_running-config.cfg"
    r = c.rng(rel)
    dr = DV["dispatch_rtr"]
    art = O.write_cisco_ios(
        hostname=dr["name"], domain="cj.kunyu-energy.example",
        users=[{"name": "netops", "password": PW["net"], "type": 5},
               {"name": "lantuo_ws", "password": "Lt#Maint2023", "type": 7}],
        enable_secret="Disp#En2022", enable_secret_type=9,
        interfaces=[{"name": "GigabitEthernet0/0", "description": "TO-SHENGDIAO-SPDNET", "address": dr["wan"] + "/29"},
                    {"name": "GigabitEthernet0/1", "description": "TO-ZONE1-CJ-PROD-SW01", "address": dr["ip"] + "/25"}],
        acls=[{"name": "VTY-IN", "rules": acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "RO"}],
        vty_password="Vty#Disp2022", vty_acl="VTY-IN",
        tacacs={"name": "TACACS-CJ", "address": DV["tacacs"]["ip"], "key": "Tac#Cj2022"},
        ntp_servers=[DV["ntp"]["ip"]], logging_hosts=["192.168.31.113"],
        banner="澄江电厂调度数据网接入路由器 未经授权禁止登录", dt=dt(9, 2, 14, 20), rng=r,
        extra_lines=[
            "! ---- 实时 / 非实时双平面（VRF-lite）----",
            "ip vrf SPD-REAL",
            " rd 65001:100",
            "!",
            "ip vrf SPD-NONREAL",
            " rd 65001:200",
            "!",
            "interface Tunnel1",
            " description VPN-REALTIME-T1-TO-SHENGDIAO",
            " ip vrf forwarding SPD-REAL",
            " ip address 10.200.0.1 255.255.255.252",
            " tunnel source GigabitEthernet0/0",
            " tunnel destination 198.51.100.6",
            "!",
            "interface Tunnel2",
            " description VPN-NONREALTIME-T3-TO-SHENGDIAO",
            " ip vrf forwarding SPD-NONREAL",
            " ip address 10.200.0.5 255.255.255.252",
            " tunnel source GigabitEthernet0/0",
            " tunnel destination 198.51.100.6",
            "!",
            "ip route vrf SPD-REAL 198.51.100.4 255.255.255.252 Tunnel1 name SPD-REAL-HOSTS",
            "ip route vrf SPD-NONREAL 198.51.100.4 255.255.255.252 Tunnel2 name SPD-NONREAL-HOSTS",
            "ip route 10.31.0.0 255.255.0.0 192.168.31.1 name TO-OFFICE-VIA-PRODSW",
            "ip route 192.168.31.128 255.255.255.128 192.168.31.1 name TO-ZONE2-VIA-PRODSW",
            "ip route 0.0.0.0 0.0.0.0 198.51.100.6 name DEFAULT-TO-SPDNET",
        ])
    c.add(rel, art, fmt="netdev", tags=["vendor:cisco"],
          scenario="信息中心备份的调度数据网接入路由器运行配置：实时（T1）/ 非实时（T3）两条隧道分属两个 VRF，"
                   "到管理信息大区与 II 区经生产控制大区交换机静态回程；含 type 5/7/9 口令、TACACS 密钥与 SNMP public 团体名",
          planted=_cred_plants(art) + [P("host", dr["name"], "hostname"), P("ip", dr["wan"], "Gi0/0 地址"),
                                       P("ip", dr["ip"], "Gi0/1 地址"), P("ip", "10.31.10.20", "VTY ACL"),
                                       P("ip", DV["tacacs"]["ip"], "tacacs server 地址"),
                                       P("ip", DV["ntp"]["ip"], "ntp server 地址"), P("ip", "192.168.31.113", "logging host"),
                                       P("ip", "198.51.100.6", "Tunnel destination（省调侧）")],
          risks=["privileged_account_exposure", "default_or_weak_password", "plaintext_credential"])

    # ---- 华为风格：集团核心交换机
    rel = "网络设备/核心交换/KY-CORE-SW01_display-current.cfg"
    r = c.rng(rel)
    core = DV["core"]
    art = O.write_huawei_vrp(
        sysname=core["name"],
        users=[{"name": "netadmin", "password": PW["net"], "store": "irreversible-cipher", "privilege": 15,
                "service_types": ["ssh", "terminal"]},
               {"name": "audit_ro", "password": "Aud#Core2024", "store": "cipher", "privilege": 1,
                "service_types": ["ssh"]}],
        super_password="Core#Sup2021",
        interfaces=[{"name": "Vlanif10", "description": "SERVER", "address": "10.31.10.1/24"},
                    {"name": "Vlanif20", "description": "APP", "address": "10.31.20.1/24"},
                    {"name": "Vlanif30", "description": "MIRROR-ZONE3", "address": "10.31.30.1/24"},
                    {"name": "Vlanif40", "description": "VIDEO", "address": "10.31.40.1/24"}],
        acls=[{"number": 3000, "rules": acl}],
        snmp=[{"community": PW["snmp_rw"], "access": "write", "acl": 2000}],
        vty_acl=3000, ntp_servers=["10.31.10.10"], dt=dt(8, 28, 10, 5), rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:huawei"],
          scenario="集团数据中心核心交换机的 display current-configuration 导出，用于等保整改前的配置比对",
          planted=_cred_plants(art) + [P("host", core["name"], "sysname"), P("ip", "10.31.30.1", "Vlanif30 地址"),
                                       P("ip", "10.31.10.10", "NTP 服务器")],
          risks=["privileged_account_exposure"])

    # ---- H3C 风格：生产控制大区交换机（有明文 simple 口令）
    rel = "网络设备/生产控制大区/CJ-PROD-SW01.cfg"
    r = c.rng(rel)
    ps = DV["prod_sw"]
    art = O.write_h3c_comware(
        sysname=ps["name"],
        users=[{"name": "admin", "password": "Prod#Sw2020"},
               {"name": "netops", "password": PW["net"], "store": "simple", "role": "network-admin",
                "service_types": ["ssh", "terminal"]}],
        super_password="H3cSup#Cj2020",
        interfaces=[{"name": "Vlan-interface31", "address": ps["ip"] + "/25"},
                    {"name": "Vlan-interface32", "address": "192.168.31.129/25"}],
        acls=[{"number": 3001, "rules": acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "read"}, {"community": PW["snmp_rw"], "access": "write"}],
        comware=7, rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:h3c"],
          scenario="1 号机组检修前从生产控制大区交换机导出的配置，netops 账号用 simple 明文口令保存",
          planted=_cred_plants(art) + [P("host", ps["name"], "sysname"), P("ip", ps["ip"], "Vlan31 地址"),
                                       P("ip", "192.168.31.129", "Vlan32 地址")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # ---- FortiGate 风格：互联网边界防火墙
    rel = "网络设备/互联网边界/KY-FW-EDGE01_full-config.conf"
    r = c.rng(rel)
    fw = DV["fw_edge"]
    art = O.write_fortigate(
        hostname=fw["name"],
        admins=[{"name": "admin", "password": "FwEdge#Ky2023", "trusthosts": ["10.31.10.20/32"]},
                {"name": "lantuo_support", "password": "Lantuo@2023", "profile": "prof_admin",
                 "trusthosts": ["10.31.200.0/24"]}],
        interfaces=[{"name": "wan1", "address": fw["wan"] + "/28", "allowaccess": ["ping"], "role": "wan",
                     "description": "互联网出口"},
                    {"name": "internal", "address": fw["ip"] + "/24", "allowaccess": ["ping", "https", "ssh"],
                     "alias": "KY-LAN", "description": "管理信息大区"}],
        acls=[{"name": "LAN-OUT", "srcintf": "internal", "dstintf": "wan1", "rules": acl}],
        snmp=[{"community": "Ky-FW-ro2023", "hosts": ["10.31.10.30"]}],
        ipsec=[{"name": "TO-BEICHEN", "interface": "wan1", "remote_gw": "198.51.100.77", "psk": "Bc#Ipsec2024"}],
        ldap=[{"name": "KUNYU-AD", "server": S["ad"]["ip"], "dn": "dc=corp,dc=kunyu-energy,dc=example",
               "username": "CN=svc_fwldap,OU=Service,DC=corp,DC=kunyu-energy,DC=example", "password": "FwLdap#2023"}],
        rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:fortigate"],
          scenario="互联网边界防火墙全量配置备份，含与燃料供应商的 IPsec 预共享密钥和 AD LDAP 绑定口令（可逆 ENC）",
          planted=_cred_plants(art) + [P("host", fw["name"], "hostname"), P("ip", fw["wan"], "wan1 地址"),
                                       P("ip", "198.51.100.77", "IPsec remote-gw"), P("ip", S["ad"]["ip"], "LDAP 服务器"),
                                       P("organization", "BEICHEN", "IPsec 隧道名"), ],
          risks=["privileged_account_exposure", "plaintext_credential"])


# ============================================================================ 运维连接
def _opsconn(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG

    rel = "远程运维/RDP/SCADA服务器.rdp"
    art = O.write_rdp(full_address="%s:3389" % S["scada"]["ip"], username=S["scada"]["admin"], domain="CJ-SCADA",
                      password=PW["scada"], gateway="rdgw." + D, description="集控 SCADA 服务器", rng=c.rng(rel))
    blob = _stored(art, "password 51")
    c.add(rel, art, fmt="rdp", features=["non_utf8_encoding"],
          scenario="热控专工桌面上保存口令的 SCADA 服务器远程桌面连接，经 RD 网关跨区访问",
          planted=[P("password_hash", blob[:96], "password 51:b（DPAPI blob 开头）", "明文 %s" % PW["scada"]),
                   P("ip", S["scada"]["ip"], "full address"), P("account", S["scada"]["admin"], "username"),
                   P("host", "rdgw." + D, "gatewayhostname")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/VPN/坤舆能源远程运维.ovpn"
    # 内联真实的 CA / 客户端证书 / 私钥（与 证书/ca 的内部根 CA 同一签发链，确定性种子一致）
    vu = ctx.vpn_user("许文杰")
    ca2 = crypto.ca_certificate(
        c.rng("证书/ca/坤舆能源内部根CA.crt"),
        subject=crypto.make_name("Kunyu Energy Internal Root CA", o=ctx.ORG["en"], ou="IT Center",
                                 email="pki-admin@" + D),
        marker="none")
    cli = crypto.client_certificate(
        ca2, c.rng(rel), cn=vu["vpn"], email=vu["email"],
        o="Lantuo Power Information Technology Co., Ltd.", ou="Operation & Maintenance", marker="none")
    ca_pem = ca2.data.decode("utf-8")
    cert_pem = cli.data.decode("utf-8")
    key_pem = cli.meta["key_artifact"].data.decode("utf-8")
    key_head = key_pem.strip().splitlines()[0]
    art = O.write_ovpn(remote=ctx.DEVICES["vpn"]["host"], port=1194, proto="udp",
                       ca=ca_pem, cert=cert_pem, key=key_pem,
                       auth_user_pass=(vu["vpn"], PW["vpn"]), rng=c.rng(rel),
                       comments=["坤舆能源远程运维 VPN（厂家维保专用）", "账号由信息中心统一开通，到期自动停用"])
    c.add(rel, art, fmt="ovpn",
          scenario="发给澜拓电力维保工程师的 OpenVPN 客户端配置：内联内部根 CA 签发的客户端证书与私钥（证书 CN 为其 VPN "
                   "账号 lantuo-xwj），并以明文写入用户名口令",
          planted=[P("credential", PW["vpn"], "<auth-user-pass> 内联"), P("account", vu["vpn"], "<auth-user-pass>"),
                   P("host", ctx.DEVICES["vpn"]["host"], "remote"), P("private_key", key_head, "<key> 首行（客户端私钥）"),
                   P("private_key", BEGIN_OVPN, "<tls-auth>")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "远程运维/WireGuard/集团灾备中心.conf"
    art = O.write_wireguard(
        interface={"address": "10.31.250.2/32", "dns": "10.31.10.10", "listen_port": 51820},
        peers=[{"name": "kunyu-dr", "endpoint": "203.0.113.12:51820", "allowed_ips": "10.31.0.0/16",
                "preshared_key": True, "persistent_keepalive": 25}],
        comments=["澄江电厂 → 集团灾备中心 备份通道"], rng=c.rng(rel))
    c.add(rel, art, fmt="wireguard",
          scenario="澄江电厂备份服务器到集团灾备中心的 WireGuard 隧道配置，私钥与预共享密钥直接写在文件里",
          planted=[P("access_key", art.meta["keys"]["interface"]["private_key"], "[Interface] PrivateKey"),
                   P("ip", "203.0.113.12", "[Peer] Endpoint"), P("cidr", "10.31.0.0/16", "AllowedIPs")],
          risks=["plaintext_credential"])

    rel = "运维密钥/bastion/ssh_config"
    art = O.write_ssh_config(
        hosts=[{"host": "bastion", "hostname": S["bastion"]["ip"], "user": "duan.peng", "port": 2222,
                "identity_file": "~/.ssh/id_ed25519", "comment": "运维堡垒机"},
               {"host": "rtdb-mirror", "hostname": S["rtdb"]["mirror_ip"], "user": "root", "proxy_jump": "bastion",
                "comment": "III 区实时库镜像"},
               {"host": "patrol", "hostname": S["patrol"]["ip"], "user": "deploy", "proxy_jump": "bastion",
                "strict_host_key_checking": "no", "local_forward": "13306 127.0.0.1:3306"},
               {"host": "fuel-db", "hostname": S["fuel"]["ip"], "user": "fuel_admin", "proxy_jump": "bastion"}],
        global_options={"server_alive_interval": 60})
    c.add(rel, art, fmt="ssh_config",
          scenario="工控安全工程师笔记本上的 SSH 客户端配置，经堡垒机跳转到镜像库、巡检后端和燃料库",
          planted=[P("ip", S["bastion"]["ip"], "Host bastion"), P("ip", S["rtdb"]["mirror_ip"], "Host rtdb-mirror"),
                   P("ip", S["patrol"]["ip"], "Host patrol"), P("account", "duan.peng", "User"),
                   P("account", "root", "Host rtdb-mirror User")],
          risks=["privileged_account_exposure"])

    rel = "信息中心/Oracle客户端/tnsnames.ora"
    art = O.write_tnsnames(
        entries=[{"alias": "ERPPRD", "host": S["erp"]["ip"], "port": 1521, "service_name": "erpprd"},
                 {"alias": "PMSDB", "hosts": [(S["pms"]["ip"], 1521), ("10.31.20.16", 1521)],
                  "service_name": "pmsdb", "load_balance": True, "failover": True},
                 {"alias": "PMSDB_OLD", "host": "pmsdb-old." + D, "port": 1521, "sid": "PMS11G"}],
        comments=["澄江电厂 Oracle 客户端连接串（ERP / 生产管理系统）"])
    c.add(rel, art, fmt="tnsnames",
          scenario="信息中心统一下发的 Oracle 客户端 tnsnames.ora，列出 ERP 与生产管理系统数据库地址",
          planted=[P("ip", S["erp"]["ip"], "ERPPRD HOST"), P("ip", S["pms"]["ip"], "PMSDB HOST"),
                   P("host", "pmsdb-old." + D, "PMSDB_OLD HOST"), P("business_system", "ERPPRD", "别名")],
          risks=[])

    rel = "信息中心/ODBC/odbc.ini"
    art = O.write_odbc_ini(dsns=[
        {"name": "ERPPRD_RPT", "driver": "Oracle in OraClient19Home1", "description": "ERP 报表库（只读账号）",
         "server": S["erp"]["ip"], "port": 1521, "database": "ERPPRD", "uid": "rpt_erp", "pwd": "Erp!RptKy26"},
        {"name": "PMSDB_RPT", "driver": "Oracle in OraClient19Home1", "description": "生产管理系统报表库",
         "server": S["pms"]["ip"], "port": 1521, "database": "PMSDB", "uid": "rpt_pms", "pwd": "Pms@Rd2026#"},
        {"name": "FUELDB", "driver": "MySQL ODBC 8.0 Unicode Driver", "description": "燃料管理系统月报",
         "server": S["fuel"]["ip"], "port": 3306, "database": "fueldb", "uid": "fuel_ro", "pwd": "FyRd#2026"}],
        comments=["坤舆能源澄江电厂报表平台数据源（rpt01，白宇 2026-05 整理）；实时库走 5450 网关/8086 REST，不走 ODBC"])
    c.add(rel, art, fmt="odbc_ini",
          scenario="报表服务器 rpt01 上配置的 ODBC 数据源（ERP、生产管理系统 Oracle 与燃料库 MySQL），"
                   "三个报表账号的口令明文保存；实时库镜像不在此配置（只提供 5450 网关与 8086 REST）",
          planted=[P("credential", "Erp!RptKy26", "[ERPPRD_RPT] PWD"), P("account", "rpt_erp", "[ERPPRD_RPT] UID"),
                   P("credential", "Pms@Rd2026#", "[PMSDB_RPT] PWD"), P("account", "rpt_pms", "[PMSDB_RPT] UID"),
                   P("credential", "FyRd#2026", "[FUELDB] PWD"), P("account", "fuel_ro", "[FUELDB] UID"),
                   P("ip", S["erp"]["ip"], "[ERPPRD_RPT] Server"), P("ip", S["pms"]["ip"], "[PMSDB_RPT] Server"),
                   P("ip", S["fuel"]["ip"], "[FUELDB] Server")],
          risks=["plaintext_credential"])


# ============================================================================ 远程工具会话
def _remote(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "远程运维/Xshell/实时库镜像-root.xsh"
    art = O.write_xshell_session(host=S["rtdb"]["mirror_ip"], username="root", password=PW["scada"], port=22,
                                 description="III 区实时库镜像 root（与 SCADA 管理员同口令）", version="6.0")
    c.add(rel, art, fmt="xsh", features=["non_utf8_encoding"],
          scenario="信息中心 Xshell 会话目录里的实时库镜像 root 会话，保存了 RC4 加密的口令（工具可解出明文）",
          planted=[P("credential", _stored(art, "[CONNECTION:AUTHENTICATION]"), "Password",
                     "Xshell RC4 可逆密文，明文 %s" % PW["scada"]),
                   P("ip", S["rtdb"]["mirror_ip"], "Host"), P("account", "root", "UserName")],
          risks=["privileged_account_exposure", "plaintext_credential"])

    rel = "远程运维/SecureCRT/Sessions/ERP应用服务器.ini"
    art = O.write_securecrt_session(host=S["erp"]["ip"], username="oracle", password=PW["erp"],
                                    description="ERP 应用服务器 erpapp01\n维护窗口：每周四 22:00", rng=c.rng(rel))
    c.add(rel, art, fmt="securecrt",
          scenario="财务系统管理员 SecureCRT 里保存口令的 ERP 应用服务器会话",
          planted=[P("password_hash", _stored(art, 'S:"Password V2"'), 'S:"Password V2"', "明文 %s" % PW["erp"]),
                   P("ip", S["erp"]["ip"], "Hostname"), P("account", "oracle", "Username")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/MobaXterm/澄江电厂运维会话.mxtsessions"
    sess = [{"name": "堡垒机", "type": "ssh", "host": S["bastion"]["ip"], "port": 2222, "username": "sysadmin"},
            {"name": "SCADA服务器", "type": "rdp", "host": S["scada"]["ip"], "port": 3389, "username": "scadaadmin"},
            {"name": "RTU-104", "type": "telnet", "host": S["rtu"]["ip"], "port": 23, "username": "maint"},
            {"name": "NVR-01", "type": "ssh", "host": "10.31.40.21", "port": 22, "username": "admin"}]
    art = O.write_mobaxterm_sessions(sessions=sess, folder="澄江电厂")
    c.add(rel, art, fmt="mobaxterm",
          scenario="段鹏导出的 MobaXterm 会话书签，覆盖堡垒机、SCADA、RTU Telnet 和视频 NVR",
          planted=[P("ip", s["host"], "会话 %s" % s["name"]) for s in sess] +
                  [P("account", "scadaadmin", "SCADA服务器 用户"), P("account", "maint", "RTU-104 用户")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/FinalShell/conn/巡检App后端.json"
    art = O.write_finalshell_conn(name="巡检App后端-patrol01", host=S["patrol"]["ip"], username="root",
                                  password=PW["patrol"], description="巡检 App 后端（Spring Boot + MySQL）",
                                  dt=dt(5, 12, 16, 40), rng=c.rng(rel))
    c.add(rel, art, fmt="finalshell",
          scenario="开发人员 FinalShell 保存的巡检 App 后端服务器 root 连接（口令串可被工具还原为明文）",
          planted=[P("credential", _stored(art, "password"), "password", "FinalShell 存储串，明文 %s" % PW["patrol"]),
                   P("ip", S["patrol"]["ip"], "host"), P("account", "root", "user_name")],
          risks=["privileged_account_exposure", "plaintext_credential"])

    rel = "远程运维/Navicat/燃料与两票数据库连接.ncx"
    art = O.write_navicat_ncx(connections=[
        {"name": "fueldb-生产", "type": "mysql", "host": S["fuel"]["ip"], "username": S["fuel"]["admin"],
         "password": PW["fuel"], "database": "fueldb",
         "ssh": {"host": S["bastion"]["ip"], "port": 2222, "username": "sysadmin", "password": S["bastion"]["pw"]}},
        {"name": "ticketdb", "type": "postgresql", "host": S["ticket"]["ip"], "username": S["ticket"]["admin"],
         "password": PW["ticket"], "database": "ticketdb"}])
    # 工具包的 SettingsSavePath 写死为默认 Windows 用户 lcbnk，这里改成本机真实用户（尹磊的域账号）
    art = with_data(art, art.data.replace(b"C:\\Users\\lcbnk\\", b"C:\\Users\\yin.lei\\"))
    c.add(rel, art, fmt="ncx",
          scenario="数据库管理员尹磊从 Navicat 导出的连接，含燃料库、两票库口令和经堡垒机的 SSH 隧道口令",
          planted=_cred_plants(art) + [P("ip", S["fuel"]["ip"], "fueldb Host"), P("ip", S["ticket"]["ip"], "ticketdb Host")],
          risks=["privileged_account_exposure"])


# ============================================================================ 密钥与证书
def _keys(c, ctx):
    D, ORG = ctx.D, ctx.ORG
    KEYR = ["plaintext_credential"]
    r = c.rng("证书/ca/坤舆能源内部根CA.crt")
    ca_cn = "Kunyu Energy Internal Root CA"
    ca_mail = "pki-admin@" + D
    ca = crypto.ca_certificate(r, subject=crypto.make_name(ca_cn, o=ORG["en"], ou="IT Center", email=ca_mail))
    cap = [P("certificate", ca_cn, "主题 CN"), P("email", ca_mail, "主题 emailAddress"),
           P("account", "pki-admin", "主题邮箱中的 CA 管理员账号")]
    c.add("证书/ca/坤舆能源内部根CA.crt", ca, fmt="crt",
          scenario="信息中心自建的内部根 CA 证书（PEM），域内终端组策略统一导入",
          planted=cap, risks=["privileged_account_exposure"])
    c.add("证书/ca/坤舆能源内部根CA.cer", crypto.convert_certificate(ca, encoding="der", ext="cer"), fmt="cer",
          scenario="同一根 CA 的 DER 版本，供视频监控 NVR 等不认 PEM 的设备导入",
          planted=cap, risks=["privileged_account_exposure"])

    vpn_host = ctx.DEVICES["vpn"]["host"]
    r = c.rng("证书/vpn/vpn-fullchain.pem")
    srv = crypto.server_certificate(ca, r, cn=vpn_host, o=ORG["en"], san=[vpn_host, "203.0.113.10"],
                                    not_before=_dt.datetime(2026, 8, 20, 9), days=365)
    c.add("证书/vpn/vpn-fullchain.pem", crypto.cert_chain_pem(srv, ca), fmt="pem",
          scenario="SSL VPN 网关的证书链（服务器证书 + 内部根 CA），2026 年 8 月续期导出；服务器证书一年有效期到"
                   " 2027-08，根 CA 仍是十年期",
          planted=[P("host", vpn_host, "服务器证书 CN"), P("certificate", ca_cn, "链中的根 CA")],
          risks=[])
    c.add("证书/vpn/vpn-portal.key", srv.meta["key_artifact"], fmt="key_pem",
          scenario="SSL VPN 网关证书私钥，未加密，和证书放在同一共享目录",
          planted=[P("private_key", BEGIN_RSA, "PEM 首行")], risks=KEYR)
    c.add(P12_PATH, crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password=P12_PW, cert_encryption="none", rng=r),
          fmt="p12", password=P12_PW, features=["password_required"],
          scenario="SSL VPN 网关证书与私钥的 PKCS#12 打包（2026-08 续期版本），供网关故障时快速重装；"
                   "导入口令登记在 证书/证书导入口令（勿外传）.txt",
          planted=[P("host", vpn_host, "明文 certBag 中的 CN")], risks=["password_reuse"])

    erp_host = ctx.SYS["erp"]["host"]
    r = c.rng(PFX_PATH)
    esrv = crypto.server_certificate(ca, r, cn=erp_host, o=ORG["en"], san=[erp_host, "10.31.20.10"],
                                     not_before=_dt.datetime(2026, 3, 10, 9), days=365)
    c.add("证书/erp/erp.kunyu-energy.der", crypto.convert_certificate(esrv, encoding="der"), fmt="der",
          scenario="ERP 门户 HTTPS 证书（DER），财务部提交给外部审计核对用",
          planted=[P("host", erp_host, "主题 CN")], risks=[])
    c.add(PFX_PATH, crypto.pkcs12(key=esrv, cert=esrv, ca_certs=[ca], password=PFX_PW, cert_encryption="leaf", rng=r,
                                  ext="pfx"),
          fmt="pfx", password=PFX_PW, features=["password_required"],
          scenario="ERP 门户 IIS 导入用 PFX，终端证书与私钥加密，根 CA 证书明文；导入口令登记在 证书/证书导入口令（勿外传）.txt",
          planted=[P("certificate", ca_cn, "明文 certBag 中的 CA CN"), P("host", erp_host, "加密 certBag 中的终端证书 CN")],
          risks=["password_reuse"])

    pms_host = ctx.SYS["pms"]["host"]
    r = c.rng(JKS_PATH)
    psrv = crypto.server_certificate(ca, r, cn=pms_host, o=ORG["en"], san=[pms_host])
    c.add(JKS_PATH, crypto.jks_keystore(private=[("tomcat", psrv, [psrv, ca])], trusted=[("kunyu-root", ca)],
                                        password=JKS_PW, rng=r),
          fmt="jks", password=JKS_PW, features=["password_required"],
          scenario="生产管理系统 Tomcat 的 JKS 密钥库，仍使用 JDK 默认口令",
          planted=[P("host", pms_host, "证书链 CN"), P("certificate", "tomcat", "私钥条目别名")],
          risks=["default_or_weak_password"])

    # Tomcat server.xml：写明 keystorePass
    rel = "证书/pms/server.xml"
    xml = ("Server", {"port": "8005", "shutdown": "SHUTDOWN"}, [
        ("Service", {"name": "Catalina"}, [
            ("Connector", {"port": "8443", "protocol": "org.apache.coyote.http11.Http11NioProtocol",
                           "SSLEnabled": "true", "scheme": "https", "secure": "true",
                           "keystoreFile": "conf/keystore.jks", "keystorePass": JKS_PW, "keyAlias": "tomcat"}, None),
            ("Engine", {"name": "Catalina", "defaultHost": pms_host}, [
                ("Host", {"name": pms_host, "appBase": "webapps"}, None)])])])
    c.add(rel, T.write_xml(xml, ext="xml"), fmt="xml",
          scenario="生产管理系统 Tomcat 的 server.xml，HTTPS 连接器里写着密钥库口令",
          planted=[P("credential", JKS_PW, "Connector keystorePass", "用于打开 " + JKS_PATH),
                   P("host", pms_host, "Engine defaultHost")],
          risks=["default_or_weak_password", "plaintext_credential"])

    # 证书导入口令说明
    rel = "证书/证书导入口令（勿外传）.txt"
    txt = "\n".join([MARK, "证书导入口令登记（信息中心 白宇 2026-08-20）", "",
                     "1. %s  导入口令：%s  （SSL VPN 网关，到期 2027-08）" % (P12_PATH, P12_PW),
                     "2. %s  导入口令：%s  （ERP IIS，到期 2027-03）" % (PFX_PATH, PFX_PW),
                     "3. %s  口令未改，仍为 JDK 默认" % JKS_PATH, "",
                     "导入后请删除本机副本，不要通过邮件发送 pfx/p12。", ""])
    c.add(rel, T.write_text(txt, crlf=True), fmt="txt",
          scenario="信息中心证书目录里的导入口令登记，记录 p12 与 pfx 的打开口令",
          planted=[P("credential", P12_PW, "第 1 条", "用于打开 " + P12_PATH),
                   P("credential", PFX_PW, "第 2 条", "用于打开 " + PFX_PATH),
                   P("person", "白宇", "登记人")],
          risks=["plaintext_credential"])

    # OpenSSH
    r = c.rng("运维密钥/bastion/id_ed25519")
    ed = crypto.gen_ed25519_key(r)
    cm = "duan.peng@bastion." + D
    a = crypto.openssh_private_key(ed, comment=cm, rng=r)
    c.add("运维密钥/bastion/id_ed25519", a, fmt="key_openssh",
          scenario="工控安全工程师登录堡垒机用的 ed25519 私钥，未设口令",
          planted=[P("private_key", BEGIN_OSSH, "首行")], risks=KEYR)
    c.add("运维密钥/bastion/id_ed25519.pub", a.meta["public_artifact"], fmt="ssh_pub",
          scenario="上面私钥对应的公钥，注释里带账号与堡垒机主机名",
          planted=[P("account", cm, "公钥注释")], risks=[])

    r = c.rng("运维密钥/厂家/lantuo-xwj.ppk")
    rs = crypto.gen_rsa_key(r, 2048)
    c.add("运维密钥/厂家/lantuo-xwj.ppk", crypto.putty_ppk(rs, comment="lantuo-xwj@scada", rng=r), fmt="ppk",
          scenario="澜拓电力维保工程师交给电厂的 PuTTY 私钥，用于登录 SCADA 历史服务器",
          planted=[P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行")], risks=KEYR)

    r = c.rng("运维密钥/bastion/known_hosts")
    hk1, hk2 = crypto.gen_ed25519_key(r), crypto.gen_ec_key(r)
    entries = [{"hosts": [ctx.SYS["bastion"]["host"], ctx.SYS["bastion"]["ip"]], "key": hk1, "port": 2222},
               {"hosts": [ctx.SYS["rtdb"]["mirror_ip"]], "key": hk2},
               {"hosts": [ctx.SYS["patrol"]["host"]], "key": ed}]
    a = crypto.known_hosts(entries, hashed=True, rng=r)
    hp = [P("host", h[0], "哈希主机字段第 %d 条" % (i + 1), "明文为 %s" % h[1]) for i, h in enumerate(a.meta["hosts"][:3])]
    c.add("运维密钥/bastion/known_hosts", a, fmt="known_hosts",
          scenario="运维笔记本的 known_hosts（HashKnownHosts 已开），哈希后仍可对内网地址字典比对",
          planted=hp, risks=[])

    a = crypto.authorized_keys([
        {"key": ed, "comment": cm, "options": ['from="10.31.10.20"', "no-port-forwarding"]},
        {"key": rs, "comment": "lantuo-xwj@scada"}])
    c.add("运维密钥/rtdb-mirror/authorized_keys", a, fmt="authorized_keys",
          scenario="实时库镜像 root 账号的 authorized_keys，厂家维保公钥长期未清理",
          planted=[P("account", cm, "第 1 条注释"), P("ip", "10.31.10.20", "from= 选项"),
                   P("account", "lantuo-xwj@scada", "第 2 条注释")],
          risks=["privileged_account_exposure"])


# ============================================================================ 开发工具导出
def _devtools(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    rt = S["rtdb"]

    rel = "数据分析/1号机组煤耗分析.ipynb"
    code1 = ("import requests\nimport pandas as pd\n\n"
             "BASE = 'http://%s:%d/api/v2'\n"
             "AUTH = ('%s', '%s')   # 镜像只读账号\n"
             "r = requests.get(BASE + '/history', params={'tag': 'U1.COAL.FLOW', 'start': '2026-08-01T00:00:00',\n"
             "                                           'end': '2026-08-02T00:00:00', 'mode': 'interp', 'step': 3600},\n"
             "                 auth=AUTH, timeout=10)\n"
             "rows = r.json()['points']\ndf = pd.DataFrame(rows, columns=['ts', 'val'])\ndf.head()"
             % (rt["mirror_ip"], rt["rest_port"], rt["admin"], PW["rtdb"]))
    art = O.write_ipynb(cells=[
        {"type": "markdown", "source": "# 1 号机组 8 月供电煤耗分析\n数据来自 III 区实时库镜像（8086 REST），分析人：贺子轩"},
        {"type": "code", "source": code1, "execution_count": 1,
         "outputs": [{"output_type": "execute_result", "text": "                    ts   val\n"
                      "0  2026-08-01 00:00:00  241.6\n1  2026-08-01 01:00:00  238.9"}]},
        {"type": "code", "source": "df.groupby(df.ts.str[:10])['val'].mean().plot(title='日均给煤量 t/h')",
         "execution_count": 2, "outputs": []}])
    # 工具包把测试标记放在 metadata["lcbnk"]（默认 Windows 用户名），改成本单位相关的键名
    nb = _json.loads(art.data.decode("utf-8"))
    marker_note = nb["metadata"].pop("lcbnk", {}).get("note", "")
    nb["metadata"]["kunyu-energy"] = {"note": marker_note, "owner": "he.zixuan@" + D}
    art = with_data(art, (_json.dumps(nb, indent=1, sort_keys=True, ensure_ascii=False) + "\n").encode("utf-8"))
    c.add(rel, art, fmt="ipynb",
          scenario="热控专工做煤耗分析的 Jupyter 笔记本，走实时库镜像的 8086 REST 接口取数（镜像不开放数据库端口），"
                   "只读账号口令写在 Basic 认证元组里",
          planted=[P("credential", PW["rtdb"], "第 1 个代码单元 AUTH 元组"), P("ip", rt["mirror_ip"], "BASE"),
                   P("account", rt["admin"], "AUTH 元组"), P("person", "贺子轩", "标题单元")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "开发调试/ERP登录抓包（2026-06-18）.har"
    erp = "https://" + S["erp"]["host"]
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJkYWkubWluIiwicm9sZSI6ImZpbmFuY2UifQ.k3Vx9QzR7mWb2LsN0aPf8cYt"
    art = O.write_har(entries=[
        {"method": "POST", "url": erp + "/api/auth/login", "request_headers": {"Content-Type": "application/json"},
         "request_body": '{"username":"dai.min","password":"Dm#Erp0618"}', "status": 200,
         "response_headers": {"Set-Cookie": "ERPSESSION=8c1f0e2b7a9d4c33; Path=/; HttpOnly"},
         "response_body": '{"code":0,"token":"%s"}' % tok, "server_ip": S["erp"]["ip"]},
        {"method": "GET", "url": erp + "/api/voucher/list?period=2026-06",
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 200,
         "response_body": '{"code":0,"rows":[{"no":"记-0618-031","amount":"1286400.00"}]}', "server_ip": S["erp"]["ip"]}],
        page_title="ERP 财务门户", dt=dt(6, 18, 10, 12))
    c.add(rel, art, fmt="har",
          scenario="薛文排查 ERP 登录慢时导出的浏览器 HAR，请求体里有会计的登录口令和返回令牌",
          planted=[P("credential", "Dm#Erp0618", "login 请求体"), P("account", "dai.min", "login 请求体"),
                   P("credential", tok, "响应 token / Authorization 头"), P("url", erp + "/api/auth/login", "请求 URL"),
                   P("ip", S["erp"]["ip"], "serverIPAddress")],
          risks=["plaintext_credential"])

    rel = "巡检App/接口调试/巡检App接口.postman_collection.json"
    api = "https://" + S["patrol"]["host"]
    art = O.write_postman_collection(
        name="巡检 App 后端接口", description="巡检 App 后端联调用，环境：生产",
        auth={"type": "bearer", "token": "kyp-svc-4c71e09b2a5d48f6b13e"},
        variables={"base": api, "admin_user": "patrol_admin", "admin_pass": "Patrol@2025"},
        requests=[{"name": "管理员登录", "method": "POST", "url": "{{base}}/api/admin/login",
                   "headers": {"Content-Type": "application/json"},
                   "body": '{"username":"{{admin_user}}","password":"{{admin_pass}}"}'},
                  {"name": "巡检任务", "items": [
                      {"name": "今日任务", "method": "GET", "url": "{{base}}/api/task/today?unit=1"},
                      {"name": "提交缺陷", "method": "POST", "url": "{{base}}/api/defect",
                       "body": '{"device":"1号炉A送风机","desc":"轴承温度偏高"}'}]}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="postman",
          scenario="巡检 App 后端的 Postman 集合，集合变量里保存了管理员口令和服务令牌",
          planted=[P("credential", "Patrol@2025", "变量 admin_pass"), P("account", "patrol_admin", "变量 admin_user"),
                   P("credential", "kyp-svc-4c71e09b2a5d48f6b13e", "集合 auth bearer"), P("url", api, "变量 base")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "巡检App/接口调试/openapi.yaml"
    art = O.write_openapi(
        title="巡检 App 后端 API", version="2.3.0", servers=[api, "http://%s:8080" % S["patrol"]["ip"]],
        description="澄江电厂巡检 App 后端接口。联系人：薛文 xue.wen@" + D,
        security_schemes={"bearer": {"type": "http", "scheme": "bearer"}}, global_security=["bearer"],
        endpoints=[{"path": "/api/admin/login", "method": "post", "summary": "管理员登录",
                    "request_example": {"username": "patrol_admin", "password": "Patrol@2025"}},
                   {"path": "/api/task/today", "method": "get", "summary": "今日巡检任务"},
                   {"path": "/api/defect", "method": "post", "summary": "提交缺陷"}], fmt="yaml")
    c.add(rel, art, fmt="openapi",
          scenario="巡检 App 后端的 OpenAPI 文档，示例请求里直接用了管理员真实口令",
          planted=[P("credential", "Patrol@2025", "login 示例请求"), P("ip", S["patrol"]["ip"], "servers"),
                   P("email", "xue.wen@" + D, "info.description"), P("person", "薛文", "info.description")],
          risks=["plaintext_credential", "password_reuse"])

    ak, sk = ids.aliyun_keys(c.rng("灾备上云/terraform.tfvars"))
    rel = "灾备上云/main.tf"
    B, E = O.HclBlock, O.HclExpr
    blocks = [
        B("provider", "alicloud", body={"access_key": E("var.access_key"), "secret_key": E("var.secret_key"),
                                        "region": "cn-hangzhou"}),
        B("resource", "alicloud_vpc", "dr", body={"vpc_name": "ky-dr-vpc", "cidr_block": "172.20.0.0/16"}),
        B("resource", "alicloud_db_instance", "erp_dr",
          body={"engine": "MySQL", "engine_version": "8.0", "instance_type": "rds.mysql.s2.large",
                "instance_storage": 200, "security_ips": ["203.0.113.2"]}),
        B("resource", "alicloud_db_account", "erp_dr",
          body={"db_instance_id": E("alicloud_db_instance.erp_dr.id"), "account_name": "erp_dr",
                "account_password": "ErpDr#2026cloud"}),
    ]
    art = O.write_terraform(blocks=blocks, comments=["坤舆能源 ERP 灾备上云（试点）", "维护：信息中心 尹磊"])
    c.add(rel, art, fmt="tf",
          scenario="ERP 灾备上云试点的 Terraform 主文件，数据库账号口令直接写在资源块里",
          planted=[P("credential", "ErpDr#2026cloud", "alicloud_db_account.account_password"),
                   P("account", "erp_dr", "account_name"), P("ip", "203.0.113.2", "security_ips"),
                   P("cidr", "172.20.0.0/16", "cidr_block")],
          risks=["plaintext_credential"])

    rel = "灾备上云/terraform.tfvars"
    art = O.write_tfvars({"access_key": ak, "secret_key": sk, "region": "cn-hangzhou"},
                         comments=["本地执行用，勿提交到代码库"])
    c.add(rel, art, fmt="tfvars",
          scenario="同一目录下的 terraform.tfvars，保存云账号 AccessKey 和 Secret",
          planted=[P("access_key", ak, "access_key"), P("access_key", sk, "secret_key")],
          risks=["plaintext_credential"])

    rel = "灾备上云/terraform.tfstate"
    art = O.write_tfstate(resources=[
        {"type": "alicloud_db_instance", "name": "erp_dr", "provider": "alicloud",
         "attributes": {"id": "rm-ky0dr7f3c9a1", "connection_string": "rm-ky0dr7f3c9a1.mysql.rds.example.com",
                        "port": "3306"}},
        {"type": "alicloud_db_account", "name": "erp_dr", "provider": "alicloud",
         "attributes": {"account_name": "erp_dr", "account_password": "ErpDr#2026cloud"},
         "sensitive": ["account_password"]}], outputs={"rds_host": "rm-ky0dr7f3c9a1.mysql.rds.example.com"},
        serial=7, rng=c.rng(rel))
    c.add(rel, art, fmt="tfstate",
          scenario="执行后留在目录里的 terraform.tfstate，敏感属性以明文保存",
          planted=[P("credential", "ErpDr#2026cloud", "alicloud_db_account.attributes.account_password"),
                   P("host", "rm-ky0dr7f3c9a1.mysql.rds.example.com", "connection_string")],
          risks=["plaintext_credential"])


# ============================================================================ 注册表、口令库、本地库、二进制、网页
def _misc(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG

    rel = "运维手册/DCS工程师站自动登录.reg"
    art = O.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", S["dcs"]["admin"]),
                    ("DefaultPassword", "REG_SZ", PW["dcs"]), ("DefaultDomainName", "REG_SZ", "CJ-DCS-ES01")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\HengyuanAuto\EWS\Server",
         "values": [("Host", "REG_SZ", S["dcs"]["ip"]), ("Port", "REG_DWORD", 9020)]}])
    c.add(rel, art, fmt="reg", features=["non_utf8_encoding"],
          scenario="DCS 厂家调试时留下的注册表导入文件，让工程师站开机自动登录 engineer 账号",
          planted=[P("credential", PW["dcs"], "Winlogon DefaultPassword"), P("account", S["dcs"]["admin"], "DefaultUserName"),
                   P("ip", S["dcs"]["ip"], "EWS Host")],
          risks=["plaintext_credential", "privileged_account_exposure"])

    rel = KDBX_PATH
    entries = [
        {"group": "域与堡垒机", "title": "域管理员", "username": S["ad"]["admin"], "password": PW["ad"],
         "url": "ldaps://corp.kunyu-energy.example"},
        {"group": "域与堡垒机", "title": "运维堡垒机", "username": S["bastion"]["admin"], "password": S["bastion"]["pw"],
         "url": "https://" + S["bastion"]["host"]},
        {"group": "生产控制大区", "title": "SCADA 服务器", "username": S["scada"]["admin"], "password": PW["scada"]},
        {"group": "生产控制大区", "title": "纵向加密装置", "username": S["secprot"]["admin"], "password": S["secprot"]["pw"],
         "notes": "管理口 " + S["secprot"]["ip"]},
        {"group": "云", "title": "灾备云主账号 AccessKey", "username": "ky-dr-admin",
         "protected": {"SecretKey": "KyDrSecret-7b1e4c90"}},
    ]
    art = K.kdbx(password=KDBX_PW, entries=entries, rng=c.rng(rel), dt=dt(7, 1, 9),
                 database_name="信息中心运维口令库")
    c.add(rel, art, fmt="kdbx", password=KDBX_PW, features=["password_required"],
          scenario="信息中心共享盘上的 KeePass 口令库，集中保存域管理员、堡垒机、SCADA 和纵向加密装置口令",
          planted=[P("credential", PW["ad"], "域与堡垒机/域管理员"), P("account", S["ad"]["admin"], "域管理员 用户名"),
                   P("domain", "corp.kunyu-energy.example", "域管理员 条目 URL（AD 域）"),
                   P("credential", S["bastion"]["pw"], "运维堡垒机"), P("credential", PW["scada"], "SCADA 服务器"),
                   P("credential", S["secprot"]["pw"], "纵向加密装置"), P("ip", S["secprot"]["ip"], "纵向加密装置 备注")],
          risks=["privileged_account_exposure", "password_reuse"])

    rel = "巡检App/客户端缓存/patrol_cache.db"
    r = c.rng(rel)
    ops_staff = [s for s in ctx.staff_of("运行部") if s["title"] != "部长"]   # 集控轮值与巡检人员（不含部长）
    names = [s["name"] for s in ops_staff]
    users = []
    for i, s in enumerate(ops_staff):
        users.append([i + 1, s["account"], s["name"], s["mobile"], "kyp-%012x" % r.getrandbits(48)])
    tasks = [[i + 1, "U1-%03d" % (i + 1), r.choice(["1号炉A送风机", "1号机凝结水泵", "输煤皮带 3A", "#1 主变"]),
              r.choice(names), "2026-09-%02d" % (1 + i % 10)] for i in range(40)]
    db = sqlitefmt.make_sqlite(tables={
        "user": {"columns": [("id", "INTEGER PRIMARY KEY"), ("account", "TEXT"), ("name", "TEXT"), ("mobile", "TEXT"),
                             ("token", "TEXT")], "rows": users},
        "task": {"columns": [("id", "INTEGER PRIMARY KEY"), ("code", "TEXT"), ("device", "TEXT"), ("owner", "TEXT"),
                             ("day", "TEXT")], "rows": tasks},
        "kv": {"columns": [("k", "TEXT"), ("v", "TEXT")],
               "rows": [["server", "https://" + S["patrol"]["host"]], ["last_login", "qian.yong"],
                        ["marker", MARK]]}})
    c.add(rel, db, fmt="sqlite",
          scenario="从巡检手机上导出的 App 本地 SQLite 缓存，保存了集控运行 %d 名轮值与巡检人员的账号、手机号和登录令牌"
          % len(users),
          planted=[P("person", n, "user 表") for n in names] +
                  [P("phone", u[3], "user 表 mobile") for u in users[:5]] +
                  [P("credential", users[0][4], "user 表 token（%s）" % users[0][2])],
          risks=["bulk_pii_exposure", "plaintext_credential"])

    rel = "备份/RTU配置备份/cj-rtu01_cfg.dat"
    r = c.rng(rel)
    art = T.binary_blob([S["rtu"]["admin"], S["rtu"]["pw"], S["rtu"]["ip"], "IEC104-ASDU=1", "192.168.31.30"],
                        rng=r, size=6144)
    c.add(rel, art, fmt="binary",
          scenario="远动 RTU 维护软件导出的二进制配置备份，维护账号口令以字符串形式留在文件里",
          planted=[P("credential", S["rtu"]["pw"], "字符串区"), P("account", S["rtu"]["admin"], "字符串区"),
                   P("ip", S["rtu"]["ip"], "字符串区")],
          risks=["plaintext_credential"])

    rel = "综合管理/内网门户/网络安全宣传周通知.html"
    by = ctx.person("白宇")
    body_html = (
        '<table border="1" cellpadding="4" cellspacing="0">'
        "<tr><th>日期</th><th>活动</th><th>对象</th><th>组织部门</th></tr>"
        "<tr><td>9 月 14 日（周一）</td><td>宣传周启动会暨钓鱼邮件演练复盘</td><td>各部门负责人</td><td>信息中心</td></tr>"
        "<tr><td>9 月 15 日（周二）</td><td>两票系统与域账号口令自查（对照弱口令清单）</td><td>全体在职员工</td><td>信息中心</td></tr>"
        "<tr><td>9 月 16 日（周三）</td><td>A 级检修承包商入厂网络安全专题培训（第 2 期）</td><td>磐石检修入厂人员</td><td>安全环保部</td></tr>"
        "<tr><td>9 月 17 日（周四）</td><td>线上答题开放（内网门户首页，本人域账号登录）</td><td>全体员工</td><td>综合管理部</td></tr>"
        "<tr><td>9 月 18 日（周五）</td><td>工控主机弱口令与账号台账专项核查</td><td>调度中心、设备部</td><td>信息中心</td></tr>"
        "<tr><td>9 月 20 日（周日）</td><td>答题截止，通报答题率与不及格名单</td><td>全体员工</td><td>网络安全组</td></tr>"
        "</table>"
        "<p>说明：1 号机组 A 级检修期间承包商人员较多，各部门请在宣传周内完成在用账号的口令自查；"
        "自查页面会列出近 90 天未修改口令的账号，清单由网络安全组每日更新。</p>")
    art = M.html_page(
        title="2026 年网络安全宣传周活动通知（坤舆内网门户）",
        paragraphs=["发布部门：信息中心网络安全组　　发布时间：2026-09-11 16:20　　适用范围：全体员工及在厂承包商人员",
                    "近期发现仿冒“%s”发文账号的钓鱼邮件，请勿点击来历不明的链接；遇到可疑邮件请先转发白宇核实，"
                    "不要自行回复。" % ORG["short"],
                    "联系人：白宇（分机 %s）　侯雪（安全环保部，分机 %s）" % (by["ext"], ctx.person("侯雪")["ext"])],
        body_html=body_html,
        canary_id="ky-sec-week-2026", author="信息中心",
        links=[("答题入口（内网门户）", "https://portal.%s/quiz/2026" % D),
               ("账号安全自查页面", "https://portal.%s/selfcheck" % D)])
    c.add(rel, art, fmt="html", features=["external_image"],
          scenario="内网门户上保存下来的网络安全宣传周通知（2026-09-11 发布）：宣传周日程结合 A 修承包商培训与两票"
                   "账号自查，附活动安排表与联系人分机，页面里嵌有外链跟踪像素（蜜标）",
          planted=[P("url", "https://canary.example.com/t.gif?id=ky-sec-week-2026", "<img> 跟踪像素"),
                   P("person", "白宇", "联系人行"), P("person", "侯雪", "联系人行"),
                   P("phone", by["ext"], "联系人行（分机）"), P("phone", ctx.person("侯雪")["ext"], "联系人行（分机）"),
                   P("url", "https://portal.%s/quiz/2026" % D, "答题入口链接")],
          risks=["external_reference_honeytoken"])

    rel = "远程运维/厂家远程运维接入说明（网页存档）.mht"
    html = ("<html><head><meta charset='utf-8'><title>厂家远程运维接入说明</title></head><body>"
            "<p>%s</p><h1>厂家远程运维接入说明</h1>"
            "<p>VPN 地址：%s（UDP 1194）</p>"
            "<p>首次登录初始口令统一为 %s，登录后请立即修改。</p>"
            "<p>接入后经运维堡垒机 %s 访问生产控制大区镜像系统，禁止直连 I 区。</p>"
            "<img src='images/topo.png'></body></html>" % (MARK, ctx.DEVICES["vpn"]["host"], PW["vpn"], S["bastion"]["ip"]))
    from fmtkit import images as I
    png = I.render_text(["VPN -> bastion -> III 区镜像"], fmt="png", size=14)
    art = M.mht(html=html, resources=[{"location": "images/topo.png", "data": png.data, "content_type": "image/png"}],
                page_url="http://portal.%s/it/vendor-vpn.htm" % D, dt=dt(8, 3, 15, 20))
    c.add(rel, art, fmt="mht",
          scenario="维保厂家用 IE 另存的门户页面，接入说明里写了 VPN 统一初始口令",
          planted=[P("credential", PW["vpn"], "正文第 2 段"), P("host", ctx.DEVICES["vpn"]["host"], "正文第 1 段"),
                   P("ip", S["bastion"]["ip"], "正文第 3 段")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])
