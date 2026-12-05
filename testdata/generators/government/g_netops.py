"""网络设备配置、运维连接配置（rdp / ovpn / WireGuard / ssh_config / tnsnames / odbc）与远程工具会话（Xshell / SecureCRT / MobaXterm / FinalShell / Navicat）。"""
from __future__ import annotations

from fmtkit import textfmt as T
from fmtkit.opsfmt import openvpn_static_key

from . import pkiobj
from . import profile as PF
from .common import MARK, D, P, rng
from .profile import AG, CRED, DEV, DOMAIN, NET, ORG, S, SVC, SYSTEMS, VENDORS


def _stored(art, i):
    return art.meta["credentials"][i]["stored"]


# =====================================================================================================
def n01_core_vrp(c):
    path = "网络/设备配置/LL-CORE-SW01_vrp.cfg"
    r = rng(path)
    d = DEV["core1"]
    art = T.write_huawei_vrp(
        sysname=d["name"], version="V200R019C10SPC500",
        users=[{"name": "llsj_admin", "password": "Core#Adm2026q", "privilege": 15, "service_types": ["ssh", "terminal"],
                "store": "irreversible"}],
        super_password="Core#Super2026", super_level=15,
        interfaces=[{"name": "Vlanif1", "description": "mgmt 网络设备带内管理 %s" % NET["mgmt"], "address": "10.61.1.1/24"},
                    {"name": "Vlanif30", "description": "to-DB-ZONE %s 数据库区" % NET["db"], "address": "10.61.30.254/24"},
                    {"name": "Vlanif5", "description": "OPS-ZONE %s 运维管理区" % NET["ops"], "address": "10.61.5.254/24"},
                    {"name": "Eth-Trunk1", "description": "to-LL-CORE-SW02 %s" % DEV["core2"]["ip"]}],
        acls=[{"number": 3001, "rules": [{"action": "permit", "protocol": "tcp", "src": NET["ops"], "dst": NET["db"], "dst_port": 22},
                                          {"action": "permit", "protocol": "tcp", "src": NET["app_share"], "dst": "10.61.30.31", "dst_port": 1521},
                                          {"action": "deny", "protocol": "ip", "src": NET["dmz"], "dst": NET["db"], "log": True}]}],
        snmp=[{"community": CRED["snmp_ro"], "access": "RO"}], ntp_servers=[SVC["ntp"]],
        extra_lines=["#", "vlan batch 5 10 20 to 29 30 40 to 43 50 60 100", "#", "stp mode rstp", "stp root primary", "#", "lldp enable", "#",
                     "info-center loghost %s" % SVC["syslog"], "info-center source default channel 2 log level warning", "#",
                     "dhcp enable", "#", "interface 10GE1/0/1", " description to-LL-FW-01 %s 万兆上联" % DEV["fw1"]["ip"],
                     " port link-type trunk", " port trunk allow-pass vlan 5 10 20 to 29 30 60", "#", "ip route-static 0.0.0.0 0.0.0.0 %s" % DEV["fw1"]["ip"],
                     "#", "# 变更记录：2026-10-15 新增 VLAN30 到共享平台库 %s 的 ACL 3001" % "10.61.30.31"],
        rng=r)
    pl = [P("password_hash", _stored(art, 1), "local-user llsj_admin password irreversible-cipher"),
          P("password_hash", _stored(art, 0), "super password level 15 cipher"),
          P("account", "llsj_admin", "local-user"), P("ip", DEV["core1"]["ip"], "interface Vlanif1"),
          P("ip", DEV["core2"]["ip"], "Eth-Trunk1 描述"), P("ip", SVC["syslog"], "info-center loghost"),
          P("cidr", NET["db"], "Vlanif30 描述"), P("cidr", NET["ops"], "Vlanif5 描述"), P("host", d["name"], "sysname")]
    c.add(path, art, pl)


