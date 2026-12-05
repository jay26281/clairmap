"""运维类文件（穹翼航空）：网络设备配置、运维连接配置、远程工具会话、密钥与证书、开发工具导出、注册表、口令库、本地库、网页。

口令在文件里以各工具自己的方式保存（哈希、可逆编码、加密串），埋设值取工具返回的
meta["credentials"][i]["stored"]，保证与文件内容逐字一致。
"""
from __future__ import annotations

from fmtkit import crypto, ids, kdbx as K, mail as M, sqlitefmt
from fmtkit import images as I
from fmtkit import opsfmt as O
from fmtkit import textfmt as T

from ._util import MARK, P, dt

# mailarc 需要引用的路径与口令
P12_PATH = "证书/avpn/avpn-gateway.p12"
P12_PW = "Avpn#P12-2026"
PFX_PATH = "证书/pss-agent/agent-portal-iis.pfx"
PFX_PW = "Pss#Pfx2025iis"   # 离线选定：manifest 其他候选都解不开它（见 notes/civil-aviation-toolkit-defects.md 第 1 条）
JKS_PATH = "证书/mro/tomcat-keystore.jks"
JKS_PW = "changeit"
KDBX_PATH = "信息技术部/运维口令库/信息技术部运维口令库.kdbx"
KDBX_PW = "QyKdbx#Ops2026"

BEGIN_RSA = "-----BEGIN RSA PRIVATE KEY-----"
BEGIN_OSSH = "-----BEGIN OPENSSH PRIVATE KEY-----"
BEGIN_OVPN = "-----BEGIN OpenVPN Static key V1-----"

# 公司内部根 CA 在 _opsconn（ovpn 内联 <ca>）与 _keys（证书目录）两处使用，用同一路径种子生成一次后复用
_CA_CACHE = {}


def _root_ca(c, ctx):
    if "ca" not in _CA_CACHE:
        r = c.rng("证书/ca/穹翼航空内部根CA.crt")
        ca_cn = "Qiongyi Airlines Internal Root CA"
        ca_mail = "pki@" + ctx.D
        ca = crypto.ca_certificate(r, subject=crypto.make_name(ca_cn, o=ctx.ORG["en"], ou="IT Department", email=ca_mail))
        _CA_CACHE["ca"] = ca
        _CA_CACHE["cn"] = ca_cn
        _CA_CACHE["mail"] = ca_mail
    return _CA_CACHE["ca"], _CA_CACHE["cn"], _CA_CACHE["mail"]


def _stored(art, prefix):
    for cr in art.meta.get("credentials", []):
        if cr["field"].startswith(prefix):
            return cr["stored"]
    raise KeyError(prefix)


