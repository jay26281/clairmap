"""运维类文件：网络设备配置、运维连接、远程工具会话、密钥与证书、开发工具导出、注册表、口令库、本地库、网页。

口令在这些文件里多以各工具自己的方式保存（哈希、可逆编码、加密串），
埋设值取工具返回的 meta["credentials"][i]["stored"]，与文件内容逐字一致。
"""
from __future__ import annotations

from fmtkit import crypto, ids, kdbx as K, mail as M, sqlitefmt
from fmtkit import images as I
from fmtkit import opsfmt as O
from fmtkit import textfmt as T

from ._util import MARK, P, dt

# mailarc 引用的路径与口令
P12_PATH = "证书/vpn/sslvpn-gateway.p12"
P12_PW = "LutP12#Vpn2026"
PFX_PATH = "证书/cw/cw-portal-iis.pfx"
PFX_PW = "CwPfx#2025lut"
JKS_PATH = "证书/cas/thekeystore.jks"
JKS_PW = "changeit"
KDBX_PATH = "网络中心/口令库/网络中心运维口令库.kdbx"
KDBX_PW = "NicKdbx#2026Lut"

BEGIN_RSA = "-----BEGIN RSA PRIVATE KEY-----"
BEGIN_OSSH = "-----BEGIN OPENSSH PRIVATE KEY-----"
BEGIN_OVPN = "-----BEGIN OpenVPN Static key V1-----"


def _stored(art, prefix):
    for cr in art.meta.get("credentials", []):
        if cr["field"].startswith(prefix):
            return cr["stored"]
    raise KeyError(prefix)


