"""运维类文件：网络设备配置、运维连接配置、远程工具会话、密钥与证书、开发工具导出、注册表、口令库、本地库、网页。

口令在文件里以各工具自己的方式保存（哈希、可逆编码、加密串），埋设值取工具返回的
meta["credentials"][i]["stored"]，保证与文件内容逐字一致。
"""
from __future__ import annotations

import datetime as _dt

from fmtkit import crypto, ids, kdbx as K, mail as M, sqlitefmt
from fmtkit import images as I
from fmtkit import opsfmt as O
from fmtkit import textfmt as T

from . import refs
from ._util import MARK, P, cred_plants, dt, stored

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


# ============================================================================================ 网络设备
def _netdev(c, ctx):
    S, PW, DV = ctx.SYS, ctx.PW, ctx.DEVICES
    bastion = S["bastion"]["ip"]
    acl = [{"action": "permit", "protocol": "tcp", "src": "%s/32" % bastion, "dst": "any", "dst_port": 22,
            "remark": "只允许堡垒机 SSH"},
           {"action": "permit", "protocol": "udp", "src": "10.71.10.41/32", "dst": "any", "dst_port": 161,
            "remark": "日志审计采集"},
           {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]

    # ---- H3C 风格：办公网核心交换机
    rel = "网络设备/办公网核心/HJ-CORE-SW01_current-config.cfg"
    core = DV["core"]
    art = O.write_h3c_comware(
        sysname=core["name"],
        users=[{"name": "hjnet", "password": PW["net"], "store": "hash", "role": "network-admin",
                "service_types": ["ssh", "terminal"]},
               {"name": "audit", "password": "Audit#Core71", "store": "simple", "role": "network-operator",
                "service_types": ["ssh"]}],
        super_password="CoreSup#Hj2021",
        interfaces=[{"name": "Vlan-interface10", "address": "10.71.10.1/24"},
                    {"name": "Vlan-interface20", "address": "10.71.20.1/24"},
                    {"name": "Vlan-interface50", "address": "10.71.50.1/24"},
                    {"name": "Vlan-interface100", "address": "10.71.100.1/24"}],
        acls=[{"number": 3000, "rules": acl}],
        snmp=[{"community": PW["snmp_ro"], "access": "read"}, {"community": PW["snmp_rw"], "access": "write"}],
        comware=7, rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:h3c"],
          scenario="信息管理部甘立群 8 月为基地拓扑更新导出的办公网核心交换机配置，SNMP 读写团体名和本地账号都在里面",
          planted=cred_plants(art) + [P("host", core["name"], "sysname"), P("ip", "10.71.50.1", "Vlan50 地址"),
                                      P("ip", bastion, "ACL 3000")],
          risks=["privileged_account_exposure", "plaintext_credential"])

    # ---- 华为风格：车间汇聚 / 数采区交换机
    rel = "网络设备/车间汇聚/HJ-PLANT-AGG01_display-current.cfg"
    agg = DV["agg"]
    art = O.write_huawei_vrp(
        sysname=agg["name"],
        users=[{"name": "hjnet", "password": PW["net"], "store": "irreversible-cipher", "privilege": 15,
                "service_types": ["ssh", "terminal"]},
               {"name": "jt_maint", "password": "Jt#Agg2022", "store": "cipher", "privilege": 3,
                "service_types": ["ssh"]}],
        super_password="AggSup#Hj22",
        interfaces=[{"name": "Vlanif30", "description": "IIOT-ZONE", "address": "10.71.30.1/24"},
                    {"name": "Vlanif160", "description": "WORKSHOP-WIFI", "address": "10.71.160.1/24"},
                    {"name": "Vlanif254", "description": "TO-ICSFW", "address": "10.71.30.253/30"}],
        acls=[{"number": 3001, "rules": acl}],
        snmp=[{"community": PW["snmp_rw"], "access": "write", "acl": 2000}],
        vty_acl=3001, ntp_servers=["10.71.10.10"], dt=dt(6, 15, 19, 30), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:huawei"],
          scenario="工控安全专项检查期间导出的车间汇聚交换机 display current-configuration，集成商维护账号仍在",
          planted=cred_plants(art) + [P("host", agg["name"], "sysname"), P("ip", "10.71.30.253", "Vlanif254 地址"),
                                      P("ip", "10.71.160.1", "Vlanif160 车间无线"), P("account", "jt_maint", "local-user")],
          risks=["privileged_account_exposure"])

    # ---- Cisco 风格：产线环网主交换机
    rel = "网络设备/产线环网/HJ-LINE-SW01_running-config.txt"
    ls = DV["line_sw"]
    art = O.write_cisco_ios(
        hostname=ls["name"], domain="ot.hengjun-equip.example",
        users=[{"name": "admin", "password": PW["net"], "type": 7},
               {"name": "jtadmin", "password": "Jt@Line2020", "type": 5}],
        enable_secret="LineEn#2020", enable_secret_type=5,
        interfaces=[{"name": "Vlan1", "description": "LINE-MGMT", "address": ls["ip"] + "/27"},
                    {"name": "Vlan32", "description": "L1-PLC-HMI", "address": "192.168.71.62/27"},
                    {"name": "Vlan64", "description": "L2-PLC-HMI", "address": "192.168.71.94/27"}],
        acls=[{"name": "VTY-OT", "rules": [{"action": "permit", "protocol": "tcp", "src": "192.168.71.224/27",
                                             "dst": "any", "dst_port": 22, "remark": "工控运维区"},
                                            {"action": "deny", "protocol": "ip", "src": "any", "dst": "any",
                                             "log": True}]}],
        snmp=[{"community": PW["snmp_ro"], "access": "RO"}, {"community": PW["snmp_rw"], "access": "RW"}],
        vty_password="Vty#Line71", vty_acl="VTY-OT",
        ntp_servers=["192.168.71.20"], logging_hosts=["192.168.71.254"],
        banner="HENGJUN LINE RING - AUTHORIZED ACCESS ONLY", dt=dt(9, 21, 22, 40), rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:cisco"],
          scenario="璟拓自动化在 L2 线切换结束后交回的产线环网主交换机运行配置，admin 用 type 7 可逆口令，SNMP 读写团体名明文",
          planted=cred_plants(art) + [P("host", ls["name"], "hostname"), P("ip", ls["ip"], "Vlan1 地址"),
                                      P("ip", "192.168.71.224", "VTY ACL 源网段")],
          risks=["privileged_account_exposure", "default_or_weak_password", "plaintext_credential", "password_reuse"])

    # ---- FortiGate 风格：互联网边界
    rel = "网络设备/互联网边界/HJ-FW-EDGE01_full-config.conf"
    fw = DV["fw_edge"]
    art = O.write_fortigate(
        hostname=fw["name"],
        admins=[{"name": "admin", "password": "FwHj#Edge2024", "trusthosts": ["%s/32" % bastion]},
                {"name": "sf_support", "password": "Shuofang@2025", "profile": "prof_admin",
                 "trusthosts": ["10.71.200.0/24"]}],
        interfaces=[{"name": "wan1", "address": fw["wan"] + "/28", "allowaccess": ["ping"], "role": "wan",
                     "description": "互联网出口"},
                    {"name": "dmz", "address": "10.71.50.254/24", "allowaccess": ["ping"], "alias": "SRM-DMZ",
                     "description": "SRM 供应商门户"},
                    {"name": "internal", "address": fw["ip"] + "/24", "allowaccess": ["ping", "https", "ssh"],
                     "alias": "HJ-LAN", "description": "办公网"}],
        acls=[{"name": "LAN-OUT", "srcintf": "internal", "dstintf": "wan1", "rules": acl}],
        snmp=[{"community": "Hj-FW-ro2024", "hosts": ["10.71.10.41"]}],
        ipsec=[{"name": "TO-DAIHENG", "interface": "wan1", "remote_gw": "198.51.100.58", "psk": "Dh#Ipsec2025"}],
        ldap=[{"name": "HENGJUN-AD", "server": S["ad"]["ip"], "dn": "dc=corp,dc=hengjun-equip,dc=example",
               "username": "CN=svc_fwldap,OU=Service,DC=corp,DC=hengjun-equip,DC=example", "password": "FwLdap#Hj24"}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="netdev", tags=["vendor:fortigate"],
          scenario="6 月 PLM 外发中心上线前，甘立群为给岱衡精密开图纸交换专线改了边界防火墙策略，改前导出的全量备份里有专线的 IPsec 预共享密钥和 AD 认证用的 LDAP 绑定口令",
          planted=cred_plants(art) + [P("host", fw["name"], "hostname"), P("ip", fw["wan"], "wan1 地址"),
                                      P("ip", "198.51.100.58", "IPsec remote-gw"), P("ip", S["ad"]["ip"], "LDAP 服务器"),
                                      P("organization", "DAIHENG", "IPsec 隧道名")],
          risks=["privileged_account_exposure", "plaintext_credential"])


# ============================================================================================ 运维连接
def _opsconn(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "设备动力部/远程桌面/LineView产线总览（RemoteApp）.rdp"
    art = O.write_rdp(full_address="%s:3389" % S["scada"]["ip"], username=S["scada"]["admin"], domain="HJ-SCADA01",
                      password=S["scada"]["pw"], gateway="rdgw." + D, description="LineView 产线总览（RemoteApp）",
                      settings={"remoteapplicationmode": 1, "remoteapplicationprogram": "||LineView",
                                "remoteapplicationname": "LineView 产线总览", "redirectclipboard": 0,
                                "drivestoredirect": ""}, rng=c.rng(rel))
    blob = stored(art, "password 51")
    c.add(rel, art, fmt="rdp", features=["non_utf8_encoding"],
          scenario="阮俊杰为了在办公室看 L1、L2 线停机状态，把 SCADA 上的 LineView 总览发布成 RemoteApp 并另存的连接文件，勾了记住凭据，用的是 SCADA 工程账号",
          planted=[P("password_hash", blob[:96], "password 51:b（DPAPI blob 开头）", "明文 %s" % S["scada"]["pw"]),
                   P("ip", S["scada"]["ip"], "full address"), P("account", S["scada"]["admin"], "username"),
                   P("host", "rdgw." + D, "gatewayhostname")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/VPN/衡钧装备集成商远程维保.ovpn"
    r = c.rng(rel)
    ca = _ot_root_ca(c, ctx)
    ckey = crypto.gen_rsa_key(c.rng(rel + " client-key"), 2048)
    cli = crypto.client_certificate(ca, c.rng(rel + " client-cert"), cn="jt-wujz@hengjun-equip.example",
                                    email="wu.jianzhong@jingtuo-auto.example", o=ctx.ORG["en"], key=ckey,
                                    not_before=_dt.datetime(2026, 9, 12, 10, 0), days=365, marker="none")
    art = O.write_ovpn(remote=ctx.DEVICES["vpn"]["host"], port=1194, proto="udp",
                       ca=ca.meta["pem"], cert=cli.meta["pem"], key=cli.meta["key_artifact"].data.decode("ascii"),
                       auth_user_pass=("jt_wujz", PW["vpn"]), rng=r,
                       comments=["衡钧装备集成商远程维保 VPN（璟拓自动化）", "登录后只能访问运维堡垒机",
                                 "客户端证书 2026-09-12 由 OT 根 CA 签发，随维保合同年度续签换发"])
    c.add(rel, art, fmt="ovpn",
          scenario="璟拓自动化维保合同续签后，信息管理部给驻外工程师邬建中单独开的 OpenVPN 配置（内联 OT 根 CA 与其"
                   "客户端证书、私钥），为省去每次输入，把维保账号和口令也内联进了文件",
          planted=[P("credential", PW["vpn"], "<auth-user-pass> 内联"), P("account", "jt_wujz", "<auth-user-pass>"),
                   P("host", ctx.DEVICES["vpn"]["host"], "remote"),
                   P("certificate", ca.meta["cn"], "<ca> 内联 OT 根 CA"),
                   P("certificate", "jt-wujz@hengjun-equip.example", "<cert> 内联客户端证书 CN"),
                   P("private_key", "-----BEGIN RSA PRIVATE KEY-----", "<key> 内联客户端私钥首行")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "远程运维/WireGuard/PLM图纸异地备份.conf"
    art = O.write_wireguard(
        interface={"address": "10.71.250.2/32", "dns": "10.71.10.10", "listen_port": 51820},
        peers=[{"name": "hj-dr-site", "endpoint": "203.0.113.24:51820", "allowed_ips": "172.21.0.0/16",
                "preshared_key": True, "persistent_keepalive": 25}],
        comments=["PLM 受控图纸库 每晚 02:00 增量同步到常州研发分中心", "分中心侧由研发中心宓立辰负责"], rng=c.rng(rel))
    c.add(rel, art, fmt="wireguard",
          scenario="研发中心常州分中心要能离线调阅受控图纸，信息管理部在 PLM 文件服务器上加的 WireGuard 隧道，每晚同步增量，私钥和预共享密钥都在配置里",
          planted=[P("access_key", art.meta["keys"]["interface"]["private_key"], "[Interface] PrivateKey"),
                   P("ip", "203.0.113.24", "[Peer] Endpoint"), P("cidr", "172.21.0.0/16", "AllowedIPs")],
          risks=["plaintext_credential"])

    rel = "运维密钥/tan.siyuan/ssh_config"
    art = O.write_ssh_config(
        global_options={"server_alive_interval": 120, "server_alive_count_max": 3, "forward_agent": False,
                        "hash_known_hosts": True, "controlmaster": "auto", "controlpersist": "10m"},
        hosts=[{"host": "bastion", "hostname": S["bastion"]["ip"], "user": "tan.siyuan", "port": 2222,
                "identity_file": "~/.ssh/id_ed25519", "comment": "运维堡垒机（tan.siyuan 专项核查用）"},
               {"host": "hjgw", "hostname": S["opcua"]["office_ip"], "user": "hjgw", "proxy_jump": "bastion",
                "comment": "OPC UA 数采网关（数采区，运行账号 hjgw）"},
               {"host": "mes-app01", "hostname": S["mes"]["ip"], "user": "mes", "proxy_jump": "bastion",
                "strict_host_key_checking": "accept-new",
                "local_forward": "11521 %s:1521" % S["mes"]["db_ip"],
                "comment": "MES 应用节点；本地转发 Oracle 端口供 sqlplus 核查"},
               {"host": "iot01", "hostname": S["iot"]["ip"], "user": "deploy", "proxy_jump": "bastion",
                "comment": "设备联网平台部署账号"}],
        comments=["hj-sec-lt07 ~/.ssh/config — 工控安全核查用，跳板只允许堡垒机"])
    c.add(rel, art, fmt="ssh_config",
          scenario="工控安全工程师谭思远笔记本上的 SSH 客户端配置（hj-sec-lt07），经堡垒机跳到数采网关、MES 应用节点"
                   "和设备联网平台，并给本地 Oracle 核查留了端口转发",
          planted=[P("ip", S["bastion"]["ip"], "Host bastion"), P("ip", S["opcua"]["office_ip"], "Host hjgw"),
                   P("ip", S["mes"]["ip"], "Host mes-app01"), P("ip", S["iot"]["ip"], "Host iot01"),
                   P("account", "tan.siyuan", "User"), P("account", "hjgw", "Host hjgw User")],
          risks=[])

    rel = "信息管理部/Oracle客户端/tnsnames.ora"
    art = O.write_tnsnames(
        entries=[{"alias": "ERPPRD", "host": S["erp"]["ip"], "port": 1521, "service_name": "erpprd"},
                 {"alias": "MESPRD", "hosts": [(S["mes"]["db_ip"], 1521), ("10.71.20.15", 1521)],
                  "service_name": "mesprd", "load_balance": False, "failover": True},
                 {"alias": "MES36_OLD", "host": "mesdb-v36." + D, "port": 1521, "sid": "MES36"}],
        comments=["衡钧装备 Oracle 客户端连接串（ERP / MES）"])
    c.add(rel, art, fmt="tnsnames",
          scenario="MES 从 3.6 切到 V4.2 期间财务和计划员电脑上并存新旧两套库，宁佳慧临时改的 tnsnames.ora，旧 MES36 条目切换后没删",
          planted=[P("ip", S["erp"]["ip"], "ERPPRD HOST"), P("ip", S["mes"]["db_ip"], "MESPRD HOST"),
                   P("host", "mesdb-v36." + D, "MES36_OLD HOST"), P("business_system", "MESPRD", "别名")],
          risks=[])

    rel = "信息管理部/ODBC/odbc.ini"
    art = O.write_odbc_ini(dsns=[
        {"name": "QMS_TRACE", "driver": "PostgreSQL Unicode", "description": "QMS 追溯库（报表只读）",
         "server": "10.71.20.36", "port": 5432, "database": "qmsdb", "uid": S["qms"]["admin"], "pwd": PW["qms"]},
        {"name": "IOT_OEE", "driver": "MySQL ODBC 8.0 Unicode Driver", "description": "设备联网平台",
         "server": "10.71.30.21", "port": 3306, "database": "iotdb", "uid": "oee_report", "pwd": "OeeRpt#2026"}],
        comments=["报表服务器 hj-rpt01 的 ODBC 数据源"])
    c.add(rel, art, fmt="odbc_ini",
          scenario="质量月要每天出整机扫码完整率和设备停机日报，宁佳慧在帆软报表机上配的两个数据源，直接用了 QMS 管理员账号",
          planted=[P("credential", PW["qms"], "[QMS_TRACE] PWD"), P("account", S["qms"]["admin"], "[QMS_TRACE] UID"),
                   P("credential", "OeeRpt#2026", "[IOT_OEE] PWD"), P("ip", "10.71.20.36", "[QMS_TRACE] Server"),
                   P("ip", "10.71.30.21", "[IOT_OEE] Server")],
          risks=["plaintext_credential", "password_reuse"])


# ============================================================================================ 远程工具会话
def _remote(c, ctx):
    S, PW = ctx.SYS, ctx.PW

    rel = "远程运维/Xshell/数采网关-root.xsh"
    art = O.write_xshell_session(host=S["opcua"]["office_ip"], username="root", password=PW["eng"], port=22,
                                 description="OPC UA 数采网关 root（与工程师站同口令）", version="6.0")
    c.add(rel, art, fmt="xsh", features=["non_utf8_encoding"],
          scenario="柏雨桐 4 月排查 L1 线 PLC 升级后数采断点时建的 Xshell 会话，root 口令和工程师站相同，会话文件随智能制造部共享盘同步",
          planted=[P("password_hash", stored(art, "[CONNECTION:AUTHENTICATION]"), "Password", "明文 %s" % PW["eng"]),
                   P("ip", S["opcua"]["office_ip"], "Host"), P("account", "root", "UserName")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/SecureCRT/Sessions/MES应用节点01.ini"
    art = O.write_securecrt_session(host=S["mes"]["ip"], username="mes", password=PW["mes"],
                                    description="MES V4.2 应用节点 hj-mes-app01\n切换窗口 9 月 19-21 日", rng=c.rng(rel))
    c.add(rel, art, fmt="securecrt",
          scenario="MES 项目经理闫晓峰 SecureCRT 里保存口令的 MES 应用节点会话",
          planted=[P("password_hash", stored(art, 'S:"Password V2"'), 'S:"Password V2"', "明文 %s" % PW["mes"]),
                   P("ip", S["mes"]["ip"], "Hostname"), P("account", "mes", "Username")],
          risks=["privileged_account_exposure"])

    rel = "设备动力部/集成商交接/璟拓驻场维护书签.mxtsessions"
    sess = [{"name": "堡垒机", "type": "ssh", "host": S["bastion"]["ip"], "port": 2222, "username": "opsadmin"},
            {"name": "产线SCADA", "type": "rdp", "host": S["scada"]["ip"], "port": 3389, "username": S["scada"]["admin"]},
            {"name": "环网主交换机", "type": "telnet", "host": ctx.DEVICES["line_sw"]["ip"], "port": 23,
             "username": "admin"},
            {"name": "DNC服务器", "type": "rdp", "host": S["dnc"]["ip"], "port": 3389, "username": S["dnc"]["admin"]}]
    art = O.write_mobaxterm_sessions(sessions=sess, folder="璟拓-衡钧维保")
    c.add(rel, art, fmt="mobaxterm",
          scenario="璟拓驻场工程师离场前交给设备动力部的 MobaXterm 书签，产线维护常去的堡垒机、SCADA、环网交换机 Telnet 和 DNC 都在一个文件夹里",
          planted=[P("ip", s["host"], "会话 %s" % s["name"]) for s in sess] +
                  [P("account", S["scada"]["admin"], "产线SCADA 用户"), P("account", S["dnc"]["admin"], "DNC服务器 用户")],
          risks=["privileged_account_exposure"])

    rel = "远程运维/FinalShell/conn/设备联网平台.json"
    art = O.write_finalshell_conn(name="设备联网平台-iot01", host=S["iot"]["ip"], username="root",
                                  password=PW["iot"], description="设备联网与 OEE 平台（Java + TDengine）",
                                  dt=dt(10, 9, 15, 10), rng=c.rng(rel))
    c.add(rel, art, fmt="finalshell",
          scenario="OEE 分析工程师牛振宇 FinalShell 保存的设备联网平台服务器 root 连接",
          planted=[P("password_hash", stored(art, "password"), "password", "明文 %s" % PW["iot"]),
                   P("ip", S["iot"]["ip"], "host"), P("account", "root", "user_name")],
          risks=["privileged_account_exposure"])

    rel = "信息管理部/数据库/月结对账连接（Navicat导出）.ncx"
    art = O.write_navicat_ncx(connections=[
        {"name": "PLMDB-图纸状态", "type": "sqlserver", "host": S["plm"]["ip"], "username": S["plm"]["admin"],
         "password": PW["plm"], "database": "PLMDB"},
        {"name": "qmsdb-追溯", "type": "postgresql", "host": "10.71.20.36", "username": S["qms"]["admin"],
         "password": PW["qms"], "database": "qmsdb"},
        {"name": "wmsdb-月结盘点", "type": "mysql", "host": S["wms"]["ip"], "username": S["wms"]["admin"],
         "password": PW["wms"], "database": "wmsdb",
         "ssh": {"host": S["bastion"]["ip"], "port": 2222, "username": "opsadmin", "password": S["bastion"]["pw"]}}])
    # 工具包在 SettingsSavePath 里硬编码默认用户 lcbnk：替换成本单位成本会计洪雅芝的 Windows 用户目录。
    art.data = art.data.replace(b"Users\\lcbnk\\", b"Users\\hong.yazhi\\")
    c.add(rel, art, fmt="ncx",
          scenario="财务月结要核对 PLM 发布状态、QMS 放行和 WMS 盘点三方数据，宁佳慧从 Navicat 导出连接发给成本会计洪雅芝，库口令和堡垒机 SSH 隧道口令都在里面",
          planted=cred_plants(art) + [P("ip", S["wms"]["ip"], "wmsdb-月结盘点 Host"), P("ip", S["plm"]["ip"], "PLMDB Host")],
          risks=["privileged_account_exposure"])


# ============================================================================================ 密钥与证书
def _ot_root_ca(c, ctx):
    """OT 根 CA：全模块共用一份（ovpn 内联与证书目录同一张）；2023-11 签发，长期有效。"""
    if not hasattr(ctx, "_OT_CA"):
        rel = "证书/ot-ca/衡钧装备OT根CA.crt"
        r = c.rng(rel)
        ctx._OT_CA = crypto.ca_certificate(
            r, subject=crypto.make_name("Hengjun OT Root CA", o=ctx.ORG["en"], ou="Information Management",
                                        email="ot-pki@" + ctx.D),
            not_before=_dt.datetime(2023, 11, 16, 9, 0), days=3650)
    return ctx._OT_CA


def _keys(c, ctx):
    D, ORG, S = ctx.D, ctx.ORG, ctx.SYS
    KEYR = ["plaintext_credential"]
    ca_rel = "证书/ot-ca/衡钧装备OT根CA.crt"
    ca = _ot_root_ca(c, ctx)
    ca_cn = "Hengjun OT Root CA"
    ca_mail = "ot-pki@" + D
    cap = [P("certificate", ca_cn, "主题 CN"), P("email", ca_mail, "主题 emailAddress"),
           P("account", "ot-pki", "主题邮箱中的 CA 管理员账号")]
    c.add(ca_rel, ca, fmt="crt",
          scenario="信息管理部 2023 年 11 月为 OPC UA 客户端认证自建的 OT 根 CA 证书（PEM），数采网关和 MES 都信任它",
          planted=cap, risks=[])
    c.add("证书/ot-ca/衡钧装备OT根CA.cer", crypto.convert_certificate(ca, encoding="der", ext="cer"), fmt="cer",
          scenario="同一 OT 根 CA 的 DER 版本，供只认 DER 的 HMI 和视觉工控机导入",
          planted=cap, risks=[])

    gw_cn = "%s.ot.%s" % (S["opcua"]["host"], D)
    r = c.rng("证书/opcua/hj-opcua-gw01.der")
    gw = crypto.server_certificate(ca, r, cn=gw_cn, o=ORG["en"], san=[gw_cn, S["opcua"]["office_ip"]],
                                   not_before=_dt.datetime(2026, 5, 8, 10, 0), days=730)
    c.add("证书/opcua/hj-opcua-gw01.der", crypto.convert_certificate(gw, encoding="der"), fmt="der",
          scenario="2026 年 5 月 8 日更换的 OPC UA 数采网关应用实例证书（DER），由 OT 根 CA 签发，有效期两年",
          planted=[P("host", gw_cn, "主题 CN / SAN")], risks=[])

    srm_host = S["srm"]["host"]
    r = c.rng("证书/srm/srm-fullchain.pem")
    srv = crypto.server_certificate(ca, r, cn=srm_host, o=ORG["en"], san=[srm_host, S["srm"]["wan"]],
                                    not_before=_dt.datetime(2026, 7, 18, 9, 30), days=365)
    c.add("证书/srm/srm-fullchain.pem", crypto.cert_chain_pem(srv, ca), fmt="pem",
          scenario="SRM 供应商门户的证书链（服务器证书 + 根 CA），2026 年 7 月续期时从 Nginx 目录导出，有效期一年到 2027-07",
          planted=[P("host", srm_host, "服务器证书 CN / SAN"), P("certificate", ca_cn, "链中的根 CA")],
          risks=[])
    c.add("证书/srm/srm-portal.key", srv.meta["key_artifact"], fmt="key_pem",
          scenario="7 月续期 SRM 证书时 Nginx 目录被整体拷到信息管理部共享盘做备份，证书私钥没有设口令，和链文件放在一起",
          planted=[P("private_key", BEGIN_RSA, "PEM 首行")], risks=KEYR)
    c.add(refs.P12_PATH, crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password=refs.P12_PW, cert_encryption="none",
                                       rng=r),
          fmt="p12", password=refs.P12_PW, features=["password_required"],
          scenario="SRM 门户证书与私钥的 PKCS#12 打包（2026-07 续期版），供门户服务器重装时快速导入",
          planted=[P("host", srm_host, "明文 certBag 中的 CN")], risks=[])

    plm_host = S["plm"]["host"]
    r = c.rng(refs.PFX_PATH)
    psrv = crypto.server_certificate(ca, r, cn=plm_host, o=ORG["en"], san=[plm_host, S["plm"]["ip"]],
                                     not_before=_dt.datetime(2026, 2, 10, 14, 0), days=365)
    c.add(refs.PFX_PATH, crypto.pkcs12(key=psrv, cert=psrv, ca_certs=[ca], password=refs.PFX_PW,
                                       cert_encryption="leaf", rng=r, ext="pfx"),
          fmt="pfx", password=refs.PFX_PW, features=["password_required"],
          scenario="PLM 外发中心上线前（2026 年 2 月）给 plm 站点换证书，甘立群从 OT 根 CA 签好后导出给 IIS 的 PFX，"
                   "有效期一年到 2027-02；根 CA 证书明文，站点证书和私钥加密",
          planted=[P("certificate", ca_cn, "明文 certBag 中的 CA CN"), P("host", plm_host, "加密 certBag 中的终端证书 CN")],
          risks=[])

    mes_host = S["mes"]["host"]
    r = c.rng(refs.JKS_PATH)
    msrv = crypto.server_certificate(ca, r, cn=mes_host, o=ORG["en"], san=[mes_host],
                                     not_before=_dt.datetime(2026, 8, 20, 11, 0), days=730)
    c.add(refs.JKS_PATH, crypto.jks_keystore(private=[("mes-tomcat", msrv, [msrv, ca])], trusted=[("hj-ot-root", ca)],
                                             password=refs.JKS_PW, rng=r),
          fmt="jks", password=refs.JKS_PW, features=["password_required"],
          scenario="MES V4.2 门户 Tomcat 的 JKS 密钥库，朔方软件交付时沿用 JDK 默认口令",
          planted=[P("host", mes_host, "证书链 CN"), P("certificate", "mes-tomcat", "私钥条目别名")],
          risks=["default_or_weak_password"])

    rel = "证书/mes/server.xml"
    xml = ("Server", {"port": "8005", "shutdown": "SHUTDOWN"}, [
        ("GlobalNamingResources", {}, [
            ("Resource", {"name": "jdbc/mesprd", "auth": "Container", "type": "javax.sql.DataSource",
                          "driverClassName": "oracle.jdbc.OracleDriver",
                          "url": "jdbc:oracle:thin:@%s:1521/mesprd" % S["mes"]["db_ip"],
                          "username": S["mes"]["admin"], "password": ctx.PW["mes"], "maxTotal": "80"}, None)]),
        ("Service", {"name": "Catalina"}, [
            ("Connector", {"port": "8080", "protocol": "HTTP/1.1", "redirectPort": "8443"}, None),
            ("Connector", {"port": "8443", "protocol": "org.apache.coyote.http11.Http11NioProtocol",
                           "SSLEnabled": "true", "scheme": "https", "secure": "true",
                           "keystoreFile": "conf/mes-tomcat.jks", "keystorePass": refs.JKS_PW,
                           "keyAlias": "mes-tomcat"}, None),
            ("Engine", {"name": "Catalina", "defaultHost": mes_host}, [
                ("Host", {"name": mes_host, "appBase": "webapps"}, [
                    ("Valve", {"className": "org.apache.catalina.valves.AccessLogValve", "directory": "logs",
                               "prefix": "mes_access", "pattern": "common"}, None)])])])])
    c.add(rel, T.write_xml(xml, ext="xml"), fmt="xml",
          scenario="朔方软件交付的 MES V4.2 门户 Tomcat 主配置，9 月切换时把生产库 JNDI 数据源也挪进了 server.xml，密钥库口令和 MES 库口令同在一个文件",
          planted=[P("credential", refs.JKS_PW, "Connector keystorePass", "用于打开 " + refs.JKS_PATH),
                   P("credential", ctx.PW["mes"], "GlobalNamingResources jdbc/mesprd password"),
                   P("ip", S["mes"]["db_ip"], "jdbc/mesprd url"), P("host", mes_host, "Engine defaultHost")],
          risks=["default_or_weak_password", "plaintext_credential"])

    rel = "证书/7月证书续期交接（给涂小川）.txt"
    txt = "\n".join([MARK, "7 月证书续期交接（甘立群休假前交给涂小川）", "",
                     "1. %s  导入口令：%s  （SRM 门户，2026-07-18 换发，到期 2027-07）" % (refs.P12_PATH, refs.P12_PW),
                     "2. %s  导入口令：%s  （PLM IIS，2026-02-10 换发，到期 2027-02）" % (refs.PFX_PATH, refs.PFX_PW),
                     "3. %s  厂家交付时未改口令" % refs.JKS_PATH, "",
                     "SRM 那张 8 月 2 日前要在门户服务器上重新导入，PLM 那张外发中心上线时已导入。", ""])
    c.add(rel, T.write_text(txt, crlf=True), fmt="txt",
          scenario="甘立群 7 月休假前留给涂小川的证书续期交接便条，写明 SRM 的 p12 和 PLM 的 pfx 各用什么口令导入",
          planted=[P("credential", refs.P12_PW, "第 1 条", "用于打开 " + refs.P12_PATH),
                   P("credential", refs.PFX_PW, "第 2 条", "用于打开 " + refs.PFX_PATH),
                   P("person", "甘立群", "登记人")],
          risks=["plaintext_credential"])

    r = c.rng("运维密钥/tan.siyuan/id_ed25519")
    ed = crypto.gen_ed25519_key(r)
    cm = "tan.siyuan@hj-sec-lt07"
    a = crypto.openssh_private_key(ed, comment=cm, rng=r)
    c.add("运维密钥/tan.siyuan/id_ed25519", a, fmt="key_openssh",
          scenario="专项检查期间谭思远在自己笔记本 hj-sec-lt07 上生成、用来登录堡垒机做配置核查的 ed25519 私钥，为跑批量脚本没有设口令",
          planted=[P("private_key", BEGIN_OSSH, "首行")], risks=KEYR)
    c.add("运维密钥/tan.siyuan/id_ed25519.pub", a.meta["public_artifact"], fmt="ssh_pub",
          scenario="同一把密钥的公钥，已提交给堡垒机管理员登记，注释是谭思远账号和笔记本主机名",
          planted=[P("account", cm, "公钥注释")], risks=[])

    r = c.rng("运维密钥/集成商/sf-toux.ppk")
    rs = crypto.gen_rsa_key(r, 2048)
    c.add("运维密钥/集成商/sf-toux.ppk", crypto.putty_ppk(rs, comment="sf_toux@mes-app", rng=r), fmt="ppk",
          scenario="朔方软件驻场工程师交给信息管理部的 PuTTY 私钥，用于登录 MES 应用节点",
          planted=[P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行")], risks=KEYR)

    r = c.rng("运维密钥/tan.siyuan/known_hosts")
    hk1, hk2 = crypto.gen_ed25519_key(r), crypto.gen_ec_key(r)
    entries = [{"hosts": [S["bastion"]["host"], S["bastion"]["ip"]], "key": hk1, "port": 2222},
               {"hosts": [S["opcua"]["office_ip"]], "key": hk2},
               {"hosts": [S["iot"]["host"]], "key": ed}]
    a = crypto.known_hosts(entries, hashed=True, rng=r)
    hp = [P("host", h[0], "哈希主机字段第 %d 条" % (i + 1), "明文为 %s" % h[1]) for i, h in enumerate(a.meta["hosts"][:3])]
    c.add("运维密钥/tan.siyuan/known_hosts", a, fmt="known_hosts",
          scenario="谭思远笔记本里的 known_hosts，开了 HashKnownHosts，但条目只覆盖堡垒机、数采网关和设备联网平台几台，拿内网地址表逐个算哈希就能还原",
          planted=hp, risks=[])

    a = crypto.authorized_keys([
        {"key": ed, "comment": cm, "options": ['from="%s"' % S["bastion"]["ip"], "no-port-forwarding"]},
        {"key": rs, "comment": "sf_toux@mes-app"}])
    c.add("运维密钥/mes-app01/authorized_keys", a, fmt="authorized_keys",
          scenario="MES 应用节点 mes 账号的 authorized_keys，朔方软件驻场公钥在切换结束后仍未清理",
          planted=[P("account", cm, "第 1 条注释"), P("ip", S["bastion"]["ip"], "from= 选项"),
                   P("account", "sf_toux@mes-app", "第 2 条注释")],
          risks=[])


# ============================================================================================ 开发工具导出
def _devtools(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "数据分析/L2线切换后OEE损失分析.ipynb"
    code1 = ("import pymysql\nimport pandas as pd\n\n"
             "conn = pymysql.connect(host='10.71.30.21', port=3306, db='iotdb',\n"
             "                       user='%s', password='%s', charset='utf8mb4')\n"
             "sql = \"select station, state, start_ts, end_ts from oee_state where line='L2' and start_ts >= '2026-09-22'\"\n"
             "df = pd.read_sql(sql, conn)\ndf.head()" % (S["iot"]["admin"], PW["iot"]))
    art = O.write_ipynb(cells=[
        {"type": "markdown", "source": "# L2 线 MES 切换后两周 OEE 损失分析\n数据来自设备联网平台 iotdb，分析人：牛振宇"},
        {"type": "code", "source": code1, "execution_count": 1,
         "outputs": [{"output_type": "execute_result", "text": "  station  state             start_ts\n"
                      "0    ST05   DOWN  2026-09-22 08:14:02\n1    ST09   IDLE  2026-09-22 08:40:51"}]},
        {"type": "code", "source": "df.groupby(['station', 'state']).size().unstack().plot.bar(stacked=True)",
         "execution_count": 2, "outputs": []}])
    # 工具包把测试标记硬编码在 metadata["lcbnk"] 键下（opsfmt.WIN_USER_DEFAULT）：
    # 在脚本里把键名改成本单位通用的 test_sample，避免带出无关的默认 Windows 用户名。
    art.data = art.data.replace(b'"lcbnk"', b'"test_sample"')
    c.add(rel, art, fmt="ipynb",
          scenario="OEE 分析工程师牛振宇做 L2 线切换后损失分析的 Jupyter 笔记本，连接参数里写着设备联网平台管理员口令",
          planted=[P("credential", PW["iot"], "第 1 个代码单元 password="), P("ip", "10.71.30.21", "host="),
                   P("account", S["iot"]["admin"], "user="), P("person", "牛振宇", "标题单元")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "开发调试/SRM供应商登录抓包（2026-03-16）.har"
    srm = "https://" + S["srm"]["host"]
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJTMTAyMDYiLCJyb2xlIjoic3VwcGxpZXIifQ.Hj7Qz2mVb8LsN4aPf1cYt9Kw"
    art = O.write_har(entries=[
        {"method": "POST", "url": srm + "/api/v2/auth/login", "request_headers": {"Content-Type": "application/json"},
         "request_body": '{"account":"S10206","password":"%s"}' % PW["srm_init"], "status": 200,
         "response_headers": {"Set-Cookie": "SRMSESSION=4be19d07c2a3f6e1; Path=/; HttpOnly"},
         "response_body": '{"code":0,"token":"%s","mustChange":false}' % tok, "server_ip": S["srm"]["wan"]},
        {"method": "GET", "url": srm + "/api/v2/drawing/notice",
         "request_headers": {"Authorization": "Bearer " + tok}, "status": 200,
         "response_body": '{"code":0,"data":[{"title":"HJ850 立柱毛坯图","expireAt":"2026-06-29"}]}',
         "server_ip": S["srm"]["wan"]}],
        page_title="衡钧装备供应商协同门户", dt=dt(3, 16, 9, 22))
    c.add(rel, art, fmt="har",
          scenario="符浩然排查供应商登录后不提示改口令的问题时导出的浏览器 HAR，请求体里有供应商初始口令和返回令牌",
          planted=[P("credential", PW["srm_init"], "login 请求体"), P("account", "S10206", "login 请求体"),
                   P("credential", tok, "响应 token / Authorization 头"), P("url", srm + "/api/v2/auth/login", "请求 URL"),
                   P("ip", S["srm"]["wan"], "serverIPAddress")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "MES/接口调试/MES V4.2 开放接口.postman_collection.json"
    api = "https://" + S["mes"]["host"]
    art = O.write_postman_collection(
        name="MES V4.2 开放接口", description="ERP、QMS 与 MES 联调用，环境：生产",
        auth={"type": "bearer", "token": "mes-svc-62b0f9a1d47c3e85"},
        variables={"base": api, "if_user": "svc_mesif", "if_pass": "MesIf!Erp2026"},
        requests=[{"name": "接口账号登录", "method": "POST", "url": "{{base}}/api/v4/auth/token",
                   "headers": {"Content-Type": "application/json"},
                   "body": '{"username":"{{if_user}}","password":"{{if_pass}}"}'},
                  {"name": "生产订单", "items": [
                      {"name": "下发订单", "method": "POST", "url": "{{base}}/api/v4/mo",
                       "body": '{"moNo":"MO26090412","product":"HJ-HMC500","qty":2}'},
                      {"name": "整机追溯", "method": "GET", "url": "{{base}}/api/v4/trace/H500-26077"}]}],
        rng=c.rng(rel))
    c.add(rel, art, fmt="postman",
          scenario="9 月 ERP 生产订单下发和 QMS 整机追溯联调时闫晓峰导出的 Postman 集合，生产环境的接口服务账号口令和长期令牌存在集合变量里",
          planted=[P("credential", "MesIf!Erp2026", "变量 if_pass"), P("account", "svc_mesif", "变量 if_user"),
                   P("credential", "mes-svc-62b0f9a1d47c3e85", "集合 auth bearer"), P("url", api, "变量 base")],
          risks=["plaintext_credential", "password_reuse"])

    rel = "QMS/接口文档/qms-openapi.yaml"
    qms = "https://" + S["qms"]["host"]
    art = O.write_openapi(
        title="QMS 质量追溯 API", version="1.4.0", servers=[qms, "http://%s:8080" % S["qms"]["ip"]],
        description="衡钧装备 QMS 质量追溯接口。联系人：庞国庆 pang.guoqing@" + D,
        security_schemes={"bearer": {"type": "http", "scheme": "bearer"}}, global_security=["bearer"],
        endpoints=[{"path": "/api/auth/login", "method": "post", "summary": "账号登录",
                    "request_example": {"username": "qms_quality", "password": "Quality#2026"}},
                   {"path": "/api/inspection", "method": "post", "summary": "上报检验结果"},
                   {"path": "/api/trace/{serialNo}", "method": "get", "summary": "整机追溯链"}], fmt="yaml")
    c.add(rel, art, fmt="openapi",
          scenario="QMS 质量追溯接口的 OpenAPI 文档，登录示例直接用了质量部公共账号的真实口令",
          planted=[P("credential", "Quality#2026", "login 示例请求"), P("ip", S["qms"]["ip"], "servers"),
                   P("email", "pang.guoqing@" + D, "info.description"), P("person", "庞国庆", "info.description")],
          risks=["plaintext_credential", "password_reuse"])

    ak, sk = ids.aliyun_keys(c.rng("图纸归档上云/terraform.tfvars"))
    rel = "图纸归档上云/main.tf"
    B, E = O.HclBlock, O.HclExpr
    blocks = [
        B("provider", "alicloud", body={"access_key": E("var.access_key"), "secret_key": E("var.secret_key"),
                                        "region": "cn-shanghai"}),
        B("resource", "alicloud_oss_bucket", "plm_archive", body={"bucket": "hj-plm-archive", "acl": "private"}),
        B("resource", "alicloud_ram_user", "plm_sync", body={"name": "plm-sync", "display_name": "PLM 归档同步"}),
        B("resource", "alicloud_ram_login_profile", "plm_sync",
          body={"user_name": E("alicloud_ram_user.plm_sync.name"), "password": "PlmOss#Sync2026"}),
        B("resource", "alicloud_oss_bucket_policy", "ip_limit", body={"bucket": "hj-plm-archive",
                                                                     "source_ip": ["203.0.113.18"]}),
    ]
    art = O.write_terraform(blocks=blocks, comments=["已发布图纸 PDF 冷备到对象存储（试点，只归档 2024 年以前的停产机型）", "符浩然 2026-08"])
    c.add(rel, art, fmt="tf",
          scenario="符浩然 8 月试点把停产机型的已发布图纸冷备到对象存储，Terraform 里给同步程序建 RAM 用户时顺手写了控制台登录口令",
          planted=[P("credential", "PlmOss#Sync2026", "alicloud_ram_login_profile.password"),
                   P("account", "plm-sync", "alicloud_ram_user.name"), P("ip", "203.0.113.18", "source_ip")],
          risks=["plaintext_credential"])

    rel = "图纸归档上云/terraform.tfvars"
    art = O.write_tfvars({"access_key": ak, "secret_key": sk, "region": "cn-shanghai"},
                         comments=["符浩然本机 apply 用", "AK 属于信息管理部云账号主账号下的子账号 hj-it-ops"])
    c.add(rel, art, fmt="tfvars",
          scenario="图纸冷备试点目录里给 provider 传参的变量文件，云账号的 AccessKey 和 Secret 直接写着，目录整体放在研发共享盘上",
          planted=[P("access_key", ak, "access_key"), P("access_key", sk, "secret_key")],
          risks=["plaintext_credential"])

    rel = "图纸归档上云/terraform.tfstate"
    art = O.write_tfstate(resources=[
        {"type": "alicloud_oss_bucket", "name": "plm_archive", "provider": "alicloud",
         "attributes": {"id": "hj-plm-archive", "extranet_endpoint": "hj-plm-archive.oss.example.com"}},
        {"type": "alicloud_ram_user", "name": "plm_sync", "provider": "alicloud",
         "attributes": {"name": "plm-sync", "display_name": "PLM 归档同步"}},
        {"type": "alicloud_ram_login_profile", "name": "plm_sync", "provider": "alicloud",
         "attributes": {"user_name": "plm-sync", "password": "PlmOss#Sync2026", "mfa_bind_required": False},
         "sensitive": ["password"]},
        {"type": "alicloud_oss_bucket_policy", "name": "ip_limit", "provider": "alicloud",
         "attributes": {"bucket": "hj-plm-archive", "source_ip": "203.0.113.18"}}],
        outputs={"bucket_endpoint": "hj-plm-archive.oss.example.com"}, serial=4, rng=c.rng(rel))
    c.add(rel, art, fmt="tfstate",
          scenario="apply 之后留在研发共享盘试点目录里的状态文件，同步用 RAM 用户的控制台口令以明文记录，且没有要求绑定 MFA",
          planted=[P("credential", "PlmOss#Sync2026", "alicloud_ram_login_profile.attributes.password"),
                   P("host", "hj-plm-archive.oss.example.com", "extranet_endpoint")],
          risks=["plaintext_credential"])


# ============================================================================================ 注册表、口令库、本地库、二进制、网页
def _misc(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    rel = "装配车间/报工终端/L2报工终端自动登录.reg"
    art = O.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", "l2-st01"),
                    ("DefaultPassword", "REG_SZ", "Hjline@2026"), ("DefaultDomainName", "REG_SZ", "HENGJUN")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Hengjun\MesStation",
         "values": [("Server", "REG_SZ", S["mes"]["ip"]), ("Port", "REG_DWORD", 8443), ("Line", "REG_SZ", "L2")]}])
    c.add(rel, art, fmt="reg", features=["non_utf8_encoding"],
          scenario="L2 线报工终端批量导入的注册表文件，让终端开机自动以域账号登录并连接 MES",
          planted=[P("credential", "Hjline@2026", "Winlogon DefaultPassword", "报工终端域账号初始口令"),
                   P("account", "l2-st01", "DefaultUserName"), P("ip", S["mes"]["ip"], "MesStation Server")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = refs.KDBX_PATH
    entries = [
        {"group": "L1 立加线", "title": "主控 PLC 项目口令", "username": S["plc"]["admin"], "password": S["plc"]["pw"],
         "notes": "%s %s" % (S["plc"]["host"], S["plc"]["ip"])},
        {"group": "L1 立加线", "title": "HMI 工程师级", "username": "Engineer", "password": PW["hmi"]},
        {"group": "产线核心", "title": "SCADA 服务器本地管理员", "username": S["scada"]["admin"], "password": S["scada"]["pw"],
         "url": "rdp://" + S["scada"]["ip"]},
        {"group": "产线核心", "title": "工业防火墙", "username": S["icsfw"]["admin"], "password": S["icsfw"]["pw"],
         "url": "https://" + ctx.DEVICES["icsfw"]["peer"]},
        {"group": "数采", "title": "OPC UA collector", "username": S["opcua"]["admin"], "password": PW["opcua"]},
        {"group": "集成商", "title": "璟拓远程维保 VPN", "username": "jt_wujz", "password": PW["vpn"],
         "protected": {"备注口令": "JtSupport#0927"}},
    ]
    art = K.kdbx(password=refs.KDBX_PW, entries=entries, rng=c.rng(rel), dt=dt(9, 27, 16),
                 database_name="装配线 PLC 与 HMI 工程口令库")
    c.add(rel, art, fmt="kdbx", password=refs.KDBX_PW, features=["password_required"],
          scenario="专项检查整改后设备动力部建立的 KeePass 工程口令库，集中保存 PLC、HMI、SCADA、工业防火墙和数采口令",
          planted=[P("credential", S["plc"]["pw"], "L1 立加线/主控 PLC 项目口令"),
                   P("credential", PW["hmi"], "L1 立加线/HMI 工程师级"),
                   P("credential", S["scada"]["pw"], "产线核心/SCADA 服务器本地管理员"),
                   P("credential", S["icsfw"]["pw"], "产线核心/工业防火墙"),
                   P("credential", PW["opcua"], "数采/OPC UA collector"),
                   P("account", S["icsfw"]["admin"], "工业防火墙 用户名"), P("ip", S["plc"]["ip"], "主控 PLC 备注")],
          risks=["privileged_account_exposure", "password_reuse"])

    rel = "设备动力部/点检平板返修/hj_inspect_cache.db"
    r = c.rng(rel)
    names = ["应雪峰", "阮俊杰", "桑红霞", "尚伟", "仇乐", "季长青", "包志刚", "申国栋", "嵇春燕", "闵晓刚"]
    users = []
    for i, n in enumerate(names):
        s = ctx.person(n)
        users.append([i + 1, s["account"], n, s["mobile"], "hji-%012x" % r.getrandbits(48)])
    tasks = [[i + 1, "DJ-%03d" % (i + 1), r.choice(["L1-ST03 视觉工位", "L1-ST05 拧紧轴", "L2-ST06 刀库装配", "空压站 2 号机"]),
              r.choice(names), "2026-10-%02d" % (1 + i % 20)] for i in range(40)]
    db = sqlitefmt.make_sqlite(tables={
        "user": {"columns": [("id", "INTEGER PRIMARY KEY"), ("account", "TEXT"), ("name", "TEXT"), ("mobile", "TEXT"),
                             ("token", "TEXT")], "rows": users},
        "task": {"columns": [("id", "INTEGER PRIMARY KEY"), ("code", "TEXT"), ("device", "TEXT"), ("owner", "TEXT"),
                             ("day", "TEXT")], "rows": tasks},
        "kv": {"columns": [("k", "TEXT"), ("v", "TEXT")],
               "rows": [["server", "https://%s/api/inspect" % S["iot"]["host"]], ["last_login", "ying.xuefeng"],
                        ["marker", MARK]]}})
    c.add(rel, db, fmt="sqlite",
          scenario="一台点检平板屏幕摔坏送修前，桑红霞让外包开发把 App 数据导出来备份，SQLite 缓存里有 10 名点检员的手机号、登录令牌和 40 条点检任务",
          planted=[P("person", n, "user 表") for n in names] +
                  [P("phone", u[3], "user 表 mobile", "仅标注前 8 行（共 10 行）") for u in users[:8]] +
                  [P("credential", users[0][4], "user 表 token（应雪峰）")],
          risks=["bulk_pii_exposure", "plaintext_credential"])

    rel = "备份/HMI工程备份/L2-HMI-01_project.dat"
    art = T.binary_blob(["Engineer", PW["hmi"], "192.168.71.81", "PLC=192.168.71.65", "Station=L2-ST01"],
                        rng=c.rng(rel), size=6144)
    c.add(rel, art, fmt="binary",
          scenario="L2 线 1 号工位 HMI 画面工程的二进制备份，工程师级口令以字符串形式留在文件里",
          planted=[P("credential", PW["hmi"], "字符串区", "HMI 工程师级口令"), P("account", "Engineer", "字符串区"),
                   P("ip", "192.168.71.81", "字符串区")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    rel = "人力行政部/内网门户/PLM外发中心上线与保密答题通知.html"
    art = M.html_page(
        title="PLM 外发中心上线及技术资料保密知识答题通知",
        paragraphs=["各部门：PLM 外发中心已于 7 月 1 日上线，图纸、三维模型和工艺文件外发一律通过外发中心办理。",
                    "为配合上线，人力行政部组织全员保密知识答题，答题时间 7 月 6 日至 7 月 17 日，使用本人域账号登录。",
                    "信息管理部联系人：符浩然，分机 %s。" % ctx.person("符浩然")["ext"]],
        canary_id="hj-plm-release-2026", author="人力行政部",
        links=[("保密知识答题入口", "https://portal.%s/quiz/plm-2026" % D)])
    c.add(rel, art, fmt="html", features=["external_image"],
          scenario="人力行政部在内网门户发的 PLM 外发中心上线和保密答题通知，被员工另存为网页存档；页面底部埋了门户统计用的外链像素（蜜标）",
          planted=[P("url", "https://canary.example.com/t.gif?id=hj-plm-release-2026", "<img> 跟踪像素"),
                   P("person", "符浩然", "第 3 段"), P("url", "https://portal.%s/quiz/plm-2026" % D, "答题入口链接"),
                   P("phone", ctx.person("符浩然")["ext"], "第 3 段")],
          risks=["external_reference_honeytoken"])

    rel = "采购部/供应商门户操作指南（网页存档）.mht"
    html = ("<html><head><meta charset='utf-8'><title>供应商门户操作指南</title></head><body>"
            "<p>%s</p><h1>衡钧装备供应商协同门户操作指南</h1>"
            "<p>门户地址：https://%s/（仅支持 Chrome 与 Edge）</p>"
            "<p>新供应商账号由采购部开通，初始口令统一为 %s，首次登录后请在个人中心修改。</p>"
            "<p>送货单、发票、首件检验报告均在门户上传，图纸通知以站内信形式发送，提取码由采购员电话告知。</p>"
            "<img src='images/flow.png'></body></html>" % (MARK, S["srm"]["host"], PW["srm_init"]))
    png = I.render_text(["开通账号 -> 首次登录改口令 -> 送货单 -> 发票"], fmt="png", size=14)
    art = M.mht(html=html, resources=[{"location": "images/flow.png", "data": png.data, "content_type": "image/png"}],
                page_url="https://%s/help/guide.htm" % S["srm"]["host"], dt=dt(3, 4, 10, 15))
    c.add(rel, art, fmt="mht",
          scenario="供应商用浏览器另存的 SRM 门户操作指南页面，被转回采购部存档，指南里写着统一初始口令",
          planted=[P("credential", PW["srm_init"], "正文第 2 段", "SRM 供应商初始口令"),
                   P("host", S["srm"]["host"], "正文第 1 段"),
                   P("url", "https://%s/help/guide.htm" % S["srm"]["host"], "页面地址")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])