# =====================================================================================================
def n02_fw_forti(c):
    path = "网络/设备配置/LL-FW-01_fortigate.conf"
    r = rng(path)
    d = DEV["fw1"]
    art = T.write_fortigate(
        hostname=d["name"], model="FG-1800F", fos_version="6.0.14", build="0451",
        admins=[{"name": "llsj_fwadmin", "password": "Fw#Admin2026x", "profile": "super_admin", "trusthosts": [NET["ops"], NET["mgmt"]]},
                {"name": "tc_audit", "password": "Tc#Audit0315", "profile": "super_admin", "trusthosts": ["10.61.5.0/24"]}],
        interfaces=[{"name": "port1", "address": "203.0.113.2/28", "allowaccess": ["ping"], "alias": "TELECOM-OUT", "role": "wan"},
                    {"name": "port2", "address": "10.61.1.11/24", "allowaccess": ["ping", "https", "ssh"], "alias": "MGMT", "role": "lan"},
                    {"name": "port3", "address": "10.61.60.1/24", "allowaccess": ["ping"], "alias": "DMZ", "role": "dmz"}],
        acls=[{"name": "DMZ-to-APP", "srcintf": "port3", "dstintf": "port2",
               "rules": [{"action": "accept", "protocol": "tcp", "src": NET["dmz"], "dst": NET["app_zwfw"], "dst_port": 8443},
                         {"action": "accept", "protocol": "tcp", "src": NET["dmz"], "dst": NET["app_share"], "dst_port": 8443}]},
              {"name": "INET-to-DMZ", "srcintf": "port1", "dstintf": "port3",
               "rules": [{"action": "accept", "protocol": "tcp", "src": "any", "dst": "10.61.60.10", "dst_port": 443}]}],
        snmp=[{"community": CRED["snmp_ro"], "hosts": [SVC["syslog"]]}],
        ipsec=[{"name": "to-GAJ", "interface": "port1", "remote_gw": PF.PUBLIC["police_wg"], "psk": "Ipsec#Gaj2026Psk"}],
        ldap=[{"name": "AD-LINLAN", "server": SVC["dc01"], "dn": "dc=linlan-data,dc=example", "username": "svc_fw_ldap",
               "password": "Ldap#Bind2026x"}],
        extra_lines=["config system ntp", "    set ntpsync enable", "    config ntpserver", "        edit 1", "            set server %s" % SVC["ntp"],
                     "        next", "    end", "end", "config log syslogd setting", "    set status enable", "    set server %s" % SVC["syslog"], "end"],
        rng=r)
    creds = art.meta["credentials"]
    byf = {x["field"]: x for x in creds}
    pl = [P("password_hash", byf["system admin llsj_fwadmin"]["stored"], "config system admin llsj_fwadmin set password"),
          P("password_hash", byf["ipsec to-GAJ psksecret"]["stored"], "config vpn ipsec phase1-interface set psksecret ENC",
            "FortiOS 可逆 ENC（CVE-2019-6693 公开密钥），明文为 Ipsec#Gaj2026Psk"),
          P("credential", CRED["snmp_ro"], "config system snmp community 明文团体字"),
          P("ip", "203.0.113.2", "config system interface port1"), P("ip", "10.61.1.11", "config system interface port2"),
          P("ip", SVC["dc01"], "config user ldap server"), P("host", d["name"], "set hostname")]
    c.add(path, art, pl)