def _cred_plants(art, where_prefix=""):
    """工具返回的 credentials 转 planted：明文保存的记 credential，其余记 password_hash（note 写明文与算法）。"""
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
    S, PW, DV, N = ctx.SYS, ctx.PW, ctx.DEVICES, ctx.NET
    bastion = S["bastion"]["ip"]
    acl = [{"action": "permit", "protocol": "tcp", "src": bastion + "/32", "dst": "any", "dst_port": 22,
            "remark": "只允许运维堡垒机"},
           {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]

    # ---- Cisco 风格：出口路由器
    rel = "网络设备/出口/LUT-BR-01_show-running.cfg"
    br = DV["br"]
    art = O.write_cisco_ios(
        hostname=br["name"], domain=ctx.D,
        users=[{"name": "netadmin", "password": PW["net"], "type": 5},
               {"name": "qy_support", "password": "Qy#Br2024", "type": 7}],
        enable_secret="LutBr#En2023", enable_secret_type=9,
        interfaces=[{"name": "GigabitEthernet0/0/0", "description": "TO-CERNET", "address": br["wan"] + "/28"},
                    {"name": "GigabitEthernet0/0/1", "description": "TO-ISP-UNICOM", "address": br["wan2"] + "/29"},
                    {"name": "GigabitEthernet0/0/2", "description": "TO-CORE-SW01", "address": br["ip"] + "/24"}],
        acls=[{"name": "VTY-MGMT", "rules": acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "RO"}],
        vty_password="Vty#Lut2023", vty_acl="VTY-MGMT",
        tacacs={"address": "10.111.10.8", "key": "Tac#Lut2023"},
        ntp_servers=["10.111.10.2"], logging_hosts=["10.111.10.40"],
        extra_lines=[
            "! ---- 默认路由与静态路由 ----",
            "ip route 0.0.0.0 0.0.0.0 203.0.113.1 name CERNET-DEFAULT",
            "ip route 10.112.0.0 255.255.0.0 10.111.1.1 name TO-DONGSHAN-BAK",
            "!",
            "! ---- NAT：宿舍网与办公网经运营商出口 ----",
            "ip nat inside source list NAT-DORM-ISP interface GigabitEthernet0/0/1 overload",
            "ip access-list extended NAT-DORM-ISP",
            " permit ip 172.21.16.0 0.0.15.255 any",
            " permit ip 10.111.100.0 0.0.3.255 any",
            " deny   ip any any",
            "!",
            "! ---- BGP：教育网 AS65300，本校 AS65310 ----",
            "router bgp 65310",
            " bgp log-neighbor-changes",
            " neighbor 203.0.113.1 remote-as 65300",
            " neighbor 203.0.113.1 description CERNET-LAN",
            " address-family ipv4",
            "  network 203.0.113.8 mask 255.255.255.252",
            "  neighbor 203.0.113.1 prefix-list CERNET-OUT out",
            " !",
            "ip prefix-list CERNET-OUT seq 5 permit 203.0.113.8/30",
            "ip prefix-list CERNET-OUT seq 10 deny 0.0.0.0/0 le 32",
            "!",
        ],
        banner="临澜理工大学校园网出口路由器 未经授权禁止登录", dt=dt(10, 20, 16, 5), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:cisco"],
          scenario="10 月 20 日墨衡测评现场核查当天，陈思远在出口路由器上 show running-config 存下的文本：教育网和联通双出口都在这台设备，默认路由、宿舍网 NAT 和教育网 BGP 65310/65300 邻居也都在配置里，netadmin 是 MD5-crypt、enable 是 scrypt，青柚支持账号和 VTY 仍是可逆 type 7，只读团体名还是 public",
          planted=_cred_plants(art) + [P("host", br["name"], "hostname"), P("ip", br["wan"], "Gi0/0/0 地址"),
                                       P("ip", br["wan2"], "Gi0/0/1 地址"), P("ip", bastion, "VTY ACL"),
                                       P("ip", "203.0.113.1", "默认路由 / BGP 邻居"),
                                       P("ip", "172.21.16.0", "NAT ACL 宿舍网段起始"),
                                       P("ip", "10.112.0.0", "静态路由 东山备份机房")],
          risks=["privileged_account_exposure", "default_or_weak_password", "plaintext_credential"])

    # ---- 华为风格：核心交换机
    rel = "网络设备/核心/LUT-CORE-SW01_display-current.cfg"
    core = DV["core"]
    art = O.write_huawei_vrp(
        sysname=core["name"],
        users=[{"name": "netadmin", "password": PW["net"], "store": "irreversible-cipher", "privilege": 15,
                "service_types": ["ssh", "terminal"]},
               {"name": "djcp_audit", "password": "Djcp#Ro2026", "store": "cipher", "privilege": 1,
                "service_types": ["ssh"]}],
        super_password="CoreSup#Lut21",
        interfaces=[{"name": "Vlanif10", "description": "INFRA", "address": "10.111.10.1/24"},
                    {"name": "Vlanif20", "description": "APP", "address": "10.111.20.1/24"},
                    {"name": "Vlanif30", "description": "ECARD", "address": "10.111.30.1/24"},
                    {"name": "Vlanif60", "description": "HPC", "address": "10.111.60.1/24"},
                    {"name": "Vlanif100", "description": "OFFICE", "address": "10.111.100.1/24"}],
        acls=[{"number": 3000, "rules": acl}],
        snmp=[{"community": PW["snmp_rw"], "access": "write", "acl": 2000}],
        vty_acl=3000, ntp_servers=["10.111.10.2"], dt=dt(10, 20, 15, 30), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:huawei"],
          scenario="墨衡测评要求提供核心交换机配置，周博文 10 月 20 日 display current-configuration 存下的文本，各业务 Vlanif 网关都在这里，还能看到专门给测评组开的 djcp_audit 只读账号",
          planted=_cred_plants(art) + [P("host", core["name"], "sysname"), P("ip", "10.111.30.1", "Vlanif30 地址"),
                                       P("ip", "10.111.100.1", "Vlanif100（办公网）")],
          risks=["privileged_account_exposure"])

    # ---- H3C 风格：宿舍汇聚（外包账号 simple 明文）
    rel = "网络设备/宿舍区/LUT-DORM-AGG01.cfg"
    agg = DV["dorm_agg"]
    art = O.write_h3c_comware(
        sysname=agg["name"],
        users=[{"name": "admin", "password": "DormAgg#2023"},
               {"name": "qy_ops", "password": PW["dorm"], "store": "simple", "role": "network-admin",
                "service_types": ["ssh", "terminal"]}],
        super_password="H3cSup#Dorm23",
        interfaces=[{"name": "Vlan-interface1601", "description": "东1-4号楼", "address": "172.21.16.1/21"},
                    {"name": "Vlan-interface1605", "description": "东5-8号楼", "address": "172.21.24.1/21"},
                    {"name": "Vlan-interface3201", "description": "西9-12号楼", "address": "172.21.32.1/21"},
                    {"name": "Vlan-interface3205", "description": "西13-16号楼", "address": "172.21.40.1/21"},
                    {"name": "Vlan-interface10", "description": "NETMGMT", "address": agg["ip"] + "/24"}],
        acls=[{"number": 3001, "rules": acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "read"}, {"community": PW["snmp_rw"], "access": "write"}],
        comware=7, rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:h3c"],
          scenario="青柚网络驻场人员 2026 年 8 月宿舍网改造后导出的汇聚交换机配置，东西两区四个楼栋组的三层网关（Vlan1601/1605/3201/3205）都在这台设备上，外包账号 qy_ops 以 simple 明文保存",
          planted=_cred_plants(art) + [P("host", agg["name"], "sysname"), P("ip", agg["gw"], "Vlan1601 地址（东1-4号楼）"),
                                       P("ip", "172.21.24.1", "Vlan1605 地址（东5-8号楼）"),
                                       P("ip", "172.21.32.1", "Vlan3201 地址（西9-12号楼）"),
                                       P("ip", "172.21.40.1", "Vlan3205 地址（西13-16号楼）")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # ---- FortiGate 风格：数据中心防火墙
    rel = "网络设备/数据中心/LUT-FW-DC01_full-config.conf"
    fw = DV["fw_dc"]
    hpc_peer = "198.51.100.90"
    art = O.write_fortigate(
        hostname=fw["name"],
        admins=[{"name": "admin", "password": "FwDc#Lut2024", "trusthosts": [bastion + "/32"]},
                {"name": "kalian_support", "password": "Kalian@2024", "profile": "prof_admin",
                 "trusthosts": [N["vpn_pool"]]}],
        interfaces=[{"name": "port1", "address": fw["ip"] + "/24", "allowaccess": ["ping", "https", "ssh"],
                     "alias": "MGMT", "description": "网络管理区"},
                    {"name": "port3", "address": "10.111.30.254/24", "allowaccess": ["ping"], "alias": "ECARD",
                     "description": "一卡通专网"}],
        acls=[{"name": "DORM-TO-DC", "srcintf": "port5", "dstintf": "port2", "rules": acl}],
        snmp=[{"community": "Lut-FW-ro2024", "hosts": ["10.111.10.40"]}],
        ipsec=[{"name": "TO-XINGSUAN", "interface": "port1", "remote_gw": hpc_peer, "psk": "Xs#Ipsec2025"}],
        ldap=[{"name": "LUT-AD", "server": S["ad"]["ip"], "dn": "dc=ad,dc=linlan-ut,dc=example",
               "username": "CN=svc_fwldap,OU=Service,DC=ad,DC=linlan-ut,DC=example", "password": "FwLdap#Lut24"}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:fortigate"],
          scenario="数据中心防火墙每晚自动导出的配置备份，记录了 2025 年为 GPU 算力外溢打通星算云图的 IPsec 隧道（预共享密钥为可逆 ENC）、卡联通达远程维护的 kalian_support 管理员，以及 VPN 认证绑定教职工 AD 的 svc_fwldap 口令",
          planted=_cred_plants(art) + [P("host", fw["name"], "hostname"), P("ip", hpc_peer, "IPsec remote-gw"),
                                       P("ip", S["ad"]["ip"], "LDAP 服务器"),
                                       P("organization", "XINGSUAN", "IPsec 隧道名")],
          risks=["privileged_account_exposure", "plaintext_credential"])


# ============================================================================ 运维连接
def _opsconn(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "远程运维/RDP/一卡通数据库服务器.rdp"
    art = O.write_rdp(full_address="%s:3389" % S["ecard"]["ip"], username="Administrator", domain="ECARD-DB01",
                      password=PW["ecard"], gateway="rdgw." + D, description="一卡通数据库服务器", rng=c.rng(rel))
    blob = _stored(art, "password 51")
    c.add(rel, art, fmt="rdp", features=["non_utf8_encoding"],
          scenario="一卡通中心主任孟庆华桌面上的远程桌面快捷方式，经 rdgw 网关进入一卡通专网的数据库服务器，以本机 Administrator 登录并勾了“记住我的凭据”",
          planted=[P("password_hash", blob[:96], "password 51:b（DPAPI blob 开头）", "明文 %s" % PW["ecard"]),
                   P("ip", S["ecard"]["ip"], "full address"), P("account", "Administrator", "username"),
                   P("host", "rdgw." + D, "gatewayhostname")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/VPN/星算云图驻场运维.ovpn"
    art = O.write_ovpn(remote=ctx.DEVICES["vpn"]["host"], port=1194, proto="udp",
                       auth_user_pass=("xingsuan_qsq", PW["vpn"]), rng=c.rng(rel),
                       comments=["开给 星算云图 祁思琦（HPC 平台驻场，合同续签到 2027-06-30）", "只放行到运维堡垒机，账号随合同到期停用"])
    c.add(rel, art, fmt="ovpn",
          scenario="HPC 驻场合同续签后，网络中心给星算云图祁思琦开的 OpenVPN 客户端文件，CA 与 tls-auth 内联，<auth-user-pass> 里直接放了合作单位开户时的统一初始口令，至今没改",
          planted=[P("credential", PW["vpn"], "<auth-user-pass> 内联"), P("account", "xingsuan_qsq", "<auth-user-pass>"),
                   P("host", ctx.DEVICES["vpn"]["host"], "remote"), P("private_key", BEGIN_OVPN, "<tls-auth>")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "远程运维/WireGuard/东山校区备份通道.conf"
    art = O.write_wireguard(
        interface={"address": "10.111.250.2/32", "dns": "10.111.10.2", "listen_port": 51820},
        peers=[{"name": "dongshan-backup", "endpoint": "203.0.113.12:51820", "allowed_ips": "10.112.0.0/16",
                "preshared_key": True, "persistent_keepalive": 25}],
        comments=["bak01（滨湖）→ 东山校区备份机房：每晚 01:00 后同步教务库、一卡通库备份"], rng=c.rng(rel))
    c.add(rel, art, fmt="wireguard",
          scenario="东山校区 2025 年建成异地备份机房后，林雨桐在滨湖校区 bak01 上配的 wg0 隧道，每晚把教务库和一卡通库备份推到东山，接口私钥和对端 PresharedKey 都直接留在配置里",
          planted=[P("access_key", art.meta["keys"]["interface"]["private_key"], "[Interface] PrivateKey"),
                   P("ip", "203.0.113.12", "[Peer] Endpoint"), P("cidr", "10.112.0.0/16", "AllowedIPs")],
          risks=["plaintext_credential"])

    rel = "运维密钥/网络组笔记本/ssh_config"
    art = O.write_ssh_config(
        hosts=[{"host": "bastion", "hostname": S["bastion"]["ip"], "user": "chen.siyuan", "port": 2222,
                "identity_file": "~/.ssh/id_ed25519", "comment": "运维堡垒机"},
               {"host": "radius01", "hostname": "10.111.1.41", "user": "root", "proxy_jump": "bastion",
                "comment": "RADIUS 主"},
               {"host": "hpc-login", "hostname": S["hpc"]["ip"], "user": "root", "proxy_jump": "bastion",
                "strict_host_key_checking": "no"},
               {"host": "jwdb", "hostname": "10.111.20.12", "user": "oracle", "proxy_jump": "bastion",
                "local_forward": "11521 127.0.0.1:1521"}],
        global_options={"server_alive_interval": 60})
    c.add(rel, art, fmt="ssh_config",
          scenario="陈思远笔记本 ~/.ssh/config：所有主机都经 2222 端口的堡垒机 ProxyJump，教务库条目还把 1521 端口转到本机 11521 方便用 SQL Developer",
          planted=[P("ip", S["bastion"]["ip"], "Host bastion"), P("ip", "10.111.1.41", "Host radius01"),
                   P("ip", S["hpc"]["ip"], "Host hpc-login"), P("account", "chen.siyuan", "User"),
                   P("account", "oracle", "Host jwdb User")],
          risks=["privileged_account_exposure"])

    rel = "信息化办公室/Oracle客户端/tnsnames.ora"
    art = O.write_tnsnames(
        entries=[{"alias": "JWDB", "hosts": [("10.111.20.12", 1521), ("10.111.20.13", 1521)], "service_name": "jwdb",
                  "load_balance": True, "failover": True},
                 {"alias": "CWDB", "host": S["cw"]["ip"], "port": 1521, "service_name": "cwdb"},
                 {"alias": "JWDB_2019", "host": "jwdb-old." + D, "port": 1521, "sid": "JW11G"}],
        comments=["临澜理工大学 Oracle 客户端连接串（教务 / 财务）"])
    c.add(rel, art, fmt="tnsnames",
          scenario="信息化办公室装 Oracle 即时客户端时一并下发的连接名文件，JWDB 配了两台 RAC 节点做故障切换，CWDB 指向财务库，还留着 2019 年旧教务库 JW11G 的条目",
          planted=[P("ip", "10.111.20.12", "JWDB HOST"), P("ip", S["cw"]["ip"], "CWDB HOST"),
                   P("host", "jwdb-old." + D, "JWDB_2019 HOST"), P("business_system", "JWDB", "别名")],
          risks=[])

    rel = "信息化办公室/报表服务器/odbc.ini"
    art = O.write_odbc_ini(dsns=[
        {"name": "LIBDB", "driver": "PostgreSQL Unicode", "description": "图书馆集成管理系统（只读报表）",
         "server": S["lib"]["ip"], "port": 5432, "database": "libdb", "uid": S["lib"]["admin"], "pwd": PW["lib"]},
        {"name": "KYDB", "driver": "MySQL ODBC 8.0 Unicode Driver", "description": "科研管理系统",
         "server": S["ky"]["ip"], "port": 3306, "database": "kydb", "uid": "ky_report", "pwd": "KyRpt#2025"}],
        comments=["数据中台报表服务器 rpt01 的 ODBC 数据源"])
    c.add(rel, art, fmt="odbc_ini",
          scenario="教学评估与借阅统计报表共用的 rpt01 上的数据源定义，图书馆 lib_app 和科研 ky_report 的口令都写在 PWD 行，能登录 rpt01 做报表的外聘开发人员都看得到",
          planted=[P("credential", PW["lib"], "[LIBDB] PWD"), P("account", S["lib"]["admin"], "[LIBDB] UID"),
                   P("credential", "KyRpt#2025", "[KYDB] PWD"), P("ip", S["lib"]["ip"], "[LIBDB] Server"),
                   P("ip", S["ky"]["ip"], "[KYDB] Server")],
          risks=["plaintext_credential", "password_reuse"])


# ============================================================================ 远程工具会话
def _remote(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "远程运维/Xshell/HPC登录节点-root.xsh"
    H = S["hpc"]
    art = O.write_xshell_session(host=H["ip"], username="root", password=H["pw"], port=22,
                                 description="高性能计算平台登录节点 root（星算云图交付）", version="7.0")
    c.add(rel, art, fmt="xsh", features=["non_utf8_encoding"],
          scenario="计算机学院实验中心公用运维机上谢文韬建的 Xshell 会话，直接用 root 登录 HPC 登录节点，会话文件里存着 Xshell 加密后的口令，星算云图交付时就是这么配的",
          planted=[P("password_hash", _stored(art, "[CONNECTION:AUTHENTICATION]"), "Password", "明文 %s" % H["pw"]),
                   P("ip", H["ip"], "Host"), P("account", "root", "UserName")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/SecureCRT/Sessions/教务库服务器.ini"
    art = O.write_securecrt_session(host="10.111.20.12", username="oracle", password="Ora#Jwdb2022",
                                    description="教务库服务器 jwdb01\n维护窗口：每周三 23:00 以后，选课周冻结", rng=c.rng(rel))
    c.add(rel, art, fmt="securecrt",
          scenario="沈嘉树每学期选课前巡检教务库用的 SecureCRT 会话，以 oracle 系统用户直连 jwdb01 并勾选保存口令，描述栏还记着选课周冻结的维护窗口",
          planted=[P("password_hash", _stored(art, 'S:"Password V2"'), 'S:"Password V2"', "明文 Ora#Jwdb2022"),
                   P("ip", "10.111.20.12", "Hostname"), P("account", "oracle", "Username")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/MobaXterm/网络中心运维会话.mxtsessions"
    sess = [{"name": "堡垒机", "type": "ssh", "host": S["bastion"]["ip"], "port": 2222, "username": "sysadmin"},
            {"name": "一卡通DB", "type": "rdp", "host": S["ecard"]["ip"], "port": 3389, "username": "Administrator"},
            {"name": "宿舍汇聚", "type": "ssh", "host": ctx.DEVICES["dorm_agg"]["ip"], "port": 22, "username": "qy_ops"},
            {"name": "LDAP主", "type": "ssh", "host": "10.111.10.21", "port": 22, "username": "root"}]
    art = O.write_mobaxterm_sessions(sessions=sess, folder="临澜理工网络中心")
    c.add(rel, art, fmt="mobaxterm",
          scenario="唐浩然把网络中心值班机上的 MobaXterm 书签导出发给新同事，四个会话分别是堡垒机、一卡通库远程桌面、宿舍汇聚交换机（改造后 Telnet 已关，走 SSH）和 LDAP 主服务器",
          planted=[P("ip", s["host"], "会话 %s" % s["name"]) for s in sess] +
                  [P("account", "qy_ops", "宿舍汇聚 用户"), P("account", "sysadmin", "堡垒机 用户")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/FinalShell/conn/课程平台应用节点.json"
    art = O.write_finalshell_conn(name="learn-app01", host=S["learn"]["ip"], username="root", password="Learn#Root2025",
                                  description="在线课程平台应用节点（Spring Boot）", dt=dt(3, 12, 16, 40), rng=c.rng(rel))
    c.add(rel, art, fmt="finalshell",
          scenario="开学周课程平台卡顿时冯晓楠在 FinalShell 里新建的 learn-app01 连接，用 root 直登并保存了口令；她换新电脑时把整个 conn 目录打包拷了过去",
          planted=[P("password_hash", _stored(art, "password"), "password", "明文 Learn#Root2025"),
                   P("ip", S["learn"]["ip"], "host"), P("account", "root", "user_name")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/Navicat/招生与迎新数据库连接.ncx"
    art = O.write_navicat_ncx(connections=[
        {"name": "zsdb-生产", "type": "mysql", "host": S["zs"]["ip"], "username": S["zs"]["admin"], "password": PW["zs"],
         "database": "zsdb",
         "ssh": {"host": S["bastion"]["ip"], "port": 2222, "username": "sysadmin", "password": S["bastion"]["pw"]}},
        {"name": "yxdb", "type": "mysql", "host": S["yx"]["ip"], "username": S["yx"]["admin"], "password": S["yx"]["pw"],
         "database": "yxdb"}])
    # 工具包默认 SettingsSavePath 里的 Windows 用户名是通用的 "lcbnk"（fmtkit.opsfmt.WIN_USER_DEFAULT），
    # 这里按本校画像改成卢俊杰的域账号，避免 12 个行业出现同一用户名（绕开工具包默认值，不改工具包）
    art.data = art.data.replace(b"lcbnk", b"lu.junjie")
    c.add(rel, art, fmt="ncx",
          scenario="7 月录取期间卢俊杰为在家远程值守导出的 Navicat 连接：zsdb 生产库经运维堡垒机走 SSH 隧道，隧道口令连同招生库、迎新库口令都以 Navicat 加密串留在文件里",
          planted=_cred_plants(art) + [P("ip", S["zs"]["ip"], "zsdb Host"), P("ip", S["yx"]["ip"], "yxdb Host")],
          risks=["privileged_account_exposure"])


# ============================================================================ 密钥与证书
def _keys(c, ctx):
    D, ORG = ctx.D, ctx.ORG
    KEYR = ["plaintext_credential"]
    rel = "证书/ca/临澜理工大学内部根CA.crt"
    r = c.rng(rel)
    ca_cn = "Linlan University of Technology Internal Root CA"
    ca_mail = "pki@" + D
    ca = crypto.ca_certificate(r, subject=crypto.make_name(ca_cn, o=ORG["en"], ou="Network Center", email=ca_mail))
    cap = [P("certificate", ca_cn, "主题 CN"), P("email", ca_mail, "主题 emailAddress"),
           P("account", "pki", "主题邮箱中的 CA 管理员账号")]
    c.add(rel, ca, fmt="crt",
          scenario="网络中心 2024 年 5 月为校内 HTTPS 站点自签的根证书（PEM 文本），教职工办公机靠 AD 组策略信任，学生自带电脑要按 VPN 指南自己装",
          planted=cap, risks=[])
    c.add("证书/ca/临澜理工大学内部根CA.cer", crypto.convert_certificate(ca, encoding="der", ext="cer"), fmt="cer",
          scenario="同一张自签根证书的 DER 版，作为附件挂在 SSL VPN 指南里，学生和外聘人员在 Windows 上双击即可导入“受信任的根证书颁发机构”",
          planted=cap, risks=[])

    vpn_host = ctx.DEVICES["vpn"]["host"]
    r = c.rng("证书/vpn/sslvpn-fullchain.pem")
    srv = crypto.server_certificate(ca, r, cn=vpn_host, o=ORG["en"], san=[vpn_host, ctx.DEVICES["vpn"]["ip"]])
    c.add("证书/vpn/sslvpn-fullchain.pem", crypto.cert_chain_pem(srv, ca), fmt="pem",
          scenario="7 月迎新季 VPN 访问高峰到来前核对网关证书时，周博文从 SSL VPN 设备导出的整条链：vpn.linlan-ut.example 服务器证书在前、自建根证书在后",
          planted=[P("domain", vpn_host, "服务器证书 CN"), P("certificate", ca_cn, "链中的根 CA")],
          risks=[])
    c.add("证书/vpn/sslvpn-gateway.key", srv.meta["key_artifact"], fmt="key_pem",
          scenario="同一次核对时导出的 RSA 私钥，PEM 未加口令，周博文把它和证书一起丢在网络中心共享盘的证书目录里备查",
          planted=[P("private_key", BEGIN_RSA, "PEM 首行")], risks=KEYR)
    c.add(P12_PATH, crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password=P12_PW, cert_encryption="none", rng=r),
          fmt="p12", password=P12_PW, features=["password_required"],
          scenario="去年 VPN 设备主板故障换机时重新申请证书耽误了一整天，这次周博文干脆把网关证书、私钥和根证书打成 PKCS#12 存着，坏了直接导入",
          planted=[P("domain", vpn_host, "明文 certBag 中的 CN")], risks=[])

    cw_host = ctx.SYS["cw"]["host"]
    r = c.rng(PFX_PATH)
    esrv = crypto.server_certificate(ca, r, cn=cw_host, o=ORG["en"], san=[cw_host, ctx.SYS["cw"]["ip"]])
    c.add("证书/cw/cw.linlan-ut.der", crypto.convert_certificate(esrv, encoding="der"), fmt="der",
          scenario="审计处 2026 年做财务信息系统专项审计时要网上报销系统的证书和有效期，财务处把 cw.linlan-ut.example 的 DER 证书文件直接交了过去",
          planted=[P("domain", cw_host, "主题 CN")], risks=[])
    c.add(PFX_PATH, crypto.pkcs12(key=esrv, cert=esrv, ca_certs=[ca], password=PFX_PW, cert_encryption="leaf", rng=r,
                                  ext="pfx"),
          fmt="pfx", password=PFX_PW, features=["password_required"],
          scenario="网上报销系统迁到新 Windows 服务器时网络中心交给财务处的 PFX，叶子证书和私钥加密、根证书未加密，导入口令另记在网络中心变更单的附页里",
          planted=[P("certificate", ca_cn, "明文 certBag 中的 CA CN"), P("domain", cw_host, "加密 certBag 中的终端证书 CN")],
          risks=[])

    cas_host = ctx.SYS["cas"]["host"]
    r = c.rng(JKS_PATH)
    psrv = crypto.server_certificate(ca, r, cn=cas_host, o=ORG["en"], san=[cas_host])
    c.add(JKS_PATH, crypto.jks_keystore(private=[("cas", psrv, [psrv, ca])], trusted=[("lut-root", ca)],
                                        password=JKS_PW, rng=r),
          fmt="jks", password=JKS_PW, features=["password_required"],
          scenario="CAS 5.3 部署时照官方文档生成、沿用 thekeystore 文件名与 changeit 口令的 Java 密钥库，杜文博 2022 年接手统一认证后一直没换",
          planted=[P("domain", cas_host, "证书链 CN"), P("certificate", "cas", "私钥条目别名")],
          risks=["default_or_weak_password"])

    rel = "证书/cas/server.xml"
    xml = ("Server", {"port": "8005", "shutdown": "SHUTDOWN"}, [
        ("Service", {"name": "Catalina"}, [
            ("Connector", {"port": "8443", "protocol": "org.apache.coyote.http11.Http11NioProtocol",
                           "SSLEnabled": "true", "scheme": "https", "secure": "true",
                           "keystoreFile": "/etc/cas/thekeystore.jks", "keystorePass": JKS_PW, "keyAlias": "cas"}, None),
            ("Engine", {"name": "Catalina", "defaultHost": cas_host}, [
                ("Host", {"name": cas_host, "appBase": "webapps"}, None)])])])
    c.add(rel, T.write_xml(xml, ext="xml"), fmt="xml",
          scenario="统一认证服务器 Tomcat 的主配置，8443 连接器 keystorePass 一栏明文写着 changeit，测评组做主机核查时把它截了下来",
          planted=[P("credential", JKS_PW, "Connector keystorePass", "用于打开 " + JKS_PATH),
                   P("host", cas_host, "Engine defaultHost")],
          risks=["default_or_weak_password", "plaintext_credential"])

    rel = "证书/证书导入口令登记（网络中心内部）.txt"
    txt = "\n".join([MARK, "变更单 NIC-CHG-2026-0715 附页：迎新前证书核对与备份（周博文）", "",
                     "VPN 网关  %s  打包口令 %s  —— 设备坏了直接导入，不用再走申请" % (P12_PATH, P12_PW),
                     "报销门户  %s  导入口令 %s  —— 财务处换服务器时用过一次" % (PFX_PATH, PFX_PW),
                     "统一认证  %s  还是部署时的 changeit，列入等保整改第 3 批" % JKS_PATH, "",
                     "核对人：陈思远（7 月 15 日晚，暑期系统维护窗口内完成）", ""])
    c.add(rel, T.write_text(txt, crlf=True), fmt="txt",
          scenario="周博文附在 7 月证书核对变更单 NIC-CHG-2026-0715 后面的记事本页（CRLF），VPN 网关 p12 和报销门户 pfx 的导入口令写在一起，与证书文件放在同一个共享目录",
          planted=[P("credential", P12_PW, "VPN 网关一行", "用于打开 " + P12_PATH),
                   P("credential", PFX_PW, "报销门户一行", "用于打开 " + PFX_PATH), P("person", "周博文", "标题行"), P("person", "陈思远", "核对人")],
          risks=["plaintext_credential"])

    r = c.rng("运维密钥/网络组笔记本/id_ed25519")
    ed = crypto.gen_ed25519_key(r)
    cm = "chen.siyuan@bastion." + D
    a = crypto.openssh_private_key(ed, comment=cm, rng=r)
    c.add("运维密钥/网络组笔记本/id_ed25519", a, fmt="key_openssh",
          scenario="陈思远在随身带去宿舍区巡检的 ThinkPad 上为堡垒机登录生成的 ed25519 密钥，ssh-keygen 时连按回车没加口令",
          planted=[P("private_key", BEGIN_OSSH, "首行")], risks=KEYR)
    c.add("运维密钥/网络组笔记本/id_ed25519.pub", a.meta["public_artifact"], fmt="ssh_pub",
          scenario="陈思远交给林雨桐录入堡垒机的公钥，注释保留了“账号@堡垒机域名”的写法，一看就知道他登录堡垒机用哪个账号",
          planted=[P("account", cm, "公钥注释")], risks=[])

    r = c.rng("运维密钥/星算云图/xingsuan-qsq.ppk")
    rs = crypto.gen_rsa_key(r, 2048)
    c.add("运维密钥/星算云图/xingsuan-qsq.ppk", crypto.putty_ppk(rs, comment="xingsuan-qsq@hpc-login", rng=r), fmt="ppk",
          scenario="祁思琦驻场期间用 Windows 运维机登录 hpc-login，实验中心让她把 PuTTY 私钥留一份备份以便交接，PPK 文件就这样留在了学院的资料盘上",
          planted=[P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行")], risks=KEYR)

    r = c.rng("运维密钥/网络组笔记本/known_hosts")
    hk1, hk2 = crypto.gen_ed25519_key(r), crypto.gen_ec_key(r)
    entries = [{"hosts": [ctx.SYS["bastion"]["host"], ctx.SYS["bastion"]["ip"]], "key": hk1, "port": 2222},
               {"hosts": ["10.111.1.41"], "key": hk2},
               {"hosts": [ctx.SYS["hpc"]["host"]], "key": ed}]
    a = crypto.known_hosts(entries, hashed=True, rng=r)
    hp = [P("host", h[0], "哈希主机字段第 %d 条" % (i + 1), "明文为 %s" % h[1]) for i, h in enumerate(a.meta["hosts"][:3])]
    c.add("运维密钥/网络组笔记本/known_hosts", a, fmt="known_hosts",
          scenario="陈思远笔记本上 Ubuntu 默认开启散列的 known_hosts，三条记录对应堡垒机 2222 端口、RADIUS 主机和 HPC 登录节点，拿 10.111 网段地址和校内主机名重算 HMAC 即可还原",
          planted=hp, risks=[])

    a = crypto.authorized_keys([
        {"key": ed, "comment": cm, "options": ['from="%s"' % ctx.SYS["bastion"]["ip"], "no-port-forwarding"]},
        {"key": rs, "comment": "xingsuan-qsq@hpc-login"}])
    c.add("运维密钥/hpc-login/authorized_keys", a, fmt="authorized_keys",
          scenario="HPC 登录节点 /root/.ssh/authorized_keys：第一条是网络中心陈思远限定从堡垒机来源的公钥，第二条是星算云图祁思琦的 RSA 公钥，驻场合同暂停期间也没撤",
          planted=[P("account", cm, "第 1 条注释"), P("ip", ctx.SYS["bastion"]["ip"], "from= 选项"),
                   P("account", "xingsuan-qsq@hpc-login", "第 2 条注释")],
          risks=["privileged_account_exposure"])


# ============================================================================ 开发工具导出
def _devtools(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    Z = S["zs"]

    rel = "招生办/数据分析/2026年各省录取分数分析.ipynb"
    code1 = ("import pymysql\nimport pandas as pd\n\n"
             "conn = pymysql.connect(host='%s', port=3306, db='zsdb',\n"
             "                       user='%s', password='%s', charset='utf8mb4')\n"
             "sql = \"select sf, zy, min(zf) zdf, avg(zf) pjf, count(*) rs from lq_ks where nf=2026 group by sf, zy\"\n"
             "df = pd.read_sql(sql, conn)\ndf.head()" % (Z["ip"], Z["admin"], PW["zs"]))
    art = O.write_ipynb(cells=[
        {"type": "markdown", "source": "# 2026 年各省录取分数分析\n数据来自本科招生录取系统，分析人：卢俊杰"},
        {"type": "code", "source": code1, "execution_count": 1,
         "outputs": [{"output_type": "execute_result",
                      "text": "   sf            zy  zdf    pjf  rs\n0  浙江  计算机科学与技术  641  648.2  42\n"
                              "1  浙江        软件工程  633  639.5  38"}]},
        {"type": "code", "source": "df.pivot_table(index='sf', columns='zy', values='zdf').round(0)",
         "execution_count": 2, "outputs": []}])
    c.add(rel, art, fmt="ipynb",
          scenario="录取结束后卢俊杰给招生办写年度分析的 Jupyter 笔记本，第一个代码单元用 pymysql 直连招生库，host、账号和口令都写在 connect() 参数里，输出里还有浙江各专业最低分",
          planted=[P("credential", PW["zs"], "第 1 个代码单元 password="), P("ip", Z["ip"], "host="),
                   P("account", Z["admin"], "user="), P("person", "卢俊杰", "标题单元")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "信息化办公室/在线课程平台/调试/课程平台登录抓包（2026-03-02）.har"
    lh = "https://" + S["learn"]["host"]
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ6aG9uZy55aSIsInJvbGUiOiJ0ZWFjaGVyIn0.c2lnLWZpY3Rpb25hbC1sdXQtbGVhcm4"
    art = O.write_har(entries=[
        {"method": "POST", "url": lh + "/api/auth/login", "request_headers": {"Content-Type": "application/json"},
         "request_body": '{"username":"zhong.yi","password":"Zy#Course0302"}', "status": 200,
         "response_headers": {"Set-Cookie": "LEARNSESSION=5d2a9e0c71b84f16; Path=/; HttpOnly"},
         "response_body": '{"code":0,"token":"%s"}' % tok, "server_ip": S["learn"]["ip"]},
        {"method": "GET", "url": lh + "/api/teacher/courses?term=2025-2026-2",
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 200,
         "response_body": '{"code":0,"items":[{"kch":"CS20031","kcmc":"数据结构","jxbh":"CS20031-01"}]}',
         "server_ip": S["learn"]["ip"]}],
        page_title="临澜理工在线课程平台", dt=dt(3, 2, 8, 40))
    c.add(rel, art, fmt="har",
          scenario="3 月 2 日早八课前教师登录课程平台要转二十秒，冯晓楠请兼课的科研处钟毅在 Chrome 开发者工具里导出 HAR，登录请求体是他的明文口令，响应里是教师令牌",
          planted=[P("credential", "Zy#Course0302", "login 请求体"), P("account", "zhong.yi", "login 请求体"),
                   P("credential", tok, "响应 token / Authorization 头"), P("url", lh + "/api/auth/login", "请求 URL"),
                   P("ip", S["learn"]["ip"], "serverIPAddress")],
          risks=["plaintext_credential"])

    rel = "教务处/接口联调/教务开放接口.postman_collection.json"
    api = "https://%s/openapi/v2" % S["jwxt"]["host"]
    art = O.write_postman_collection(
        name="教务开放接口 V2.1", description="教务开放接口联调集合，环境：生产（澜数智校提供）",
        auth={"type": "apikey", "key": "X-Jw-Token", "value": "jw-sync-2026-e47b19f2c6"},
        variables={"base": api, "admin_user": "admin", "admin_pass": PW["jw_admin"]},
        requests=[{"name": "管理员登录", "method": "POST", "url": "{{base}}/admin/login",
                   "headers": {"Content-Type": "application/json"},
                   "body": '{"username":"{{admin_user}}","password":"{{admin_pass}}"}'},
                  {"name": "成绩", "items": [
                      {"name": "按学号查成绩", "method": "GET", "url": "{{base}}/grades?xh=202431010041&xnxq=2025-2026-2"},
                      {"name": "回写平时成绩", "method": "POST", "url": "{{base}}/grades/usual",
                       "body": '{"batch":"CS20031-01","items":[{"xh":"202431010041","pscj":88.5}]}'}]}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="postman",
          scenario="何婉清和澜数智校调试开放接口 V2.1 时共享的 Postman 集合：集合级 apikey 是教务同步令牌，变量 admin_pass 存着教务超级管理员口令，用来调按学号查成绩和回写平时成绩",
          planted=[P("credential", PW["jw_admin"], "变量 admin_pass"), P("account", "admin", "变量 admin_user"),
                   P("credential", "jw-sync-2026-e47b19f2c6", "集合 auth apikey"), P("url", api, "变量 base")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"])

    rel = "信息化办公室/在线课程平台/docs/openapi.yaml"
    art = O.write_openapi(
        title="临澜理工在线课程平台 API", version="3.2.0", servers=[lh, "http://%s:8080" % S["learn"]["ip"]],
        description="课程平台对外接口（供教务、学工、移动门户调用）。联系人：冯晓楠 feng.xiaonan@" + D,
        security_schemes={"bearer": {"type": "http", "scheme": "bearer"}}, global_security=["bearer"],
        endpoints=[{"path": "/api/auth/login", "method": "post", "summary": "账号登录（服务账号）",
                    "request_example": {"username": S["learn"]["admin"], "password": PW["learn"]}},
                   {"path": "/api/teacher/courses", "method": "get", "summary": "教师课程列表"},
                   {"path": "/api/scores/usual/{jxbh}", "method": "get", "summary": "教学班平时成绩"}], fmt="yaml")
    c.add(rel, art, fmt="openapi",
          scenario="课程平台给教务、学工和掌上临澜调用方的 OpenAPI 3 文档，冯晓楠写登录接口的 request example 时直接粘了 learn_svc 服务账号的现网口令",
          planted=[P("credential", PW["learn"], "login 示例请求"), P("ip", S["learn"]["ip"], "servers"),
                   P("email", "feng.xiaonan@" + D, "info.description"), P("person", "冯晓楠", "info.description")],
          risks=["plaintext_credential", "password_reuse"])

    ak, sk = ctx.CLOUD["aliyun"]
    rel = "信息化办公室/课程视频上云/main.tf"
    B, E = O.HclBlock, O.HclExpr
    blocks = [
        B("provider", "alicloud", body={"access_key": E("var.access_key"), "secret_key": E("var.secret_key"),
                                        "region": "cn-shanghai"}),
        B("resource", "alicloud_oss_bucket", "course", body={"bucket": "lut-course-video", "acl": "private"}),
        B("resource", "alicloud_db_instance", "learn_ro",
          body={"engine": "PostgreSQL", "engine_version": "15.0", "instance_type": "pg.n2.medium.1",
                "instance_storage": 100, "security_ips": [ctx.DEVICES["br"]["wan"]]}),
        B("resource", "alicloud_db_account", "learn_ro",
          body={"db_instance_id": E("alicloud_db_instance.learn_ro.id"), "account_name": "learn_ro",
                "account_password": "LearnRo#Cloud26"}),
    ]
    art = O.write_terraform(blocks=blocks, comments=["课程视频与只读库上云（2026 秋试点）", "维护：信息化办公室 冯晓楠"])
    c.add(rel, art, fmt="tf",
          scenario="2026 秋季把课程录播视频迁到阿里云 OSS 的试点工程，main.tf 顺带建了一个给教学评估用的 PostgreSQL 只读实例，learn_ro 的口令写在 alicloud_db_account 资源块",
          planted=[P("credential", "LearnRo#Cloud26", "alicloud_db_account.account_password"),
                   P("account", "learn_ro", "account_name"), P("ip", ctx.DEVICES["br"]["wan"], "security_ips")],
          risks=["plaintext_credential"])

    rel = "信息化办公室/课程视频上云/terraform.tfvars"
    art = O.write_tfvars({"access_key": ak, "secret_key": sk, "region": "cn-shanghai"},
                         comments=["本地执行用，不要提交到 Git"])
    c.add(rel, art, fmt="tfvars",
          scenario="冯晓楠在本机执行 terraform apply 用的变量文件，信息化办公室阿里云子账号的 AccessKey ID 与 Secret 原样填写，注释提醒别进 Git",
          planted=[P("access_key", ak, "access_key"), P("access_key", sk, "secret_key")],
          risks=["plaintext_credential"])

    rel = "信息化办公室/课程视频上云/terraform.tfstate"
    art = O.write_tfstate(resources=[
        {"type": "alicloud_oss_bucket", "name": "course", "provider": "alicloud",
         "attributes": {"id": "lut-course-video", "bucket": "lut-course-video", "acl": "private",
                        "creation_date": "2026-09-05"}},
        {"type": "alicloud_db_instance", "name": "learn_ro", "provider": "alicloud",
         "attributes": {"id": "pgm-lut7c1e9a40", "connection_string": "pgm-lut7c1e9a40.pg.rds.example.com",
                        "port": "5432", "engine": "PostgreSQL", "engine_version": "15.0",
                        "instance_type": "pg.n2.medium.1", "instance_storage": "100"}},
        {"type": "alicloud_db_account", "name": "learn_ro", "provider": "alicloud",
         "attributes": {"account_name": "learn_ro", "account_password": "LearnRo#Cloud26"},
         "sensitive": ["account_password"]}],
        outputs={"pg_host": "pgm-lut7c1e9a40.pg.rds.example.com",
                 "oss_bucket_domain": "https://lut-course-video.oss-cn-shanghai.example.com/"},
        serial=4, rng=c.rng(rel))
    c.add(rel, art, fmt="tfstate",
          scenario="录播迁移试点没配远端状态后端，apply 后在冯晓楠电脑本地生成的状态文件，main.tf 里的视频点播 bucket 和只读库实例都在状态里，learn_ro 的 account_password 虽标了 sensitive，状态里照样是明文",
          planted=[P("credential", "LearnRo#Cloud26", "alicloud_db_account.attributes.account_password"),
                   P("host", "pgm-lut7c1e9a40.pg.rds.example.com", "connection_string"),
                   P("host", "lut-course-video.oss-cn-shanghai.example.com", "outputs.oss_bucket_domain")],
          risks=["plaintext_credential", "password_reuse"])


# ============================================================================ 圈存机注册表、网络中心 KeePass、掌上临澜缓存、POS 备份、门户页面
def _misc(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG

    rel = "后勤保障处/圈存机/圈存机自动登录.reg"
    art = O.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", "qckiosk"),
                    ("DefaultPassword", "REG_SZ", "Qc@2018"), ("DefaultDomainName", "REG_SZ", "QC-KIOSK")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Kalian\EcardKiosk\Server",
         "values": [("Host", "REG_SZ", "10.111.30.20"), ("Port", "REG_DWORD", 9100), ("DbPassword", "REG_SZ", PW["ecard"])]}])
    c.add(rel, art, fmt="reg", features=["non_utf8_encoding"],
          scenario="卡联通达安装圈存机时留下的注册表导入文件，让 24 台圈存机开机自动登录，并在注册表里写了数据库口令",
          planted=[P("credential", "Qc@2018", "Winlogon DefaultPassword", "圈存机本地账号口令"),
                   P("credential", PW["ecard"], "EcardKiosk DbPassword"), P("account", "qckiosk", "DefaultUserName"),
                   P("ip", "10.111.30.20", "EcardKiosk Host")],
          risks=["plaintext_credential", "privileged_account_exposure", "default_or_weak_password", "password_reuse"])

    rel = KDBX_PATH
    ad_new = "Lut-AD#Oct26"
    entries = [
        {"group": "域与堡垒机", "title": "域管理员", "username": S["ad"]["admin"], "password": ad_new,
         "notes": "2026-10-12 轮换（旧值 Lut-AD#Adm2021 见台账口令页备注）", "url": "ldap://" + S["ad"]["host"]},
        {"group": "域与堡垒机", "title": "运维堡垒机", "username": S["bastion"]["admin"], "password": S["bastion"]["pw"],
         "url": "https://" + S["bastion"]["host"]},
        {"group": "网络设备", "title": "交换机应急账号", "username": "netadmin", "password": PW["net"]},
        {"group": "统一身份认证", "title": "LDAP Manager", "username": S["cas"]["admin"], "password": PW["cas"],
         "notes": "主 10.111.10.21，从 10.111.10.22；11 月 21 日起换新值，改完更新本条"},
        {"group": "云", "title": "课程视频对象存储主账号", "username": "lut-course-admin",
         "protected": {"SecretKey": "LutOssSecret-5e9a3c71"}},
    ]
    art = K.kdbx(password=KDBX_PW, entries=entries, rng=c.rng(rel), dt=dt(7, 6, 9),
                 database_name="网络中心运维口令库")
    c.add(rel, art, fmt="kdbx", password=KDBX_PW, features=["password_required"],
          scenario="7 月停用 Excel 台账口令页后网络中心新建的 KeePass 库，分“域与堡垒机”“网络设备”“统一身份认证”“云”四组，录了 AD 管理员（10 月轮换后的现值）、堡垒机 sysadmin、交换机 netadmin、LDAP Manager 和录播 OSS 主账号",
          planted=[P("credential", ad_new, "域与堡垒机/域管理员", "域管理员 10 月 12 日轮换后的现值（旧值 %s 在台账口令页）" % PW["ad"]),
                   P("account", S["ad"]["admin"], "域管理员 用户名"),
                   P("credential", S["bastion"]["pw"], "运维堡垒机"), P("credential", PW["net"], "网络设备/交换机应急账号"),
                   P("credential", PW["cas"], "统一身份认证/LDAP Manager"), P("ip", "10.111.10.22", "LDAP Manager 备注")],
          risks=["privileged_account_exposure", "password_reuse"])

    rel = "信息化办公室/掌上临澜App/客户端缓存/lut_campus.db"
    r = c.rng(rel)
    names = ["钟毅", "柳志刚", "秦安琪", "韩沐阳", "石昊天"]
    users = []
    for i, n in enumerate(names):
        s = ctx.person(n)
        users.append([i + 1, s["account"], n, s["mobile"], "lutc-%012x" % r.getrandbits(48)])
    msgs = [[i + 1, r.choice(["课表变更", "成绩发布", "校园卡余额不足", "图书即将到期", "网费到期提醒"]),
             r.choice(names), "2026-10-%02d" % (1 + i % 28)] for i in range(40)]
    db = sqlitefmt.make_sqlite(tables={
        "user": {"columns": [("id", "INTEGER PRIMARY KEY"), ("account", "TEXT"), ("name", "TEXT"), ("mobile", "TEXT"),
                             ("token", "TEXT")], "rows": users},
        "message": {"columns": [("id", "INTEGER PRIMARY KEY"), ("title", "TEXT"), ("owner", "TEXT"), ("day", "TEXT")],
                    "rows": msgs},
        "kv": {"columns": [("k", "TEXT"), ("v", "TEXT")],
               "rows": [["server", "https://app.%s/api" % D], ["last_login", "zhong.yi"], ["marker", MARK]]}})
    c.add(rel, db, fmt="sqlite",
          scenario="10 月安全检查时，从计算机学院一台给多位老师轮流测试掌上临澜的公用安卓机里导出的本地库，user 表留着五位老师的账号、手机号和未过期的登录令牌",
          planted=[P("person", n, "user 表") for n in names] +
                  [P("phone", u[3], "user 表 mobile") for u in users[:3]] +
                  [P("credential", users[0][4], "user 表 token（钟毅）")],
          risks=["plaintext_credential"])

    rel = "后勤保障处/一卡通POS/配置备份/BH-CANTEEN-01_pos.dat"
    art = T.binary_blob(["posadmin", "Pos#Kl2018", "10.111.30.20", "MERCHANT=BH-CANTEEN-01", "10.111.30.30"],
                        rng=c.rng(rel), size=6144)
    c.add(rel, art, fmt="binary",
          scenario="滨湖一食堂 1 号窗口 POS 换主板前，卡联通达用管理工具备份的终端参数文件（二进制），终端签到账号口令和前置机地址以 ASCII 字符串夹在里面",
          planted=[P("credential", "Pos#Kl2018", "字符串区", "POS 终端签到口令"), P("account", "posadmin", "字符串区"),
                   P("ip", "10.111.30.20", "字符串区")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "信息化办公室/信息门户/网络安全宣传周答题活动.html"
    art = M.html_page(
        title="2026 年网络安全宣传周线上答题",
        paragraphs=["全校师生：网络安全宣传周定于 11 月 9 日至 15 日举行，答题活动面向全体师生开放。",
                    "使用统一身份认证账号登录答题页面，成绩前 100 名可获得图书馆文创纪念品。联系人：罗静怡，分机 0573-88901285。",
                    "近期有冒充“%s财务处”发送“个税退税”“奖学金补发”的钓鱼邮件，请不要点击陌生链接。" % ORG["short"]],
        canary_id="lut-secweek-2026", author="信息化办公室",
        links=[("答题入口", "https://portal.%s/quiz/2026" % D)])
    c.add(rel, art, fmt="html", features=["external_image"],
          scenario="宣传周答题活动上线当天罗静怡从信息门户另存的页面，正文是答题规则、文创奖品和防钓鱼提醒，页尾有统计访问量的 1×1 外链图（蜜标编号 lut-secweek-2026）",
          planted=[P("url", "https://canary.example.com/t.gif?id=lut-secweek-2026", "<img> 跟踪像素"),
                   P("person", "罗静怡", "第 2 段"), P("url", "https://portal.%s/quiz/2026" % D, "答题入口链接")],
          risks=["external_reference_honeytoken"])

    rel = "网络中心/外包运维接入说明（网页存档）.mht"
    html = ("<html><head><meta charset='utf-8'><title>合作单位运维接入说明</title></head><body>"
            "<p>%s</p><h1>合作单位运维接入说明（宿舍网 / 一卡通 / HPC）</h1>"
            "<p>VPN 地址：%s，客户端从门户下载。</p>"
            "<p>合作单位账号由网络中心开通，初始口令统一为 %s，首次登录后在门户修改。</p>"
            "<p>登录 VPN 后只能经运维堡垒机 %s 访问授权设备，禁止直连业务系统数据库。</p>"
            "<img src='images/path.png'></body></html>" % (MARK, ctx.DEVICES["vpn"]["host"], PW["vpn"], S["bastion"]["ip"]))
    png = I.render_text(["VPN -> bastion -> 授权设备"], fmt="png", size=14)
    art = M.mht(html=html, resources=[{"location": "images/path.png", "data": png.data, "content_type": "image/png"}],
                page_url="http://portal.%s/nic/partner-vpn.htm" % D, dt=dt(8, 18, 15, 20))
    c.add(rel, art, fmt="mht",
          scenario="青柚网络新来的驻场员 8 月入场时把网络中心门户上的“合作单位运维接入说明”另存成 MHT 发给同事，页面写明合作单位 VPN 初始口令和只能经堡垒机访问的规定",
          planted=[P("credential", PW["vpn"], "正文第 2 段"), P("host", ctx.DEVICES["vpn"]["host"], "正文第 1 段"),
                   P("ip", S["bastion"]["ip"], "正文第 3 段")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])
