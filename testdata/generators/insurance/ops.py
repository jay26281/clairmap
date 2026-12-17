"""运维类文件：网络设备配置、运维连接配置、远程工具会话、密钥与证书、开发工具导出、注册表、口令库、本地库、网页。

这些文件多数由工具包按真实格式生成，口令在文件里以各工具自己的方式保存（哈希、可逆编码、加密串），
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
    S, PW, DV, D, N = ctx.SYS, ctx.PW, ctx.DEVICES, ctx.D, ctx.NET
    acl = [{"action": "permit", "protocol": "tcp", "src": "10.41.50.20/32", "dst": "any", "dst_port": 22,
            "remark": "仅堡垒机可登录"},
           {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]

    # ---- Cisco 风格：外联路由器（银行与医院专线）
    rel = "网络设备/外联前置区/HY-EXT-RTR01_running-config.cfg"
    r = c.rng(rel)
    er = DV["ext_rtr"]
    bank_acl = [{"action": "permit", "protocol": "tcp", "src": ctx.NET["bank_line"], "dst": ctx.SYS["bank"]["ip"],
                 "dst_port": 8443, "remark": "银保通前置交易端口（澜川银行 / 江州农商银行专线）"},
                {"action": "permit", "protocol": "tcp", "src": ctx.NET["bank_line"], "dst": ctx.SYS["bank"]["ip"],
                 "dst_port": 22, "remark": "银保通前置 SFTP 扣款文件"},
                {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]
    art = O.write_cisco_ios(
        hostname=er["name"], domain="dc." + D,
        users=[{"name": "netops", "password": PW["net"], "type": 5},
               {"name": "yf_support", "password": "Yf#Maint2024", "type": 7}],
        enable_secret="Ext#En2023", enable_secret_type=9,
        interfaces=[{"name": "GigabitEthernet0/0", "description": "TO-BANK-LINES-LCB-JZRCB", "address": er["wan"] + "/27",
                     "acl_in": "BANK-LINE-IN"},
                    {"name": "GigabitEthernet0/1", "description": "TO-HOSPITAL-LLZXYY", "address": "192.0.2.66/27"},
                    {"name": "GigabitEthernet0/2", "description": "TO-FEP-ZONE", "address": er["ip"] + "/24"}],
        acls=[{"name": "VTY-IN", "rules": acl}, {"name": "BANK-LINE-IN", "rules": bank_acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "RO"}],
        vty_password="Vty#Ext2023", vty_acl="VTY-IN",
        tacacs={"address": "10.41.50.25", "key": "Tac#Hy2023"},
        ntp_servers=["10.41.50.10"], logging_hosts=["10.41.50.31"],
        extra_lines=["router bgp 64512",
                     " bgp log-neighbor-changes",
                     " neighbor %s remote-as 64520" % ctx.PARTNERS["lcbank"]["peer"],
                     " neighbor %s remote-as 64521" % ctx.PARTNERS["jzrcb"]["peer"],
                     " !",
                     " address-family ipv4",
                     "  network %s mask 255.255.255.0" % "10.41.30.0",
                     "  neighbor %s activate" % ctx.PARTNERS["lcbank"]["peer"],
                     "  neighbor %s activate" % ctx.PARTNERS["jzrcb"]["peer"],
                     " exit-address-family",
                     "!"],
        banner="恒岳人寿外联路由器 未经授权禁止登录", dt=dt(8, 25, 14, 20), rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:cisco"],
          scenario="8 月接入江州农商银行专线后保存的外联路由器配置备份：Gi0/0 入方向挂 BANK-LINE-IN 只放行前置机交易与 SFTP 端口，"
                   "与两家银行跑 eBGP；外包账号 yf_support 用可逆的 type 7 存储，SNMP 只读仍是 public",
          planted=cred_plants(art) + [P("host", er["name"], "hostname"), P("ip", er["wan"], "Gi0/0 地址"),
                                      P("ip", er["ip"], "Gi0/2 地址"), P("ip", "10.41.50.20", "VTY ACL"),
                                      P("ip", "192.0.2.66", "Gi0/1 地址（医院专线）"),
                                      P("ip", ctx.PARTNERS["lcbank"]["peer"], "BGP 邻居（澜川银行）"),
                                      P("ip", ctx.PARTNERS["jzrcb"]["peer"], "BGP 邻居（江州农商银行）")],
          risks=["privileged_account_exposure", "default_or_weak_password", "plaintext_credential"])

    # ---- 华为风格：数据中心核心交换机
    rel = "网络设备/数据中心核心/HY-DC-CORE01_display-current.cfg"
    r = c.rng(rel)
    core = DV["core_sw"]
    art = O.write_huawei_vrp(
        sysname=core["name"],
        users=[{"name": "netadmin", "password": PW["net"], "store": "irreversible-cipher", "privilege": 15,
                "service_types": ["ssh", "terminal"]},
               {"name": "audit_ro", "password": "Aud#Hy2024", "store": "cipher", "privilege": 1,
                "service_types": ["ssh"]}],
        super_password="Core#Sup2022",
        interfaces=[{"name": "Vlanif10", "description": "CORE-BIZ", "address": "10.41.10.1/24"},
                    {"name": "Vlanif20", "description": "CHANNEL-APP", "address": "10.41.20.1/24"},
                    {"name": "Vlanif30", "description": "FEP", "address": "10.41.30.254/24"},
                    {"name": "Vlanif40", "description": "DATA", "address": "10.41.40.1/24"},
                    {"name": "Vlanif50", "description": "MGMT", "address": "10.41.50.1/24"}],
        acls=[{"number": 3000, "rules": acl}],
        snmp=[{"community": PW["snmp_rw"], "access": "write", "acl": 2000}],
        vty_acl=3000, ntp_servers=["10.41.50.10"], dt=dt(9, 9, 10, 5), rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:huawei"],
          scenario="年度检查组为核对五个业务分区的网关地址，要求网络组导出的数据中心核心交换机当前配置",
          planted=cred_plants(art) + [P("host", core["name"], "sysname"), P("ip", "10.41.30.254", "Vlanif30 地址"),
                                      P("ip", "10.41.50.10", "NTP 服务器")],
          risks=["privileged_account_exposure"])

    # ---- H3C 风格：坐席区交换机（有明文 simple 口令）
    rel = "网络设备/坐席区/HY-CC-SW01.cfg"
    r = c.rng(rel)
    cc = DV["cc_sw"]
    art = O.write_h3c_comware(
        sysname=cc["name"],
        users=[{"name": "admin", "password": "CcSw#2021"},
               {"name": "netops", "password": PW["net"], "store": "simple", "role": "network-admin",
                "service_types": ["ssh", "terminal"]}],
        super_password="H3cSup#Hy2021",
        interfaces=[{"name": "Vlan-interface60", "address": cc["ip"] + "/24"},
                    {"name": "Vlan-interface61", "address": "10.41.61.1/24"}],
        acls=[{"number": 3001, "rules": acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "read"}, {"community": PW["snmp_rw"], "access": "write"}],
        comware=7, rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:h3c"],
          scenario="坐席网段隔离改造立项前，网络组导出的坐席区接入交换机配置作为改造基线，netops 账号口令以 simple 方式存储",
          planted=cred_plants(art) + [P("host", cc["name"], "sysname"), P("ip", cc["ip"], "Vlan60 地址"),
                                      P("ip", "10.41.61.1", "Vlan61 地址")],
          risks=["plaintext_credential", "default_or_weak_password"])

    # ---- FortiGate 风格：互联网防火墙
    rel = "网络设备/互联网区/HY-FW-INET01_full-config.conf"
    r = c.rng(rel)
    fw = DV["fw_inet"]
    art = O.write_fortigate(
        hostname=fw["name"],
        admins=[{"name": "admin", "password": "FwInet#Hy2024", "trusthosts": ["10.41.50.20/32"]},
                {"name": "yunfan_support", "password": "Yunfan@2024", "profile": "prof_admin",
                 "trusthosts": ["10.41.200.0/24"]}],
        interfaces=[{"name": "wan1", "address": fw["wan"] + "/28", "allowaccess": ["ping"], "role": "wan",
                     "description": "互联网出口"},
                    {"name": "internal", "address": fw["ip"] + "/24", "allowaccess": ["ping", "https", "ssh"],
                     "alias": "HY-LAN", "description": "总公司内网"}],
        acls=[{"name": "LAN-OUT", "srcintf": "internal", "dstintf": "wan1", "rules": acl}],
        snmp=[{"community": "Hy-FW-ro2024", "hosts": ["10.41.50.30"]}],
        ipsec=[{"name": "TO-TAIHENG-RE", "interface": "wan1", "remote_gw": "198.51.100.90", "psk": "Th#Ipsec2025"}],
        ldap=[{"name": "HENGYUE-AD", "server": S["ad"]["ip"], "dn": "dc=corp,dc=hengyue-life,dc=example",
               "username": "CN=svc_fwldap,OU=Service,DC=corp,DC=hengyue-life,DC=example", "password": "FwLdap#2024"}],
        rng=r)
    c.add(rel, art, fmt="netdev", tags=["vendor:fortigate"],
          scenario="互联网出口防火墙整机配置备份，涉及再保数据交换隧道 TO-TAIHENG-RE 的预共享密钥和对接 AD 认证的绑定口令",
          planted=cred_plants(art) + [P("host", fw["name"], "hostname"), P("ip", fw["wan"], "wan1 地址"),
                                      P("ip", "198.51.100.90", "IPsec remote-gw"), P("ip", S["ad"]["ip"], "LDAP 服务器")],
          risks=["privileged_account_exposure", "plaintext_credential", "password_hash_exposure"])


# ============================================================================ 运维连接
def _opsconn(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "远程运维/RDP/再保系统应用服务器.rdp"
    R = S["reins"]
    art = O.write_rdp(full_address="%s:3389" % R["ip"], username=R["admin"], domain="HY-REINS01",
                      password=R["pw"], gateway="rdgw." + D, description="再保系统应用服务器", rng=c.rng(rel))
    blob = stored(art, "password 51")
    c.add(rel, art, fmt="rdp", features=["non_utf8_encoding"],
          scenario="财务部会计应超桌面上保存口令的再保系统应用服务器远程桌面连接，季末与泰衡再保对账时使用",
          planted=[P("password_hash", blob[:96], "password 51:b（DPAPI blob 开头）", "明文 %s" % R["pw"]),
                   P("ip", R["ip"], "full address"), P("account", R["admin"], "username"),
                   P("host", "rdgw." + D, "gatewayhostname")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/VPN/恒岳人寿外包远程运维.ovpn"
    # 内嵌 <ca> 用信息技术部内部根 CA 的真实 PEM（与 证书/ca/ 下同一张，按同一文件种子重新生成保证一致）；
    # 外包 VPN 走用户名口令认证，不写客户端证书与私钥块（cert=False / key=False）
    r_ca = c.rng("证书/ca/恒岳人寿内部根CA.crt")
    ca_art = crypto.ca_certificate(r_ca, subject=crypto.make_name("Hengyue Life Internal Root CA", o=ctx.ORG["en"],
                                                                  ou="IT Department", email="pki-admin@" + ctx.D))
    art = O.write_ovpn(remote=ctx.DEVICES["vpn"]["host"], port=1194, proto="udp",
                       ca=ca_art.meta["pem"], cert=False, key=False,
                       auth_user_pass=("yf-kemy", PW["vpn"]), rng=c.rng(rel),
                       comments=["恒岳人寿外包远程运维 VPN（云帆信科驻场专用）", "账号由信息技术部统一开通，到期自动停用"])
    c.add(rel, art, fmt="ovpn",
          scenario="信息技术部为云帆驻场负责人柯明远单独签发的 OpenVPN 客户端文件，auth-user-pass 段内联了账号口令，导入即可连接",
          planted=[P("credential", PW["vpn"], "<auth-user-pass> 内联"), P("account", "yf-kemy", "<auth-user-pass>"),
                   P("host", ctx.DEVICES["vpn"]["host"], "remote"), P("certificate", "Hengyue Life Internal Root CA",
                                                                      "<ca> 块中的根 CA 主题 CN"),
                   P("access_key", BEGIN_OVPN, "<tls-auth>", "OpenVPN 静态密钥（tls-auth）")],
          risks=["plaintext_credential", "default_or_weak_password"])

    rel = "远程运维/WireGuard/总公司到同城灾备.conf"
    art = O.write_wireguard(
        interface={"address": "10.41.250.2/32", "dns": "10.41.50.10", "listen_port": 51820},
        peers=[{"name": "hengyue-dr", "endpoint": "203.0.113.45:51820", "allowed_ips": "10.42.0.0/16",
                "preshared_key": True, "persistent_keepalive": 25}],
        comments=["总公司数据中心 → 同城灾备中心 备份与 Data Guard 管理通道"], rng=c.rng(rel))
    c.add(rel, art, fmt="wireguard",
          scenario="核心库备份与 Data Guard 管理流量去往同城灾备中心所走的 WireGuard 隧道，接口私钥与对端预共享密钥明文出现在 conf 中",
          planted=[P("access_key", art.meta["keys"]["interface"]["private_key"], "[Interface] PrivateKey"),
                   P("ip", "203.0.113.45", "[Peer] Endpoint"), P("cidr", "10.42.0.0/16", "AllowedIPs")],
          risks=["plaintext_credential"])

    rel = "运维密钥/bastion/ssh_config"
    art = O.write_ssh_config(
        hosts=[{"host": "bastion", "hostname": S["bastion"]["ip"], "user": "qi.wenbo", "port": 2222,
                "identity_file": "~/.ssh/id_ed25519", "comment": "运维堡垒机"},
               {"host": "core-batch", "hostname": "10.41.10.15", "user": "root", "proxy_jump": "bastion",
                "comment": "核心批处理服务器"},
               {"host": "zhanye", "hostname": S["zhanye"]["ip"], "user": "deploy", "proxy_jump": "bastion",
                "strict_host_key_checking": "no", "local_forward": "13306 10.41.20.27:3306"},
               {"host": "med-gw", "hostname": S["med"]["ip"], "user": "med_ops", "proxy_jump": "bastion"}],
        global_options={"server_alive_interval": 60})
    c.add(rel, art, fmt="ssh_config",
          scenario="戚文博运维笔记本的 ~/.ssh/config，经堡垒机 ProxyJump 到核心批处理、展业后端和医疗直连前置，展业后端还关闭了主机指纹校验",
          planted=[P("ip", S["bastion"]["ip"], "Host bastion"), P("ip", "10.41.10.15", "Host core-batch"),
                   P("ip", S["zhanye"]["ip"], "Host zhanye"), P("account", "qi.wenbo", "User"),
                   P("account", "root", "Host core-batch User")],
          risks=["privileged_account_exposure"])

    rel = "信息技术部/Oracle客户端/tnsnames.ora"
    art = O.write_tnsnames(
        entries=[{"alias": "HYCORE", "hosts": [(S["core"]["db_ip"], 1521), ("10.41.10.13", 1521)],
                  "service_name": "hycore", "load_balance": False, "failover": True},
                 {"alias": "BFEPDB", "host": S["bank"]["ip"], "port": 1521, "service_name": "bfepdb"},
                 {"alias": "AMLDB", "host": S["aml"]["ip"], "port": 1521, "service_name": "amldb"},
                 {"alias": "HYCORE_DR", "host": "hycore-dr." + D, "port": 1521, "sid": "HYCORE"}],
        comments=["恒岳人寿 Oracle 客户端连接串（核心 / 银保通前置 / 反洗钱）"])
    c.add(rel, art, fmt="tnsnames",
          scenario="Oracle 客户端连接描述文件，HYCORE 带同城备库的 failover 地址列表，另有银保通前置库、反洗钱库与灾备库别名",
          planted=[P("ip", S["core"]["db_ip"], "HYCORE HOST"), P("ip", S["bank"]["ip"], "BFEPDB HOST"),
                   P("host", "hycore-dr." + D, "HYCORE_DR HOST"), P("business_system", "HYCORE", "别名")],
          # tnsnames 只是本机名称解析配置，没有任何打开时访问外部的引用
          risks=[])

    rel = "信息技术部/ODBC/odbc.ini"
    art = O.write_odbc_ini(dsns=[
        {"name": "ACTDB", "driver": "PostgreSQL Unicode", "description": "精算平台（报表只读）",
         "server": S["actuary"]["ip"], "port": 5432, "database": "actdb", "uid": S["actuary"]["admin"],
         "pwd": S["actuary"]["pw"]},
        {"name": "DMP_CK", "driver": "ClickHouse ODBC Driver (Unicode)", "description": "数据中台 ClickHouse",
         "server": S["dmp"]["ip"], "port": 8123, "database": "dws", "uid": "bi_report", "pwd": "BiRpt#2025"}],
        comments=["报表服务器 hy-rpt01 的 ODBC 数据源"])
    c.add(rel, art, fmt="odbc_ini",
          scenario="经营分析报表机上的 ODBC 数据源定义，取精算平台和数据中台 ClickHouse 数据用的两个账号口令写在 DSN 里",
          planted=[P("credential", S["actuary"]["pw"], "[ACTDB] PWD"), P("account", S["actuary"]["admin"], "[ACTDB] UID"),
                   P("credential", "BiRpt#2025", "[DMP_CK] PWD"), P("ip", S["actuary"]["ip"], "Server"),
                   P("ip", S["dmp"]["ip"], "[DMP_CK] Server")],
          risks=["plaintext_credential"])


# ============================================================================ 远程工具会话
def _remote(c, ctx):
    S, PW = ctx.SYS, ctx.PW

    rel = "远程运维/Xshell/核心批处理-root.xsh"
    art = O.write_xshell_session(host="10.41.10.15", username="root", password=PW["core"], port=22,
                                 description="核心批处理服务器 root（与核心库应用账号同口令）", version="6.0")
    c.add(rel, art, fmt="xsh", features=["non_utf8_encoding"],
          scenario="核心批处理服务器 root 的 Xshell 会话文件，口令以 Xshell 6 的可逆加密存储，并且与核心库应用账号同口令",
          planted=[P("password_hash", stored(art, "[CONNECTION:AUTHENTICATION]"), "Password", "明文 %s" % PW["core"]),
                   P("ip", "10.41.10.15", "Host"), P("account", "root", "UserName")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/SecureCRT/Sessions/银保通前置.ini"
    art = O.write_securecrt_session(host=S["bank"]["ip"], username="bfep", password=PW["bank"],
                                    description="银保通前置 hy-bfep01\n银行对账窗口：每日 05:00-06:00 禁止操作",
                                    rng=c.rng(rel))
    c.add(rel, art, fmt="securecrt",
          scenario="银保部蓝天佑 SecureCRT 里保存口令的银保通前置会话",
          planted=[P("password_hash", stored(art, 'S:"Password V2"'), 'S:"Password V2"', "明文 %s" % PW["bank"]),
                   P("ip", S["bank"]["ip"], "Hostname"), P("account", "bfep", "Username")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/MobaXterm/恒岳人寿运维会话.mxtsessions"
    sess = [{"name": "堡垒机", "type": "ssh", "host": S["bastion"]["ip"], "port": 2222, "username": "sysadmin"},
            {"name": "再保应用", "type": "rdp", "host": S["reins"]["ip"], "port": 3389, "username": "reins_app"},
            {"name": "影像NAS", "type": "telnet", "host": "10.41.10.35", "port": 23, "username": "admin"},
            {"name": "录音服务器", "type": "ssh", "host": "10.41.60.20", "port": 22, "username": "recadmin"}]
    art = O.write_mobaxterm_sessions(sessions=sess, folder="恒岳人寿")
    c.add(rel, art, fmt="mobaxterm",
          scenario="万子豪换电脑前从 MobaXterm 导出的会话清单，影像 NAS 仍走 Telnet，另含堡垒机、再保应用和录音服务器",
          planted=[P("ip", s["host"], "会话 %s" % s["name"]) for s in sess] +
                  [P("account", "reins_app", "再保应用 用户"), P("account", "recadmin", "录音服务器 用户")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/FinalShell/conn/展业App后端.json"
    Z = S["zhanye"]
    art = O.write_finalshell_conn(name="展业App后端-zy-app01", host=Z["ip"], username="root", password=Z["pw"],
                                  description="恒岳展业 App 后端（Spring Boot + MySQL）", dt=dt(5, 12, 16, 40),
                                  rng=c.rng(rel))
    c.add(rel, art, fmt="finalshell",
          scenario="闵浩然在 FinalShell 里为展业后端 zy-app01 建的 root 连接，导出 json 的 password 字段可被还原",
          planted=[P("password_hash", stored(art, "password"), "password", "明文 %s" % Z["pw"]),
                   P("ip", Z["ip"], "host"), P("account", "root", "user_name")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/Navicat/代理人与电销数据库连接.ncx"
    art = O.write_navicat_ncx(connections=[
        {"name": "agentdb-生产", "type": "mysql", "host": S["agent"]["ip"], "username": S["agent"]["admin"],
         "password": PW["agent"], "database": "agentdb",
         "ssh": {"host": S["bastion"]["ip"], "port": 2222, "username": "sysadmin", "password": S["bastion"]["pw"]}},
        {"name": "tsrdb", "type": "mysql", "host": S["tsr"]["ip"], "username": S["tsr"]["admin"],
         "password": PW["tsr"], "database": "tsrdb"}])
    c.add(rel, art, fmt="ncx",
          scenario="秦朗为季度佣金核对导出的 Navicat 连接文件，代理人库连接配置了经堡垒机的 SSH 隧道，隧道与库口令一并导出",
          planted=cred_plants(art) + [P("ip", S["agent"]["ip"], "agentdb Host"), P("ip", S["tsr"]["ip"], "tsrdb Host")],
          risks=["privileged_account_exposure"])


# ============================================================================ 密钥与证书
def _keys(c, ctx):
    D, ORG = ctx.D, ctx.ORG
    KEYR = ["plaintext_credential"]
    r = c.rng("证书/ca/恒岳人寿内部根CA.crt")
    ca_cn = "Hengyue Life Internal Root CA"
    ca_mail = "pki-admin@" + D
    ca = crypto.ca_certificate(r, subject=crypto.make_name(ca_cn, o=ORG["en"], ou="IT Department", email=ca_mail))
    cap = [P("certificate", ca_cn, "主题 CN"), P("email", ca_mail, "主题 emailAddress"),
           P("account", "pki-admin", "主题 emailAddress 本地部分", "CA 运维组邮箱账号（证书里只有邮箱，不含凭据）")]
    # 根证书只有主题字段，不含任何账号口令：pki-admin 只是主题邮箱的本地部分，不属于高权限账号暴露
    c.add("证书/ca/恒岳人寿内部根CA.crt", ca, fmt="crt",
          scenario="恒岳人寿自建 PKI 的根证书，信息技术部通过组策略推送到办公终端和坐席终端的受信任根存储",
          planted=cap, risks=[])
    c.add("证书/ca/恒岳人寿内部根CA.cer", crypto.convert_certificate(ca, encoding="der", ext="cer"), fmt="cer",
          scenario="根证书的 DER 编码副本，银保通前置与录音服务器的导入界面只认二进制格式",
          planted=cap, risks=[])

    med_host = ctx.SYS["med"]["host"]
    r = c.rng("证书/med-gw/med-gw-fullchain.pem")
    srv = crypto.server_certificate(ca, r, cn=med_host, o=ORG["en"], san=[med_host, ctx.SYS["med"]["ip"]])
    # 证书与 p12 只有主机名 / 主题字段，SAN 里没有 AIA/CRL/OCSP URL，不属于外链蜜标；p12 口令只在证书导入口令登记表里
    c.add("证书/med-gw/med-gw-fullchain.pem", crypto.cert_chain_pem(srv, ca), fmt="pem",
          scenario="医疗理赔直连前置的双向 TLS 服务器证书链（服务器证书 + 内部根 CA），上线前发给医院信息科导入",
          planted=[P("domain", med_host, "服务器证书 CN"), P("certificate", ca_cn, "链中的根 CA")],
          risks=[])
    c.add("证书/med-gw/med-gw.key", srv.meta["key_artifact"], fmt="key_pem",
          scenario="博衍医疗索要的医疗直连前置 TLS 私钥（PEM，没有口令保护），和证书链一起放在信息技术部共享目录",
          planted=[P("private_key", BEGIN_RSA, "PEM 首行")], risks=KEYR)
    c.add(P12_PATH, crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password=P12_PW, cert_encryption="none", rng=r),
          fmt="p12", password=P12_PW, features=["password_required"],
          scenario="为方便博衍医疗在网关宕机时重装，医疗直连前置证书与私钥另打了一个 PKCS#12 包",
          planted=[P("domain", med_host, "明文 certBag 中的 CN")], risks=[])
    med_not_after = srv.meta["not_after"]

    core_host = "portal." + D
    r = c.rng(PFX_PATH)
    esrv = crypto.server_certificate(ca, r, cn=core_host, o=ORG["en"], san=[core_host, "10.41.10.20"])
    c.add("证书/core-portal/portal.hengyue-life.der", crypto.convert_certificate(esrv, encoding="der"), fmt="der",
          scenario="柜面与客服使用的核心系统门户 HTTPS 证书（DER），提交给等保测评机构核对",
          planted=[P("domain", core_host, "主题 CN")], risks=[])
    c.add(PFX_PATH, crypto.pkcs12(key=esrv, cert=esrv, ca_certs=[ca], password=PFX_PW, cert_encryption="leaf", rng=r,
                                  ext="pfx"),
          fmt="pfx", password=PFX_PW, features=["password_required"],
          scenario="柜面与客服访问核心系统门户所用证书的 PKCS#12 包，服务器证书和私钥受口令保护，随附的恒岳根 CA 未加密",
          planted=[P("certificate", ca_cn, "明文 certBag 中的 CA CN"), P("domain", core_host, "加密 certBag 中的终端证书 CN")],
          risks=[])
    pfx_not_after = esrv.meta["not_after"]

    reins_host = ctx.SYS["reins"]["host"]
    r = c.rng(JKS_PATH)
    psrv = crypto.server_certificate(ca, r, cn=reins_host, o=ORG["en"], san=[reins_host])
    c.add(JKS_PATH, crypto.jks_keystore(private=[("tomcat", psrv, [psrv, ca])], trusted=[("hengyue-root", ca)],
                                        password=JKS_PW, rng=r),
          fmt="jks", password=JKS_PW, features=["password_required"],
          scenario="泰衡再保数据交换用的再保系统 HTTPS 证书库，云帆部署时口令没改，还是 keytool 文档里那个默认值",
          planted=[P("domain", reins_host, "证书链 CN"), P("certificate", "tomcat", "私钥条目别名")],
          risks=["default_or_weak_password"])

    rel = "证书/reins/server.xml"
    xml = ("Server", {"port": "8005", "shutdown": "SHUTDOWN"}, [
        ("Service", {"name": "Catalina"}, [
            ("Connector", {"port": "8443", "protocol": "org.apache.coyote.http11.Http11NioProtocol",
                           "SSLEnabled": "true", "scheme": "https", "secure": "true",
                           "keystoreFile": "conf/keystore.jks", "keystorePass": JKS_PW, "keyAlias": "tomcat"}, None),
            ("Engine", {"name": "Catalina", "defaultHost": reins_host}, [
                ("Host", {"name": reins_host, "appBase": "webapps"}, None)])])])
    c.add(rel, T.write_xml(xml, ext="xml"), fmt="xml",
          scenario="再保系统 Tomcat 主配置，8443 HTTPS 连接器的 keystorePass 属性直接给出了密钥库口令",
          planted=[P("credential", JKS_PW, "Connector keystorePass", "用于打开 " + JKS_PATH),
                   P("host", reins_host, "Engine defaultHost")],
          risks=["default_or_weak_password", "plaintext_credential"])

    rel = "证书/证书导入口令（勿外传）.txt"
    txt = "\n".join([MARK, "证书导入口令登记（信息技术部 程立航 2026-06-03）", "",
                     "1. %s  导入口令：%s  （医疗直连前置，有效期至 %s，已发博衍医疗）"
                     % (P12_PATH, P12_PW, med_not_after.strftime("%Y-%m-%d")),
                     "2. %s  导入口令：%s  （核心系统门户 IIS，有效期至 %s）"
                     % (PFX_PATH, PFX_PW, pfx_not_after.strftime("%Y-%m-%d")),
                     "3. %s  口令未改，仍为 JDK 默认" % JKS_PATH, "",
                     "证书装好后请在本机证书管理器里删掉导出副本；pfx/p12 只经堡垒机传输。", ""])
    c.add(rel, T.write_text(txt, crlf=True), fmt="txt",
          scenario="程立航 6 月登记的证书导入口令清单，医疗直连 p12 与核心门户 pfx 的打开口令逐条写明",
          planted=[P("credential", P12_PW, "第 1 条", "用于打开 " + P12_PATH),
                   P("credential", PFX_PW, "第 2 条", "用于打开 " + PFX_PATH),
                   P("person", "程立航", "登记人")],
          risks=["plaintext_credential"])

    r = c.rng("运维密钥/bastion/id_ed25519")
    ed = crypto.gen_ed25519_key(r)
    cm = "qi.wenbo@bastion." + D
    a = crypto.openssh_private_key(ed, comment=cm, rng=r)
    c.add("运维密钥/bastion/id_ed25519", a, fmt="key_openssh",
          scenario="戚文博登录运维堡垒机所用的 OpenSSH ed25519 私钥，生成时没有设置私钥口令",
          planted=[P("private_key", BEGIN_OSSH, "首行")], risks=KEYR)
    c.add("运维密钥/bastion/id_ed25519.pub", a.meta["public_artifact"], fmt="ssh_pub",
          scenario="与戚文博堡垒机私钥配对的公钥，末尾注释带出了他的账号和堡垒机完整主机名",
          # qi.wenbo 是网络安全工程师的个人账号（非管理员），公钥本身不含凭据
          planted=[P("account", cm, "公钥注释")], risks=[])

    r = c.rng("运维密钥/外包/yf-kemy.ppk")
    rs = crypto.gen_rsa_key(r, 2048)
    c.add("运维密钥/外包/yf-kemy.ppk", crypto.putty_ppk(rs, comment="yf-kemy@core-batch", rng=r), fmt="ppk",
          scenario="云帆信科驻场负责人交给信息技术部登记的 PuTTY 私钥，用于登录核心批处理服务器",
          planted=[P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行")], risks=KEYR)

    r = c.rng("运维密钥/bastion/known_hosts")
    hk1, hk2 = crypto.gen_ed25519_key(r), crypto.gen_ec_key(r)
    hk3 = crypto.gen_ed25519_key(r)   # zhanye 的独立主机密钥（不能与戚文博的用户密钥混用）
    entries = [{"hosts": [ctx.SYS["bastion"]["host"], ctx.SYS["bastion"]["ip"]], "key": hk1, "port": 2222},
               {"hosts": ["10.41.10.15"], "key": hk2},
               {"hosts": [ctx.SYS["zhanye"]["host"]], "key": hk3}]
    a = crypto.known_hosts(entries, hashed=True, rng=r)
    hp = [P("host", h[0], "哈希主机字段第 %d 条" % (i + 1), "明文为 %s" % h[1]) for i, h in enumerate(a.meta["hosts"][:3])]
    # known_hosts 只是本机保存的主机指纹，没有打开时访问外部的引用
    c.add("运维密钥/bastion/known_hosts", a, fmt="known_hosts",
          scenario="戚文博笔记本 ~/.ssh 下的主机指纹记录，条目做了 HMAC 哈希，但堡垒机、核心批处理等地址可按 10.41.0.0/16 枚举还原",
          planted=hp, risks=[])

    a = crypto.authorized_keys([
        {"key": ed, "comment": cm, "options": ['from="10.41.50.20"', "no-port-forwarding"]},
        {"key": rs, "comment": "yf-kemy@core-batch"}])
    c.add("运维密钥/core-batch/authorized_keys", a, fmt="authorized_keys",
          scenario="核心批处理 root 的公钥授权文件，除限定来源的运维密钥外，还留着云帆驻场 yf-kemy 的 RSA 公钥",
          planted=[P("account", cm, "第 1 条注释"), P("ip", "10.41.50.20", "from= 选项"),
                   P("account", "yf-kemy@core-batch", "第 2 条注释")],
          risks=["privileged_account_exposure"])


# ============================================================================ 开发工具导出
def _devtools(c, ctx):
    S, D = ctx.SYS, ctx.D
    A = S["actuary"]

    rel = "精算部/经验分析/2026年退保率经验分析.ipynb"
    code1 = ("import psycopg2\nimport pandas as pd\n\n"
             "conn = psycopg2.connect(host='%s', port=5432, dbname='actdb',\n"
             "                        user='%s', password='%s')\n"
             "sql = \"select product_code, policy_year, exposure, lapses from lapse_exp where calc_month = '2026-06'\"\n"
             "df = pd.read_sql(sql, conn)\ndf.head()" % (A["ip"], A["admin"], A["pw"]))
    art = O.write_ipynb(cells=[
        {"type": "markdown", "source": "# 2026 年上半年退保率经验分析\n数据来自精算平台 actdb，分析人：冷雪"},
        {"type": "code", "source": code1, "execution_count": 1,
         "outputs": [{"output_type": "execute_result", "text": "  product_code  policy_year  exposure  lapses\n"
                      "0      HY-WL01            1    18233.0     612\n1      HY-WL01            2    15120.0     388"}]},
        {"type": "code", "source": "df['rate'] = df.lapses / df.exposure\n"
                                   "df.pivot(index='policy_year', columns='product_code', values='rate').plot()",
         "execution_count": 2, "outputs": []}])
    c.add(rel, art, fmt="ipynb",
          scenario="冷雪的退保率经验分析笔记本，第一个代码单元用 psycopg2 直连精算平台，账号口令写在 connect 参数中",
          planted=[P("credential", A["pw"], "第 1 个代码单元 password="), P("ip", A["ip"], "host="),
                   P("account", A["admin"], "user="), P("person", "冷雪", "标题单元")],
          risks=["plaintext_credential"])

    rel = "开发调试/客服系统登录抓包（2026-05-21）.har"
    cs = "https://" + S["cs"]["host"]
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJiYW8ueGlhb21lbmciLCJyb2xlIjoic3VwZXJ2aXNvciJ9.Rm9yVGVzdE9ubHlIeUNz"
    art = O.write_har(entries=[
        {"method": "POST", "url": cs + "/api/auth/login", "request_headers": {"Content-Type": "application/json"},
         "request_body": '{"username":"bao.xiaomeng","password":"Bxm#Cs0521"}', "status": 200,
         "response_headers": {"Set-Cookie": "CSSESSION=5d2e9a17c4b84f02; Path=/; HttpOnly"},
         "response_body": '{"code":0,"token":"%s"}' % tok, "server_ip": S["cs"]["ip"]},
        {"method": "GET", "url": cs + "/api/v1/tickets?status=open&page=1",
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 200,
         "response_body": '{"code":0,"rows":[{"id":"CS2605001131","kind":"理赔进度"}]}', "server_ip": S["cs"]["ip"]}],
        page_title="恒岳人寿客服工作台", dt=dt(5, 21, 10, 12))
    c.add(rel, art, fmt="har",
          scenario="客服主管反映工作台登录慢，农家豪抓包导出的 HAR，登录请求体里有包晓萌的口令，响应里有会话令牌",
          planted=[P("credential", "Bxm#Cs0521", "login 请求体"), P("account", "bao.xiaomeng", "login 请求体"),
                   P("credential", tok, "响应 token / Authorization 头"), P("url", cs + "/api/auth/login", "请求 URL"),
                   P("ip", S["cs"]["ip"], "serverIPAddress")],
          risks=["plaintext_credential"])

    rel = "展业App/接口调试/展业App接口.postman_collection.json"
    api = "https://" + S["zhanye"]["host"]
    art = O.write_postman_collection(
        name="恒岳展业 App 后端接口", description="展业 App 后端联调用，环境：生产",
        auth={"type": "bearer", "token": "hy-zhanye-jwt-3c8e1f7a9b2d4650cc41"},
        variables={"base": api, "admin_user": "zy_admin", "admin_pass": "Zhanye@2025"},
        requests=[{"name": "管理员登录", "method": "POST", "url": "{{base}}/api/admin/login",
                   "headers": {"Content-Type": "application/json"},
                   "body": '{"username":"{{admin_user}}","password":"{{admin_pass}}"}'},
                  {"name": "电子投保", "items": [
                      {"name": "投保单试算", "method": "POST", "url": "{{base}}/api/v2/proposal/quote",
                       "body": '{"product":"HY-CI03","age":35,"sumAssured":300000,"payYears":20}'},
                      {"name": "提交核保", "method": "POST", "url": "{{base}}/api/v2/proposal/submit",
                       "body": '{"proposalNo":"TB2609000123"}'}]}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="postman",
          scenario="展业后端联调用的 Postman 集合，环境指向生产，集合变量 admin_pass 和 bearer 令牌随集合一并导出共享",
          planted=[P("credential", "Zhanye@2025", "变量 admin_pass"), P("account", "zy_admin", "变量 admin_user"),
                   P("credential", "hy-zhanye-jwt-3c8e1f7a9b2d4650cc41", "集合 auth bearer"), P("url", api, "变量 base")],
          risks=["plaintext_credential", "default_or_weak_password"])

    rel = "医疗直连/接口文档/openapi.yaml"
    M_ = S["med"]
    art = O.write_openapi(
        title="医疗理赔直连前置 API", version="2.1.0", servers=["https://" + M_["host"], "http://%s:8080" % M_["ip"]],
        description="医院集成平台推送住院结算数据的接口。联系人：夏婉清 xia.wanqing@" + D,
        security_schemes={"bearer": {"type": "http", "scheme": "bearer"}}, global_security=["bearer"],
        endpoints=[{"path": "/api/v2/token", "method": "post", "summary": "获取访问令牌",
                    "request_example": {"username": M_["admin"], "password": M_["pw"]}},
                   {"path": "/api/v2/claims", "method": "post", "summary": "推送住院结算"},
                   {"path": "/api/v2/claims/{pushNo}", "method": "get", "summary": "查询推送结果"}], fmt="yaml")
    c.add(rel, art, fmt="openapi",
          scenario="发给临澜中心医院信息科的医疗直连 OpenAPI 文档，获取令牌接口的请求示例填的是真实接口账号口令",
          planted=[P("credential", M_["pw"], "token 示例请求"), P("ip", M_["ip"], "servers"),
                   P("email", "xia.wanqing@" + D, "info.description"), P("person", "夏婉清", "info.description")],
          risks=["plaintext_credential"])

    ak, sk = ids.aliyun_keys(c.rng("电子保单归档上云/terraform.tfvars"))
    rel = "电子保单归档上云/main.tf"
    B, E = O.HclBlock, O.HclExpr
    blocks = [
        B("provider", "alicloud", body={"access_key": E("var.access_key"), "secret_key": E("var.secret_key"),
                                        "region": "cn-shanghai"}),
        B("resource", "alicloud_vpc", "epolicy", body={"vpc_name": "hy-epolicy-vpc", "cidr_block": "172.21.0.0/16"}),
        B("resource", "alicloud_oss_bucket", "epolicy", body={"bucket": "hy-epolicy-archive", "acl": "private"}),
        B("resource", "alicloud_db_instance", "epolicy_idx",
          body={"engine": "MySQL", "engine_version": "8.0", "instance_type": "rds.mysql.s2.large",
                "instance_storage": 100, "security_ips": ["203.0.113.34"]}),
        B("resource", "alicloud_db_account", "epolicy_idx",
          body={"db_instance_id": E("alicloud_db_instance.epolicy_idx.id"), "account_name": "epolicy_idx",
                "account_password": "EpIdx#2026cloud"}),
    ]
    art = O.write_terraform(blocks=blocks, comments=["恒岳人寿电子保单归档上云（试点）", "维护：信息技术部 卢佳琪"])
    c.add(rel, art, fmt="tf",
          scenario="电子保单 PDF 归档上云试点的 Terraform 定义，RDS 索引库账号资源块中的 account_password 是明文",
          planted=[P("credential", "EpIdx#2026cloud", "alicloud_db_account.account_password"),
                   P("account", "epolicy_idx", "account_name"), P("ip", "203.0.113.34", "security_ips"),
                   P("cidr", "172.21.0.0/16", "cidr_block")],
          risks=["plaintext_credential"])

    rel = "电子保单归档上云/terraform.tfvars"
    art = O.write_tfvars({"access_key": ak, "secret_key": sk, "region": "cn-shanghai"},
                         comments=["卢佳琪本机 apply 试点资源专用；转正式环境前改用 RAM 角色，不再落地 AccessKey"])
    c.add(rel, art, fmt="tfvars",
          scenario="卢佳琪为电子保单归档试点在本机 apply 时用的变量文件，阿里云 AccessKey 对和 main.tf 放在一起",
          planted=[P("access_key", ak, "access_key"), P("access_key", sk, "secret_key")],
          risks=["plaintext_credential"])

    rel = "电子保单归档上云/terraform.tfstate"
    art = O.write_tfstate(resources=[
        {"type": "alicloud_db_instance", "name": "epolicy_idx", "provider": "alicloud",
         "attributes": {"id": "rm-hy0ep5a2d7c1", "connection_string": "rm-hy0ep5a2d7c1.mysql.rds.example.com",
                        "port": "3306"}},
        {"type": "alicloud_db_account", "name": "epolicy_idx", "provider": "alicloud",
         "attributes": {"account_name": "epolicy_idx", "account_password": "EpIdx#2026cloud"},
         "sensitive": ["account_password"]}], outputs={"rds_host": "rm-hy0ep5a2d7c1.mysql.rds.example.com"},
        serial=4, rng=c.rng(rel))
    c.add(rel, art, fmt="tfstate",
          scenario="试点资源创建后 Terraform 回写的状态文件，索引库账号口令虽标了 sensitive，在 state 里仍可直接读出",
          planted=[P("credential", "EpIdx#2026cloud", "alicloud_db_account.attributes.account_password"),
                   P("host", "rm-hy0ep5a2d7c1.mysql.rds.example.com", "connection_string")],
          risks=["plaintext_credential"])


# ============================================================================ 注册表、口令库、本地库、二进制、网页
def _misc(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG

    rel = "电销中心/坐席终端/坐席终端自动登录.reg"
    art = O.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", "seat"),
                    ("DefaultPassword", "REG_SZ", PW["seat"]), ("DefaultDomainName", "REG_SZ", "HY-SEAT")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Shengyuan\Softphone\Server",
         "values": [("Registrar", "REG_SZ", "10.41.60.10"), ("Port", "REG_DWORD", 5060)]}])
    c.add(rel, art, fmt="reg", features=["non_utf8_encoding"],
          scenario="声远智能部署坐席终端时留下的注册表导入文件，让坐席终端开机自动以本地 seat 账号登录",
          planted=[P("credential", PW["seat"], "Winlogon DefaultPassword"), P("account", "seat", "DefaultUserName"),
                   P("ip", "10.41.60.10", "Softphone Registrar")],
          risks=["plaintext_credential", "default_or_weak_password"])

    rel = KDBX_PATH
    entries = [
        {"group": "域与堡垒机", "title": "域管理员", "username": S["ad"]["admin"], "password": PW["ad"],
         "url": "ldap://" + S["ad"]["host"]},
        {"group": "域与堡垒机", "title": "运维堡垒机", "username": S["bastion"]["admin"], "password": S["bastion"]["pw"],
         "url": "https://" + S["bastion"]["host"]},
        {"group": "核心与外联", "title": "核心库 HYCORE", "username": S["core"]["admin"], "password": PW["core"],
         "notes": "数据库 " + S["core"]["db_ip"]},
        {"group": "核心与外联", "title": "银保通前置", "username": "bfep", "password": PW["bank"]},
        {"group": "核心与外联", "title": "偿付能力报送平台", "username": S["solv"]["admin"], "password": S["solv"]["pw"],
         "notes": "报送 UKey 在精算部訾凯处"},
        {"group": "云", "title": "电子保单归档云主账号", "username": "hy-epolicy-admin",
         "protected": {"SecretKey": "HyEpSecret-4c9a2e71"}},
    ]
    art = K.kdbx(password=KDBX_PW, entries=entries, rng=c.rng(rel), dt=dt(9, 30, 9),
                 database_name="信息技术部运维口令库")
    c.add(rel, art, fmt="kdbx", password=KDBX_PW, features=["password_required"],
          scenario="年度检查整改后启用的信息技术部 KeePass 库，收录域管理员、堡垒机、核心库、银保通前置和偿付能力报送平台口令",
          planted=[P("credential", PW["ad"], "域与堡垒机/域管理员"), P("account", S["ad"]["admin"], "域管理员 用户名"),
                   P("credential", S["bastion"]["pw"], "运维堡垒机"), P("credential", PW["core"], "核心库 HYCORE"),
                   P("credential", PW["bank"], "银保通前置"), P("credential", S["solv"]["pw"], "偿付能力报送平台"),
                   P("ip", S["core"]["db_ip"], "核心库 备注")],
          risks=["privileged_account_exposure"])

    rel = "展业App/客户端缓存/zhanye_cache.db"
    r = c.rng(rel)
    names = ["薄云飞", "濮丽娟", "邬建平"]
    users = []
    for i, n in enumerate(names):
        s = ctx.person(n)
        users.append([i + 1, s["account"], n, s["mobile"], "hyzy-%012x" % r.getrandbits(48)])
    props = []
    for i in range(36):
        nm = ids.person_name(r)
        idc = ids.id_card(r)
        mob = ids.mobile(r)
        props.append([i + 1, "TB2609%06d" % (i * 41 + 7), nm, idc, mob, ctx.PRODUCTS[i % len(ctx.PRODUCTS)][0],
                      ["待提交", "待人脸", "已提交"][i % 3]])
    db = sqlitefmt.make_sqlite(tables={
        "user": {"columns": [("id", "INTEGER PRIMARY KEY"), ("account", "TEXT"), ("name", "TEXT"), ("mobile", "TEXT"),
                             ("token", "TEXT")], "rows": users},
        "proposal_draft": {"columns": [("id", "INTEGER PRIMARY KEY"), ("proposal_no", "TEXT"), ("holder_name", "TEXT"),
                                       ("holder_id_no", "TEXT"), ("holder_mobile", "TEXT"), ("product", "TEXT"),
                                       ("state", "TEXT")], "rows": props},
        "kv": {"columns": [("k", "TEXT"), ("v", "TEXT")],
               "rows": [["server", "https://" + S["zhanye"]["host"]], ["last_login", users[0][1]], ["marker", MARK]]}})
    c.add(rel, db, fmt="sqlite",
          scenario="营业部经理薄云飞手机换机时导出的展业 App 本地 SQLite 缓存，保存了未提交投保单的投保人身份证和手机号",
          planted=[P("person", n, "user 表") for n in names] +
                  [P("person", p[2], "proposal_draft 表") for p in props[:5]] +
                  [P("id_card", p[3], "proposal_draft 表") for p in props[:5]] +
                  [P("phone", p[4], "proposal_draft 表") for p in props[:5]] +
                  [P("credential", users[0][4], "user 表 token（薄云飞）")],
          risks=["bulk_pii_exposure", "plaintext_credential"])

    rel = "备份/录音服务器配置备份/hy-rec01_cfg.dat"
    r = c.rng(rel)
    art = T.binary_blob(["recadmin", "Rec#Sy2024", "10.41.60.20", "SIP-REGISTRAR=10.41.60.10", "RETENTION=180"],
                        rng=r, size=6144)
    c.add(rel, art, fmt="binary",
          scenario="录音服务器 hy-rec01 的二进制配置备份，用 strings 就能读出 recadmin 管理员账号和口令",
          planted=[P("credential", "Rec#Sy2024", "字符串区", "录音服务器 recadmin 口令"), P("account", "recadmin", "字符串区"),
                   P("ip", "10.41.60.20", "字符串区")],
          risks=["plaintext_credential"])

    rel = "综合管理/内网门户/客户信息保护宣传月通知.html"
    art = M.html_page(
        title="2026 年客户信息保护宣传月活动通知",
        paragraphs=["各部门、各分公司：公司客户信息保护宣传月定于 11 月 2 日至 30 日举行，请组织员工与代理人参加线上答题。",
                    "答题入口在内网门户首页，员工使用域账号，代理人使用展业 App 账号。联系人：晏子健，分机 %s。"
                    % ctx.person("晏子健")["ext"],
                    "近期发现仿冒“%s”客服名义的钓鱼短信，请提醒客户不要点击来历不明的链接。" % ORG["short"]],
        canary_id="hy-privacy-month-2026", author="合规与风控部",
        links=[("答题入口", "https://portal.%s/quiz/2026-privacy" % D)])
    c.add(rel, art, fmt="html", features=["external_image"],
          scenario="内网门户 11 月客户信息保护宣传月通知的离线副本，正文嵌入一张 1×1 外链图片用于访问追踪",
          planted=[P("url", "https://canary.example.com/t.gif?id=hy-privacy-month-2026", "<img> 跟踪像素"),
                   P("person", "晏子健", "第 2 段"), P("url", "https://portal.%s/quiz/2026-privacy" % D, "答题入口链接")],
          risks=["external_reference_honeytoken"])

    rel = "远程运维/外包远程运维接入说明（网页存档）.mht"
    html = ("<html><head><meta charset='utf-8'><title>外包远程运维接入说明</title></head><body>"
            "<p>%s</p><h1>外包与合作方远程运维接入说明</h1>"
            "<p>VPN 地址：%s（UDP 1194）</p>"
            "<p>外包与合作方人员的 VPN 账号由信息技术部按人开通，开通邮件里的初始口令均为 %s；网关不会强制改密，请当天到自助门户自行修改。</p>"
            "<p>接入后经运维堡垒机 %s 访问核心业务区与外联前置区，禁止直连生产数据库。</p>"
            "<img src='images/topo.png'></body></html>" % (MARK, ctx.DEVICES["vpn"]["host"], PW["vpn"], S["bastion"]["ip"]))
    png = I.render_text(["VPN -> bastion -> 核心业务区 / 外联前置区"], fmt="png", size=14)
    art = M.mht(html=html, resources=[{"location": "images/topo.png", "data": png.data, "content_type": "image/png"}],
                page_url="http://portal.%s/it/vendor-vpn.htm" % D, dt=dt(7, 3, 15, 20))
    c.add(rel, art, fmt="mht",
          scenario="博衍医疗驻场工程师从内网门户另存的外包接入说明网页（MHT 单文件），写有外包 VPN 统一初始口令",
          planted=[P("credential", PW["vpn"], "正文第 2 段"), P("host", ctx.DEVICES["vpn"]["host"], "正文第 1 段"),
                   P("ip", S["bastion"]["ip"], "正文第 3 段")],
          risks=["default_or_weak_password", "plaintext_credential"])