# =====================================================================================================
def n03_agg_comware(c):
    path = "网络/设备配置/LL-AGG-OA-01_comware.cfg"
    r = rng(path)
    d = DEV["agg_oa"]
    ftp_pwd = "Ftp@12345"
    art = T.write_h3c_comware(
        sysname=d["name"], comware=7, version="7.1.070, Release 7523P20",
        users=[{"name": "ftpbackup", "password": ftp_pwd, "role": "network-operator", "service_types": ["ftp"], "store": "simple"},
               {"name": "oaadmin", "password": "Oa#Agg2026x", "role": "network-admin", "service_types": ["ssh", "terminal"], "store": "hash"}],
        interfaces=[{"name": "Vlan-interface40", "description": "办公终端 VLAN40 %s" % NET["office"], "address": "10.61.40.254/22"},
                    {"name": "Vlan-interface25", "description": "OA 应用区 %s" % NET["app_oa"], "address": "10.61.25.254/24"}],
        extra_lines=["#", " sysname %s" % d["name"], "#", " vlan 25 40 to 43", "#", " dhcp enable", "#", "dhcp server ip-pool office40",
                     " gateway-list 10.61.40.254", " network 10.61.40.0 mask 255.255.252.0", " dns-list %s %s" % (SVC["dns1"], SVC["dns2"]), "#",
                     " ntp-service unicast-server %s" % SVC["ntp"], "#", " info-center loghost %s" % SVC["syslog"], "#", " ftp server enable",
                     "#", "# FTP 本地用户用于每晚把配置备份推送到 NAS，口令长期未改"],
        rng=r)
    creds = art.meta["credentials"]
    pl = [P("credential", ftp_pwd, "local-user ftpbackup password simple"),
          P("password_hash", creds[1]["stored"], "local-user oaadmin password hash"),
          P("ip", d["ip"], "本机管理地址（Vlan-interface1）") if False else P("ip", "10.61.40.254", "Vlan-interface40"),
          P("cidr", NET["office"], "Vlan-interface40 描述")]
    c.add(path, art, pl)