def _cred_plants(art, where_prefix=""):
    """工具返回的 credentials：明文保存记 credential，其余记 password_hash（note 写明文与算法）。"""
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
    acl = [{"action": "permit", "protocol": "tcp", "src": "10.101.10.20/32", "dst": "any", "dst_port": 22,
            "remark": "only bastion"},
           {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]
    kiosk_acl = [{"action": "permit", "protocol": "tcp", "src": ctx.NET["kiosk"], "dst": S["dcs"]["ip"] + "/32",
                  "dst_port": 1521, "remark": "kiosk to dcs frontend"},
                 {"action": "deny", "protocol": "ip", "src": ctx.NET["kiosk"], "dst": "any", "log": True}]

    # ---- Cisco 风格：机场接入路由器
    rel = "网络设备/机场接入/LZY-APT-RTR01_running-config.cfg"
    r = c.rng(rel)
    ar = DV["apt_rtr"]
    art = O.write_cisco_ios(
        hostname=ar["name"], domain="lzy.qiongyi-air.example",
        users=[{"name": "netops", "password": PW["net"], "type": 5},
               {"name": "yunheng_ws", "password": "Yh#Cupps2023", "type": 7}],
        enable_secret="Apt#En2023", enable_secret_type=9,
        interfaces=[{"name": "GigabitEthernet0/0/0", "description": "TO-LZY-AIRPORT-IX", "address": ar["wan"] + "/28"},
                    {"name": "GigabitEthernet0/0/1", "description": "QY-T2-CHECKIN", "address": ar["ip"] + "/24"},
                    {"name": "GigabitEthernet0/0/2", "description": "QY-T2-KIOSK", "address": "10.101.52.1/24"}],
        acls=[{"name": "VTY-IN", "rules": acl}, {"name": "ACL-KIOSK", "rules": kiosk_acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "RO"}, {"community": PW["snmp_rw"], "access": "RW"}],
        vty_password="Vty#Apt2023", vty_acl="VTY-IN",
        tacacs={"address": "10.101.10.30", "key": "Tac#Qy2023"},
        ntp_servers=["10.101.10.10"], logging_hosts=["10.101.10.113"],
        banner="Qiongyi Airlines LZY T2 access router - authorized use only", dt=dt(9, 14, 23, 40), rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:cisco"],
          scenario=("9 月 14 日深夜，割接要改 ACL-KIOSK 放行新前置机，动手前霍明先 show run 存了一份 T2 接入路由器配置；"
                   "里面有 netops 和云衡驻场账号的 type 5/7、enable 的 type 9、TACACS 共享密钥和两个 SNMP 团体名"),
          planted=_cred_plants(art) + [P("host", ar["name"], "hostname"), P("ip", ar["wan"], "Gi0/0/0 地址"),
                                       P("ip", ar["ip"], "Gi0/0/1 地址"), P("ip", "10.101.52.1", "Gi0/0/2 地址")],
          risks=["privileged_account_exposure", "default_or_weak_password", "plaintext_credential", "password_reuse"])

    # ---- 华为风格：总部核心交换机
    rel = "网络设备/总部核心/QY-HQ-CORE01_display-current.cfg"
    r = c.rng(rel)
    core = DV["core"]
    art = O.write_huawei_vrp(
        sysname=core["name"],
        users=[{"name": "netadmin", "password": PW["net"], "store": "irreversible-cipher", "privilege": 15,
                "service_types": ["ssh", "terminal"]},
               {"name": "audit_ro", "password": "Aud#Qy2024", "store": "cipher", "privilege": 1,
                "service_types": ["ssh"]}],
        super_password="Core#Qy2021",
        interfaces=[{"name": "Vlanif10", "description": "DC-SERVER", "address": "10.101.10.1/24"},
                    {"name": "Vlanif20", "description": "APP", "address": "10.101.20.1/24"},
                    {"name": "Vlanif30", "description": "OCC", "address": "10.101.30.1/24"},
                    {"name": "Vlanif40", "description": "MRO-HANGAR", "address": "10.101.40.254/24"}],
        acls=[{"number": 3000, "rules": acl}],
        snmp=[{"community": PW["snmp_rw"], "access": "write", "acl": 2000}],
        vty_acl=3000, ntp_servers=["10.101.10.10"], dt=dt(9, 6, 10, 20), rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:huawei"],
          scenario=("霍明 9 月 6 日画割接拓扑前在总部核心上导出的当前配置，用来核对运控区、机务机库区各 Vlanif 网关，"
                   "SNMP 写团体名和本地管理员都在"),
          planted=_cred_plants(art) + [P("host", core["name"], "sysname"), P("ip", "10.101.30.1", "Vlanif30 地址"),
                                       P("ip", "10.101.10.10", "NTP 服务器")],
          risks=["privileged_account_exposure"])

    # ---- H3C 风格：机库交换机
    rel = "网络设备/机库/LZY-HGR-SW01.cfg"
    r = c.rng(rel)
    hs = DV["hangar_sw"]
    art = O.write_h3c_comware(
        sysname=hs["name"],
        users=[{"name": "admin", "password": "Hgr#Sw2021"},
               {"name": "netops", "password": PW["net"], "store": "simple", "role": "network-admin",
                "service_types": ["ssh", "terminal"]}],
        super_password="H3cSup#Hgr21",
        interfaces=[{"name": "Vlan-interface40", "address": hs["ip"] + "/24"},
                    {"name": "Vlan-interface41", "address": "10.101.41.1/24"}],
        acls=[{"number": 3001, "rules": acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "read"}, {"community": PW["snmp_rw"], "access": "write"}],
        comware=7, rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:h3c"],
          scenario=("翼维要在 2 号机库临时接 20 台工卡录入终端，开 Vlan41 之前导出的机库交换机配置，"
                   "早年开局时 netops 用 simple 方式存了口令一直没改"),
          planted=_cred_plants(art) + [P("host", hs["name"], "sysname"), P("ip", hs["ip"], "Vlan40 地址"),
                                       P("ip", "10.101.41.1", "Vlan41 地址")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # ---- FortiGate 风格：互联网边界防火墙
    rel = "网络设备/互联网边界/QY-FW-INET01_full-config.conf"
    r = c.rng(rel)
    fw = DV["fw_edge"]
    art = O.write_fortigate(
        hostname=fw["name"],
        admins=[{"name": "admin", "password": "FwInet#Qy2023", "trusthosts": ["10.101.10.20/32"]},
                {"name": "yunheng_support", "password": "Yunheng@2023", "profile": "prof_admin",
                 "trusthosts": ["10.101.200.0/24"]}],
        interfaces=[{"name": "wan1", "address": fw["wan"] + "/28", "allowaccess": ["ping"], "role": "wan",
                     "description": "internet"},
                    {"name": "internal", "address": fw["ip"] + "/24", "allowaccess": ["ping", "https", "ssh"],
                     "alias": "QY-LAN", "description": "office"}],
        acls=[{"name": "LAN-OUT", "srcintf": "internal", "dstintf": "wan1", "rules": acl}],
        snmp=[{"community": "Qy-FW-ro2023", "hosts": ["10.101.10.30"]}],
        ipsec=[{"name": "TO-YUNHENG", "interface": "wan1", "remote_gw": "198.51.100.70", "psk": "Yh#Ipsec2024"}],
        ldap=[{"name": "QIONGYI-AD", "server": S["ad"]["ip"], "dn": "dc=corp,dc=qiongyi-air,dc=example",
               "username": "CN=svc_fwldap,OU=Service,DC=corp,DC=qiongyi-air,DC=example", "password": "FwLdap#Qy23"}],
        rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:fortigate"],
          scenario=("云衡航信托管的离港主机走 IPsec 到总部，防火墙每周日自动备份的全量配置；隧道 TO-YUNHENG 的预共享密钥、"
                   "VPN 用户认证用的 LDAP 绑定口令都以可逆 ENC 形式保存，还有一个托管方支持管理员"),
          planted=_cred_plants(art) + [P("host", fw["name"], "hostname"), P("ip", fw["wan"], "wan1 地址"),
                                       P("ip", "198.51.100.70", "IPsec remote-gw"), P("ip", S["ad"]["ip"], "LDAP 服务器")],
          risks=["privileged_account_exposure", "plaintext_credential"])


# ============================================================================ 运维连接
def _opsconn(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "远程运维/RDP/QAR译码服务器.rdp"
    art = O.write_rdp(full_address="%s:3389" % S["qar"]["ip"], username=S["qar"]["admin"], domain="QAR-DEC01",
                      password=PW["qar"], gateway="rdgw." + D, description="QAR 译码服务器", rng=c.rng(rel))
    blob = _stored(art, "password 51")
    c.add(rel, art, fmt="rdp", features=["non_utf8_encoding"],
          scenario=("解晴每天早上要看前一天各机的译码是否完成，在办公电脑桌面放了一个勾了记住凭据的 QAR 译码服务器"
                   "远程桌面快捷方式，走 RD 网关进机务区"),
          planted=[P("password_hash", blob[:96], "password 51:b（DPAPI blob 开头）", "明文 %s" % PW["qar"]),
                   P("ip", S["qar"]["ip"], "full address"), P("account", S["qar"]["admin"], "username"),
                   P("host", "rdgw." + D, "gatewayhostname")],
          risks=["privileged_account_exposure"])

    rel = "机场VPN/客户端配置/翼维航空-机场VPN.ovpn"
    ca_art, ca_cn, _ = _root_ca(c, ctx)
    art = O.write_ovpn(remote=ctx.DEVICES["vpn"]["host"], port=1194, proto="udp",
                       ca=ca_art.data.decode("utf-8"), cert=False, key=False,
                       auth_user_pass=("yiwei-zwl", PW["vpn"]), rng=c.rng(rel),
                       comments=["Qiongyi Airlines airport VPN for contractor Yiwei Aero",
                                 "账号到期自动停用（2026-10-31）；服务端证书由公司内部根 CA 签发"])
    c.add(rel, art, fmt="ovpn",
          scenario=("C 检开工前霍明用邮件发给翼维现场负责人卓文亮的 OpenVPN 配置：内联公司根 CA 做服务端校验，"
                   "认证走 auth-user-pass（不内置客户端证书与私钥），为了不让对方每次输口令把账号和统一初始口令"
                   "内联进了配置，账号 10 月底到期"),
          planted=[P("credential", PW["vpn"], "<auth-user-pass> 内联"), P("account", "yiwei-zwl", "<auth-user-pass>"),
                   P("host", ctx.DEVICES["vpn"]["host"], "remote"), P("private_key", BEGIN_OVPN, "<tls-auth>"),
                   P("certificate", ca_cn, "<ca> 内联")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "远程运维/WireGuard/备份运控中心.conf"
    art = O.write_wireguard(
        interface={"address": "10.101.250.2/32", "dns": "10.101.10.10", "listen_port": 51820},
        peers=[{"name": "cwu-backup-occ", "endpoint": "203.0.113.45:51820", "allowed_ips": "10.101.0.0/16",
                "preshared_key": True, "persistent_keepalive": 25}],
        comments=["LZY 运控中心 → 苍梧备份运控中心 数据同步通道"], rng=c.rng(rel))
    c.add(rel, art, fmt="wireguard",
          scenario=("运控中心按局方要求在苍梧设了备份运控席，运控库每 5 分钟往那边同步一次，这是 LZY 端的 WireGuard 隧道"
                   "配置，本端私钥和 PSK 就放在文件里"),
          planted=[P("access_key", art.meta["keys"]["interface"]["private_key"], "[Interface] PrivateKey"),
                   P("ip", "203.0.113.45", "[Peer] Endpoint"), P("cidr", "10.101.0.0/16", "AllowedIPs")],
          risks=["plaintext_credential"])

    rel = "运维密钥/bastion/ssh_config"
    art = O.write_ssh_config(
        hosts=[{"host": "bastion", "hostname": S["bastion"]["ip"], "user": "huo.ming", "port": 2222,
                "identity_file": "~/.ssh/id_ed25519", "comment": "运维堡垒机"},
               {"host": "dcsfe", "hostname": S["dcs"]["ip"], "user": "root", "proxy_jump": "bastion",
                "comment": "离港前置机"},
               {"host": "acars-gw", "hostname": S["acars"]["ip"], "user": S["acars"]["admin"], "proxy_jump": "bastion",
                "strict_host_key_checking": "no"},
               {"host": "crew-db", "hostname": S["crew"]["ip"], "user": "postgres", "proxy_jump": "bastion",
                "local_forward": "15432 127.0.0.1:5432"}],
        global_options={"server_alive_interval": 60})
    c.add(rel, art, fmt="ssh_config",
          scenario=("霍明笔记本的 ~/.ssh/config：先上堡垒机 2222，再 ProxyJump 到离港前置机 root、ACARS 网关和排班库，"
                   "排班库还开了本地 15432 端口转发"),
          planted=[P("ip", S["bastion"]["ip"], "Host bastion"), P("ip", S["dcs"]["ip"], "Host dcsfe"),
                   P("ip", S["acars"]["ip"], "Host acars-gw"), P("account", "huo.ming", "User"),
                   P("account", "root", "Host dcsfe User")],
          risks=["privileged_account_exposure"])

    rel = "信息技术部/Oracle客户端/tnsnames.ora"
    art = O.write_tnsnames(
        entries=[{"alias": "DCSFE", "hosts": [(S["dcs"]["ip"], 1521), ("10.101.50.10", 1521)], "service_name": "dcsfe",
                  "failover": True},
                 {"alias": "PSSDB", "host": S["pss"]["ip"], "port": 1521, "service_name": "pssdb"},
                 {"alias": "MROPRD", "host": S["mro"]["ip"], "port": 1521, "service_name": "mroprd"},
                 {"alias": "PARTSDB", "host": "partsdb-old." + D, "port": 1521, "sid": "PARTS11G"}],
        comments=["穹翼航空 Oracle 客户端连接串（离港前置 / 订座 / 机务 / 航材）",
                  "DCSFE 第二条 10.101.50.10 为割接前旧前置机 lzy-dcsfe00，保留 7 天做回退"])
    c.add(rel, art, fmt="tnsnames",
          scenario=("割接后樊静怡给值机主管和航材计划员电脑统一推送的 Oracle 连接名文件，DCSFE 一条写了新前置机与"
                   "保留回退的旧前置机做 failover，航材库还指向老 11g 主机"),
          planted=[P("ip", S["dcs"]["ip"], "DCSFE HOST"), P("ip", "10.101.50.10", "DCSFE 第二 HOST（旧前置机）"),
                   P("ip", S["pss"]["ip"], "PSSDB HOST"),
                   P("host", "partsdb-old." + D, "PARTSDB HOST"), P("business_system", "MROPRD", "别名")])

    rel = "信息技术部/ODBC/odbc.ini"
    art = O.write_odbc_ini(dsns=[
        {"name": "FOQA", "driver": "ODBC Driver 17 for SQL Server", "description": "QAR 译码库",
         "server": S["qar"]["ip"], "port": 1433, "database": "FOQA", "uid": S["qar"]["admin"], "pwd": PW["qar"]},
        {"name": "FFPDB", "driver": "MySQL ODBC 8.0 Unicode Driver", "description": "常旅客库（报表只读）",
         "server": S["ffp"]["ip"], "port": 3306, "database": "ffpdb", "uid": "ffp_report", "pwd": "FfpRpt#2025"}],
        comments=["报表服务器 rpt01 的 ODBC 数据源（飞行品质月报、常旅客月报）"])
    c.add(rel, art, fmt="odbc_ini",
          scenario=("rpt01 每月 3 日自动出飞行品质月报和常旅客会员月报，报表服务器上两个 ODBC 数据源直接用 qaradmin 连"
                   "译码库、用 ffp_report 连常旅客库，口令都填在 DSN 里"),
          planted=[P("credential", PW["qar"], "[FOQA] PWD"), P("account", S["qar"]["admin"], "[FOQA] UID"),
                   P("credential", "FfpRpt#2025", "[FFPDB] PWD"), P("ip", S["qar"]["ip"], "Server"),
                   P("ip", S["ffp"]["ip"], "[FFPDB] Server")],
          risks=["plaintext_credential", "password_reuse"])


# ============================================================================ 远程工具会话
def _remote(c, ctx):
    S, PW = ctx.SYS, ctx.PW

    rel = "远程运维/Xshell/离港前置机-root.xsh"
    art = O.write_xshell_session(host=S["dcs"]["ip"], username="root", password=PW["dcs"], port=22,
                                 description="离港前置机 root（与 dcsadmin 同口令）", version="6.0")
    c.add(rel, art, fmt="xsh", features=["non_utf8_encoding"],
          scenario=("窦立伟调岗时把自己 Xshell 的会话文件夹整个拷给樊静怡，其中连离港前置机 root 的那个会话记住了口令，"
                   "描述栏还注明与 dcsadmin 同口令"),
          planted=[P("password_hash", _stored(art, "[CONNECTION:AUTHENTICATION]"), "Password", "明文 %s" % PW["dcs"]),
                   P("ip", S["dcs"]["ip"], "Host"), P("account", "root", "UserName")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/SecureCRT/Sessions/ACARS网关.ini"
    a = S["acars"]
    art = O.write_securecrt_session(host=a["ip"], username=a["admin"], password=a["pw"],
                                    description="ACARS 地空数据链网关 acars-gw01\n维护窗口：每周二 02:00", rng=c.rng(rel))
    c.add(rel, art, fmt="securecrt",
          scenario=("ACARS 网关每周二 02:00 有维护窗口，运行监控席翟海川在 SecureCRT 里建了直连会话并让它记住了 V2 加密口令"),
          planted=[P("password_hash", _stored(art, 'S:"Password V2"'), 'S:"Password V2"', "明文 %s" % a["pw"]),
                   P("ip", a["ip"], "Hostname"), P("account", a["admin"], "Username")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/MobaXterm/穹翼航空运维会话.mxtsessions"
    sess = [{"name": "堡垒机", "type": "ssh", "host": S["bastion"]["ip"], "port": 2222, "username": "sysadmin"},
            {"name": "QAR译码", "type": "rdp", "host": S["qar"]["ip"], "port": 3389, "username": S["qar"]["admin"]},
            {"name": "ACARS网关", "type": "telnet", "host": S["acars"]["ip"], "port": 23, "username": S["acars"]["admin"]},
            {"name": "自助值机05", "type": "vnc", "host": "10.101.52.15", "port": 5900, "username": "kioskmaint"}]
    art = O.write_mobaxterm_sessions(sessions=sess, folder="穹翼航空")
    c.add(rel, art, fmt="mobaxterm",
          scenario=("窦立伟交接前从 MobaXterm 导出的书签文件，堡垒机 SSH、QAR 译码 RDP、ACARS 网关 Telnet 和 5 号自助值机机"
                   "的 VNC 都在一个“穹翼航空”文件夹下"),
          planted=[P("ip", s["host"], "会话 %s" % s["name"]) for s in sess] +
                  [P("account", S["qar"]["admin"], "QAR译码 用户"), P("account", "kioskmaint", "自助值机05 用户")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/FinalShell/conn/行李查询服务器.json"
    art = O.write_finalshell_conn(name="行李查询-baggage01", host=S["bag"]["ip"], username="root",
                                  password=S["bag"]["pw"], description="行李查询系统（Spring Boot + MySQL）",
                                  dt=dt(7, 20, 9, 30), rng=c.rng(rel))
    c.add(rel, art, fmt="finalshell",
          scenario=("7 月 20 日延误行李列表加载慢，开发在 FinalShell 里加了 baggage01 的 root 连接上去看慢查询，"
                   "填的口令就是后台 bag_admin 那一个"),
          planted=[P("password_hash", _stored(art, "password"), "password", "明文 %s" % S["bag"]["pw"]),
                   P("ip", S["bag"]["ip"], "host"), P("account", "root", "user_name")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/Navicat/常旅客与地服保障数据库连接.ncx"
    art = O.write_navicat_ncx(connections=[
        {"name": "ffpdb-生产", "type": "mysql", "host": S["ffp"]["ip"], "username": S["ffp"]["admin"],
         "password": PW["ffp"], "database": "ffpdb",
         "ssh": {"host": S["bastion"]["ip"], "port": 2222, "username": "sysadmin", "password": S["bastion"]["pw"]}},
        {"name": "gssdb", "type": "mysql", "host": S["gss"]["ip"], "username": S["gss"]["admin"],
         "password": S["gss"]["pw"], "database": "gssdb"}])
    c.add(rel, art, fmt="ncx",
          scenario=("谭博文换新笔记本时从 Navicat 导出的连接文件，常旅客生产库要先经堡垒机 SSH 隧道，地服保障库直连，"
                   "三组口令都被 Navicat 以可逆方式存着"),
          planted=_cred_plants(art) + [P("ip", S["ffp"]["ip"], "ffpdb Host"), P("ip", S["gss"]["ip"], "gssdb Host")],
          risks=["privileged_account_exposure"])


# ============================================================================ 密钥与证书
def _keys(c, ctx):
    D, ORG = ctx.D, ctx.ORG
    KEYR = ["plaintext_credential"]
    ca, ca_cn, ca_mail = _root_ca(c, ctx)
    cap = [P("certificate", ca_cn, "主题 CN"), P("email", ca_mail, "主题 emailAddress"),
           P("account", "pki", "主题邮箱中的 CA 管理账号")]
    c.add("证书/ca/穹翼航空内部根CA.crt", ca, fmt="crt",
          scenario=("值机柜台、EFB 平板访问内网服务都要信任公司自签根证书，信息技术部 PKI 目录里放的 PEM 原件，"
                   "主题邮箱是 pki 管理账号"),
          planted=cap)
    c.add("证书/ca/穹翼航空内部根CA.cer", crypto.convert_certificate(ca, encoding="der", ext="cer"), fmt="cer",
          scenario=("自助值机机和行李牌打印机的证书导入界面只收二进制格式，樊静怡把公司根证书转成 .cer 拷进 U 盘挨台导入"),
          planted=cap)

    vpn_host = ctx.DEVICES["vpn"]["host"]
    r = c.rng("证书/avpn/avpn-fullchain.pem")
    srv = crypto.server_certificate(ca, r, cn=vpn_host, o=ORG["en"], san=[vpn_host, ctx.DEVICES["vpn"]["ip"]])
    c.add("证书/avpn/avpn-fullchain.pem", crypto.cert_chain_pem(srv, ca), fmt="pem",
          scenario=("外委用的机场 VPN 去年 9 月换过证书，霍明续期时从 QY-AVPN 导出的整条链，"
                   "给翼维客户端校验服务端用"),
          planted=[P("domain", vpn_host, "服务器证书 CN"), P("certificate", ca_cn, "链中的根 CA")])
    c.add("证书/avpn/avpn-gateway.key", srv.meta["key_artifact"], fmt="key_pem",
          scenario=("同一次续期从 QY-AVPN 导出的 RSA 私钥，PEM 明文没有口令保护，跟证书链放在信息技术部共享盘同一个文件夹"),
          planted=[P("private_key", BEGIN_RSA, "PEM 首行")], risks=KEYR)
    c.add(P12_PATH, crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password=P12_PW, cert_encryption="none", rng=r),
          fmt="p12", password=P12_PW, features=["password_required"],
          scenario=("霍明担心 C 检期间 VPN 网关硬件出问题，把证书、私钥和根证书打成一个 p12 备着，"
                   "换备机时一次导入，打开口令记在证书目录的登记文本里"),
          planted=[P("domain", vpn_host, "明文 certBag 中的 CN")])

    api_host = ctx.SYS["web"]["host"]
    r = c.rng("证书/member-api/api.qiongyi-air.der")
    asrv = crypto.server_certificate(ca, r, cn=api_host, o=ORG["en"], san=[api_host, "10.101.20.40"])
    c.add("证书/member-api/api.qiongyi-air.der", crypto.convert_certificate(asrv, encoding="der"), fmt="der",
          scenario=("App 6.8 要做证书锁定，苗宇航从会员后端导出的服务器证书 DER 文件，准备把指纹写进客户端"),
          planted=[P("domain", api_host, "主题 CN")])

    pss_host = ctx.SYS["pss"]["host"]
    r = c.rng(PFX_PATH)
    psrv = crypto.server_certificate(ca, r, cn=pss_host, o=ORG["en"], san=[pss_host, ctx.SYS["pss"]["ip"]])
    c.add(PFX_PATH, crypto.pkcs12(key=psrv, cert=psrv, ca_certs=[ca], password=PFX_PW, cert_encryption="leaf", rng=r,
                                  ext="pfx"),
          fmt="pfx", password=PFX_PW, features=["password_required"],
          scenario=("代理人出票门户 4 月换证书时给 IIS 准备的 PFX，代理门户自己的证书和私钥加了密，"
                   "附带的公司根证书没加密"),
          planted=[P("certificate", ca_cn, "明文 certBag 中的 CA CN"), P("domain", pss_host, "加密 certBag 中的终端证书 CN")])

    mro_host = ctx.SYS["mro"]["host"]
    r = c.rng(JKS_PATH)
    msrv = crypto.server_certificate(ca, r, cn=mro_host, o=ORG["en"], san=[mro_host])
    c.add(JKS_PATH, crypto.jks_keystore(private=[("mro-tomcat", msrv, [msrv, ca])], trusted=[("qiongyi-root", ca)],
                                        password=JKS_PW, rng=r),
          fmt="jks", password=JKS_PW, features=["password_required"],
          scenario=("机务维修系统 HTTPS 用的 Java 密钥库是 2018 年翼维上线时生成的，口令就是 JDK 自带的那个，"
                   "翼维说改了要重新部署所以一直没动"),
          planted=[P("domain", mro_host, "证书链 CN"), P("certificate", "mro-tomcat", "私钥条目别名")],
          risks=["default_or_weak_password"])

    rel = "证书/mro/server.xml"
    xml = ("Server", {"port": "8005", "shutdown": "SHUTDOWN"}, [
        ("Service", {"name": "Catalina"}, [
            ("Connector", {"port": "8443", "protocol": "org.apache.coyote.http11.Http11NioProtocol",
                           "SSLEnabled": "true", "scheme": "https", "secure": "true",
                           "keystoreFile": "conf/tomcat-keystore.jks", "keystorePass": JKS_PW, "keyAlias": "mro-tomcat"},
             None),
            ("Engine", {"name": "Catalina", "defaultHost": mro_host}, [
                ("Host", {"name": mro_host, "appBase": "webapps"}, None)])])])
    c.add(rel, T.write_xml(xml, ext="xml"), fmt="xml",
          scenario=("与上面密钥库配套的应用服务器主配置，8443 连接器的 keystorePass 属性写着那个默认口令"),
          planted=[P("credential", JKS_PW, "Connector keystorePass", "用于打开 " + JKS_PATH),
                   P("host", mro_host, "Engine defaultHost")],
          risks=["default_or_weak_password", "plaintext_credential"])

    rel = "证书/证书导入口令登记（勿外传）.txt"
    txt = "\n".join([MARK, "VPN 网关 / 代理门户证书包的打开口令（霍明记，2026-09-16，割接当晚核对过）", "",
                     "1. %s  导入口令：%s  （机场 VPN 网关，到期 2027-09）" % (P12_PATH, P12_PW),
                     "2. %s  导入口令：%s  （销售代理门户 IIS，到期 2027-04）" % (PFX_PATH, PFX_PW),
                     "3. %s  口令沿用 JDK 默认，翼维说改了要重新部署" % JKS_PATH, "",
                     "证书导入完成后删除本机副本；pfx/p12 不通过邮件或即时通讯发送。", ""])
    c.add(rel, T.write_text(txt, crlf=True), fmt="txt",
          scenario=("霍明 9 月 16 日（离港割接收尾复核时）在证书文件夹里留的一张便条式文本：VPN 网关 p12 和代理门户 pfx "
                   "各自的导入口令、到期月份，以及机务库密钥库为什么还是默认口令"),
          planted=[P("credential", P12_PW, "第 1 条", "用于打开 " + P12_PATH),
                   P("credential", PFX_PW, "第 2 条", "用于打开 " + PFX_PATH), P("person", "霍明", "登记人")],
          risks=["plaintext_credential"])

    r = c.rng("运维密钥/bastion/id_ed25519")
    ed = crypto.gen_ed25519_key(r)
    cm = "huo.ming@bastion." + D
    a = crypto.openssh_private_key(ed, comment=cm, rng=r)
    c.add("运维密钥/bastion/id_ed25519", a, fmt="key_openssh",
          scenario=("霍明工作笔记本 ~/.ssh 下连运维堡垒机 2222 端口的密钥，为了配合割接夜的批量脚本生成时没加 passphrase"),
          planted=[P("private_key", BEGIN_OSSH, "首行")], risks=KEYR)
    c.add("运维密钥/bastion/id_ed25519.pub", a.meta["public_artifact"], fmt="ssh_pub",
          scenario=("霍明那把堡垒机密钥的 .pub 文件，注释字段是 huo.ming@bastion 加公司域名，"
                   "同一把公钥也被放进了机务库服务器"),
          planted=[P("account", cm, "公钥注释")], risks=["privileged_account_exposure"])

    r = c.rng("运维密钥/外委/yiwei-zwl.ppk")
    rs = crypto.gen_rsa_key(r, 2048)
    c.add("运维密钥/外委/yiwei-zwl.ppk", crypto.putty_ppk(rs, comment="yiwei-zwl@mro", rng=r), fmt="ppk",
          scenario="翼维航空外委工程师交给信息技术部的 PuTTY 私钥，C 检期间用于登录机务维修系统服务器",
          planted=[P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行")], risks=KEYR)

    r = c.rng("运维密钥/bastion/known_hosts")
    hk1, hk2 = crypto.gen_ed25519_key(r), crypto.gen_ec_key(r)
    entries = [{"hosts": [ctx.SYS["bastion"]["host"], ctx.SYS["bastion"]["ip"]], "key": hk1, "port": 2222},
               {"hosts": [ctx.SYS["dcs"]["ip"]], "key": hk2},
               {"hosts": [ctx.SYS["crew"]["host"]], "key": ed}]
    a = crypto.known_hosts(entries, hashed=True, rng=r)
    hp = [P("host", h[0], "哈希主机字段第 %d 条" % (i + 1), "明文为 %s" % h[1]) for i, h in enumerate(a.meta["hosts"][:3])]
    c.add("运维密钥/bastion/known_hosts", a, fmt="known_hosts",
          scenario=("同一台笔记本上的主机指纹记录，开了主机名哈希，但只要拿 10.101 网段逐个算一遍就能还原出"
                   "堡垒机、离港前置机和排班库"),
          planted=hp)

    a = crypto.authorized_keys([
        {"key": ed, "comment": cm, "options": ['from="10.101.10.20"', "no-port-forwarding"]},
        {"key": rs, "comment": "yiwei-zwl@mro"}])
    c.add("运维密钥/mro-db01/authorized_keys", a, fmt="authorized_keys",
          scenario=("mro-db01 上 oracle 用户的公钥授权文件：霍明那把限定从堡垒机来，另一把是 C 检时给翼维 yiwei-zwl 加的，"
                   "B-Q306 9 月出厂后没人删"),
          planted=[P("account", cm, "第 1 条注释"), P("ip", "10.101.10.20", "from= 选项"),
                   P("account", "yiwei-zwl@mro", "第 2 条注释")],
          risks=["privileged_account_exposure"])


# ============================================================================ 开发工具导出
def _devtools(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    q = S["qar"]

    rel = "飞行品质/分析笔记/NX320着陆过载分布分析.ipynb"
    code1 = ("import pymssql\nimport pandas as pd\n\n"
             "conn = pymssql.connect(server='%s', port=1433, database='FOQA',\n"
             "                       user='%s', password='%s')\n"
             "sql = \"select tail, flight_no, peak from exceedance where event = '着陆垂直过载大' and created >= '2026-06-01'\"\n"
             "df = pd.read_sql(sql, conn)\ndf.head()" % (q["ip"], q["admin"], PW["qar"]))
    art = O.write_ipynb(cells=[
        {"type": "markdown", "source": "# NX320 机队 6-8 月着陆过载分布\n数据来自 QAR 译码库，分析人：解晴"},
        {"type": "code", "source": code1, "execution_count": 1,
         "outputs": [{"output_type": "execute_result", "text": "    tail flight_no   peak\n"
                      "0  B-Q306    QY1207  1.842\n1  B-Q312    QY1215  1.811"}]},
        {"type": "code", "source": "df.groupby('tail')['peak'].describe().sort_values('mean', ascending=False).head(10)",
         "execution_count": 2, "outputs": []}])
    c.add(rel, art, fmt="ipynb",
          scenario=("B-Q306 等几架 NX320 夏季着陆偏重，解晴为安全监察部做 6-8 月着陆垂直过载分布，Jupyter 第一格就用"
                   "qaradmin 直连 FOQA 库"),
          planted=[P("credential", PW["qar"], "第 1 个代码单元 password="), P("ip", q["ip"], "server="),
                   P("account", q["admin"], "user="), P("person", "解晴", "标题单元")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "开发调试/App会员登录抓包（2026-10-25）.har"
    api = "https://" + S["web"]["host"]
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJRWTMxMDAwODI1NCIsInRpZXIiOiJHT0xEIn0.Vq7mXc2Lr9NbT0eKf4sWa1Yd"
    art = O.write_har(entries=[
        {"method": "POST", "url": api + "/api/v3/member/login", "request_headers": {"Content-Type": "application/json"},
         "request_body": '{"cardNo":"QY310008254","password":"Gold#Qy1025"}', "status": 200,
         "response_headers": {"Set-Cookie": "QYSESSION=5d2a9e1c0b7f4366; Path=/; HttpOnly"},
         "response_body": '{"code":0,"token":"%s"}' % tok, "server_ip": S["web"]["ip"]},
        {"method": "GET", "url": api + "/api/v3/member/points?cardNo=QY310008254",
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 200,
         "response_body": '{"code":0,"points":86210,"tier":"GOLD"}', "server_ip": S["web"]["ip"]}],
        page_title="穹翼航空会员中心", dt=dt(10, 25, 8, 12))
    c.add(rel, art, fmt="har",
          scenario=("10 月 25 日换季早上大量旅客查新时刻，App 会员登录转圈，苗宇航用金卡测试会员复现后存下的抓包，"
                   "登录请求体和返回的 Bearer 令牌都在"),
          planted=[P("credential", "Gold#Qy1025", "login 请求体"), P("account", "QY310008254", "login 请求体 cardNo"),
                   P("credential", tok, "响应 token / Authorization 头"), P("url", api + "/api/v3/member/login", "请求 URL"),
                   P("ip", S["web"]["ip"], "serverIPAddress")],
          risks=["plaintext_credential"])

    rel = "行李查询/接口调试/行李查询接口.postman_collection.json"
    bapi = "http://%s:8080" % S["bag"]["ip"]
    art = O.write_postman_collection(
        name="行李查询系统接口", description="行李查询后台与外站行李查询员 App 联调，环境：生产",
        auth={"type": "bearer", "token": "bag-svc-9e02b4f7c13a58d6e1af"},
        variables={"base": bapi, "admin_user": S["bag"]["admin"], "admin_pass": S["bag"]["pw"]},
        requests=[{"name": "管理员登录", "method": "POST", "url": "{{base}}/admin/api/login",
                   "headers": {"Content-Type": "application/json"},
                   "body": '{"username":"{{admin_user}}","password":"{{admin_pass}}"}'},
                  {"name": "不正常行李", "items": [
                      {"name": "按行李牌查询", "method": "GET", "url": "{{base}}/api/bag/QY418237"},
                      {"name": "登记派送", "method": "POST", "url": "{{base}}/api/delivery",
                       "body": '{"tag":"QY418237","address":"澜州市临港新区","eta":"2026-07-20T18:00"}'}]}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="postman",
          scenario=("外站行李查询员 App 联调少收行李派送时用的 Postman 集合，环境直接指向生产后台，"
                   "集合变量填着 bag_admin 口令，集合级认证挂着服务令牌"),
          planted=[P("credential", S["bag"]["pw"], "变量 admin_pass"), P("account", S["bag"]["admin"], "变量 admin_user"),
                   P("credential", "bag-svc-9e02b4f7c13a58d6e1af", "集合 auth bearer"), P("url", bapi, "变量 base")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"])

    rel = "常旅客/接口文档/ffp-partner-openapi.yaml"
    fapi = "https://%s/openapi/v2" % S["ffp"]["host"]
    art = O.write_openapi(
        title="常旅客积分合作方接口", version="2.4.0", servers=[fapi, "http://%s:8080/openapi/v2" % S["ffp"]["ip"]],
        description="穹翼航空常旅客合作方接口。联系人：谭博文 %s" % ctx.person("谭博文")["email"],
        security_schemes={"basic": {"type": "http", "scheme": "basic"}}, global_security=["basic"],
        endpoints=[{"path": "/partner/token", "method": "post", "summary": "合作方换取令牌",
                    "request_example": {"appId": "hotel-lzy01", "user": "ffp_partner", "password": PW["ffp"]}},
                   {"path": "/member/{cardNo}", "method": "get", "summary": "查询会员等级"},
                   {"path": "/points/accrue", "method": "post", "summary": "积分累积"}], fmt="yaml")
    c.add(rel, art, fmt="openapi",
          scenario=("酒店、租车合作方接入常旅客积分累积用的 OpenAPI 2.4 文档，谭博文写换取令牌的示例时顺手填了生产环境"
                   "ffp_partner 的口令"),
          planted=[P("credential", PW["ffp"], "token 示例请求"), P("ip", S["ffp"]["ip"], "servers"),
                   P("email", ctx.person("谭博文")["email"], "info.description"), P("person", "谭博文", "info.description")],
          risks=["plaintext_credential", "password_reuse"])

    ak, sk = ids.aliyun_keys(c.rng("QAR上云/terraform.tfvars"))
    rel = "QAR上云/main.tf"
    B, E = O.HclBlock, O.HclExpr
    blocks = [
        B("provider", "alicloud", body={"access_key": E("var.access_key"), "secret_key": E("var.secret_key"),
                                        "region": "cn-shanghai"}),
        B("resource", "alicloud_oss_bucket", "qar_raw", body={"bucket": "qy-qar-raw-archive", "acl": "private"}),
        B("resource", "alicloud_db_instance", "foqa_ro",
          body={"engine": "PostgreSQL", "engine_version": "15.0", "instance_type": "pg.n2.medium.1",
                "instance_storage": 500, "security_ips": ["203.0.113.34"]}),
        B("resource", "alicloud_db_account", "foqa_ro",
          body={"db_instance_id": E("alicloud_db_instance.foqa_ro.id"), "account_name": "foqa_ro",
                "account_password": "FoqaRo#2026cloud"}),
    ]
    art = O.write_terraform(blocks=blocks, comments=["穹翼航空 QAR 原始数据上云归档（试点）", "维护：信息技术部 解晴"])
    c.add(rel, art, fmt="tf",
          scenario=("局方要求 QAR 原始数据至少留存 30 天，解晴试点把原始帧归档到云上对象存储并开一个只读分析库，"
                   "建库账号的资源块里口令写死"),
          planted=[P("credential", "FoqaRo#2026cloud", "alicloud_db_account.account_password"),
                   P("account", "foqa_ro", "account_name"), P("ip", "203.0.113.34", "security_ips")],
          risks=["plaintext_credential"])

    rel = "QAR上云/terraform.tfvars"
    art = O.write_tfvars({"access_key": ak, "secret_key": sk, "region": "cn-shanghai"},
                         comments=["QAR 上云试点 解晴 2026-08；主账号密钥，试点结束后改用 RAM 子账号"])
    c.add(rel, art, fmt="tfvars",
          scenario=("QAR 上云目录里解晴自己填的变量文件，放的是试点用的云主账号密钥对，没加进 .gitignore"),
          planted=[P("access_key", ak, "access_key"), P("access_key", sk, "secret_key")],
          risks=["plaintext_credential"])

    rel = "QAR上云/terraform.tfstate"
    art = O.write_tfstate(resources=[
        {"type": "alicloud_db_instance", "name": "foqa_ro", "provider": "alicloud",
         "attributes": {"id": "pgm-qy0qar5e8b2d", "connection_string": "pgm-qy0qar5e8b2d.pg.rds.example.com",
                        "port": "5432"}},
        {"type": "alicloud_db_account", "name": "foqa_ro", "provider": "alicloud",
         "attributes": {"account_name": "foqa_ro", "account_password": "FoqaRo#2026cloud"},
         "sensitive": ["account_password"]}], outputs={"foqa_host": "pgm-qy0qar5e8b2d.pg.rds.example.com"},
        serial=4, rng=c.rng(rel))
    c.add(rel, art, fmt="tfstate",
          scenario=("8 月第四次 apply 之后留下的状态文件，只读分析库的地址和 foqa_ro 口令都在 attributes 里，"
                   "被一起同步到了部门网盘"),
          planted=[P("credential", "FoqaRo#2026cloud", "alicloud_db_account.attributes.account_password"),
                   P("host", "pgm-qy0qar5e8b2d.pg.rds.example.com", "connection_string")],
          risks=["plaintext_credential"])


# ============================================================================ 注册表、口令库、本地库、二进制、网页
def _misc(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG

    rel = "离港系统/值机柜台终端/柜台终端自动登录.reg"
    art = O.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", "ckiop"),
                    ("DefaultPassword", "REG_SZ", "Ckiop#2022"), ("DefaultDomainName", "REG_SZ", "LZY-CKI")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\YunhengAIS\CUPPS\Frontend",
         "values": [("Host", "REG_SZ", S["dcs"]["ip"]), ("Port", "REG_DWORD", 7001)]}])
    c.add(rel, art, fmt="reg", features=["non_utf8_encoding"],
          scenario="云衡航信驻场调试时留下的注册表导入文件，让值机柜台终端开机自动登录柜台共用账号",
          planted=[P("credential", "Ckiop#2022", "Winlogon DefaultPassword"), P("account", "ckiop", "DefaultUserName"),
                   P("ip", S["dcs"]["ip"], "CUPPS Frontend Host")],
          risks=["plaintext_credential", "password_reuse"])

    rel = KDBX_PATH
    entries = [
        {"group": "域与堡垒机", "title": "域管理员", "username": S["ad"]["admin"], "password": PW["ad"],
         "url": "ldap://" + S["ad"]["host"]},
        {"group": "域与堡垒机", "title": "运维堡垒机", "username": S["bastion"]["admin"], "password": S["bastion"]["pw"],
         "url": "https://" + S["bastion"]["host"]},
        {"group": "旅客服务", "title": "离港前置库", "username": S["dcs"]["admin"], "password": PW["dcs"]},
        {"group": "旅客服务", "title": "订座接口", "username": S["pss"]["admin"], "password": PW["pss"]},
        {"group": "运行", "title": "ACARS 网关", "username": S["acars"]["admin"], "password": S["acars"]["pw"],
         "notes": "管理口 " + S["acars"]["ip"]},
        {"group": "云", "title": "QAR 上云主账号 AccessKey", "username": "qy-qar-admin",
         "protected": {"SecretKey": "QyQarSecret-4d9e2b71"}},
    ]
    art = K.kdbx(password=KDBX_PW, entries=entries, rng=c.rng(rel), dt=dt(9, 1, 9),
                 database_name="信息技术部运维口令库")
    c.add(rel, art, fmt="kdbx", password=KDBX_PW, features=["password_required"],
          scenario=("9 月 1 日起信息技术部要求运维口令只进口令库，第一版 kdbx 按域与堡垒机、旅客服务、运行、云四个分组"
                   "录了 AD、离港前置、订座接口、ACARS 网关等 6 条"),
          planted=[P("credential", PW["ad"], "域与堡垒机/域管理员"), P("account", S["ad"]["admin"], "域管理员 用户名"),
                   P("credential", S["bastion"]["pw"], "运维堡垒机"), P("credential", PW["dcs"], "离港前置库"),
                   P("credential", PW["pss"], "订座接口"), P("ip", S["acars"]["ip"], "ACARS 网关 备注")],
          risks=["password_reuse"])

    rel = "地服保障/机坪平板缓存/gss_pad_cache.db"
    r = c.rng(rel)
    names = ["牛家豪", "迟丽娜", "仇文斌", "邬敏", "景春燕", "茅丽", "尚可", "郁欢", "楚怡", "甘雨桐", "车文博", "卜嘉怡"]
    users = []
    for i, n in enumerate(names):
        s = ctx.person(n)
        users.append([i + 1, s["account"], n, s["mobile"], "gss-%012x" % r.getrandbits(48)])
    tasks = [[i + 1, "QY1%03d" % (200 + i), ctx.FLEET[i % len(ctx.FLEET)],
              r.choice(["加油", "配餐", "清洁", "行李装卸", "客梯车"]), r.choice(names),
              "2026-07-%02d %02d:%02d" % (11 + i % 7, 6 + i % 15, (i * 7) % 60)] for i in range(42)]
    db = sqlitefmt.make_sqlite(tables={
        "user": {"columns": [("id", "INTEGER PRIMARY KEY"), ("account", "TEXT"), ("name", "TEXT"), ("mobile", "TEXT"),
                             ("token", "TEXT")], "rows": users},
        "ramp_task": {"columns": [("id", "INTEGER PRIMARY KEY"), ("flight", "TEXT"), ("tail", "TEXT"), ("task", "TEXT"),
                                  ("owner", "TEXT"), ("planned", "TEXT")], "rows": tasks},
        "kv": {"columns": [("k", "TEXT"), ("v", "TEXT")],
               "rows": [["server", "http://%s:8090/gss/api" % S["gss"]["ip"]], ["last_login", ctx.person("牛家豪")["account"]],
                        ["unlock_pin", "0718"], ["marker", MARK]]}})
    c.add(rel, db, fmt="sqlite",
          scenario=("一台机坪平板 7 月摔坏送修前，牛家豪让信息技术部把地服保障 App 的本地库拷出来留底："
                   "12 名班组与值守人员的手机和登录令牌、一周的加油配餐派工，还有解锁码"),
          planted=[P("person", n, "user 表") for n in names[:6]] +
                  [P("phone", u[3], "user 表 mobile") for u in users[:6]] +
                  [P("credential", users[0][4], "user 表 token（牛家豪）"),
                   P("credential", "0718", "kv 表 unlock_pin", "机坪平板解锁码")],
          risks=["bulk_pii_exposure", "plaintext_credential", "default_or_weak_password"])

    rel = "备份/ACARS网关配置备份/acars-gw01_cfg.dat"
    r = c.rng(rel)
    a = S["acars"]
    art = T.binary_blob([a["admin"], a["pw"], a["ip"], "DSP=192.0.2.130:5020", "STATION=LZYQYXA"], rng=r, size=6144)
    c.add(rel, art, fmt="binary",
          scenario=("云程数据链换地面站前，翟海川用网关厂商的维护工具做的配置快照（私有二进制格式），"
                   "维护账号口令和 DSP 地址以明文字符串夹在里面"),
          planted=[P("credential", a["pw"], "字符串区"), P("account", a["admin"], "字符串区"), P("ip", a["ip"], "字符串区")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "综合管理部/内网门户/宣传周专题-退改签诈骗短信识别答题.html"
    art = M.html_page(
        title="旅客退改签诈骗短信识别：9 月宣传周线上答题",
        paragraphs=["今年宣传周（9 月 21 日至 27 日）的线上答题围绕冒充航司客服的“航班取消、改签理赔”短信，值机、售票和客舱岗位每人至少答一轮。",
                    "值机柜台和客舱岗位没有固定电脑的，可以用航前准备室和柜台后台的终端答题，题库问题找信息技术部康小雨，分机 0573-6630233。",
                    "暑运以来客服中心接到 31 起旅客被骗转账的求助，诈骗短信里的“%s理赔专线”不是我司号码，航班变动只以官网、App 和 95 开头的官方短号为准。" % ORG["short"]],
        canary_id="qy-sec-week-2026", author="信息技术部",
        links=[("答题入口", "https://portal.%s/quiz/2026" % D)])
    c.add(rel, art, fmt="html", features=["external_image"],
          scenario=("康小雨在内网门户发布的宣传周答题专题页（另存的 HTML），主题是教一线员工识别冒充航司的退改签诈骗短信，"
                   "页面底部藏了一个外链跟踪像素"),
          planted=[P("url", "https://canary.example.com/t.gif?id=qy-sec-week-2026", "<img> 跟踪像素"),
                   P("person", "康小雨", "第 2 段"), P("url", "https://portal.%s/quiz/2026" % D, "答题入口链接")],
          risks=["external_reference_honeytoken"])

    rel = "机场VPN/外委单位机场VPN接入说明（网页存档）.mht"
    html = ("<html><head><meta charset='utf-8'><title>外委单位机场 VPN 接入说明</title></head><body>"
            "<p>%s</p><h1>外委单位机场 VPN 接入说明</h1>"
            "<p>VPN 地址：%s（UDP 1194），客户端配置由信息技术部霍明发放。</p>"
            "<p>各外委单位第一次连入时口令都是 %s，进机务区工作站后在 VPN 自助页面改掉。</p>"
            "<p>接入后经运维堡垒机 %s 访问机务区与机场接入区，禁止直连离港前置机。</p>"
            "<img src='images/avpn-path.png'></body></html>" % (MARK, ctx.DEVICES["vpn"]["host"], PW["vpn"],
                                                              S["bastion"]["ip"]))
    png = I.render_text(["AVPN -> bastion -> MRO / airport zone"], fmt="png", size=14)
    art = M.mht(html=html, resources=[{"location": "images/avpn-path.png", "data": png.data, "content_type": "image/png"}],
                page_url="http://portal.%s/it/contractor-avpn.htm" % D, dt=dt(8, 1, 15, 20))
    c.add(rel, art, fmt="mht",
          scenario=("翼维驻场工程师 8 月 1 日在机库电脑上把内网门户的“外委机场 VPN 接入”页存成单文件网页，"
                   "页面写着首次登录的统一初始口令和必须经堡垒机的接入路径"),
          planted=[P("credential", PW["vpn"], "正文第 2 段"), P("host", ctx.DEVICES["vpn"]["host"], "正文第 1 段"),
                   P("ip", S["bastion"]["ip"], "正文第 3 段")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])
