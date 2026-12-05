"""运维类文件：网络设备配置、运维连接、远程工具会话、密钥与证书、开发工具导出、注册表、口令库、本地库、网页。

多数文件由工具包按真实格式生成，口令以各工具自己的方式保存（哈希、可逆编码、加密串），
埋设值取工具返回的 meta["credentials"][i]["stored"]，保证与文件内容逐字一致。
"""
from __future__ import annotations

from fmtkit import crypto, ids, kdbx as K, mail as M, sqlitefmt
from fmtkit import images as I
from fmtkit import opsfmt as O
from fmtkit import textfmt as T

from ._util import (JKS_PATH, JKS_PW, KDBX_PATH, KDBX_PW, MARK, P, P12_PATH, P12_PW, PFX_PATH, PFX_PW, cred_plants,
                    dt, stored)

BEGIN_RSA = "-----BEGIN RSA PRIVATE KEY-----"
BEGIN_OSSH = "-----BEGIN OPENSSH PRIVATE KEY-----"
BEGIN_OVPN = "-----BEGIN OpenVPN Static key V1-----"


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
    jump = [{"action": "permit", "protocol": "tcp", "src": "10.51.50.20/32", "dst": "any", "dst_port": 22,
             "remark": "只允许运维堡垒机登录"},
            {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]

    # ---- Cisco 风格：托管机房低延时交换机
    rel = "网络设备/托管机房/CG-COLO-LL01_running-config.cfg"
    sw = DV["colo_sw"]
    art = O.write_cisco_ios(
        hostname=sw["name"], domain="colo." + D,
        users=[{"name": "netops", "password": PW["net"], "type": 5},
               {"name": "lanyue_fe", "password": "Ly#Colo2025", "type": 7}],
        enable_secret="Colo#En2024", enable_secret_type=9,
        interfaces=[{"name": "Ethernet1/1", "description": "TO-DGSE-MD-FEED-A", "address": "10.51.60.30/31"},
                    {"name": "Ethernet1/2", "description": "TO-BP-DG01", "address": sw["ip"] + "/26"},
                    {"name": "Ethernet1/48", "description": "UPLINK-CG-EXR-RT01", "address": "10.51.60.62/30"}],
        acls=[{"name": "VTY-IN", "rules": jump}],
        snmp=[{"community": PW["snmp_ro"], "access": "RO"}],
        vty_password="Vty#Colo2024", vty_acl="VTY-IN",
        tacacs={"address": "10.51.50.30", "key": "Tac#Cgsec2024"},
        ntp_servers=["10.51.50.5"], logging_hosts=["10.51.50.40"],
        banner="澄观证券东港托管机房 低延时交换机 未经授权禁止登录", dt=dt(10, 14, 21, 5), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:cisco"],
          scenario="澜岳网络在切换前一周备份的托管机房低延时交换机运行配置，含 type 5/7/9 口令和 TACACS 共享密钥",
          planted=cred_plants(art) + [P("host", sw["name"], "hostname"), P("ip", sw["ip"], "Eth1/2 地址"),
                                      P("ip", "10.51.50.30", "TACACS 服务器")],
          risks=["privileged_account_exposure", "default_or_weak_password", "plaintext_credential"])

    # ---- 华为风格：核心交换机
    rel = "网络设备/核心交换/CG-CORE-SW01_display-current.cfg"
    core = DV["core"]
    art = O.write_huawei_vrp(
        sysname=core["name"],
        users=[{"name": "netadmin", "password": PW["net"], "store": "irreversible-cipher", "privilege": 15,
                "service_types": ["ssh", "terminal"]},
               {"name": "audit_ro", "password": "Aud#Core2025", "store": "cipher", "privilege": 1,
                "service_types": ["ssh"]}],
        super_password="CgCore#Sup21",
        interfaces=[{"name": "Vlanif10", "description": "TRADE-CORE", "address": "10.51.10.1/24"},
                    {"name": "Vlanif20", "description": "QUOTE-MCAST", "address": "10.51.20.1/24"},
                    {"name": "Vlanif30", "description": "OFFER", "address": "10.51.30.1/24"},
                    {"name": "Vlanif40", "description": "APP", "address": "10.51.40.1/24"},
                    {"name": "Vlanif50", "description": "OPS-MGMT", "address": "10.51.50.1/24"}],
        acls=[{"number": 3000, "rules": jump}],
        snmp=[{"community": PW["snmp_rw"], "access": "write", "acl": 2000}],
        extra_lines=["multicast routing-enable", "#",
                     "interface LoopBack1", " description PIM-RP-MCAST", " ip address 10.51.255.1 255.255.255.255",
                     " pim sm", "#",
                     "interface MEth0/0/0", " description OAM-MGMT", " ip address 10.51.0.1 255.255.0.0", "#",
                     "vlan 20", " igmp-snooping enable"],
        vty_acl=3000, ntp_servers=["10.51.50.5"], dt=dt(10, 13, 18, 30), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:huawei"],
          scenario="10 月 13 日切换演练当晚，网络组沈若溪按变更单留存的交易核心交换机配置快照，Vlanif20 承载交易所行情组播，"
                   "LoopBack1（10.51.255.1）为 PIM-SM 汇聚点，Vlan20 开启 IGMP Snooping",
          planted=cred_plants(art) + [P("host", core["name"], "sysname"), P("ip", "10.51.20.1", "Vlanif20 地址"),
                                      P("ip", "10.51.50.5", "NTP 服务器"), P("ip", "10.51.255.1", "LoopBack1 地址"),
                                      P("ip", "10.51.0.1", "MEth0/0/0 管理地址")],
          risks=["privileged_account_exposure"])

    # ---- H3C 风格：交易所专线路由器
    rel = "网络设备/交易所专线/CG-EXR-RT01.cfg"
    ex = DV["exr"]
    art = O.write_h3c_comware(
        sysname=ex["name"],
        users=[{"name": "admin", "password": "Exr#Admin2022"},
               {"name": "netops", "password": PW["net"], "store": "simple", "role": "network-admin",
                "service_types": ["ssh", "terminal"]}],
        super_password="H3cSup#Exr22",
        interfaces=[{"name": "GigabitEthernet1/0/1", "address": ex["wan"] + "/27"},
                    {"name": "GigabitEthernet1/0/2", "address": ex["ip"] + "/24"}],
        acls=[{"number": 3001, "rules": jump}],
        snmp=[{"community": PW["snmp_ro"], "access": "read"}, {"community": PW["snmp_rw"], "access": "write"}],
        comware=7, rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:h3c"],
          scenario="交易所专线路由器配置备份，netops 本地账号用 simple 明文保存，SNMP 读写团体名同时开放",
          planted=cred_plants(art) + [P("host", ex["name"], "sysname"), P("ip", ex["wan"], "G1/0/1 地址")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # ---- FortiGate 风格：互联网防火墙
    rel = "网络设备/互联网边界/CG-FW-INET01_full-config.conf"
    fw = DV["fw"]
    art = O.write_fortigate(
        hostname=fw["name"],
        admins=[{"name": "admin", "password": "FwInet#Cg2024", "trusthosts": ["10.51.50.20/32"]},
                {"name": "mingzhan_ops", "password": "Mz@2024ops", "profile": "prof_admin",
                 "trusthosts": ["10.51.200.0/24"]}],
        interfaces=[{"name": "wan1", "address": fw["wan"] + "/28", "allowaccess": ["ping"], "role": "wan",
                     "description": "互联网出口"},
                    {"name": "internal", "address": fw["ip"] + "/24", "allowaccess": ["ping", "https", "ssh"],
                     "alias": "CG-APP", "description": "应用区"}],
        acls=[{"name": "QAPI-IN", "srcintf": "wan1", "dstintf": "internal",
               "rules": [{"action": "permit", "protocol": "tcp", "src": "203.0.113.40/26", "dst": "10.51.40.51/32",
                          "dst_port": 9443, "remark": "量化客户白名单（托管机房出口段，一户一地址）"}]}],
        snmp=[{"community": "Cg-FW-ro2024", "hosts": ["10.51.50.40"]}],
        ipsec=[{"name": "TO-LCB-BANK", "interface": "wan1", "remote_gw": "192.0.2.141", "psk": "Lcb#Ipsec2025"}],
        ldap=[{"name": "CGSEC-AD", "server": S["ad"]["ip"], "dn": "dc=corp,dc=chengguan-sec,dc=example",
               "username": "CN=svc_fwldap,OU=Service,DC=corp,DC=chengguan-sec,DC=example", "password": "FwLdap#Cg24"}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:fortigate"],
          scenario="互联网区 FortiGate 的整机备份：量化客户入站白名单、通往澜川商业银行存管备份链路的隧道密钥和管理员走域认证的绑定账号都在里面",
          planted=cred_plants(art) + [P("host", fw["name"], "hostname"), P("ip", fw["wan"], "wan1 地址"),
                                      P("ip", "192.0.2.141", "IPsec remote-gw"), P("ip", S["ad"]["ip"], "LDAP 服务器")],
          risks=["privileged_account_exposure", "plaintext_credential"])


# ============================================================================ 运维连接
def _opsconn(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "远程运维/RDP/投行底稿服务器.rdp"
    art = O.write_rdp(full_address="%s:3389" % S["dg"]["ip"], username="ibwp_admin", domain="CGSEC",
                      password=S["dg"]["pw"], gateway="rdgw." + D, description="投行底稿管理系统服务器", rng=c.rng(rel))
    blob = stored(art, "password 51")
    c.add(rel, art, fmt="rdp", features=["non_utf8_encoding"],
          scenario="投行总部系统管理员桌面上保存口令的底稿服务器远程桌面连接，经 RD 网关登录",
          planted=[P("password_hash", blob[:96], "password 51:b（DPAPI blob 开头）", "明文 %s" % S["dg"]["pw"]),
                   P("ip", S["dg"]["ip"], "full address"), P("account", "ibwp_admin", "username"),
                   P("host", "rdgw." + D, "gatewayhostname")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/VPN/恒朔金融驻场运维.ovpn"
    # 内嵌块用语料里真实生成的内部根 CA 与其签发的客户端证书（securities-19），种子与 _keys 的根证书一致
    ca = crypto.ca_certificate(c.rng("证书/ca/澄观证券内部根CA.crt"),
                               subject=crypto.make_name("Chengguan Securities Internal Root CA", o=ctx.ORG["en"],
                                                        ou="Information Technology", email="pki-admin@" + D))
    r = c.rng(rel + "/client-cert")
    csrv = crypto.server_certificate(ca, r, cn="hs-wuhd.client." + D, o=ctx.ORG["en"], san=["hs-wuhd.client." + D])
    key_head = next(ln for ln in csrv.meta["key_artifact"].data.decode().splitlines() if ln.startswith("-----BEGIN"))
    art = O.write_ovpn(remote=ctx.DEVICES["vpn"]["host"], port=1194, proto="udp",
                       ca=ca.data.decode(), cert=csrv.data.decode(), key=csrv.meta["key_artifact"].data.decode(),
                       auth_user_pass=("hs-wuhd", PW["vpn"]), rng=c.rng(rel),
                       comments=["新一代集中交易切换保障：恒朔金融实施组共用，只放行到 10.51.50.20 运维堡垒机",
                                 "客户端证书由公司内部根 CA 签发，撤销即断开；保障期截至 2026-11-30，盘中 9:15-15:00 不得连入"])
    c.add(rel, art, fmt="ovpn",
          scenario="恒朔金融柜台实施组三名驻场人员共用的 hs-wuhd 隧道配置（内嵌公司内部根 CA 签发的客户端证书），"
                   "切换保障期内开通，账号口令以内联 auth-user-pass 写死",
          planted=[P("credential", PW["vpn"], "<auth-user-pass> 内联"), P("account", "hs-wuhd", "<auth-user-pass>"),
                   P("host", ctx.DEVICES["vpn"]["host"], "remote"), P("private_key", key_head, "<key> 块（客户端证书私钥）"),
                   P("certificate", "-----BEGIN CERTIFICATE-----", "<ca>/<cert> 块（公司内部根 CA 及其签发的客户端证书）")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "远程运维/WireGuard/临江灾备备份通道.conf"
    art = O.write_wireguard(
        interface={"address": "10.51.250.2/32", "dns": "10.51.50.10", "listen_port": 51820},
        peers=[{"name": "linjiang-dr", "endpoint": "203.0.113.40:51820", "allowed_ips": ctx.NET["dr"],
                "preshared_key": True, "persistent_keepalive": 25}],
        comments=["日终清算文件（结算明细、对账回报）推送临江同城灾备的备用链路", "灾备专线中断时由清算组值班人员手工拉起，平时不启用"], rng=c.rng(rel))
    c.add(rel, art, fmt="wireguard",
          scenario="清算托管部为灾备专线中断准备的日终清算文件推送隧道，平时不拉起，接口私钥与对端 PSK 都以明文躺在配置里",
          planted=[P("access_key", art.meta["keys"]["interface"]["private_key"], "[Interface] PrivateKey"),
                   P("ip", "203.0.113.40", "[Peer] Endpoint"), P("cidr", ctx.NET["dr"], "AllowedIPs")],
          risks=["plaintext_credential"])

    rel = "运维密钥/bastion/ssh_config"
    art = O.write_ssh_config(
        hosts=[{"host": "bastion", "hostname": S["bastion"]["ip"], "user": "wen.xiaozhou", "port": 2222,
                "identity_file": "~/.ssh/id_ed25519", "comment": "运维堡垒机"},
               {"host": "jzjy-db01", "hostname": S["jzjy"]["ip"], "user": "oracle", "proxy_jump": "bastion",
                "comment": "集中交易主库"},
               {"host": "qs-app01", "hostname": S["clear"]["ip"], "user": "oracle", "proxy_jump": "bastion",
                "local_forward": "11521 127.0.0.1:1521"},
               {"host": "bp-dg01", "hostname": "10.51.60.11", "user": "root", "proxy_jump": "bastion",
                "strict_host_key_checking": "no"}],
        global_options={"server_alive_interval": 30})
    c.add(rel, art, fmt="ssh_config",
          scenario="DBA 闻晓舟笔记本上的 SSH 客户端配置，经堡垒机跳转到集中交易主库、清算库和托管机房报盘机",
          planted=[P("ip", S["bastion"]["ip"], "Host bastion"), P("ip", S["jzjy"]["ip"], "Host jzjy-db01"),
                   P("ip", "10.51.60.11", "Host bp-dg01"), P("account", "wen.xiaozhou", "User"),
                   P("account", "root", "Host bp-dg01 User")],
          risks=["privileged_account_exposure"])

    rel = "信息技术部/Oracle客户端/tnsnames.ora"
    art = O.write_tnsnames(
        entries=[{"alias": "JZJYDB", "hosts": [(S["jzjy"]["ip"], 1521), ("10.51.80.11", 1521)],
                  "service_name": "jzjydb", "load_balance": False, "failover": True},
                 {"alias": "RZRQDB", "host": S["rzrq"]["ip"], "port": 1521, "service_name": "rzrqdb"},
                 {"alias": "QSDB", "host": S["clear"]["ip"], "port": 1521, "service_name": "qsdb"},
                 {"alias": "JZJYHIS", "host": "jzjyhis-db." + D, "port": 1521, "sid": "JZJYHIS"}],
        comments=["澄观证券交易核心区 Oracle 连接串（主库 + 同城灾备 failover）"])
    c.add(rel, art, fmt="tnsnames",
          scenario="信息技术部统一下发的 tnsnames.ora，列出集中交易、两融、清算和历史库地址，带灾备 failover",
          planted=[P("ip", S["jzjy"]["ip"], "JZJYDB HOST"), P("ip", "10.51.80.11", "JZJYDB 灾备 HOST"),
                   P("host", "jzjyhis-db." + D, "JZJYHIS HOST"), P("business_system", "RZRQDB", "别名")],
          risks=[])

    rel = "监管报送/ODBC/odbc.ini"
    art = O.write_odbc_ini(dsns=[
        {"name": "JGBS", "driver": "Oracle 19 ODBC driver", "description": "监管报送平台 Oracle 库（ETL 直连）",
         "server": "10.51.40.62", "port": 1521, "database": "JGBS", "uid": S["report"]["admin"], "pwd": PW["report"]},
        {"name": "SDX", "driver": "MySQL ODBC 8.0 Unicode Driver", "description": "适当性系统库（井佳的月度报表账号）",
         "server": "10.51.40.72", "port": 3306, "database": "sdx", "uid": "sdx_report", "pwd": "SdxRpt#2025"}],
        comments=["监管报送 ETL 与适当性月度报表的数据源登记（jgbs-rpt01，风险管理部房雪松 2026-07 下发）"])
    c.add(rel, art, fmt="odbc_ini",
          scenario="监管报送报表服务器上的 ODBC 数据源，报送 ETL 账号和适当性报表账号口令明文保存",
          planted=[P("credential", PW["report"], "[JGBS] PWD"), P("account", S["report"]["admin"], "[JGBS] UID"),
                   P("credential", "SdxRpt#2025", "[SDX] PWD"), P("ip", "10.51.40.72", "[SDX] Server")],
          risks=["plaintext_credential", "password_reuse"])


# ============================================================================ 远程工具会话
def _remote(c, ctx):
    S, PW = ctx.SYS, ctx.PW

    rel = "远程运维/Xshell/集中交易主库-oracle.xsh"
    art = O.write_xshell_session(host=S["jzjy"]["ip"], username="oracle", password=PW["jzjy"], port=22,
                                 description="集中交易主库 oracle（与应用账号同口令）", version="7.0")
    c.add(rel, art, fmt="xsh", features=["non_utf8_encoding"],
          scenario="闻晓舟值守日终批处理时开的 Xshell 会话，连集中交易主库 oracle 用户，Xshell 把口令加密存进了会话文件",
          planted=[P("password_hash", stored(art, "[CONNECTION:AUTHENTICATION]"), "Password", "明文 %s" % PW["jzjy"]),
                   P("ip", S["jzjy"]["ip"], "Host"), P("account", "oracle", "UserName")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/SecureCRT/Sessions/报盘网关bp-gw01.ini"
    art = O.write_securecrt_session(host=S["bp"]["ip"], username=S["bp"]["admin"], password=PW["bp"],
                                    description="报盘网关 bp-gw01\n盘中禁止重启", rng=c.rng(rel))
    c.add(rel, art, fmt="securecrt",
          scenario="报盘工程师 SecureCRT 里保存口令的报盘网关会话",
          planted=[P("password_hash", stored(art, 'S:"Password V2"'), 'S:"Password V2"', "明文 %s" % PW["bp"]),
                   P("ip", S["bp"]["ip"], "Hostname"), P("account", S["bp"]["admin"], "Username")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/MobaXterm/交易运维会话.mxtsessions"
    sess = [{"name": "堡垒机", "type": "ssh", "host": S["bastion"]["ip"], "port": 2222, "username": "yue.jun"},
            {"name": "行情网关", "type": "ssh", "host": S["hq"]["ip"], "port": 22, "username": S["hq"]["admin"]},
            {"name": "存管前置", "type": "ssh", "host": S["cg"]["ip"], "port": 22, "username": S["cg"]["admin"]},
            {"name": "域控", "type": "rdp", "host": S["ad"]["ip"], "port": 3389, "username": "Administrator"}]
    art = O.write_mobaxterm_sessions(sessions=sess, folder="澄观交易运维")
    c.add(rel, art, fmt="mobaxterm",
          scenario="岳峻导出的 MobaXterm 会话书签，覆盖堡垒机、行情网关、存管前置和域控",
          planted=[P("ip", s["host"], "会话 %s" % s["name"]) for s in sess] +
                  [P("account", S["cg"]["admin"], "存管前置 用户"), P("account", "Administrator", "域控 用户")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/FinalShell/conn/投顾平台tougu-app01.json"
    art = O.write_finalshell_conn(name="投顾平台-tougu-app01", host=S["tg"]["ip"], username="root",
                                  password="Tougu#Root25", description="投顾组合调仓信号推送服务（鸣栈信息驻场维护，20:00 后推送）",
                                  dt=dt(6, 3, 14, 10), rng=c.rng(rel))
    c.add(rel, art, fmt="finalshell",
          scenario="投顾外包商鸣栈信息的驻场电脑里，FinalShell 记住了 tougu-app01 的 root 口令，晚间调仓信号推送失败时用它排障",
          planted=[P("password_hash", stored(art, "password"), "password", "明文 Tougu#Root25"),
                   P("ip", S["tg"]["ip"], "host"), P("account", "root", "user_name")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/Navicat/OTC与适当性库连接.ncx"
    art = O.write_navicat_ncx(connections=[
        {"name": "otcdb-生产", "type": "postgresql", "host": "10.51.40.22", "username": S["otc"]["admin"],
         "password": PW["otc"], "database": "otcdb",
         "ssh": {"host": S["bastion"]["ip"], "port": 2222, "username": "bastion_root", "password": S["bastion"]["pw"]}},
        {"name": "sdx-生产", "type": "mysql", "host": "10.51.40.72", "username": S["sdx"]["admin"],
         "password": S["sdx"]["pw"], "database": "sdx"}])
    # 工具包把 SettingsSavePath 硬编码为 C:\Users\lcbnk\...（与其他行业相同），这里按本行业画像改为尚文博的用户目录
    data = art.data.replace(b"lcbnk", b"shang.wenbo")
    c.add(rel, data, fmt="ncx",
          scenario="OTC 新产品上线前尚文博把 Navicat 连接导出给同事核对产品风险等级映射，柜台债库、适当性库和堡垒机隧道口令一并带出",
          planted=cred_plants(art) + [P("ip", "10.51.40.22", "otcdb Host"), P("ip", "10.51.40.72", "sdx Host")],
          risks=["privileged_account_exposure"])


# ============================================================================ 密钥与证书
def _keys(c, ctx):
    D, ORG = ctx.D, ctx.ORG
    KEYR = ["plaintext_credential"]
    rel = "证书/ca/澄观证券内部根CA.crt"
    r = c.rng(rel)
    ca_cn = "Chengguan Securities Internal Root CA"
    ca_mail = "pki-admin@" + D
    ca = crypto.ca_certificate(r, subject=crypto.make_name(ca_cn, o=ORG["en"], ou="Information Technology", email=ca_mail))
    cap = [P("certificate", ca_cn, "主题 CN"), P("email", ca_mail, "主题 emailAddress"),
           P("domain", D, "主题 emailAddress 域名")]
    c.add(rel, ca, fmt="crt", scenario="PKI 管理员庞朗签发报盘网关与内部站点证书所用的自建根证书，营业部柜台终端和掌上澄观测试机都要求预置",
          planted=cap, risks=[])
    c.add("证书/ca/澄观证券内部根CA.cer", crypto.convert_certificate(ca, encoding="der", ext="cer"), fmt="cer",
          scenario="同一根证书转成 DER 的副本，东港托管机房的 KVM 管理页只认这种编码",
          planted=cap, risks=[])

    # 报盘网关 → 交易所 TLS 证书
    bp_cn = "bp-gw01.offer." + D
    r = c.rng(P12_PATH)
    bsrv = crypto.server_certificate(ca, r, cn=bp_cn, o=ORG["en"], san=[bp_cn, ctx.SYS["bp"]["ip"]])
    c.add("证书/报盘/bp-gw01-fullchain.pem", crypto.cert_chain_pem(bsrv, ca), fmt="pem",
          scenario="报盘组按交易所接入测试要求提交的 bp-gw01 证书链文件，站点证书在前、自建根证书在后",
          planted=[P("domain", bp_cn, "服务器证书 CN"), P("certificate", ca_cn, "链中的根 CA")],
          risks=[])
    c.add("证书/报盘/bp-gw01.key", bsrv.meta["key_artifact"], fmt="key_pem",
          scenario="bp-gw01 连交易所的 TLS 私钥，年度换证时从网关拷出后没加密码，一直留在信息技术部证书目录",
          planted=[P("private_key", BEGIN_RSA, "PEM 首行")], risks=KEYR)
    c.add(P12_PATH, crypto.pkcs12(key=bsrv, cert=bsrv, ca_certs=[ca], password=P12_PW, cert_encryption="none", rng=r),
          fmt="p12", password=P12_PW, features=["password_required"],
          scenario="报盘网关证书与私钥的 PKCS#12 打包，灾备演练时发现灾备侧版本过旧后重新导出",
          planted=[P("domain", bp_cn, "明文 certBag 中的 CN")], risks=[])

    # App 后端 IIS 证书
    api_host = ctx.SYS["app"]["host"]
    r = c.rng(PFX_PATH)
    asrv = crypto.server_certificate(ca, r, cn=api_host, o=ORG["en"], san=[api_host, "203.0.113.36"])
    c.add("证书/app/api.chengguan-sec.der", crypto.convert_certificate(asrv, encoding="der"), fmt="der",
          scenario="掌上澄观 App 后端 HTTPS 证书（DER），提交给移动安全检测机构核对证书绑定",
          planted=[P("domain", api_host, "主题 CN")], risks=[])
    c.add(PFX_PATH, crypto.pkcs12(key=asrv, cert=asrv, ca_certs=[ca], password=PFX_PW, cert_encryption="leaf", rng=r,
                                  ext="pfx"),
          fmt="pfx", password=PFX_PW, features=["password_required"],
          scenario="掌上澄观接口域名的证书包，移动应用安全检测前重签；包内只加密了站点证书和私钥，根证书部分不需口令就能读出",
          planted=[P("certificate", ca_cn, "明文 certBag 中的 CA CN"), P("domain", api_host, "加密 certBag 中的终端证书 CN")],
          risks=[])

    # 投顾平台 JKS
    tg_host = ctx.SYS["tg"]["host"]
    r = c.rng(JKS_PATH)
    tsrv = crypto.server_certificate(ca, r, cn=tg_host, o=ORG["en"], san=[tg_host])
    c.add(JKS_PATH, crypto.jks_keystore(private=[("tougu", tsrv, [tsrv, ca])], trusted=[("cgsec-root", ca)],
                                        password=JKS_PW, rng=r),
          fmt="jks", password=JKS_PW, features=["password_required"],
          scenario="鸣栈信息部署投顾平台接入层时生成的 Java 密钥库，口令沿用 keytool 出厂值没有修改",
          planted=[P("domain", tg_host, "证书链 CN"), P("certificate", "tougu", "私钥条目别名")],
          risks=["default_or_weak_password"])

    rel = "证书/投顾/server.xml"
    xml = ("Server", {"port": "8005", "shutdown": "SHUTDOWN"}, [
        ("Service", {"name": "Catalina"}, [
            ("Connector", {"port": "8443", "protocol": "org.apache.coyote.http11.Http11NioProtocol",
                           "SSLEnabled": "true", "scheme": "https", "secure": "true",
                           "keystoreFile": "conf/tougu-keystore.jks", "keystorePass": JKS_PW, "keyAlias": "tougu"}, None),
            ("Engine", {"name": "Catalina", "defaultHost": tg_host}, [
                ("Host", {"name": tg_host, "appBase": "webapps"}, None)])])])
    c.add(rel, T.write_xml(xml, ext="xml"), fmt="xml",
          scenario="投顾平台 8443 端口的 Tomcat 配置随版本包一起放进发布目录，keystorePass 就是密钥库的默认口令",
          planted=[P("credential", JKS_PW, "Connector keystorePass", "用于打开 " + JKS_PATH),
                   P("host", tg_host, "Engine defaultHost")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])

    rel = "证书/证书导入口令登记（勿外传）.txt"
    txt = "\n".join([MARK, "报盘与 App 证书年检台账（PKI 管理员 庞朗，2026-09-22 更新，年检截止 10 月 10 日）", "",
                     "证书文件 | 用途 | 到期 | 导入口令 | 保管",
                     "%s | 报盘网关连东港所、南湾所交易接入 TLS | 2027-11 | %s | 报盘组聂一鸣" % (P12_PATH, P12_PW),
                     "%s | 掌上澄观接口 IIS 站点 | 2027-05 | %s | 应用组晏子豪" % (PFX_PATH, PFX_PW),
                     "%s | 投顾平台接入层 Tomcat | 2027-03 | 未改（keytool 出厂值） | 鸣栈信息" % JKS_PATH, "",
                     "备注：交易所下发的交易单元数字证书由报盘组单独登记，换发按交易所技术通知办理；",
                     "年检完成后各保管人在本台账签字，台账本身不出信息技术部。", ""])
    c.add(rel, T.write_text(txt, crlf=True), fmt="txt",
          scenario="庞朗为年度换证准备的证书台账，保管人一列之外，报盘网关证书包和 App 站点证书包的导入口令也写在了表里",
          planted=[P("credential", P12_PW, "台账第 1 行", "用于打开 " + P12_PATH),
                   P("credential", PFX_PW, "台账第 2 行", "用于打开 " + PFX_PATH), P("person", "庞朗", "台账标题")],
          risks=["plaintext_credential"])

    rel = "运维密钥/dba-闻晓舟/id_ed25519"
    r = c.rng(rel)
    ed = crypto.gen_ed25519_key(r)
    cm = "wen.xiaozhou@bastion." + D
    a = crypto.openssh_private_key(ed, comment=cm, rng=r)
    c.add(rel, a, fmt="key_openssh", scenario="DBA 闻晓舟日终批处理值守时登录堡垒机 2222 端口用的 OpenSSH 私钥，生成时直接回车跳过了保护口令",
          planted=[P("private_key", BEGIN_OSSH, "首行")], risks=KEYR)
    c.add("运维密钥/dba-闻晓舟/id_ed25519.pub", a.meta["public_artifact"], fmt="ssh_pub",
          scenario="闻晓舟提交给堡垒机管理员登记的 .pub 文件，注释暴露了 wen.xiaozhou 账号和堡垒机域名",
          planted=[P("account", cm, "公钥注释")], risks=[])

    rel = "运维密钥/厂家/hs-wuhd.ppk"
    r = c.rng(rel)
    rs = crypto.gen_rsa_key(r, 2048)
    c.add(rel, crypto.putty_ppk(rs, comment="hs-wuhd@jzjy2", rng=r), fmt="ppk",
          scenario="恒朔金融驻场工程师交来的 PuTTY 私钥，用于登录新柜台应用服务器",
          planted=[P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行")], risks=KEYR)

    rel = "运维密钥/dba-闻晓舟/known_hosts"
    r = c.rng(rel)
    hk1, hk2 = crypto.gen_ed25519_key(r), crypto.gen_ec_key(r)
    entries = [{"hosts": [ctx.SYS["bastion"]["host"], ctx.SYS["bastion"]["ip"]], "key": hk1, "port": 2222},
               {"hosts": [ctx.SYS["jzjy"]["ip"]], "key": hk2},
               {"hosts": [ctx.SYS["clear"]["host"]], "key": ed}]
    a = crypto.known_hosts(entries, hashed=True, rng=r)
    hp = [P("host", h[0], "哈希主机字段第 %d 条" % (i + 1), "明文为 %s" % h[1]) for i, h in enumerate(a.meta["hosts"][:3])]
    c.add(rel, a, fmt="known_hosts",
          scenario="闻晓舟笔记本 .ssh 下的 known_hosts，主机名虽已哈希，拿 10.51 网段逐个算一遍就能还原出堡垒机、集中交易主库和清算主机",
          planted=hp, risks=[])

    a = crypto.authorized_keys([
        {"key": ed, "comment": cm, "options": ['from="10.51.50.20"', "no-port-forwarding"]},
        {"key": rs, "comment": "hs-wuhd@jzjy2"}])
    c.add("运维密钥/jzjy2-app01/authorized_keys", a, fmt="authorized_keys",
          scenario="新柜台应用服务器 root 的 authorized_keys，厂家驻场公钥在切换支持期结束后没有清理",
          planted=[P("account", cm, "第 1 条注释"), P("ip", "10.51.50.20", "from= 选项"),
                   P("account", "hs-wuhd@jzjy2", "第 2 条注释")],
          risks=["privileged_account_exposure"])


# ============================================================================ 开发工具导出
def _devtools(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "数据分析/两融客户维持担保比例分布分析.ipynb"
    code1 = ("import cx_Oracle\nimport pandas as pd\n\n"
             "conn = cx_Oracle.connect(user='%s', password='%s', dsn='%s:1521/RZRQDB')\n"
             "sql = \"select khh, wcdbbl, rzye, rqye from rzrq_khzc where rq = '20260724'\"\n"
             "df = pd.read_sql(sql, conn)\ndf.describe()" % (S["rzrq"]["admin"], S["rzrq"]["pw"], S["rzrq"]["ip"]))
    art = O.write_ipynb(cells=[
        {"type": "markdown", "source": "# 7 月 24 日两融客户维持担保比例分布\n分析人：关一帆（风险管理部）"},
        {"type": "code", "source": code1, "execution_count": 1,
         "outputs": [{"output_type": "execute_result", "text": "            wcdbbl          rzye\n"
                      "count  18342.000  1.834200e+04\nmean       2.871  6.120443e+05"}]},
        {"type": "code", "source": "df[df.wcdbbl < 1.5].shape[0]", "execution_count": 2,
         "outputs": [{"output_type": "execute_result", "text": "437"}]}])
    c.add(rel, art, fmt="ipynb",
          scenario="风控岗关一帆做维持担保比例分布分析的 Jupyter 笔记本，连接语句里写着两融风控库口令",
          planted=[P("credential", S["rzrq"]["pw"], "第 1 个代码单元 password="), P("ip", S["rzrq"]["ip"], "dsn="),
                   P("account", S["rzrq"]["admin"], "user="), P("person", "关一帆", "标题单元")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "开发调试/监管报送平台登录抓包（2026-07-03）.har"
    base = "https://" + S["report"]["host"]
    r = c.rng(rel)
    sig = "".join(r.choice("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-") for _ in range(43))
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ0ZW5nLmhhb3JhbiIsInJvbGUiOiJyZXBvcnRfYWRtaW4iLCJleHAiOjE3NTEyMzQ1Njd9." + sig
    art = O.write_har(entries=[
        {"method": "POST", "url": base + "/api/auth/login", "request_headers": {"Content-Type": "application/json"},
         "request_body": '{"username":"teng.haoran","password":"Thr#Jgbs0703"}', "status": 200,
         "response_headers": {"Set-Cookie": "JGBSSESSION=4d7e19c0a2b3; Path=/; HttpOnly"},
         "response_body": '{"code":0,"token":"%s"}' % tok, "server_ip": S["report"]["ip"]},
        {"method": "GET", "url": base + "/api/report/task?date=2026-07-03",
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 302, "status_text": "Found",
         "response_headers": {"Location": base + "/login?reason=session-expired",
                              "Set-Cookie": "JGBSSESSION=4d7e19c0a2b3; Path=/; Max-Age=0"},
         "response_body": "", "response_mime": "text/plain", "redirect_url": "/login?reason=session-expired",
         "server_ip": S["report"]["ip"]},
        {"method": "GET", "url": base + "/login?reason=session-expired", "status": 200,
         "response_headers": {"Content-Type": "text/html; charset=utf-8"}, "response_mime": "text/html",
         "response_body": "<html><body><p>会话已过期，请重新登录。</p></body></html>", "server_ip": S["report"]["ip"]}],
        page_title="监管报送平台", dt=dt(7, 3, 16, 5))
    c.add(rel, art, fmt="har",
          scenario="7 月 3 日报送客户资金日报时，滕浩然登录后访问报送任务被 302 弹回登录页（会话过期），"
                   "存下 Chrome 网络记录发给厂商排查，里面有他的报送平台口令和会话令牌",
          planted=[P("credential", "Thr#Jgbs0703", "login 请求体"), P("account", "teng.haoran", "login 请求体"),
                   P("credential", tok, "响应 token / Authorization 头"), P("url", base + "/api/auth/login", "请求 URL"),
                   P("ip", S["report"]["ip"], "serverIPAddress")],
          risks=["plaintext_credential"])

    rel = "量化网关/接口调试/量化网关接口.postman_collection.json"
    api = "https://" + S["qapi"]["host"] + ":9443"
    art = O.write_postman_collection(
        name="量化网关生产运维（白名单与限速）", description="量化业务组调整客户白名单、报单限速用，直连生产网关；仅限晏子豪、韶华使用",
        auth={"type": "bearer", "token": "cgq-ops-7a93e1d04b6c52f8e9"},
        variables={"base": api, "ops_user": S["qapi"]["admin"], "ops_pass": S["qapi"]["pw"]},
        requests=[{"name": "运维登录", "method": "POST", "url": "{{base}}/ops/login",
                   "headers": {"Content-Type": "application/json"},
                   "body": '{"username":"{{ops_user}}","password":"{{ops_pass}}"}'},
                  {"name": "客户管理", "items": [
                      {"name": "白名单查询", "method": "GET", "url": "{{base}}/ops/whitelist?fund=880100023417"},
                      {"name": "调整限速", "method": "POST", "url": "{{base}}/ops/limit",
                       "body": '{"fund":"880100023417","rps":200}'}]}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="postman",
          scenario="量化业务组给客户调报单限速时用的生产运维请求集，集合变量存着网关运维口令，鉴权页签放着长期有效的令牌",
          planted=[P("credential", S["qapi"]["pw"], "变量 ops_pass"), P("account", S["qapi"]["admin"], "变量 ops_user"),
                   P("credential", "cgq-ops-7a93e1d04b6c52f8e9", "集合 auth bearer"), P("url", api, "变量 base")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"])

    rel = "量化网关/接口调试/openapi.yaml"
    art = O.write_openapi(
        title="量化交易接入 API", version="2.1.0", servers=[api, "http://%s:8080" % S["qapi"]["ip"]],
        description="澄观证券量化交易接入 API。技术联系人：晏子豪 yan.zihao@" + D,
        security_schemes={"bearer": {"type": "http", "scheme": "bearer"}}, global_security=["bearer"],
        endpoints=[{"path": "/ops/login", "method": "post", "summary": "运维登录",
                    "request_example": {"username": S["qapi"]["admin"], "password": S["qapi"]["pw"]}},
                   {"path": "/v1/order", "method": "post", "summary": "委托下单"},
                   {"path": "/v1/order/cancel", "method": "post", "summary": "撤单"}], fmt="yaml")
    c.add(rel, art, fmt="openapi",
          scenario="量化网关的 OpenAPI 文档，示例请求里直接用了运维账号真实口令，曾发给客户技术团队",
          planted=[P("credential", S["qapi"]["pw"], "login 示例请求"), P("ip", S["qapi"]["ip"], "servers"),
                   P("email", "yan.zihao@" + D, "info.description"), P("person", "晏子豪", "info.description")],
          risks=["plaintext_credential", "password_reuse"])

    ak, sk = ids.aliyun_keys(c.rng("报送归档上云/terraform.tfvars"))
    rel = "报送归档上云/main.tf"
    B, E = O.HclBlock, O.HclExpr
    blocks = [
        B("provider", "alicloud", body={"access_key": E("var.access_key"), "secret_key": E("var.secret_key"),
                                        "region": "cn-shanghai"}),
        B("resource", "alicloud_vpc", "archive", body={"vpc_name": "cgsec-archive-vpc", "cidr_block": "172.22.0.0/16"}),
        B("resource", "alicloud_db_instance", "jgbs_archive",
          body={"engine": "MySQL", "engine_version": "8.0", "instance_type": "rds.mysql.s2.large",
                "instance_storage": 500, "security_ips": ["203.0.113.35"]}),
        B("resource", "alicloud_db_account", "jgbs_archive",
          body={"db_instance_id": E("alicloud_db_instance.jgbs_archive.id"), "account_name": "jgbs_arc",
                "account_password": "JgbsArc#2026cloud"}),
    ]
    art = O.write_terraform(blocks=blocks, comments=["监管报送历史库（2016 年以前）云上只读归档试点，不接生产报送链路", "变更单 CG-CHG-2026-0412，执行人：滕浩然"])
    c.add(rel, art, fmt="tf",
          scenario="为满足报送数据长期保存要求，滕浩然把 2016 年以前的报送历史库迁到云上 RDS 的编排脚本，jgbs_arc 口令写死在 alicloud_db_account 里",
          planted=[P("credential", "JgbsArc#2026cloud", "alicloud_db_account.account_password"),
                   P("account", "jgbs_arc", "account_name"), P("ip", "203.0.113.35", "security_ips"),
                   P("cidr", "172.22.0.0/16", "cidr_block")],
          risks=["plaintext_credential"])

    rel = "报送归档上云/terraform.tfvars"
    art = O.write_tfvars({"access_key": ak, "secret_key": sk, "region": "cn-shanghai"},
                         comments=["报送归档试点子账号 cgsec-archive-admin 的密钥", "apply 完成后应在云控制台吊销，勿随目录拷贝"])
    c.add(rel, art, fmt="tfvars",
          scenario="滕浩然本机跑编排时用的变量文件，存着报送归档云子账号的 AccessKey ID 与 Secret，整个目录后来被拷到了共享盘",
          planted=[P("access_key", ak, "access_key"), P("access_key", sk, "secret_key")],
          risks=["plaintext_credential"])

    rel = "报送归档上云/terraform.tfstate"
    art = O.write_tfstate(resources=[
        {"type": "alicloud_db_instance", "name": "jgbs_archive", "provider": "alicloud",
         "attributes": {"id": "rm-cg0arc5d1e7b", "connection_string": "rm-cg0arc5d1e7b.mysql.rds.example.com",
                        "port": "3306"}},
        {"type": "alicloud_db_account", "name": "jgbs_archive", "provider": "alicloud",
         "attributes": {"account_name": "jgbs_arc", "account_password": "JgbsArc#2026cloud"},
         "sensitive": ["account_password"]}], outputs={"rds_host": "rm-cg0arc5d1e7b.mysql.rds.example.com"},
        serial=4, rng=c.rng(rel))
    c.add(rel, art, fmt="tfstate",
          scenario="归档 RDS 建好后生成的状态文件，jgbs_arc 的口令虽被标为 sensitive，在 state 里依旧原样可读",
          planted=[P("credential", "JgbsArc#2026cloud", "alicloud_db_account.attributes.account_password"),
                   P("host", "rm-cg0arc5d1e7b.mysql.rds.example.com", "connection_string")],
          risks=["plaintext_credential"])


# ============================================================================ 注册表、口令库、本地库、二进制、网页
def _misc(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG

    rel = "营业部/柜台终端/柜台终端自动登录.reg"
    art = O.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", "svc_branch"),
                    ("DefaultPassword", "REG_SZ", "Branch#Svc2026"), ("DefaultDomainName", "REG_SZ", "CGSEC")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\HengshuoFintech\GuiTai\Server",
         "values": [("Primary", "REG_SZ", "10.51.10.12"), ("Port", "REG_DWORD", 7001)]}])
    c.add(rel, art, fmt="reg", features=["non_utf8_encoding"],
          scenario="营业部运维为免输口令导入柜台终端的注册表文件，让终端开机自动以域服务账号登录",
          planted=[P("credential", "Branch#Svc2026", "Winlogon DefaultPassword"), P("account", "svc_branch", "DefaultUserName"),
                   P("ip", "10.51.10.12", "GuiTai Primary")],
          risks=["plaintext_credential", "password_reuse"])

    entries = [
        {"group": "域与堡垒机", "title": "域管理员", "username": S["ad"]["admin"], "password": PW["ad"],
         "url": "ldap://" + S["ad"]["host"]},
        {"group": "域与堡垒机", "title": "运维堡垒机", "username": S["bastion"]["admin"], "password": S["bastion"]["pw"],
         "url": "https://" + S["bastion"]["host"]},
        {"group": "交易核心", "title": "集中交易主库 sys", "username": "sys", "password": "JzSys#Ora2019",
         "notes": "主库 " + S["jzjy"]["ip"] + "，灾备 10.51.80.11"},
        {"group": "交易核心", "title": "报盘网关", "username": S["bp"]["admin"], "password": PW["bp"],
         "notes": "盘中禁止改口令；改后须同步东港托管机房备机 bp-dg01"},
        {"group": "存管前置", "title": "三方存管前置", "username": S["cg"]["admin"], "password": PW["cg"],
         "notes": "银证转账 8:30-16:00 开放，改口令需提前告知澜川、鹭洲两家存管行"},
        {"group": "云", "title": "报送归档云主账号", "username": "cgsec-archive-admin",
         "protected": {"SecretKey": "CgArcSecret-5e2a91c7"}},
    ]
    art = K.kdbx(password=KDBX_PW, entries=entries, rng=c.rng(KDBX_PATH), dt=dt(9, 28, 9),
                 database_name="交易运维口令库")
    c.add(KDBX_PATH, art, fmt="kdbx", password=KDBX_PW, features=["password_required"],
          scenario="交易运维组切换前把散落在 Excel 台账里的特权口令迁进的 KeePass 库，按交易核心、存管前置、报盘分组，主口令随启用通知群发",
          planted=[P("credential", PW["ad"], "域与堡垒机/域管理员"), P("account", S["ad"]["admin"], "域管理员 用户名"),
                   P("credential", S["bastion"]["pw"], "运维堡垒机"), P("credential", "JzSys#Ora2019", "集中交易主库 sys"),
                   P("credential", PW["bp"], "报盘网关"), P("credential", PW["cg"], "三方存管前置")],
          risks=["privileged_account_exposure", "password_reuse", "plaintext_credential"])

    rel = "掌上澄观App/客户端缓存/cgsec_app.db"
    r = c.rng(rel)
    custs = []
    acct = 10023417
    for i in range(12):
        n = ids.person_name(r)
        acct += r.randrange(37, 402)
        custs.append([i + 1, "3105%08d" % acct, n, ids.mobile(r), "cga-%012x" % r.getrandbits(48)])
    favs = [[i + 1, "%06d" % (600000 + r.randrange(4000)), custs[i % 12][1]] for i in range(40)]
    db = sqlitefmt.make_sqlite(tables={
        "account": {"columns": [("id", "INTEGER PRIMARY KEY"), ("fund_acct", "TEXT"), ("name", "TEXT"), ("mobile", "TEXT"),
                                ("token", "TEXT")], "rows": custs},
        "favorite": {"columns": [("id", "INTEGER PRIMARY KEY"), ("sec_code", "TEXT"), ("fund_acct", "TEXT")], "rows": favs},
        "kv": {"columns": [("k", "TEXT"), ("v", "TEXT")],
               "rows": [["server", "https://api." + D], ["last_login", custs[0][1]], ["marker", MARK]]}})
    c.add(rel, db, fmt="sqlite",
          scenario="App 测试从一台营业部演示手机里导出的本地 SQLite 缓存，12 名客户在这台手机上登录过，令牌未清理",
          planted=[P("person", u[2], "account 表") for u in custs[:6]] +
                  [P("phone", u[3], "account 表 mobile") for u in custs[:6]] +
                  [P("credential", custs[0][4], "account 表 token（首行客户）")],
          risks=["bulk_pii_exposure", "plaintext_credential"])

    rel = "备份/报盘机配置备份/bp-dg01_cfg.dat"
    r = c.rng(rel)
    art = T.binary_blob(["bpuser", PW["bp"], "10.51.60.11", "UNIT=0D0217", "GW=198.51.100.70"], rng=r, size=6144)
    c.add(rel, art, fmt="binary",
          scenario="恒朔金融报盘程序导出的二进制配置备份，报盘登录口令以字符串形式留在文件里",
          planted=[P("credential", PW["bp"], "字符串区"), P("account", "bpuser", "字符串区"), P("ip", "198.51.100.70", "字符串区")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "办公室/内网门户/新一代集中交易系统上线客户告知.html"
    art = M.html_page(
        title="新一代集中交易系统上线客户告知",
        paragraphs=["尊敬的客户：本公司新一代集中交易系统定于 2026 年 10 月 17 日至 18 日切换，期间暂停网上交易与银证转账。",
                    "10 月 19 日起请使用新版掌上澄观 App 登录，原交易密码保持不变。客户服务热线由经纪业务总部包振宇负责协调。",
                    "近期有不法分子冒充“%s”发送升级短信，本公司不会通过短信链接要求您输入交易密码。" % ORG["short"]],
        canary_id="cgsec-cutover-2026", author="办公室",
        links=[("新版 App 下载", "https://www.%s/app/download" % D)])
    c.add(rel, art, fmt="html", features=["external_image"],
          scenario="办公室在内网门户保存的切换客户告知网页，页面里嵌着外链跟踪像素（蜜标）",
          planted=[P("url", "https://canary.example.com/t.gif?id=cgsec-cutover-2026", "<img> 跟踪像素"),
                   P("person", "包振宇", "第 2 段"), P("url", "https://www.%s/app/download" % D, "下载链接")],
          risks=["external_reference_honeytoken"])

    rel = "远程运维/厂家切换支持接入说明（网页存档）.mht"
    html = ("<html><head><meta charset='utf-8'><title>新一代集中交易切换保障 第三方人员入场须知</title></head><body>"
            "<p>%s</p><h1>新一代集中交易切换保障 · 第三方人员入场须知</h1>"
            "<h2>一、保障时段</h2><p>10 月 17 日 15:30 闭市后至 10 月 19 日 9:00 开盘前；19 日起进入一个月跟踪期，"
            "跟踪期内盘中只允许查看，不允许任何变更。</p>"
            "<h2>二、远程接入</h2><p>入场登记后由信息安全岗开通 SSL VPN，网关 %s（%s）。"
            "保障账号首次下发的口令统一为 %s，登录后由本人在自助页修改。</p>"
            "<p>所有操作经运维堡垒机 %s 进入，报盘区和东港托管机房不对第三方开放直连，操作全程录像。</p>"
            "<h2>三、操作纪律</h2><p>涉及集中交易库、清算批处理的命令须双人复核，切换指挥部确认后执行；"
            "发现与交易所测试结果不一致的，立即报告值班经理，不得自行回退。</p>"
            "<img src='images/path.png'></body></html>"
            % (MARK, ctx.DEVICES["vpn"]["host"], ctx.DEVICES["vpn"]["ip"], PW["vpn"], S["bastion"]["ip"]))
    png = I.render_text(["SSL VPN -> 堡垒机 10.51.50.20 -> 交易核心区（录像审计）"], fmt="png", size=14)
    art = M.mht(html=html, resources=[{"location": "images/path.png", "data": png.data, "content_type": "image/png"}],
                page_url="http://portal.%s/it/jzjy2-cutover/third-party.htm" % D, dt=dt(10, 9, 15, 20))
    c.add(rel, art, fmt="mht",
          scenario="恒朔金融实施组把信息技术部门户上的切换保障入场须知另存成 MHT 转给新进场的同事，须知第二节写着保障账号的统一首发口令",
          planted=[P("credential", PW["vpn"], "第二节 远程接入"), P("host", ctx.DEVICES["vpn"]["host"], "第二节 远程接入"),
                   P("ip", S["bastion"]["ip"], "第二节 第 2 段")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])
