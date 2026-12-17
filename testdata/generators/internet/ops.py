"""运维类文件：网络设备配置、运维连接配置、远程工具会话、密钥与证书、开发工具导出、注册表、口令库、
本地库、二进制备份与网页（芃屿科技）。

多数文件由工具包按真实格式生成，口令在文件里以各工具自己的方式保存（哈希、可逆编码、加密串），
埋设值取工具返回的 meta["credentials"][i]["stored"]，保证与文件内容逐字一致。
"""
from __future__ import annotations

import datetime as _dt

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
    PW, DV, N = ctx.PW, ctx.DEVICES, ctx.NET
    jump = ctx.SYS["bastion"]["ip"]
    mgmt_acl = [{"action": "permit", "protocol": "tcp", "src": jump + "/32", "dst": "any", "dst_port": 22,
                 "remark": "只允许堡垒机登录设备"},
                {"action": "permit", "protocol": "udp", "src": "10.81.50.0/24", "dst": "any", "dst_port": 161,
                 "remark": "监控区 SNMP 采集"},
                {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]

    # ---- Cisco：IDC 边界路由器
    rel = "网络设备/IDC边界/PY-BR-RT01_show-run.txt"
    br = DV["border"]
    art = O.write_cisco_ios(
        hostname=br["name"], domain="idc." + ctx.D,
        users=[{"name": "netops", "password": PW["net"], "type": 5},
               {"name": "zq_support", "password": "Zq#Idc2021", "type": 7}],
        enable_secret="Br#Enable2022", enable_secret_type=9,
        interfaces=[{"name": "GigabitEthernet0/0/0", "description": "TO-ZHANQIAO-BGP", "address": br["wan"] + "/28"},
                    {"name": "GigabitEthernet0/0/1", "description": "TO-PY-FW-IDC01", "address": br["ip"] + "/30"},
                    {"name": "GigabitEthernet0/0/2", "description": "HUILAN-PAY-LINE", "address": "198.51.100.65/30"}],
        acls=[{"name": "MGMT-IN", "rules": mgmt_acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "RO"}, {"community": PW["snmp_rw"], "access": "RW", "acl": "MGMT-IN"}],
        vty_password="Vty#Br2022", vty_acl="MGMT-IN",
        tacacs={"address": "10.81.10.15", "key": "Tac#Py-idc22"},
        ntp_servers=["10.81.10.15"], logging_hosts=[ctx.SYS["log"]["ip"]],
        banner="Pengyu IDC border router - authorized access only", dt=dt(10, 16, 1, 40), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:cisco"],
          scenario="SRE 网络工程师聂远在 10·15 故障次日凌晨备份的 IDC 边界路由器运行配置，含 type 5/7/9 口令、"
                   "TACACS 密钥、public 只读团体名和与拓扑图相同的读写团体名",
          planted=cred_plants(art) + [P("host", br["name"], "hostname"), P("ip", br["wan"], "Gi0/0/0 地址"),
                                      P("ip", "198.51.100.65", "汇岚专线接口"), P("ip", jump, "MGMT-IN ACL")],
          risks=["privileged_account_exposure", "default_or_weak_password", "plaintext_credential", "password_reuse"])

    # ---- 华为：核心交换机
    rel = "网络设备/核心/PY-CORE-SW01_current-configuration.cfg"
    core = DV["core"]
    art = O.write_huawei_vrp(
        sysname=core["name"],
        users=[{"name": "netadmin", "password": PW["net"], "store": "irreversible-cipher", "privilege": 15,
                "service_types": ["ssh"]},
               {"name": "zabbix_ro", "password": "Zbx#Core2025", "store": "cipher", "privilege": 1,
                "service_types": ["ssh"]}],
        super_password="Core#Sup2023",
        interfaces=[{"name": "Vlanif10", "description": "INFRA", "address": "10.81.10.1/24"},
                    {"name": "Vlanif20", "description": "SERVICE", "address": "10.81.20.1/24"},
                    {"name": "Vlanif40", "description": "STORAGE", "address": "10.81.40.1/24"},
                    {"name": "Vlanif60", "description": "K8S-NODE", "address": "10.81.60.1/24"},
                    {"name": "Vlanif70", "description": "BIGDATA", "address": "10.81.70.1/24"}],
        acls=[{"number": 3000, "rules": mgmt_acl}],
        snmp=[{"community": "Py-Core-ro25", "access": "read", "acl": 2000}],
        vty_acl=3000, ntp_servers=["10.81.10.15"], dt=dt(8, 25, 22, 10), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:huawei"],
          scenario="公开桶事件后聂远为复盘网络访问路径导出的核心交换机 display current-configuration，"
                   "本地账号与团体名都以 cipher 形式保存",
          planted=cred_plants(art) + [P("host", core["name"], "sysname"), P("ip", "10.81.60.1", "Vlanif60 地址"),
                                      P("ip", "10.81.50.0", "ACL 3000 source")],
          risks=["privileged_account_exposure"])

    # ---- H3C：办公网接入交换机（simple 明文）
    rel = "网络设备/办公网/PY-OA-SW03.cfg"
    sw = DV["office_sw"]
    art = O.write_h3c_comware(
        sysname=sw["name"],
        users=[{"name": "admin", "password": "admin"},
               {"name": "netops", "password": PW["net"], "store": "simple", "role": "network-admin",
                "service_types": ["ssh", "telnet"]}],
        super_password="H3c#Oa2022",
        interfaces=[{"name": "Vlan-interface100", "address": sw["ip"] + "/24"},
                    {"name": "Vlan-interface104", "address": "10.81.104.1/24"}],
        acls=[{"number": 3001, "rules": mgmt_acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "read"}],
        comware=7, rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:h3c"],
          scenario="行政部 IT 桂晨曦为排查客服区掉线从办公网接入交换机导出的配置，admin 还是出厂口令，"
                   "netops 以 simple 明文保存",
          planted=cred_plants(art) + [P("host", sw["name"], "sysname"), P("ip", sw["ip"], "Vlan100 地址"),
                                      P("ip", "10.81.104.1", "Vlan104 地址")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # ---- FortiGate：IDC 防火墙
    rel = "网络设备/IDC边界/PY-FW-IDC01_backup.conf"
    fw = DV["fw"]
    art = O.write_fortigate(
        hostname=fw["name"],
        admins=[{"name": "admin", "password": "FwIdc#Py2024", "trusthosts": [jump + "/32"]},
                {"name": "zhanqiao_noc", "password": "Zhanqiao@2024", "profile": "prof_admin",
                 "trusthosts": ["198.51.100.90/32"]}],
        interfaces=[{"name": "wan1", "address": fw["wan"] + "/28", "allowaccess": ["ping"], "role": "wan",
                     "description": "栈桥云 BGP 出口"},
                    {"name": "internal1", "address": fw["ip"] + "/24", "allowaccess": ["ping", "https", "ssh"],
                     "alias": "PY-IDC", "description": "IDC 内网"}],
        acls=[{"name": "IDC-OUT", "srcintf": "internal1", "dstintf": "wan1", "rules": mgmt_acl}],
        snmp=[{"community": "Py-Fw-ro2024", "hosts": ["10.81.50.20"]}],
        ipsec=[{"name": "TO-HUILAN", "interface": "wan1", "remote_gw": "198.51.100.66", "psk": "Hl#Ipsec-py2026"}],
        ldap=[{"name": "PY-LDAP", "server": ctx.SYS["sso"]["ip"], "dn": "dc=pengyu-tech,dc=example",
               "username": "uid=svc-ldap-bind,ou=system,dc=pengyu-tech,dc=example", "password": "Bind#Svc-ldap22"}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:fortigate"],
          scenario="10·15 支付回调超时排障时，聂远怀疑去汇岚的隧道在抖，从 PY-FW-IDC01 上整份 show 下来留底；"
                   "隧道 PSK 和对接 SSO 的绑定口令是可逆 ENC 串，远程管理员口令以 SH2 哈希保存",
          planted=cred_plants(art) + [P("host", fw["name"], "hostname"), P("ip", fw["wan"], "wan1 地址"),
                                      P("ip", "198.51.100.66", "IPsec remote-gw"), P("ip", ctx.SYS["sso"]["ip"], "LDAP 服务器")],
          risks=["privileged_account_exposure", "plaintext_credential", "password_hash_exposure"])


# ============================================================================ 运维连接
def _opsconn(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "客服部/远程桌面/KF-APP01工单服务器.rdp"
    art = O.write_rdp(full_address="10.81.20.42:3389", username="Administrator", domain="KF-APP01",
                      password="KfApp#Adm2024", gateway="rdgw." + D, description="客服工单系统应用服务器", rng=c.rng(rel))
    blob = stored(art, "password 51")
    c.add(rel, art, fmt="rdp", features=["non_utf8_encoding"],
          scenario="工单系统管理员卜子健桌面上保存了口令的 KF-APP01 远程桌面连接，经 RD 网关登录",
          planted=[P("password_hash", blob[:96], "password 51:b（DPAPI blob 开头）", "明文 KfApp#Adm2024"),
                   P("ip", "10.81.20.42", "full address"), P("account", "Administrator", "username"),
                   P("host", "rdgw." + D, "gatewayhostname")],
          risks=["privileged_account_exposure"])

    rel = "归档/外包交付/知微客服驻场VPN.ovpn"
    art = O.write_ovpn(remote=ctx.DEVICES["vpn"]["host"], port=1194, proto="udp",
                       auth_user_pass=("zw-vendor01", PW["vpn"]), rng=c.rng(rel),
                       comments=["芃屿科技 外包驻场 VPN（知微客服，仅可访问 10.81.104.0/24）",
                                 "账号由安全部开通，双十一后停用"])
    c.add(rel, art, fmt="ovpn",
          scenario="安全部发给知微客服驻场主管的 OpenVPN 配置，内联证书并以明文写入共用账号口令",
          planted=[P("credential", PW["vpn"], "<auth-user-pass> 内联", "外包 VPN 统一初始口令"),
                   P("account", "zw-vendor01", "<auth-user-pass>"),
                   P("host", ctx.DEVICES["vpn"]["host"], "remote"), P("private_key", BEGIN_OVPN, "<tls-auth>")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "SRE/wireguard/sre-home-wg0.conf"
    art = O.write_wireguard(
        interface={"address": "10.81.201.7/32", "dns": "10.81.10.15", "listen_port": 51820},
        peers=[{"name": "py-idc-wg", "endpoint": "203.0.113.22:51820", "allowed_ips": "10.81.0.0/16, 172.20.0.0/16",
                "preshared_key": True, "persistent_keepalive": 25}],
        comments=["SRE 居家值班直连 IDC（凌峰），不经过 SSL VPN"], rng=c.rng(rel))
    c.add(rel, art, fmt="wireguard",
          scenario="容器平台负责人凌峰自己搭的居家值班 WireGuard 隧道配置，绕过 SSL VPN 直连 IDC 和 Pod 网段",
          planted=[P("access_key", art.meta["keys"]["interface"]["private_key"], "[Interface] PrivateKey"),
                   P("ip", "203.0.113.22", "[Peer] Endpoint"), P("cidr", ctx.NET["container"], "AllowedIPs")],
          risks=["plaintext_credential"])

    rel = "SRE/ssh/ning.siyuan-laptop/config"
    art = O.write_ssh_config(
        hosts=[{"host": "jump", "hostname": S["bastion"]["host"], "user": "ning.siyuan", "port": 22,
                "identity_file": "~/.ssh/id_ed25519_py", "comment": "生产堡垒机"},
               {"host": "master-*", "hostname": "%h." + D, "user": "root", "proxy_jump": "jump",
                "comment": "K8s master"},
               {"host": "ucdb", "hostname": "10.81.40.11", "user": "dba", "proxy_jump": "jump",
                "local_forward": "13306 127.0.0.1:3306"},
               {"host": "es-hot", "hostname": S["log"]["ip"], "user": "elastic", "proxy_jump": "jump",
                "strict_host_key_checking": "no"}],
        global_options={"server_alive_interval": 30})
    c.add(rel, art, fmt="ssh_config",
          scenario="SRE 宁思远笔记本上的 SSH 客户端配置，经堡垒机跳转到 K8s master、用户中心主库和日志热节点",
          planted=[P("host", S["bastion"]["host"], "Host jump"), P("ip", "10.81.40.11", "Host ucdb"),
                   P("ip", S["log"]["ip"], "Host es-hot"), P("account", "ning.siyuan", "User"),
                   P("account", "root", "Host master-* User")],
          risks=["privileged_account_exposure"])

    rel = "风控与支付部/遗留结算系统/tnsnames.ora"
    art = O.write_tnsnames(
        entries=[{"alias": "SETTLEPRD", "host": "10.81.40.95", "port": 1521, "service_name": "settleprd"},
                 {"alias": "SETTLE_RAC", "hosts": [("10.81.40.96", 1521), ("10.81.40.97", 1521)],
                  "service_name": "settle", "load_balance": True, "failover": True},
                 {"alias": "SETTLE_2019", "host": "settle-old." + D, "port": 1521, "sid": "STL11G"}],
        comments=["遗留清结算系统 Oracle 连接（2019 年外包交付，资金结算连若曦对账时使用）"])
    c.add(rel, art, fmt="tnsnames",
          scenario="资金结算连若曦电脑上的 Oracle 客户端 tnsnames.ora，连接 2019 年外包交付、尚未下线的清结算库",
          planted=[P("ip", "10.81.40.95", "SETTLEPRD HOST"), P("ip", "10.81.40.96", "SETTLE_RAC HOST"),
                   P("host", "settle-old." + D, "SETTLE_2019 HOST"), P("business_system", "SETTLEPRD", "别名")],
          risks=[])

    rel = "数据部/BI报表服务器/odbc.ini"
    art = O.write_odbc_ini(dsns=[
        {"name": "PY_DW", "driver": "ClickHouse ODBC Driver (Unicode)", "description": "数仓 ads 层（BI 报表）",
         "server": S["dw"]["ip"], "port": 8123, "database": "ads", "uid": S["dw"]["admin"], "pwd": S["dw"]["pw"]},
        {"name": "PY_KEFU", "driver": "ODBC Driver 18 for SQL Server", "description": "客服工单库（满意度报表）",
         "server": "10.81.20.42", "port": 1433, "database": "KefuTicket", "uid": "bi_reader", "pwd": "BiRead#Kf2025"}],
        comments=["BI 报表服务器 bi01 的 ODBC 数据源（巫晴）"])
    c.add(rel, art, fmt="odbc_ini",
          scenario="BI 开发巫晴在报表服务器上配置的 ODBC 数据源，数仓共用分析账号和客服库只读账号口令明文保存",
          planted=[P("credential", S["dw"]["pw"], "[PY_DW] PWD", "数仓共用分析账号口令"),
                   P("account", S["dw"]["admin"], "[PY_DW] UID"), P("credential", "BiRead#Kf2025", "[PY_KEFU] PWD"),
                   P("ip", S["dw"]["ip"], "[PY_DW] Server")],
          risks=["plaintext_credential", "password_reuse"])


# ============================================================================ 远程工具会话
def _remote(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "SRE/Xshell/Sessions/ucenter-db01-root.xsh"
    art = O.write_xshell_session(host="10.81.40.11", username="root", password=PW["root"], port=22,
                                 description="用户中心主库 root（2019 批次统一口令）", version="7.0")
    c.add(rel, art, fmt="xsh", features=["non_utf8_encoding"],
          scenario="公开桶事件当晚骆诗雨为直连 ucenter-db01 拉 binlog 临时建的 Xshell 7 会话，勾了记住口令，"
                   "存下的是 2019 年那批虚机的 root 口令",
          planted=[P("password_hash", stored(art, "[CONNECTION:AUTHENTICATION]"), "Password", "明文 %s" % PW["root"]),
                   P("ip", "10.81.40.11", "Host"), P("account", "root", "UserName")],
          risks=["privileged_account_exposure"])

    rel = "SRE/SecureCRT/Sessions/k8s-master-1.ini"
    art = O.write_securecrt_session(host=ctx.K8S["masters"][0], username="root", password="K8sM#root2025",
                                    description="prod-ly1 master-1\n升级窗口：5 月 12 日", rng=c.rng(rel))
    c.add(rel, art, fmt="securecrt",
          scenario="容器平台负责人凌峰 SecureCRT 里保存口令的 K8s master-1 root 会话，5 月升级时创建",
          planted=[P("password_hash", stored(art, 'S:"Password V2"'), 'S:"Password V2"', "明文 K8sM#root2025"),
                   P("ip", ctx.K8S["masters"][0], "Hostname"), P("account", "root", "Username")],
          risks=["privileged_account_exposure"])

    rel = "SRE/MobaXterm/SRE生产会话.mxtsessions"
    sess = [{"name": "堡垒机", "type": "ssh", "host": S["bastion"]["ip"], "port": 22, "username": "sysadmin"},
            {"name": "KF-APP01", "type": "rdp", "host": "10.81.20.42", "port": 3389, "username": "Administrator"},
            {"name": "核心交换机", "type": "ssh", "host": ctx.DEVICES["core"]["ip"], "port": 22, "username": "netadmin"},
            {"name": "办公网交换机", "type": "telnet", "host": ctx.DEVICES["office_sw"]["ip"], "port": 23,
             "username": "netops"}]
    art = O.write_mobaxterm_sessions(sessions=sess, folder="芃屿-生产")
    c.add(rel, art, fmt="mobaxterm",
          scenario="网络工程师聂远导出的 MobaXterm 会话书签，覆盖堡垒机、客服服务器和两台交换机（办公网交换机仍用 Telnet）",
          planted=[P("ip", s["host"], "会话 %s" % s["name"]) for s in sess] +
                  [P("account", "sysadmin", "堡垒机 用户"), P("account", "netadmin", "核心交换机 用户")],
          risks=["privileged_account_exposure"])

    rel = "平台研发部/FinalShell/conn/rec-gpu-node07.json"
    art = O.write_finalshell_conn(name="rec-gpu-node07", host="10.81.60.87", username="root", password="Gpu#Rec-node07",
                                  description="推荐服务 GPU 推理节点（风扇告警那台）", dt=dt(8, 14, 16, 5), rng=c.rng(rel))
    c.add(rel, art, fmt="finalshell",
          scenario="推荐工程开发鲍逸飞 FinalShell 里保存的 GPU 推理节点 root 连接，8 月排查风扇告警时建",
          planted=[P("password_hash", stored(art, "password"), "password", "明文 Gpu#Rec-node07"),
                   P("ip", "10.81.60.87", "host"), P("account", "root", "user_name")],
          risks=["privileged_account_exposure"])

    rel = "SRE/Navicat/生产数据库连接（骆诗雨导出）.ncx"
    art = O.write_navicat_ncx(connections=[
        {"name": "ucenter-主库", "type": "mysql", "host": "10.81.40.11", "username": S["ucenter"]["admin"],
         "password": S["ucenter"]["pw"], "database": "ucenter",
         "ssh": {"host": S["bastion"]["ip"], "port": 22, "username": "sysadmin", "password": PW["bastion"]}},
        {"name": "paydb", "type": "mysql", "host": "10.81.40.21", "username": "pay_svc", "password": PW["pay_db"],
         "database": "paydb"},
        {"name": "risk_rule", "type": "mysql", "host": "10.81.40.51", "username": S["risk"]["admin"],
         "password": S["risk"]["pw"], "database": "risk_rule"}])
    # 绕开工具包写死的 SettingsSavePath 用户名（WIN_USER_DEFAULT=lcbnk）：导出人骆诗雨的域账号是 luo.shiyu
    art = art.__class__(data=art.data.replace(b"lcbnk", b"luo.shiyu"), texts=art.texts, ext=art.ext, meta=art.meta)
    c.add(rel, art, fmt="ncx",
          scenario="DBA 骆诗雨换电脑时从 Navicat 导出的生产库连接（SettingsSavePath 为她的域账号目录），"
                   "含用户中心、支付、风控三个库和经堡垒机的 SSH 隧道口令",
          planted=cred_plants(art) + [P("ip", "10.81.40.21", "paydb Host"), P("ip", "10.81.40.51", "risk_rule Host")],
          risks=["privileged_account_exposure"])


# ============================================================================ 密钥与证书
def _keys(c, ctx):
    D, ORG = ctx.D, ctx.ORG
    KEYR = ["plaintext_credential"]
    rel = "证书/ca/Pengyu-Internal-Root-CA.crt"
    r = c.rng(rel)
    ca_cn = "Pengyu Internal Root CA G2"
    ca_mail = "pki@" + D
    ca = crypto.ca_certificate(r, subject=crypto.make_name(ca_cn, o=ORG["en"], ou="Security", email=ca_mail),
                               not_before=_dt.datetime(2024, 5, 20), days=3650)
    cap = [P("certificate", ca_cn, "主题 CN"), P("email", ca_mail, "主题 emailAddress"),
           P("organization", ORG["en"], "主题 O"), P("domain", D, "主题 emailAddress 的域")]
    c.add(rel, ca, fmt="crt",
          scenario="安全部 2024 年自建的内部根 CA 证书（PEM，有效期 10 年），办公电脑与 K8s 节点都预置信任",
          planted=cap, risks=[])
    c.add("证书/ca/Pengyu-Internal-Root-CA.cer", crypto.convert_certificate(ca, encoding="der", ext="cer"), fmt="cer",
          scenario="同一根 CA 的 DER 版本，给客服坐席 Windows 电脑用 certutil 导入",
          planted=cap, risks=[])

    api_host = ctx.SYS["appgw"]["host"]
    r = c.rng("证书/api-gateway/api.pengyu-tech-fullchain.pem")
    srv = crypto.server_certificate(ca, r, cn=api_host, o=ORG["en"], san=[api_host, "api-staging." + D,
                                                                         ctx.DEVICES["slb"]["vip"]],
                                    not_before=_dt.datetime(2026, 3, 12), days=398)
    c.add("证书/api-gateway/api.pengyu-tech-fullchain.pem", crypto.cert_chain_pem(srv, ca), fmt="pem",
          scenario="App 网关对内 mTLS 用的证书链（服务器证书 2026-03 签发，有效期约 13 个月 + 内部根 CA），"
                   "HAProxy 与 APISIX 共用",
          planted=[P("domain", api_host, "服务器证书 CN"), P("certificate", ca_cn, "链中的根 CA")],
          risks=[])
    c.add("证书/api-gateway/api.pengyu-tech.key", srv.meta["key_artifact"], fmt="key_pem",
          scenario="凌峰用内部 CA 给 api 域名签 mTLS 证书时 openssl genrsa 出的私钥，没加 -aes256；HAProxy 和 APISIX "
                   "都要挂这张证书，就一直和链文件并排放着",
          planted=[P("private_key", BEGIN_RSA, "PEM 首行")], risks=KEYR)
    c.add(P12_PATH, crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password=P12_PW, cert_encryption="none", rng=r),
          fmt="p12", password=P12_PW, features=["password_required"],
          scenario="App 网关证书与私钥的 PKCS#12 打包，给 SLB 管理界面导入",
          planted=[P("domain", api_host, "明文 certBag 中的 CN")], risks=["password_reuse"])

    kefu_host = ctx.SYS["kefu"]["host"]
    r = c.rng(PFX_PATH)
    ksrv = crypto.server_certificate(ca, r, cn=kefu_host, o=ORG["en"], san=[kefu_host, "10.81.20.42"],
                                     not_before=_dt.datetime(2026, 10, 11), days=398)
    c.add("证书/kefu/kefu.pengyu-tech.der", crypto.convert_certificate(ksrv, encoding="der"), fmt="der",
          scenario="客服工单系统 HTTPS 证书（DER，10 月切 HTTPS 时签发），提交给知微客服做坐席电脑白名单",
          planted=[P("domain", kefu_host, "主题 CN")], risks=[])
    c.add(PFX_PATH, crypto.pkcs12(key=ksrv, cert=ksrv, ca_certs=[ca], password=PFX_PW, cert_encryption="leaf", rng=r,
                                  ext="pfx"),
          fmt="pfx", password=PFX_PW, features=["password_required"],
          scenario="卜子健 10 月把工单系统从 HTTP 切到 HTTPS 时在 IIS 管理器里导入的 PFX；导出时勾了“包括证书路径”，"
                   "所以内部根 CA 也被打了进去，而且这一部分没有加密",
          planted=[P("certificate", ca_cn, "明文 certBag 中的 CA CN"), P("domain", kefu_host, "加密 certBag 中的终端证书 CN")],
          risks=["password_reuse"])

    adm_host = "legacy-admin." + D
    r = c.rng(JKS_PATH)
    asrv = crypto.server_certificate(ca, r, cn=adm_host, o=ORG["en"], san=[adm_host],
                                     not_before=_dt.datetime(2019, 5, 16), days=730)
    c.add(JKS_PATH, crypto.jks_keystore(private=[("legacy-admin", asrv, [asrv, ca])], trusted=[("pengyu-root", ca)],
                                        password=JKS_PW, rng=r),
          fmt="jks", password=JKS_PW, features=["password_required"],
          scenario="优惠券运营老后台是 2019 年外包写的 Spring MVC 系统，keytool 生成密钥库时一路回车，"
                   "口令停在 changeit；证书是 2019 年 5 月签的两枚有效期证书（早已过期），平台研发部一直没排期迁移",
          planted=[P("domain", adm_host, "证书链 CN"), P("certificate", "legacy-admin", "私钥条目别名")],
          risks=["default_or_weak_password"])
    rel = "遗留系统/coupon-admin/tomcat/conf/server.xml"
    xml = ("Server", {"port": "8005", "shutdown": "SHUTDOWN"}, [
        ("Service", {"name": "Catalina"}, [
            ("Connector", {"port": "8080", "protocol": "HTTP/1.1", "redirectPort": "8443"}, None),
            ("Connector", {"port": "8443", "protocol": "org.apache.coyote.http11.Http11NioProtocol",
                           "SSLEnabled": "true", "scheme": "https", "secure": "true",
                           "keystoreFile": "conf/keystore.jks", "keystorePass": JKS_PW, "keyAlias": "legacy-admin"}, None),
            ("Engine", {"name": "Catalina", "defaultHost": adm_host}, [
                ("Host", {"name": adm_host, "appBase": "webapps"}, None)])])])
    c.add(rel, T.write_xml(xml, ext="xml"), fmt="xml",
          scenario="衡安复测渗透问题 H-02 时向平台研发部要的优惠券老后台 Tomcat 主配置原件：8080 未强制跳转，"
                   "8443 那一段的 keystorePass 属性直接是 changeit",
          planted=[P("credential", JKS_PW, "Connector keystorePass", "用于打开 " + JKS_PATH),
                   P("host", adm_host, "Engine defaultHost")],
          risks=["default_or_weak_password", "plaintext_credential"])

    # OpenSSH
    rel = "SRE/ssh/keys/id_ed25519_py"
    r = c.rng(rel)
    ed = crypto.gen_ed25519_key(r)
    cm = "ning.siyuan@jump." + D
    a = crypto.openssh_private_key(ed, comment=cm, rng=r)
    c.add(rel, a, fmt="key_openssh",
          scenario="SRE 宁思远登录堡垒机用的 ed25519 私钥，未设口令，跟 ssh_config 放在同一个备份目录",
          planted=[P("private_key", BEGIN_OSSH, "首行")], risks=KEYR)
    c.add("SRE/ssh/keys/id_ed25519_py.pub", a.meta["public_artifact"], fmt="ssh_pub",
          scenario="宁思远贴到堡垒机“个人公钥”页的 ed25519 公钥文件，注释 ning.siyuan@jump 让审计一眼对上了同目录的私钥",
          planted=[P("account", cm, "公钥注释")], risks=[])

    rel = "安全部/渗透测试/衡安交付/hengan-pt01.ppk"
    r = c.rng(rel)
    rs = crypto.gen_rsa_key(r, 2048)
    c.add(rel, crypto.putty_ppk(rs, comment="hengan-pt01@pentest-2026q3", rng=r), fmt="ppk",
          scenario="衡安信息测试人员第三季度渗透测试交还的 PuTTY 私钥，对应公钥仍留在一台跳板机的 authorized_keys 里",
          planted=[P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行")], risks=KEYR)

    rel = "SRE/ssh/known_hosts"
    r = c.rng(rel)
    hk1, hk2 = crypto.gen_ed25519_key(r), crypto.gen_ec_key(r)
    entries = [{"hosts": [ctx.SYS["bastion"]["host"], ctx.SYS["bastion"]["ip"]], "key": hk1},
               {"hosts": ["10.81.40.11"], "key": hk2},
               {"hosts": [ctx.SYS["log"]["host"]], "key": ed, "port": 2222}]
    a = crypto.known_hosts(entries, hashed=True, rng=r)
    hp = [P("host", h[0], "哈希主机字段第 %d 条" % (i + 1), "明文为 %s" % h[1]) for i, h in enumerate(a.meta["hosts"][:3])]
    c.add(rel, a, fmt="known_hosts",
          scenario="宁思远 MacBook 里的 ~/.ssh/known_hosts，主机名虽是 |1| 哈希，但只有三条，把 10.81.0.0/16 "
                   "和 *.pengyu-tech.example 常用名枚举一遍就能对出堡垒机、用户中心库和日志节点",
          planted=hp, risks=[])

    a = crypto.authorized_keys([
        {"key": ed, "comment": cm, "options": ['from="%s"' % ctx.SYS["bastion"]["ip"], "no-agent-forwarding"]},
        {"key": rs, "comment": "hengan-pt01@pentest-2026q3"}])
    c.add("SRE/ssh/jump-test01_authorized_keys", a, fmt="authorized_keys",
          scenario="测试跳板机 jump-test01 root 的 authorized_keys，渗透测试结束一个多月后衡安的公钥还没清理",
          planted=[P("account", cm, "第 1 条注释"), P("ip", ctx.SYS["bastion"]["ip"], "from= 选项"),
                   P("account", "hengan-pt01@pentest-2026q3", "第 2 条注释")],
          risks=["privileged_account_exposure"])


# ============================================================================ 开发工具导出
def _devtools(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    R = S["rec"]

    rel = "数据部/推荐模型/召回模型离线评估.ipynb"
    code1 = ("from pymilvus import connections, Collection\nimport clickhouse_connect\n\n"
             "connections.connect(host='10.81.30.18', port='19530', user='%s', password='%s')\n"
             "col = Collection('item_vec_v7')\n"
             "ch = clickhouse_connect.get_client(host='%s', username='%s', password='%s')\n"
             "clicks = ch.query_df(\"select user_id, item_id from dwd.click_log where dt='2026-07-20' limit 200000\")\n"
             "clicks.shape" % (R["admin"], R["pw"], S["dw"]["ip"], S["dw"]["admin"], S["dw"]["pw"]))
    art = O.write_ipynb(cells=[
        {"type": "markdown", "source": "# item_vec_v7 召回离线评估（Recall@50）\n分析人：荀立 2026-07-21"},
        {"type": "code", "source": code1, "execution_count": 1, "outputs": [{"output_type": "execute_result",
                                                                             "text": "(200000, 2)"}]},
        {"type": "code", "source": "recall_at_50 = evaluate(col, clicks, k=50)\nrecall_at_50", "execution_count": 2,
         "outputs": [{"output_type": "execute_result", "text": "0.3127"}]}])
    # 绕开工具包写死的 notebook metadata 键 "lcbnk"（残留字样）：改成中性的 py_notebook_meta 键
    import json as _json
    nb = _json.loads(art.data)
    md = nb["metadata"]
    md["py_notebook_meta"] = md.pop("lcbnk")
    art = art.__class__(data=_json.dumps(nb, indent=1, sort_keys=True, ensure_ascii=False).encode() + b"\n",
                        texts=art.texts, ext=art.ext, meta=art.meta)
    c.add(rel, art, fmt="ipynb",
          scenario="算法工程师荀立 7 月做召回模型离线评估的 Jupyter 笔记本，连接 Milvus 与数仓的口令都在第一个单元格",
          planted=[P("credential", R["pw"], "第 1 个代码单元 Milvus password"),
                   P("credential", S["dw"]["pw"], "第 1 个代码单元 ClickHouse password"),
                   P("ip", "10.81.30.18", "connections.connect host"), P("person", "荀立", "标题单元")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "平台研发部/ops-admin/调试/运营后台登录抓包（2026-10-16）.har"
    base = "https://ops.%s" % D
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJsaWFuLnJ1b3hpIiwicm9sZSI6ImZpbmFuY2UifQ.Vh3pQ9xLk2mT7rB0aN5cYw"
    ua = {"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) "
                        "Chrome/128.0.6613.119 Safari/537.36"}
    art = O.write_har(entries=[
        {"method": "POST", "url": base + "/api/auth/login", "request_headers": dict(ua, **{"Content-Type": "application/json"}),
         "request_body": '{"username":"lian.ruoxi","password":"Lrx#Fin1016"}', "status": 200, "time": 214.3,
         "response_headers": {"Set-Cookie": "PYOPS=5e2a9c71b8d04f13; Path=/; HttpOnly",
                              "Content-Type": "application/json"},
         "response_body": '{"code":0,"token":"%s"}' % tok, "server_ip": "10.81.20.61"},
        {"method": "GET", "url": base + "/api/admin/refund/list?batch=20261015-dup&page=1&size=50",
         "request_headers": dict(ua, **{"Authorization": "Bearer " + tok, "Accept": "application/json"}),
         "status": 200, "time": 163.8,
         "response_headers": {"Content-Type": "application/json"},
         "response_body": '{"code":0,"total":412,"page":1,"items":50}', "server_ip": "10.81.20.61"},
        {"method": "GET", "url": base + "/api/admin/refund/list?batch=20261015-dup&page=2&size=50",
         "request_headers": dict(ua, **{"Authorization": "Bearer " + tok, "Accept": "application/json"}),
         "status": 200, "time": 148.2,
         "response_headers": {"Content-Type": "application/json"},
         "response_body": '{"code":0,"total":412,"page":2,"items":50}', "server_ip": "10.81.20.61"},
        {"method": "GET", "url": base + "/api/admin/refund/RF2026101505074",
         "request_headers": dict(ua, **{"Authorization": "Bearer " + tok, "Accept": "application/json"}),
         "status": 200, "time": 96.1,
         "response_headers": {"Content-Type": "application/json"},
         "response_body": '{"code":0,"refund":{"id":"RF2026101505074","order":"PO26101511223344","status":"REFUNDED",'
                          '"amount":129.00}}', "server_ip": "10.81.20.61"},
        {"method": "GET", "url": base + "/api/admin/sso/whoami",
         "request_headers": dict(ua, **{"Authorization": "Bearer " + tok, "Accept": "application/json"}),
         "status": 401, "time": 3021.5,
         "response_headers": {"Content-Type": "application/json"},
         "response_body": '{"code":40101,"msg":"SSO token expired, retry login"}', "server_ip": "10.81.20.61"},
        {"method": "POST", "url": base + "/api/auth/refresh",
         "request_headers": dict(ua, **{"Content-Type": "application/json"}),
         "request_body": '{"refresh_token":"pyrt_7c1d94a2b8e64f05a3","username":"lian.ruoxi"}', "status": 200,
         "time": 187.4,
         "response_headers": {"Content-Type": "application/json"},
         "response_body": '{"code":0,"token":"%s","expires_in":7200}' % tok, "server_ip": "10.81.20.61"},
        {"method": "POST", "url": base + "/api/admin/refund/batch-approve",
         "request_headers": dict(ua, **{"Authorization": "Bearer " + tok, "Content-Type": "application/json"}),
         "request_body": '{"batch":"20261015-dup","ids":["RF2026101505074"],"approve":true,"reason":"10·15 重复扣款"}',
         "status": 200, "time": 412.7,
         "response_headers": {"Content-Type": "application/json"},
         "response_body": '{"code":0,"approved":1}', "server_ip": "10.81.20.61"},
        {"method": "GET", "url": base + "/api/admin/export/refund?batch=20261015-dup&format=csv",
         "request_headers": dict(ua, **{"Authorization": "Bearer " + tok, "Accept": "text/csv"}),
         "status": 200, "time": 1855.9,
         "response_headers": {"Content-Type": "text/csv; charset=utf-8",
                              "Content-Disposition": "attachment; filename=refund-20261015-dup.csv"},
         "response_body": "refund_id,order_id,status,amount\r\nRF2026101505074,PO26101511223344,REFUNDED,129.00",
         "server_ip": "10.81.20.61"}],
        page_title="芃屿运营后台", dt=dt(10, 16, 11, 3))
    c.add(rel, art, fmt="har",
          scenario="前端邝浩然 10 月 16 日排查运营后台 SSO 偶发 401 时让资金结算连若曦导出的浏览器 HAR，"
                   "请求体里有她的登录口令和返回令牌",
          planted=[P("credential", "Lrx#Fin1016", "login 请求体"), P("account", "lian.ruoxi", "login 请求体"),
                   P("credential", tok, "响应 token / Authorization 头"), P("url", base + "/api/auth/login", "请求 URL"),
                   P("ip", "10.81.20.61", "serverIPAddress")],
          risks=["plaintext_credential"])

    rel = "平台研发部/pyconf/调试/pyconf管理接口.postman_collection.json"
    api = "https://" + S["conf"]["host"]
    art = O.write_postman_collection(
        name="pyconf 管理接口", description="配置中心管理接口，迁移批次二联调用（生产）",
        auth={"type": "bearer", "token": "pyconf-ak-2026-6e19a4c7b8f2"},
        variables={"base": api, "admin_user": S["conf"]["admin"], "admin_pass": PW["conf"]},
        requests=[{"name": "管理员登录", "method": "POST", "url": "{{base}}/api/v1/login",
                   "headers": {"Content-Type": "application/json"},
                   "body": '{"username":"{{admin_user}}","password":"{{admin_pass}}"}'},
                  {"name": "配置项", "items": [
                      {"name": "查询 order-service", "method": "GET", "url": "{{base}}/api/v1/ns/prod/apps/order-service"},
                      {"name": "发布灰度开关", "method": "POST", "url": "{{base}}/api/v1/ns/prod/release",
                       "body": '{"key":"gray.app68.checkout_v2","value":"20%"}'}]}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="postman",
          scenario="架构师谭一鸣配置中心迁移联调用的 Postman 集合，集合变量保存了 pyconf 生产管理员口令，"
                   "认证用的是新跨应用令牌",
          planted=[P("credential", PW["conf"], "变量 admin_pass", "pyconf conf_admin 口令"),
                   P("account", S["conf"]["admin"], "变量 admin_user"),
                   P("credential", "pyconf-ak-2026-6e19a4c7b8f2", "集合 auth bearer", "pyconf 跨应用只读令牌"),
                   P("url", api, "变量 base")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"])

    rel = "平台研发部/risk-engine/docs/openapi.yaml"
    art = O.write_openapi(
        title="风控引擎 API", version="3.1.0", servers=["https://" + S["risk"]["host"], "http://10.81.30.25:8080"],
        description="下单 / 登录 / 提现风控决策接口。联系人：阮清扬 ruan.qingyang@" + D,
        security_schemes={"apikey": {"type": "apiKey", "in": "header", "name": "X-Risk-Key"}}, global_security=["apikey"],
        endpoints=[{"path": "/v1/check", "method": "post", "summary": "下单风控",
                    "request_example": {"user_id": 3100007919, "amount": 899.0, "device": "a1b2c3",
                                        "api_key": "rk-live-91fe3c07ab"}},
                   {"path": "/v1/rules/reload", "method": "post", "summary": "重新加载规则",
                    "request_example": {"operator": S["risk"]["admin"], "password": S["risk"]["pw"]}},
                   {"path": "/v1/blacklist", "method": "get", "summary": "查询黑名单"}], fmt="yaml")
    c.add(rel, art, fmt="openapi",
          scenario="风控策略阮清扬维护的风控引擎 OpenAPI 文档，示例请求里直接用了生产 API Key 和规则运维账号口令",
          planted=[P("credential", "rk-live-91fe3c07ab", "/v1/check 示例 api_key"),
                   P("credential", S["risk"]["pw"], "/v1/rules/reload 示例 password", "风控引擎 risk_ops 口令"),
                   P("email", "ruan.qingyang@" + D, "info.description"), P("ip", "10.81.30.25", "servers")],
          risks=["plaintext_credential", "password_reuse"])

    tc_id, tc_key = ids.tencent_keys(c.rng("平台研发部/crash-archive/terraform.tfvars"))
    rel = "平台研发部/crash-archive/main.tf"
    B, E = O.HclBlock, O.HclExpr
    blocks = [
        B("provider", "tencentcloud", body={"secret_id": E("var.secret_id"), "secret_key": E("var.secret_key"),
                                            "region": "ap-shanghai"}),
        B("resource", "tencentcloud_cos_bucket", "crash", body={"bucket": "py-app-crash-1300000001", "acl": "private"}),
        B("resource", "tencentcloud_postgresql_instance", "crash_meta",
          body={"name": "py-crash-meta", "engine_version": "15", "root_user": "crash_admin",
                "root_password": "Crash#Pg-2026", "memory": 4, "storage": 100}),
        B("resource", "tencentcloud_security_group_rule", "office",
          body={"type": "ingress", "cidr_ip": "203.0.113.16/28", "ip_protocol": "tcp", "port_range": "5432"}),
    ]
    art = O.write_terraform(blocks=blocks, comments=["屿集 App 崩溃日志归档（腾讯云 COS + PostgreSQL）",
                                                     "维护：Android 苗苗 / SRE 鄢家豪"])
    c.add(rel, art, fmt="tf",
          scenario="移动端崩溃日志归档的 Terraform 主文件（腾讯云），PostgreSQL 实例 root 口令直接写在资源块里",
          planted=[P("credential", "Crash#Pg-2026", "tencentcloud_postgresql_instance.root_password"),
                   P("account", "crash_admin", "root_user"), P("cidr", "203.0.113.16/28", "security_group_rule.cidr_ip")],
          risks=["plaintext_credential"])

    rel = "平台研发部/crash-archive/terraform.tfvars"
    art = O.write_tfvars({"secret_id": tc_id, "secret_key": tc_key, "region": "ap-shanghai"},
                         comments=["本地 apply 用（苗苗），已加入 .gitignore 但还是被提交过一次"])
    c.add(rel, art, fmt="tfvars",
          scenario="同一目录下的 terraform.tfvars，保存腾讯云 SecretId / SecretKey，曾被误提交到代码库",
          planted=[P("access_key", tc_id, "secret_id"), P("access_key", tc_key, "secret_key")],
          risks=["plaintext_credential"])

    rel = "平台研发部/crash-archive/terraform.tfstate"
    art = O.write_tfstate(resources=[
        {"type": "tencentcloud_postgresql_instance", "name": "crash_meta", "provider": "tencentcloud",
         "attributes": {"id": "postgres-py7c2k9m", "private_access_ip": "172.31.8.14", "root_user": "crash_admin",
                        "root_password": "Crash#Pg-2026"}, "sensitive": ["root_password"]},
        {"type": "tencentcloud_cos_bucket", "name": "crash", "provider": "tencentcloud",
         "attributes": {"bucket": "py-app-crash-1300000001",
                        "cos_bucket_url": "py-app-crash-1300000001.cos.ap-shanghai.example.com"}}],
        outputs={"crash_bucket": "py-app-crash-1300000001.cos.ap-shanghai.example.com"}, serial=12, rng=c.rng(rel))
    c.add(rel, art, fmt="tfstate",
          scenario="苗苗本地跑完崩溃归档的 Terraform 后没配远端 backend，state 跟着代码目录进了 Git，"
                   "PostgreSQL 实例的 root_password 在 attributes 里一字不差",
          planted=[P("credential", "Crash#Pg-2026", "postgresql_instance.attributes.root_password"),
                   P("host", "py-app-crash-1300000001.cos.ap-shanghai.example.com", "cos_bucket_url")],
          risks=["plaintext_credential", "password_reuse"])


# ============================================================================ 注册表、口令库、本地库、二进制、网页
def _misc(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG

    rel = "客服部/坐席工具/KF-PC自动登录域账号.reg"
    art = O.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", "kf-shared"),
                    ("DefaultPassword", "REG_SZ", "KfShared@2026"), ("DefaultDomainName", "REG_SZ", ORG["ad_domain"])]},
        {"path": r"HKEY_CURRENT_USER\Software\Pengyu\SoftPhone",
         "values": [("Server", "REG_SZ", "10.81.104.10"), ("AutoLogin", "REG_DWORD", 1)]}])
    c.add(rel, art, fmt="reg", features=["non_utf8_encoding"],
          scenario="IT 桌面支持桂晨曦给客服区公共电脑做的注册表导入文件，开机自动登录域里的坐席共享账号",
          planted=[P("credential", "KfShared@2026", "Winlogon DefaultPassword", "坐席共享域账号口令"),
                   P("account", "kf-shared", "DefaultUserName"), P("ip", "10.81.104.10", "SoftPhone Server")],
          risks=["plaintext_credential"])

    rel = KDBX_PATH
    entries = [
        {"group": "基础设施", "title": "堡垒机 sysadmin", "username": "sysadmin", "password": PW["bastion"],
         "url": "https://" + S["bastion"]["host"]},
        {"group": "基础设施", "title": "AD 域管理员", "username": "PENGYU\\Administrator", "password": PW["ad"],
         "url": "ldap://" + ctx.ORG["ad_fqdn"]},
        {"group": "中间件", "title": "Jenkins 管理员", "username": S["ci"]["admin"], "password": PW["jenkins"],
         "url": "https://" + S["ci"]["host"]},
        {"group": "中间件", "title": "MinIO 根账号", "username": "minio-root", "password": PW["minio"]},
        {"group": "网络", "title": "设备本地账号 netops", "username": "netops", "password": PW["net"],
         "notes": "全部网络设备相同，大促后统一改"},
        {"group": "云", "title": "AWS 海外日志账号", "username": "py-cdn-logs",
         "protected": {"SecretKey": "py-aws-console-Ld9#2026"}},
    ]
    art = K.kdbx(password=KDBX_PW, entries=entries, rng=c.rng(rel), dt=dt(9, 30, 18), database_name="SRE 生产口令库")
    c.add(rel, art, fmt="kdbx", password=KDBX_PW, features=["password_required"],
          scenario="SRE 共享盘上的 KeePass 口令库，9 月底台账复核后由卢景行建立，集中保存堡垒机、域管理员、Jenkins、"
                   "MinIO 和网络设备口令",
          planted=[P("credential", PW["bastion"], "基础设施/堡垒机 sysadmin"),
                   P("credential", PW["ad"], "基础设施/AD 域管理员"), P("account", "PENGYU\\Administrator", "AD 域管理员 用户名"),
                   P("credential", PW["jenkins"], "中间件/Jenkins 管理员"), P("credential", PW["minio"], "中间件/MinIO 根账号"),
                   P("credential", PW["net"], "网络/设备本地账号 netops")],
          risks=["privileged_account_exposure", "password_reuse"])

    rel = "平台研发部/yuji-android/测试机导出/yuji_local_cache.db"
    r = c.rng(rel)
    users = []
    for i in range(12):
        users.append([i + 1, "U%010d" % (3100000000 + i * 7919), ids.person_name(r), ids.mobile(r),
                      "pyat_%016x" % r.getrandbits(64)])
    addrs = [[i + 1, users[i % 12][1], "临屿市%s区%s路 %d 号" % (["屿湖", "未来", "云栖"][i % 3], ["望江", "文一", "丰潭"][i % 3],
                                                           10 + i * 7), "2026-09-%02d" % (1 + i)] for i in range(36)]
    db = sqlitefmt.make_sqlite(tables={
        "account": {"columns": [("id", "INTEGER PRIMARY KEY"), ("user_id", "TEXT"), ("nickname", "TEXT"),
                                ("mobile", "TEXT"), ("access_token", "TEXT")], "rows": users},
        "address": {"columns": [("id", "INTEGER PRIMARY KEY"), ("user_id", "TEXT"), ("detail", "TEXT"),
                                ("updated", "TEXT")], "rows": addrs},
        "kv": {"columns": [("k", "TEXT"), ("v", "TEXT")],
               "rows": [["api_base", "https://%s/api/v3" % S["appgw"]["host"]], ["gray", "app68"], ["marker", MARK]]}})
    c.add(rel, db, fmt="sqlite",
          scenario="测试开发莘雅从一台共用测试机上导出的屿集 App 本地 SQLite 缓存，里面混着 12 个真实用户登录过的令牌、"
                   "手机号和收货地址",
          planted=[P("person", u[2], "account 表") for u in users[:6]] +
                  [P("phone", u[3], "account 表 mobile") for u in users[:6]] +
                  [P("credential", users[0][4], "account 表 access_token（第 1 行）")],
          risks=["bulk_pii_exposure", "plaintext_credential"])

    rel = "风控与支付部/加密机/hsm-01_config_backup.bin"
    r = c.rng(rel)
    art = T.binary_blob(["hsm-01", "hsm_admin", "Hsm#Pay-2024ko", "10.81.40.120", "KEK-SLOT=3",
                         "KEY-CEREMONY=2026-01-15", "OPERATOR=che.yutong", "pay-gateway-mtls"], rng=r, size=8192)
    c.add(rel, art, fmt="binary",
          scenario="支付网关加密机管理软件导出的二进制配置备份，管理员口令以字符串形式留在文件里",
          planted=[P("credential", "Hsm#Pay-2024ko", "字符串区", "加密机 hsm_admin 口令"), P("account", "hsm_admin", "字符串区"),
                   P("ip", "10.81.40.120", "字符串区")],
          risks=["plaintext_credential", "privileged_account_exposure"])

    rel = "SRE/作战室/双十一值守须知（内网门户存档）.html"
    art = M.html_page(
        title="2026 双十一技术值守须知",
        paragraphs=["11 月 10 日 20:00 至 11 月 12 日 02:00 进入值守，作战室在屿集大厦 17 层，值守人员请提前 30 分钟签到。",
                    "值守期间所有生产变更须在作战室群内报备，回滚按《大促期间紧急回滚操作指引》执行。SRE 联系人卢景行，"
                    "分机 0573-8806299。",
                    "近期有冒充“%s IT 支持”索要 VPN 口令的电话，任何人不会在电话里要你的口令。" % ORG["short"]],
        canary_id="py-d11-oncall-2026", author="SRE 运维部",
        links=[("回滚指引", "https://wiki.%s/sre/release/rollback-policy" % D)])
    c.add(rel, art, fmt="html", features=["external_image"],
          scenario="SRE 运维部发布在内网门户的双十一值守须知页面存档，页面里嵌有外链跟踪像素（蜜标）",
          planted=[P("url", "https://canary.example.com/t.gif?id=py-d11-oncall-2026", "<img> 跟踪像素"),
                   P("person", "卢景行", "第 2 段"), P("url", "https://wiki.%s/sre/release/rollback-policy" % D, "回滚指引链接")],
          risks=["external_reference_honeytoken"])

    rel = "安全部/wiki存档/生产访问申请流程（wiki另存）.mht"
    html = ("<html><head><meta charset='utf-8'><title>生产访问申请流程</title></head><body>"
            "<p>%s</p><h1>生产访问申请流程</h1>"
            "<p>所有生产访问经堡垒机 %s，账号与 SSO 一致。</p>"
            "<p>外包与驻场人员先连 VPN %s，初始口令统一为 %s，首次登录后修改。</p>"
            "<p>数据库临时访问须在 OA 提交审批，由 DBA 开通临时账号，有效期不超过 72 小时。</p>"
            "<img src='images/flow.png'></body></html>" % (MARK, S["bastion"]["host"], ctx.DEVICES["vpn"]["host"], PW["vpn"]))
    png = I.render_text(["VPN -> 堡垒机 -> 生产（审批后）"], fmt="png", size=14)
    art = M.mht(html=html, resources=[{"location": "images/flow.png", "data": png.data, "content_type": "image/png"}],
                page_url="https://wiki.%s/sec/prod-access" % D, dt=dt(9, 3, 10, 20))
    c.add(rel, art, fmt="mht",
          scenario="知微客服驻场主管用 IE 另存的芃屿 wiki 页面，生产访问流程说明里写了外包 VPN 统一初始口令",
          planted=[P("credential", PW["vpn"], "正文第 2 段", "外包 VPN 统一初始口令"),
                   P("host", S["bastion"]["host"], "正文第 1 段"), P("host", ctx.DEVICES["vpn"]["host"], "正文第 2 段")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])