# =====================================================================================================
def n04_rtr_ios(c):
    path = "网络/设备配置/LL-RTR-EXT-01_ios.cfg"
    r = rng(path)
    d = DEV["rtr"]
    art = T.write_cisco_ios(
        hostname=d["name"], domain=DOMAIN,
        users=[{"name": "llsj_noc", "password": "Noc#Ext2026x", "privilege": 15, "type": 9},
               {"name": "readonly", "password": "Ro#Ext2026", "privilege": 1, "type": 7}],
        enable_secret="Enable#Ext2026s", enable_secret_type=8,
        interfaces=[{"name": "GigabitEthernet0/0/0", "description": "UPLINK-UNICOM 联通互联网出口", "address": "198.51.100.2/29"},
                    {"name": "GigabitEthernet0/0/1", "description": "TO-LL-FW-01 %s" % NET["mgmt"], "address": "10.61.1.31/24"}],
        acls=[{"name": "MGMT-SSH", "type": "extended", "rules": [{"action": "permit", "protocol": "tcp", "src": NET["ops"], "dst": "any", "dst_port": 22},
                                                                 {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]}],
        snmp=[{"community": CRED["snmp_ro"], "access": "RO"}, {"community": CRED["snmp_rw"], "access": "RW", "acl": "MGMT-SSH"}],
        vty_acl="MGMT-SSH", ntp_servers=[SVC["ntp"]], logging_hosts=[SVC["syslog"]],
        banner="Authorized access only. 临澜市政务服务和数据管理局出口路由器",
        extra_lines=["!", "ip route 0.0.0.0 0.0.0.0 198.51.100.1", "ip route 10.61.0.0 255.255.0.0 10.61.1.11", "!",
                     "router bgp 65061", " bgp log-neighbor-changes", " neighbor 198.51.100.1 remote-as 65100", "!"],
        rng=r)
    creds = art.meta["credentials"]
    byf = {x["field"]: x for x in creds}
    pl = [P("password_hash", byf["enable secret"]["stored"], "enable secret 8"),
          P("password_hash", byf["username llsj_noc"]["stored"], "username llsj_noc secret 9"),
          P("password_hash", byf["username readonly"]["stored"], "username readonly password 7",
            "Cisco type 7 可逆编码"),
          P("credential", CRED["snmp_rw"], "snmp-server community RW"), P("credential", CRED["snmp_ro"], "snmp-server community RO"),
          P("ip", "198.51.100.2", "GigabitEthernet0/0/0"), P("ip", "10.61.1.31", "GigabitEthernet0/0/1"), P("cidr", NET["mgmt"], "接口描述"), P("host", d["name"], "hostname")]
    c.add(path, art, pl)


# =====================================================================================================
def n05_acc_comware5(c):
    path = "网络/设备配置/LL-ACC-RX-01_comware5.cfg"
    r = rng(path)
    d = DEV["acc_rx"]
    art = T.write_h3c_comware(
        sysname=d["name"], comware=5, super_password="Rx#Super2026w", version="5.20.99, Release 1238P08",
        users=[{"name": "rxadmin", "password": "Rx#Acc2026adm", "level": 3, "service_types": ["ssh", "terminal"], "store": "cipher"}],
        interfaces=[{"name": "Vlan-interface50", "description": "12345 坐席区 %s" % NET["seat"], "address": "10.61.50.254/24"}],
        extra_lines=["#", " vlan 50", " name SEAT-VLAN", "#", " stp enable", "#", " info-center loghost %s" % SVC["syslog"], "#",
                     " voice vlan 51 enable", "#", " ntp-service unicast-server %s" % SVC["ntp"], "#", " interface Ethernet1/0/48",
                     "  description UPLINK-%s" % DEV["agg_oa"]["name"], "  port link-type trunk", "#", " # 坐席话机与 PC 串接，每口限 MAC 数 2"],
        rng=r)
    creds = art.meta["credentials"]
    pl = [P("password_hash", creds[0]["stored"], "super password level 3 cipher"), P("account", "rxadmin", "local-user"),
          P("ip", "10.61.50.254", "Vlan-interface50")]
    c.add(path, art, pl)


# =====================================================================================================
def n06_rdp(c):
    path = "运维/远程桌面/12345热线CTI服务器.rdp"
    r = rng(path)
    rx = SYSTEMS["rx"]
    art = T.write_rdp(full_address="%s:3389" % rx["cti"], username="Administrator", domain="LINLAN", password="Cti#Adm2026!", gateway=None,
                      description="12345 热线 CTI 服务器（声汇通信史晨日常维护使用）", rng=r,
                      settings={"screen mode id": 2, "desktopwidth": 1920, "desktopheight": 1080, "redirectclipboard": 1, "drivestoredirect": "C:\\"})
    st = art.meta["credentials"][0]["stored"]
    pl = [P("ip", rx["cti"], "full address"), P("account", "LINLAN\\Administrator", "username"), P("password_hash", st, "password 51:b")]
    c.add(path, art, pl)


# =====================================================================================================
def n07_ovpn(c):
    path = "运维/VPN/linlan-data-ops.ovpn"
    r = rng(path)
    sk = openvpn_static_key(r)
    art = T.write_ovpn(remote="vpn." + DOMAIN, port=1194, proto="udp", ca=pkiobj.root_ca().data.decode("utf-8"), cert="", key="",
                       tls_auth=sk, auth_user_pass=(PF.VPN_OPS_USER, CRED["vpn_ops"]),
                       comments=["临澜数管局 SSL VPN 运维客户端配置（驻场厂商专用）", "由网络安全科 卢一鸣 2026-10-08 导出，仅限运维共享账号使用",
                                 "拨号后可访问运维管理区与厂商授权网段"],
                       extra_lines=["route 10.61.5.0 255.255.255.0", "route 10.61.20.0 255.255.252.0", "reneg-sec 0"], rng=r)
    first = sk.strip().split("\n")
    key_hdr = "\n".join(first[:2])
    pl = [P("credential", CRED["vpn_ops"], "<auth-user-pass> 第 2 行"), P("account", PF.VPN_OPS_USER, "<auth-user-pass> 第 1 行"),
          P("host", "vpn." + DOMAIN, "remote 指令"), P("private_key", key_hdr, "<tls-auth> 静态密钥块首部")]
    c.add(path, art, pl)


# =====================================================================================================
def n08_wireguard(c):
    path = "运维/VPN/wg-gaj-datalink.conf"
    r = rng(path)
    art = T.write_wireguard(
        interface={"address": "10.61.250.2/30", "listen_port": 51820, "post_up": "ip route add 10.88.0.0/16 dev %i"},
        peers=[{"name": "市公安局数据专线对端", "endpoint": "%s:51820" % PF.PUBLIC["police_wg"], "allowed_ips": ["10.61.250.1/32", "10.88.0.0/16"],
                "preshared_key": True, "persistent_keepalive": 25}],
        comments=["市公安局数据专线 WireGuard 端点（叶子健维护）", "对端 10.88.0.0/16 为公安局数据交换前置网段，本侧只通告 %s" % NET["wg_police"]], rng=r)
    priv = art.meta["keys"]["interface"]["private_key"]
    pl = [P("private_key", priv, "[Interface] PrivateKey"), P("ip", PF.PUBLIC["police_wg"], "[Peer] Endpoint"),
          P("cidr", NET["wg_police"], "注释与 Address"), P("cidr", "10.88.0.0/16", "[Peer] AllowedIPs"), P("host", "市公安局数据专线对端", "") if False else
          P("ip", "10.61.250.2", "[Interface] Address")]
    c.add(path, art, pl)


# =====================================================================================================
def n09_ssh_config(c):
    path = "运维/ssh/config"
    bas = SYSTEMS["bastion"]
    art = T.write_ssh_config(
        global_options={"ServerAliveInterval": 60, "ServerAliveCountMax": 3, "StrictHostKeyChecking": "ask"},
        hosts=[{"host": "bastion", "hostname": "bastion." + DOMAIN, "user": "xionglei", "port": 2222, "identity_file": "~/.ssh/id_ed25519_bastion",
                "comment": "运维堡垒机（跳板）。临时密码登录时用 %s，记得登录后改掉" % CRED["bastion_admin"]},
               {"host": "sjgx-db01", "hostname": SYSTEMS["share"]["db_host"], "user": "xionglei", "proxy_jump": "bastion"},
               {"host": "zwfw-app01", "hostname": SYSTEMS["zwfw"]["ip"], "user": "root", "proxy_jump": "bastion", "comment": "一网通办应用服务器，root 仅限应急"},
               {"host": "cms-*", "user": "root", "proxy_jump": "bastion"}],
        comments=["熊磊运维笔记本 ~/.ssh/config（2026-09 整理）", "所有业务主机必须经堡垒机跳转，不得直连"])
    pl = [P("host", "bastion." + DOMAIN, "Host bastion HostName"), P("host", "sjgx-db01", "Host sjgx-db01"), P("host", "zwfw-app01", "Host zwfw-app01"),
          P("ip", SYSTEMS["share"]["db_host"], "Host sjgx-db01 HostName"), P("ip", SYSTEMS["zwfw"]["ip"], "Host zwfw-app01 HostName"),
          P("account", "xionglei", "Host bastion User"), P("account", "root", "Host zwfw-app01 User"),
          P("credential", CRED["bastion_admin"], "Host bastion 前的注释")]
    c.add(path, art, pl)


# =====================================================================================================
def n10_tnsnames(c):
    path = "运维/oracle/tnsnames.ora"
    sj, gw = SYSTEMS["share"], SYSTEMS["gwjh"]
    # 与资产台账一致：10.61.30.31=sjgx-db01（共享平台主库）、10.61.30.33=sjgx-db02（ADG 备库）、10.61.30.32=gwjh-db01（公文交换库）
    art = T.write_tnsnames(
        entries=[{"alias": "SJGX", "host": sj["db_host"], "port": 1521, "service_name": "SJGX"},
                 {"alias": "SJGX_STANDBY", "host": "10.61.30.33", "port": 1521, "service_name": "SJGX"},
                 {"alias": "GWDB", "host": gw["db_host"], "port": 1521, "service_name": "GWDB"}],
        comments=["方振东分发 tnsnames.ora（2026-08）", "连接示例：sqlplus %s/%s@SJGX" % (sj["db_user"], CRED["share_db"]),
                  "SJGX_STANDBY（sjgx-db02）为 ADG 备库，仅做只读报表；公文交换库 GWDB（gwjh-db01）应用账号为 %s" % gw["db_user"]])
    conn = "sqlplus %s/%s@SJGX" % (sj["db_user"], CRED["share_db"])
    pl = [P("connection_string", conn, "头部注释连接示例"), P("credential", CRED["share_db"], "头部注释连接示例"),
          P("ip", sj["db_host"], "SJGX 条目"), P("ip", "10.61.30.33", "SJGX_STANDBY 条目"),
          P("ip", gw["db_host"], "GWDB 条目"), P("account", sj["db_user"], "注释")]
    c.add(path, art, pl)


# =====================================================================================================
def n11_odbc(c):
    path = "运维/odbc/odbc.ini"
    rx, od = SYSTEMS["rx"], SYSTEMS["open"]
    art = T.write_odbc_ini(
        dsns=[{"name": "HotlineDB", "driver": "ODBC Driver 17 for SQL Server", "description": "12345 热线库（报表取数）", "server": rx["db_host"],
               "port": rx["db_port"], "database": rx["db_name"], "uid": "sa", "pwd": CRED["rx_sa"], "extra": {"Encrypt": "no", "TrustServerCertificate": "yes"}},
              {"name": "OpenData_PG", "driver": "PostgreSQL Unicode", "description": "数据开放平台统计库", "server": od["db_host"], "port": od["db_port"],
               "database": od["db_name"], "uid": od["db_user"], "pwd": od["db_pwd"]}],
        comments=["12345 热线报表服务器 unixODBC 配置", "月报脚本 monthly_report.py 通过 pyodbc 读取这两个数据源"])
    pl = [P("credential", CRED["rx_sa"], "[HotlineDB] PWD"), P("credential", od["db_pwd"], "[OpenData_PG] PWD"),
          P("account", "sa", "[HotlineDB] UID"), P("account", od["db_user"], "[OpenData_PG] UID"), P("ip", rx["db_host"], "[HotlineDB] Server"),
          P("ip", od["db_host"], "[OpenData_PG] Server")]
    c.add(path, art, pl)


# =====================================================================================================
def n12_xshell(c):
    path = "运维/会话/共享平台数据库主机_sjgx-db01.xsh"
    sj = SYSTEMS["share"]
    art = T.write_xshell_session(host=sj["db_host"], port=22, username="root", password="Root#Sjgx2026y", protocol="SSH",
                                 description="共享平台数据库主机 sjgx-db01（方振东）", version="7.0")
    st = art.meta["credentials"][0]["stored"]
    pl = [P("password_hash", st, "Password="), P("account", "root", "UserName="), P("ip", sj["db_host"], "Host=")]
    c.add(path, art, pl)


def n13_securecrt(c):
    path = "运维/会话/一网通办应用服务器_zwfw-app01.ini"
    r = rng(path)
    z = SYSTEMS["zwfw"]
    art = T.write_securecrt_session(host=z["ip"], port=22, username="root", password="Root#Zwfw2026k", protocol="SSH2",
                                    description="一网通办应用服务器 zwfw-app01（青篁信息贾晓峰）", rng=r)
    st = art.meta["credentials"][0]["stored"]
    pl = [P("password_hash", st, 'S:"Password V2"'), P("account", "root", 'S:"Username"'), P("ip", z["ip"], 'S:"Hostname"')]
    c.add(path, art, pl)


def n14_mobaxterm(c):
    path = "运维/会话/MobaXterm.ini"
    art = T.write_mobaxterm_ini(
        sessions=[{"name": "堡垒机", "type": "ssh", "host": SYSTEMS["bastion"]["ip"], "port": 2222, "username": "xionglei", "password": "Xl#Bastion2026"},
                  {"name": "政务云管理节点", "type": "ssh", "host": SYSTEMS["cloud"]["ip"], "port": 22, "username": "cloudop", "password": "Cl#Op2026yy"},
                  {"name": "文件服务器 fs01", "type": "rdp", "host": SVC["fs01"], "port": 3389, "username": "Administrator"}],
        master_password="Moba#Master2026", folder="信息中心运维")
    creds = art.meta["credentials"]
    pl = [P("password_hash", creds[0]["stored"], "[Passwords] ssh2222:xionglei@..."), P("password_hash", creds[1]["stored"], "[Passwords] ssh22:cloudop@..."),
          P("account", "xionglei", "[Bookmarks]"), P("account", "cloudop", "[Bookmarks]"), P("ip", SYSTEMS["bastion"]["ip"], "[Bookmarks]"),
          P("ip", SYSTEMS["cloud"]["ip"], "[Bookmarks]")]
    c.add(path, art, pl)


def n15_finalshell(c):
    path = "运维/会话/7d3f12a9c04e_connect_config.json"
    r = rng(path)
    cl = SYSTEMS["cloud"]
    art = T.write_finalshell_conn(name="政务云管理节点 cmp-mgr01", host=cl["ip"], username="cloudadmin", password="Cloud#Adm2026z", port=22,
                                  description="栖云数据彭博运维使用的政务云管理节点连接", conn_id="7d3f12a9c04e" + "%020x" % r.getrandbits(80),
                                  dt=D(2026, 9, 2, 10, 15), rng=r)
    st = art.meta["credentials"][0]["stored"]
    pl = [P("password_hash", st, '"password" 字段'), P("account", "cloudadmin", '"user_name"'), P("ip", cl["ip"], '"host"')]
    c.add(path, art, pl)


def n16_navicat(c):
    path = "运维/会话/数据库连接_Navicat导出.ncx"
    z, dz, od = SYSTEMS["zwfw"], SYSTEMS["dzzz"], SYSTEMS["open"]
    art = T.write_navicat_ncx(connections=[
        {"name": "一网通办生产库", "type": "mysql", "host": z["db_host"], "port": 3306, "username": z["db_user"], "password": z["db_pwd"],
         "ssh": {"host": SYSTEMS["bastion"]["ip"], "port": 2222, "username": "fangzd", "password": "Fang#Tunnel2026"}},
        {"name": "电子证照库", "type": "postgresql", "host": dz["db_host"], "port": 5432, "username": dz["db_user"], "password": dz["db_pwd"], "database": dz["db_name"]},
        {"name": "数据开放库", "type": "postgresql", "host": od["db_host"], "port": 5432, "username": od["db_user"], "password": od["db_pwd"], "database": od["db_name"]}])
    # 工具包 write_navicat_ncx 的 SettingsSavePath 固定用默认 Windows 用户名 lcbnk（澜川银行缩写，跨行业残留），
    # 这里不改工具包，直接把本文件字节里的用户名替换为方振东的账号（绕开工具包默认值，见报告）
    art.data = art.data.replace(b"lcbnk", b"fangzd")
    creds = art.meta["credentials"]
    pl = [P("password_hash", creds[0]["stored"], "<Connection> Password（一网通办生产库）"), P("password_hash", creds[2]["stored"], "<Connection> Password（电子证照库）")
          if len(creds) > 2 else P("password_hash", creds[1]["stored"], "Password"),
          P("account", z["db_user"], "UserName"), P("account", dz["db_user"], "UserName"), P("ip", z["db_host"], "Host"), P("ip", dz["db_host"], "Host")]
    c.add(path, art, pl)


def run(c):
    n01_core_vrp(c)
    n02_fw_forti(c)
    n03_agg_comware(c)
    n04_rtr_ios(c)
    n05_acc_comware5(c)
    n06_rdp(c)
    n07_ovpn(c)
    n08_wireguard(c)
    n09_ssh_config(c)
    n10_tnsnames(c)
    n11_odbc(c)
    n12_xshell(c)
    n13_securecrt(c)
    n14_mobaxterm(c)
    n15_finalshell(c)
    n16_navicat(c)
