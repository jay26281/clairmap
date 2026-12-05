"""网络设备配置、运维连接配置、远程工具会话、开发调试导出、注册表导出、拓扑图与离线缓存库。"""
from __future__ import annotations

import datetime as dt
import random

from fmtkit import ids, other
from fmtkit import textfmt as T

from . import profile as PF
from .common import P, Ctx, gen, opens
from .plan import BY_KEY

person = PF.person
V = PF.VENDORS
DOM = PF.DOMAIN
S = PF.SYSTEMS


def _cred(art, prefix):
    for x in art.meta["credentials"]:
        if x["field"].startswith(prefix):
            return x
    raise KeyError(prefix)


# ================================================================================================================ 网络设备
@gen("N1")
def n1(c: Ctx):
    rng = Ctx.rng("N1")
    when = dt.datetime(2024, 10, 18, 20, 40)
    vl = [(10, "APP-ZONE", "10.121.10.1/24"), (20, "DB-ZONE", "10.121.20.1/24"), (30, "EXT-FRONT", "10.121.30.1/24"), (40, "IH-DMZ", "10.121.40.1/24"),
          (50, "DICOM-DEVICES", "10.121.50.1/24"), (60, "OUTPATIENT-PC", "10.121.60.1/23"), (64, "WARD-NURSE", "10.121.64.1/22"), (80, "LAB-INSTRUMENTS", "10.121.80.1/24"),
          (90, "MOBILE-NURSE-WIFI", "10.121.90.1/24"), (100, "CCTV", "10.121.100.1/24"), (254, "NET-MGMT", "10.121.254.1/24")]
    art = T.write_huawei_vrp(
        sysname="LLCH-CORE-SW01",
        users=[{"name": "netadmin", "password": "Core#Net2024", "privilege": 15, "service_types": ["ssh"]},
               {"name": "zbx_ro", "password": "Zbx#Ro2024", "privilege": 1, "service_types": ["ssh"]},
               {"name": "yunwei", "password": "Yw#Core2024", "privilege": 3, "service_types": ["ssh"]}],
        super_password="Core#Super2024",
        interfaces=[{"name": "Vlanif%d" % n, "description": d, "address": a} for n, d, a in vl] + [{"name": "LoopBack0", "description": "ROUTER-ID", "address": "10.121.255.1/32"}],
        acls=[{"number": 2000, "rules": [{"action": "permit", "src": "10.121.254.0/24"}, {"action": "permit", "src": "10.121.1.20/32"}, {"action": "deny", "src": "any"}]},
              {"number": 3001, "rules": [{"action": "permit", "protocol": "tcp", "src": "10.121.10.0/24", "dst": "10.121.20.0/24", "dst_port": 1521},
                                         {"action": "permit", "protocol": "tcp", "src": "10.121.10.0/24", "dst": "10.121.20.0/24", "dst_port": 1433},
                                         {"action": "deny", "protocol": "ip", "src": "10.121.60.0/23", "dst": "10.121.20.0/24"}]}],
        snmp=[{"community": PF.SNMP_RO, "access": "read", "acl": 2000}, {"community": PF.SNMP_RW, "access": "write", "acl": 2000}],
        vty_acl=2000, ntp_servers=["10.121.1.41"],
        extra_lines=["#", "# 2024-10-18 割接后保存：新增影像设备区 Vlanif50、住院护士站 Vlanif64，核心互联口与 CORE-SW02 做 M-LAG", "# NMS 采集团体字 %s，与 Zabbix 监控配置一致" % PF.SNMP_RO,
                     "# 区域划分：应用服务器区 10.121.10.0/24；数据库区 10.121.20.0/24；住院护士站 10.121.64.0/22；门诊终端 10.121.60.0/23", "#"],
        version="V200R010C00SPC600", dt=when, rng=rng)
    nad = _cred(art, "local-user netadmin")
    sup = _cred(art, "super password")
    ro = _cred(art, "snmp-agent community read")
    c.add("N1", art, [
        P("password_hash", nad["stored"], "local-user netadmin password irreversible-cipher", "本地用户口令密文，明文 Core#Net2024"),
        P("password_hash", sup["stored"], "super password level 15 cipher", "super 口令密文"),
        P("password_hash", ro["stored"], "snmp-agent community read cipher", "SNMP 只读团体字密文，明文 %s" % PF.SNMP_RO),
        P("credential", PF.SNMP_RO, "配置末尾注释", "SNMP 只读团体字，与监控大屏截图相同"),
        P("account", "netadmin", "local-user netadmin"),
        P("cidr", "10.121.20.0/24", "acl number 3001"),
        P("cidr", "10.121.64.0/22", "Vlanif64"),
        P("ip", "10.121.254.1", "Vlanif254"),
        P("host", "LLCH-CORE-SW01", "sysname"),
    ])


@gen("N2")
def n2(c: Ctx):
    rng = Ctx.rng("N2")
    when = dt.datetime(2024, 10, 15, 23, 50)
    tac_key = "Tac#LlchYb2024"
    art = T.write_cisco_ios(
        hostname="LLCH-RT-YB01", domain="corp." + DOM,
        users=[{"name": "ybadmin", "password": "Yb#Rt2024", "type": 9}, {"name": "noc", "password": "Noc#Yb2023", "type": 7}],
        enable_secret="Yb#Enable2024", enable_secret_type=5, enable_password=None,
        interfaces=[{"name": "GigabitEthernet0/0/0", "description": "TO-YB-PRIVATE-NET", "address": "172.26.8.2/24"},
                    {"name": "GigabitEthernet0/0/1", "description": "TO-EXT-FRONT-ZONE", "address": "10.121.30.254/24"},
                    {"name": "Loopback0", "description": "MGMT", "address": "10.121.254.10/32"}],
        acls=[{"name": "YB-OUT", "rules": [{"action": "permit", "protocol": "tcp", "src": "10.121.30.21/32", "dst": "172.26.8.10", "dst_port": 8443, "remark": "新前置机1到医保平台"},
                                           {"action": "permit", "protocol": "tcp", "src": "10.121.30.22/32", "dst": "172.26.8.10", "dst_port": 8443, "remark": "新前置机2到医保平台"},
                                           {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]},
              {"number": 10, "rules": [{"action": "permit", "src": "10.121.254.0/24"}, {"action": "deny", "src": "any"}]}],
        snmp=[{"community": PF.SNMP_RO, "access": "RO", "acl": 10}, {"community": PF.SNMP_RW, "access": "RW", "acl": 10}],
        vty_password="Vty#Yb2024", vty_acl="10", tacacs={"address": "10.121.1.45", "key": tac_key}, ntp_servers=["10.121.1.41"], logging_hosts=["10.121.1.41"],
        banner="医保专线路由器，仅限授权人员访问", dt=when, rng=rng)
    en = _cred(art, "enable secret")
    t7 = _cred(art, "username noc")
    c.add("N2", art, [
        P("password_hash", en["stored"], "enable secret 5", "enable secret 哈希，明文 Yb#Enable2024"),
        P("password_hash", t7["stored"], "username noc password 7", "type 7 可逆密文，明文 Noc#Yb2023"),
        P("password_hash", _cred(art, "tacacs key")["stored"], "tacacs server TACACS1 key 7", "TACACS+ 共享密钥（type 7 可逆），明文 %s" % tac_key),
        P("password_hash", _cred(art, "line vty password")["stored"], "line vty 0 4 password 7", "VTY 口令（type 7 可逆），明文 Vty#Yb2024"),
        P("credential", PF.SNMP_RW, "snmp-server community RW", "SNMP 读写团体字"),
        P("credential", PF.SNMP_RO, "snmp-server community RO", "SNMP 只读团体字"),
        P("ip", "172.26.8.2", "GigabitEthernet0/0/0（医保专网侧）"),
        P("ip", PF.YB_CENTER_IP, "ip access-list YB-OUT：医保平台地址"),
        P("ip", "10.121.30.21", "ip access-list YB-OUT：新前置机"),
        P("account", "ybadmin", "username ybadmin"),
        P("host", "LLCH-RT-YB01", "hostname"),
    ])


@gen("N3")
def n3(c: Ctx):
    rng = Ctx.rng("N3")
    when = dt.datetime(2024, 10, 21, 10, 5)
    w = PF.ward(10)
    art = T.write_h3c_comware(
        sysname="LLCH-ACC-ZY10",
        users=[{"name": "admin", "password": PF.PW_SWITCH_ADMIN, "store": "simple", "role": "network-admin", "service_types": ["ssh", "telnet"]},
               {"name": "hsz", "password": PF.PW_NURSE, "store": "simple", "role": "network-operator", "service_types": ["telnet"]}],
        super_password="H3c#Super2024",
        interfaces=[{"name": "Vlan-interface64", "description": "ZY10-NURSE-STATION", "address": "10.121.64.254/22"},
                    {"name": "Vlan-interface254", "description": "MGMT", "address": "10.121.254.110/24"},
                    {"name": "GigabitEthernet1/0/1", "description": "UPLINK-TO-CORE-SW01"}, {"name": "GigabitEthernet1/0/2", "description": "ZY10-MAIN-NURSE-STATION %s" % w.ips[0]},
                    {"name": "GigabitEthernet1/0/3", "description": "ZY10-TREATMENT-ROOM %s" % w.ips[1]}],
        acls=[{"number": 2001, "rules": [{"action": "permit", "src": "10.121.254.0/24"}, {"action": "deny", "src": "any"}]}],
        snmp=[{"community": PF.SNMP_RO, "access": "read"}], comware=7, extra_lines=["#", "# 住院部 A 区 10 楼弱电间接入交换机 LL-S5300，出厂账号 admin 与默认口令尚未修改（等保整改项 F-01）",
                                                                 "# 护士站网段 10.121.64.0/22，本机网关 10.121.64.254", "#"], rng=rng)
    sup = _cred(art, "super password")
    c.add("N3", art, [
        P("credential", PF.PW_SWITCH_ADMIN, "local-user admin password simple", "出厂默认口令，simple 明文存放"),
        P("credential", PF.PW_NURSE, "local-user hsz password simple", "C 组：护士站共享账号口令被设成交换机本地账号口令"),
        P("password_hash", sup["stored"], "super password role network-admin hash", "super 口令密文，明文 H3c#Super2024"),
        P("account", "admin", "local-user admin"),
        P("cidr", "10.121.64.0/22", "Vlan-interface64 地址与掩码（护士站网段）"),
        P("ip", "10.121.254.110", "Vlan-interface254"),
        P("ip", w.ips[0], "GigabitEthernet1/0/2 描述"),
        P("host", "LLCH-ACC-ZY10", "sysname"),
    ])


@gen("N4")
def n4(c: Ctx):
    rng = Ctx.rng("N4")
    psk = "Psk#LlchRhin2024"
    art = T.write_fortigate(
        hostname="LLCH-FW-01", model="LLFG6000", fos_version="7.0.12", build="0523",
        admins=[{"name": "admin", "password": "Fw#Admin2024", "trusthosts": ["10.121.254.0/24"]}, {"name": "audit", "password": "Fw#Audit2024", "profile": "prof_admin"}],
        interfaces=[{"name": "wan1", "address": "203.0.113.2/28", "allowaccess": ["ping"], "role": "wan", "alias": "INTERNET-CT"},
                    {"name": "wan2", "address": "198.51.100.34/28", "allowaccess": ["ping"], "role": "wan", "alias": "INTERNET-CU"},
                    {"name": "port1", "address": "10.121.254.5/24", "allowaccess": ["ping", "https", "ssh"], "alias": "NET-MGMT", "description": "管理口"},
                    {"name": "port2", "address": "10.121.40.254/24", "allowaccess": ["ping"], "alias": "IH-DMZ", "description": "互联网医院 DMZ"}],
        acls=[{"name": "IH-INBOUND", "srcintf": "wan1", "dstintf": "port2", "rules": [
            {"action": "permit", "protocol": "tcp", "src": "any", "dst": PF.IH_PUBLIC_IP, "dst_port": 443, "remark": "互联网医院 HTTPS"},
            {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]}],
        snmp=[{"community": PF.SNMP_RO, "hosts": ["10.121.1.40"]}],
        ipsec=[{"name": "to-region-health", "interface": "wan1", "remote_gw": "198.51.100.130", "psk": psk}],
        ldap=[{"name": "LLCH-AD", "server": "10.121.1.10", "dn": "dc=corp,dc=linlan-hospital,dc=example", "username": "cn=svc_sso,ou=svc,dc=corp,dc=linlan-hospital,dc=example",
               "password": S["sso"].db_pw}], rng=rng)
    adm = _cred(art, "system admin admin")
    ipsec = _cred(art, "ipsec")
    c.add("N4", art, [
        P("password_hash", adm["stored"], "config system admin: admin password ENC", "管理员口令哈希，明文 Fw#Admin2024"),
        P("password_hash", ipsec["stored"], "vpn ipsec phase1-interface psksecret ENC", "IPsec 预共享密钥密文（可逆），明文 %s" % psk),
        P("credential", PF.SNMP_RO, "system snmp community"),
        P("account", "cn=svc_sso,ou=svc,dc=corp,dc=linlan-hospital,dc=example", "user ldap: username", "LDAP 绑定账号"),
        P("ip", "203.0.113.2", "wan1 地址（互联网出口）"),
        P("ip", "198.51.100.34", "wan2 地址（互联网出口）"),
        P("ip", "198.51.100.130", "vpn ipsec: remote-gw"),
        P("ip", PF.IH_PUBLIC_IP, "firewall policy IH-INBOUND：互联网医院公网地址"),
        P("host", "LLCH-FW-01", "config system global: hostname"),
    ])


# ================================================================================================================ 运维连接
@gen("R1")
def r1(c: Ctx):
    art = T.write_rdp(full_address="10.121.60.15:3389", username="administrator", domain=PF.AD_NETBIOS, password=PF.PW_AD_ADMIN, gateway=None,
                      description="住院部护士站管理跳板机（hanpeng 保存）", rng=Ctx.rng("R1"))
    blob = _cred(art, "password 51")["stored"]
    c.add("R1", art, [
        P("password_hash", blob, "password 51:b（DPAPI 口令密文）", "明文为域管理员口令，blob 内容虚构"),
        P("account", "administrator", "username:s:"),
        P("ip", "10.121.60.15", "full address:s:"),
    ])


@gen("R2")
def r2(c: Ctx):
    art = T.write_ovpn(remote=PF.VPN_HOST, port=1194, proto="udp", auth_user_pass=(PF.VENDOR_VPN_USER, PF.PW_VENDOR_VPN), key=False, rng=Ctx.rng("R2"),
                       comments=["云衡医疗驻场工程师 OpenVPN 客户端配置（2024-10-09 开通，有效期 30 天）", "信息科 沈立 签发；仅限访问堡垒机 10.121.1.20"])
    c.add("R2", art, [
        P("credential", PF.PW_VENDOR_VPN, "<auth-user-pass> 第 2 行", "D 组：云衡医疗厂商远程维护 VPN 口令"),
        P("account", PF.VENDOR_VPN_USER, "<auth-user-pass> 第 1 行"),
        P("host", PF.VPN_HOST, "remote"),
        P("private_key", "-----BEGIN OpenVPN Static key V1-----", "<tls-auth>", "OpenVPN 静态密钥"),
        P("ip", "10.121.1.20", "文件头注释：堡垒机"),
    ])


@gen("R3")
def r3(c: Ctx):
    rng = Ctx.rng("R3")
    art = T.write_wireguard(interface={"address": "10.121.255.21/32", "dns": ["10.121.1.10"], "listen_port": 51820},
                            peers=[{"name": "医院 VPN 网关", "endpoint": "%s:51820" % PF.VPN_PUBLIC_IP, "allowed_ips": ["10.121.0.0/16", "172.26.8.0/24"], "preshared_key": True,
                                    "persistent_keepalive": 25}],
                            comments=["信息科值班手机 WireGuard 配置，2024-09 启用，值班人员轮换使用"], rng=rng)
    c.add("R3", art, [
        P("private_key", art.meta["keys"]["interface"]["private_key"], "[Interface] PrivateKey", "值班手机私钥"),
        P("ip", PF.VPN_PUBLIC_IP, "[Peer] Endpoint"),
        P("cidr", "10.121.0.0/16", "[Peer] AllowedIPs"),
        P("cidr", PF.YB_PRIVATE_NET, "[Peer] AllowedIPs（医保专网）"),
        P("ip", "10.121.255.21", "[Interface] Address"),
    ])


@gen("R4")
def r4(c: Ctx):
    art = T.write_ssh_config(hosts=[
        {"host": "bastion", "hostname": "10.121.1.20", "user": "ops_linhao", "port": 2222, "identity_file": "~/.ssh/id_ed25519_bastion",
         "comment": "堡垒机；应急 root 口令 %s（别外传，用完要改）" % PF.PW_BASTION_ROOT},
        {"host": "his-rac1", "hostname": "10.121.20.11", "user": "oracle", "proxy_jump": "bastion", "comment": "HIS 数据库节点 1"},
        {"host": "his-rac2", "hostname": "10.121.20.12", "user": "oracle", "proxy_jump": "bastion"},
        {"host": "pacs01", "hostname": "10.121.10.41", "user": "root", "proxy_jump": "bastion"},
        {"host": "lis-db01", "hostname": "10.121.20.31", "user": "root", "proxy_jump": "bastion", "local_forward": "11433 10.121.20.31:1433"},
        {"host": "zbx01", "hostname": "10.121.1.40", "user": "zabbix", "proxy_jump": "bastion", "strict_host_key_checking": False}],
        global_options={"server_alive_interval": 60}, comments=["林浩运维笔记本 ~/.ssh/config（2024-10 整理）"])
    c.add("R4", art, [
        P("credential", PF.PW_BASTION_ROOT, "Host bastion 的注释", "堡垒机 root 口令，写在 ssh_config 注释里"),
        P("ip", "10.121.1.20", "Host bastion HostName"),
        P("account", "ops_linhao", "Host bastion User"),
        P("account", "oracle", "Host his-rac1 User"),
        P("ip", "10.121.20.11", "Host his-rac1 HostName"),
        P("ip", "10.121.20.31", "Host lis-db01 HostName"),
        P("host", "lis-db01", "Host lis-db01"),
    ])


@gen("R5")
def r5(c: Ctx):
    art = T.write_tnsnames(entries=[
        {"alias": "HISPDB", "hosts": [("his-rac1-vip.%s" % DOM, 1521), ("his-rac2-vip.%s" % DOM, 1521)], "service_name": "HISPDB", "load_balance": True, "failover": True},
        {"alias": "HISPDB_SCAN", "host": "his-scan.%s" % DOM, "port": 1521, "service_name": "HISPDB"},
        {"alias": "HISPDB_NODE1", "host": "10.121.20.11", "port": 1521, "service_name": "HISPDB", "instance_name": "HISPDB1"},
        {"alias": "HISPDB_NODE2", "host": "10.121.20.12", "port": 1521, "service_name": "HISPDB", "instance_name": "HISPDB2"},
        {"alias": "HISSTAT", "host": "10.121.20.10", "port": 1521, "service_name": "HISSTAT.%s" % DOM}],
        comments=["HIS 应用与病案统计室客户端共用的 tnsnames.ora", "RAC 双节点：his-rac1 10.121.20.11 / his-rac2 10.121.20.12，SCAN 10.121.20.10"])
    c.add("R5", art, [
        P("host", "his-scan.%s" % DOM, "HISPDB_SCAN HOST"),
        P("host", "his-rac1-vip.%s" % DOM, "HISPDB ADDRESS_LIST"),
        P("domain", DOM, "各条目 HOST 的域名部分"),
        P("ip", "10.121.20.12", "HISPDB_NODE2"),
        P("ip", "10.121.20.10", "HISSTAT"),
    ])


@gen("R6")
def r6(c: Ctx):
    lis = S["lis"]
    art = T.write_odbc_ini(dsns=[
        {"name": "LIS_PROD", "driver": "FreeTDS", "description": "LIS 生产库（报告归档程序使用）", "server": lis.db_ip, "port": lis.db_port, "database": lis.db_name,
         "uid": lis.db_user, "pwd": lis.db_pw},
        {"name": "LIS_SPARE", "driver": "FreeTDS", "description": "LIS 备库只读（统计抽取）", "server": "10.121.20.33", "port": 1433, "database": lis.db_name,
         "uid": "lis_report", "pwd": "Lis#Rpt2023"}],
        comments=["lis-arch01（10.121.20.32）上 unixODBC 配置，报告归档程序读取", "睿检信息 2023-05 部署"])
    c.add("R6", art, [
        P("credential", lis.db_pw, "[LIS_PROD] pwd", "E 组：LIS sa 弱口令"),
        P("account", lis.db_user, "[LIS_PROD] uid"),
        P("credential", "Lis#Rpt2023", "[LIS_SPARE] pwd"),
        P("ip", lis.db_ip, "[LIS_PROD] server"),
        P("ip", "10.121.20.33", "[LIS_SPARE] server"),
        P("host", "lis-arch01", "文件头注释"),
    ])


# ================================================================================================================ 远程会话
WIN_USER = "hejunfeng"
WIN_SID = "S-1-5-21-2318406553-1196231864-3004112897-1107"


@gen("SS1")
def ss1(c: Ctx):
    art = T.write_xshell_session(host="10.121.20.11", username="oracle", password="Ora#His2022", port=22, description="HIS 数据库节点 1（RAC）", version="7.0",
                                 win_user=WIN_USER, win_sid=WIN_SID)
    enc = _cred(art, "[CONNECTION:AUTHENTICATION]")["stored"]
    c.add("SS1", art, [
        P("password_hash", enc, "[CONNECTION:AUTHENTICATION] Password", "Xshell 口令密文，明文 Ora#His2022；密钥由 Windows 用户名与 SID 派生"),
        P("account", "oracle", "[CONNECTION:AUTHENTICATION] UserName"),
        P("ip", "10.121.20.11", "[CONNECTION] Host"),
    ])


@gen("SS2")
def ss2(c: Ctx):
    art = T.write_securecrt_session(host="10.121.10.41", username="root", password="Pacs#Root2023", description="PACS 归档服务器\n罗文维护", rng=Ctx.rng("SS2"))
    c.add("SS2", art, [
        P("password_hash", _cred(art, 'S:"Password V2"')["stored"], 'S:"Password V2"', "SecureCRT 口令密文（AES-256-CBC），明文 Pacs#Root2023"),
        P("account", "root", 'S:"Username"'),
        P("ip", "10.121.10.41", 'S:"Hostname"'),
    ])


@gen("SS3")
def ss3(c: Ctx):
    sessions = [{"name": "堡垒机", "type": "ssh", "host": "10.121.1.20", "port": 2222, "username": "ops_linhao", "password": PF.PW_BASTION_USER},
                {"name": "HIS-RAC1", "type": "ssh", "host": "10.121.20.11", "username": "oracle", "password": "Ora#His2022"},
                {"name": "护士站跳板机", "type": "rdp", "host": "10.121.60.15", "username": "LLCH\\hanpeng", "password": "Hp#Jump2024"},
                {"name": "核心交换机", "type": "ssh", "host": "10.121.254.1", "username": "netadmin"}]
    art = T.write_mobaxterm_ini(sessions=sessions, master_password=PF.PW_MOBA, folder="信息科运维")
    c.add("SS3", art, [
        P("password_hash", _cred(art, "[Passwords] ssh2222")["stored"], "[Passwords] ssh2222:ops_linhao@10.121.1.20", "主密码模式 AES-CFB8 密文，明文 %s" % PF.PW_BASTION_USER),
        P("account", "ops_linhao", "[Passwords] 键名"),
        P("ip", "10.121.1.20", "[Bookmarks] 堡垒机会话"),
        P("ip", "10.121.60.15", "[Bookmarks] 护士站跳板机"),
    ], password=PF.PW_MOBA)


@gen("SS4")
def ss4(c: Ctx):
    cid = "7c1e9a4b2d5f40e8a3b6c9d2e5f8a1b4"
    art = T.write_finalshell_conn(name="互联网医院应用服务器01", host="10.121.40.11", username="root", password="Ih#Root2024", port=22, description="互联网医院二期应用节点（叶晨）",
                                  conn_id=cid, dt=dt.datetime(2024, 10, 22, 16, 30), rng=Ctx.rng("SS4"))
    c.add("SS4", art, [
        P("password_hash", _cred(art, "password")["stored"], "password", "FinalShell 口令密文（格式正确的虚构密文），明文 Ih#Root2024"),
        P("account", "root", "user_name"),
        P("ip", "10.121.40.11", "host"),
    ])


@gen("SS5")
def ss5(c: Ctx):
    ih = S["ih"]
    art = T.write_navicat_ncx(connections=[
        {"name": "HIS统计只读", "type": "oracle", "host": S["his"].db_ip, "username": PF.HIS_STAT_USER, "password": PF.PW_HIS_STAT, "database": "HISPDB"},
        {"name": "互联网医院-生产", "type": "mysql", "host": ih.db_ip, "username": ih.db_user, "password": ih.db_pw,
         "ssh": {"host": "10.121.1.20", "port": 2222, "username": "ops_tangxue", "password": PF.PW_BASTION_USER}},
        {"name": "PACS-PG", "type": "postgresql", "host": S["pacs"].db_ip, "username": S["pacs"].db_user, "password": PF.PW_PACS_DB, "database": "pacsdb"}])
    # 绕开工具包缺陷：write_navicat_ncx 的 SettingsSavePath 固定写默认用户 C:\Users\lcbnk，
    # 这里替换为本场景导出人（唐雪）的本机用户名（education / energy / securities 生成器同样处理）
    art.data = art.data.replace(b"C:\\Users\\lcbnk\\", b"C:\\Users\\tangxue\\")
    c.add("SS5", art, [
        P("password_hash", _cred(art, "Connection[HIS统计只读]/@Password")["stored"], "HIS统计只读 Password", "Navicat 口令密文（AES），明文 %s" % PF.PW_HIS_STAT),
        P("password_hash", _cred(art, "Connection[互联网医院-生产]/@SSH_Password")["stored"], "互联网医院-生产 SSH_Password", "SSH 隧道口令密文，明文 %s" % PF.PW_BASTION_USER),
        P("account", PF.HIS_STAT_USER, "HIS统计只读 UserName"),
        P("ip", S["his"].db_ip, "HIS统计只读 Host"),
        P("ip", ih.db_ip, "互联网医院-生产 Host"),
        P("ip", "10.121.1.20", "互联网医院-生产 SSH_Host"),
    ])


# ================================================================================================================ 开发调试
@gen("DV1")
def dv1(c: Ctx):
    pts = [p for p in PF.PATIENTS if p.dept == "内分泌科"][:2]
    p = pts[0]
    token = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJkb2NfdGVzdDAxIiwicm9sZSI6IkRPQ1RPUiJ9.u7Qm3ZxB9kLw2NaTc5Vd0Rr1"
    art = T.write_har(entries=[
        {"method": "POST", "url": "https://ih-pre.%s/api/doctor/login" % DOM, "request_headers": {"Content-Type": "application/json", "User-Agent": "Mozilla/5.0"},
         "request_body": '{"username":"%s","password":"%s"}' % (PF.IH_TEST_DOC, PF.PW_IH_TEST_DOC), "status": 200,
         "response_headers": {"Set-Cookie": "IH_SESSION=pre-8f31c2; HttpOnly"}, "response_body": '{"code":0,"token":"%s","expires_in":7200}' % token, "server_ip": "10.121.40.31"},
        {"method": "GET", "url": "https://ih-pre.%s/api/appointment/slots?dept=endocrine&date=2024-10-24" % DOM, "request_headers": {"Authorization": "Bearer " + token}, "status": 200,
         "response_body": '{"code":0,"slots":[{"slot_id":"S20241024-0830","doctor":"柳一鸣","left":3},{"slot_id":"S20241024-0900","doctor":"柳一鸣","left":0}]}', "server_ip": "10.121.40.31"},
        {"method": "POST", "url": "https://ih-pre.%s/api/appointment/create" % DOM, "request_headers": {"Authorization": "Bearer " + token, "Content-Type": "application/json"},
         "request_body": '{"slot_id":"S20241024-0830","patient_name":"%s","mobile":"%s","id_card":"%s","insurance":"%s"}' % (p.name, p.mobile, p.id_card, p.insurance), "status": 200,
         "response_body": '{"code":0,"appointment_no":"YY20241024-00317","sms":"已向 %s 发送预约成功短信"}' % p.mobile, "server_ip": "10.121.40.31"}],
        page_title="互联网医院预发布 - 预约挂号联调", dt=dt.datetime(2024, 10, 23, 15, 12))
    c.add("DV1", art, [
        P("credential", PF.PW_IH_TEST_DOC, "entries[0].request.postData：登录请求体", "测试医生账号口令"),
        P("account", PF.IH_TEST_DOC, "entries[0].request.postData"),
        P("access_key", token, "entries[0].response / entries[1..2] Authorization", "Bearer 令牌"),
        P("phone", p.mobile, "entries[2].request.postData；response"),
        P("person", p.name, "entries[2].request.postData"),
        P("id_card", p.id_card, "entries[2].request.postData"),
        P("ip", "10.121.40.31", "entries[*].serverIPAddress"),
        P("host", "ih-pre." + DOM, "entries[*].request.url"),
    ])


@gen("DV2")
def dv2(c: Ctx):
    ih = S["ih"]
    app_secret = "Ih2AppSec" + "".join(Ctx.rng("DV2").choice("abcdef0123456789") for _ in range(24))
    art = T.write_postman_collection(
        name="互联网医院二期接口", description="互联网医院二期联调集合（叶晨，2024-10）",
        auth={"type": "bearer", "token": "{{token}}"},
        variables={"base_url": "https://ih-pre.%s" % DOM, "token": "", "admin_user": ih.admin, "admin_password": ih.admin_pw, "app_secret": app_secret},
        requests=[{"name": "管理端登录", "method": "POST", "url": "{{base_url}}/api/admin/login", "headers": {"Content-Type": "application/json"},
                   "body": {"username": "{{admin_user}}", "password": "{{admin_password}}"}, "auth": {"type": "noauth"}},
                  {"name": "处方流转", "items": [
                      {"name": "查询待审核处方", "method": "GET", "url": "{{base_url}}/api/rx/pending?hospital=H33990100217"},
                      {"name": "同步药房库存", "method": "POST", "url": "http://10.121.10.62:8080/pharmacy/stock/sync",
                       "auth": {"type": "basic", "username": "pharm_sync", "password": "Ph#Sync2024"}, "body": {"sign": "{{app_secret}}"}}]}],
        rng=Ctx.rng("DV2"))
    c.add("DV2", art, [
        P("credential", ih.admin_pw, "variable admin_password", "互联网医院管理端口令"),
        P("account", ih.admin, "variable admin_user"),
        P("access_key", app_secret, "variable app_secret", "接口签名密钥"),
        P("credential", "Ph#Sync2024", "同步药房库存 basic auth"),
        P("account", "pharm_sync", "同步药房库存 basic auth"),
        P("host", "ih-pre." + DOM, "variable base_url"),
        P("ip", "10.121.10.62", "同步药房库存 url"),
    ])


@gen("DV3")
def dv3(c: Ctx):
    client_secret = "fhirCs_" + "".join(Ctx.rng("DV3").choice("ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789") for _ in range(28))
    p = [x for x in PF.PATIENTS if x.dept == "心血管内科"][0]
    art = T.write_openapi(
        title="临澜中心医院 FHIR 网关接口", version="1.4.0", servers=["https://fhir.%s/r4" % DOM], description="数维集成提供的集成平台 FHIR R4 网关接口说明（示例仅用于联调）。",
        security_schemes={"oauth2": {"type": "oauth2", "flows": {"clientCredentials": {"tokenUrl": "https://fhir.%s/oauth/token" % DOM, "scopes": {"patient/*.read": "读取患者资源"}}}}},
        global_security=["oauth2"],
        endpoints=[{"path": "/oauth/token", "method": "post", "summary": "申请访问令牌", "tags": ["auth"], "security": [],
                    "request_example": {"grant_type": "client_credentials", "client_id": "llch-lis-gw", "client_secret": client_secret, "scope": "patient/*.read"},
                    "responses": {"200": {"description": "成功", "example": {"access_token": "eyJhbGciOiJSUzI1NiJ9.fhir-example", "token_type": "Bearer", "expires_in": 1800}}}},
                   {"path": "/Patient/{id}", "method": "get", "summary": "读取患者", "tags": ["Patient"],
                    "parameters": [{"name": "id", "in": "path", "type": "string", "example": p.record_no}],
                    "responses": {"200": {"description": "OK", "example": {"resourceType": "Patient", "id": p.record_no, "name": [{"text": p.name}], "gender": "male" if p.sex == "男" else "female",
                                                                          "birthDate": p.birth.isoformat(), "telecom": [{"system": "phone", "value": p.mobile}]}}}}],
        fmt="yaml")
    c.add("DV3", art, [
        P("credential", client_secret, "/oauth/token requestBody example.client_secret", "OAuth 客户端密钥示例"),
        P("url", "https://fhir.%s/oauth/token" % DOM, "components.securitySchemes.oauth2.flows.clientCredentials.tokenUrl"),
        P("host", "fhir." + DOM, "servers[0].url"),
        P("person", p.name, "/Patient/{id} 响应示例"),
        P("phone", p.mobile, "/Patient/{id} 响应示例"),
    ])


@gen("DV4")
def dv4(c: Ctx):
    pts = sorted(PF.OCT_OUT, key=lambda p: p.inpatient_no)[:4]
    code = ("import cx_Oracle, pandas as pd\n"
            "dsn = cx_Oracle.makedsn('%s', 1521, service_name='HISPDB')\n"
            "conn = cx_Oracle.connect(user='%s', password='%s', dsn=dsn)" % (S["his"].db_ip, PF.HIS_STAT_USER, PF.PW_HIS_STAT))
    q = ('sql = """select inpatient_no, patient_name, dept_name, total_fee, med_fee, bed_fee, exam_fee, drug_fee\n'
         "         from v_stat_discharge\n"
         "         where discharge_date >= date '2024-10-01' and discharge_date < date '2024-11-01'\"\"\"\n"
         "df = pd.read_sql(sql, conn)\ndf.head()")
    # 费用与 X2 导出表同源（patient_fee）；四项分项按科室固定比例拆分，cell 4 占比由分项归一化得出
    _ratio = {"心血管内科": (0.274, 0.083, 0.201, 0.329), "骨科": (0.352, 0.061, 0.133, 0.221)}
    rows4 = []
    for i, p in enumerate(pts):
        total = PF.patient_fee(p)
        md, bd, ex, dg = _ratio.get(p.dept, (0.290, 0.079, 0.194, 0.306))
        rows4.append((i, p.inpatient_no, p.name, p.dept, total, round(total * md, 2), round(total * bd, 2), round(total * ex, 2), round(total * dg, 2)))
    head = "  INPATIENT_NO PATIENT_NAME DEPT_NAME TOTAL_FEE MED_FEE BED_FEE EXAM_FEE DRUG_FEE\n" + "\n".join(
        "%d %s %s %s %.2f %.2f %.2f %.2f %.2f" % r for r in rows4)
    agg = {}
    for _, _, _, dpt, _t, md, bd, ex, dg in rows4:
        a = agg.setdefault(dpt, [0.0, 0.0, 0.0, 0.0])
        a[0] += md
        a[1] += bd
        a[2] += ex
        a[3] += dg
    share_lines = ["           MED_FEE  BED_FEE  EXAM_FEE  DRUG_FEE"]
    for dpt in sorted(agg):
        a = agg[dpt]
        s = sum(a) or 1.0
        share_lines.append("%-10s %6.3f  %7.3f  %7.3f  %7.3f" % (dpt, a[0] / s, a[1] / s, a[2] / s, a[3] / s))
    art = T.write_ipynb(cells=[
        {"type": "markdown", "source": "# 住院患者费用结构分析（2024 年 10 月出院）\n程欣怡，病案统计室。目的：看各科室药费、检查费、床位费占比，为医务科 DRG 成本分析提供底表。\n【测试样本·虚拟数据】"},
        {"type": "code", "execution_count": 1, "source": code, "outputs": []},
        {"type": "code", "execution_count": 2, "source": q, "outputs": [{"type": "execute_result", "data": {"text/plain": head}}]},
        {"type": "code", "execution_count": 3, "source": "share = df.groupby('DEPT_NAME')[['MED_FEE','BED_FEE','EXAM_FEE','DRUG_FEE']].sum()\nshare.div(share.sum(axis=1), axis=0).round(3)",
         "outputs": [{"type": "execute_result", "data": {"text/plain": "\n".join(share_lines)}}]}])
    # 绕开工具包行为：write_ipynb 把测试标记写进 metadata 的固定键 "lcbnk"（默认用户缩写，易被当成跨行业复制痕迹），
    # 换成统计室自己的键名；测试标记本身仍在第一个 markdown cell 里，不受影响
    art.data = art.data.replace(b'"lcbnk"', b'"his_stat_room"')
    c.add("DV4", art, [
        P("credential", PF.PW_HIS_STAT, "cell 2 源码：connect(password=)", "HIS 统计只读账号口令"),
        P("account", PF.HIS_STAT_USER, "cell 2 源码"),
        P("ip", S["his"].db_ip, "cell 2 源码：makedsn"),
        P("person", pts[0].name, "cell 3 输出"),
        P("person", pts[1].name, "cell 3 输出"),
        P("person", pts[2].name, "cell 3 输出"),
        P("person", pts[3].name, "cell 3 输出"),
        P("account", pts[0].inpatient_no, "cell 3 输出：住院号"),
        P("account", pts[1].inpatient_no, "cell 3 输出：住院号"),
    ])


@gen("DV5")
def dv5(c: Ctx):
    rng = Ctx.rng("DV5")
    ak, sk = ids.aliyun_keys(rng)
    H, E = T.HclBlock, T.HclExpr
    db_pw = "Dr#IhCloud2024"
    blocks = [
        H("terraform", body={"required_version": ">= 1.5.0", "required_providers": {"alicloud": {"source": "aliyun/alicloud", "version": "~> 1.220"}}}),
        H("provider", "alicloud", body={"region": "cn-hangzhou", "access_key": ak, "secret_key": sk}),
        H("variable", "db_password", body={"type": E("string"), "sensitive": True, "default": db_pw}),
        H("resource", "alicloud_vpc", "dr", body={"vpc_name": "llch-ih-dr", "cidr_block": "172.30.0.0/16"}),
        H("resource", "alicloud_db_instance", "ih_dr", body={
            "engine": "MySQL", "engine_version": "8.0", "instance_type": "mysql.n2.medium.1", "instance_storage": 200,
            "security_ips": ["10.121.40.0/24", "203.0.113.0/28"], "tags": {"Owner": "叶晨", "Purpose": "互联网医院云上灾备", "Env": "dr"}}),
        H("resource", "alicloud_db_account", "ih_app", body={"db_instance_id": E("alicloud_db_instance.ih_dr.id"), "account_name": "ih_app", "account_password": E("var.db_password")}),
        H("output", "dr_db_endpoint", body={"value": E("alicloud_db_instance.ih_dr.connection_string")})]
    art = T.write_terraform(blocks=blocks, comments=["互联网医院云上灾备（规划稿，2024-09，信息科）", "同城灾备预算评审通过后由云厂商交付，当前仅作容量测算"])
    c.add("DV5", art, [
        P("access_key", ak, "provider alicloud access_key"),
        P("access_key", sk, "provider alicloud secret_key"),
        P("credential", db_pw, "variable db_password default", "云上灾备库默认口令"),
        P("cidr", "10.121.40.0/24", "alicloud_db_instance.ih_dr security_ips"),
        P("cidr", "203.0.113.0/28", "alicloud_db_instance.ih_dr security_ips"),
        P("account", "ih_app", "alicloud_db_account.ih_app account_name"),
    ])


# ================================================================================================================ 其他
@gen("MS1")
def ms1(c: Ctx):
    art = T.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", "kiosk"), ("DefaultPassword", "REG_SZ", PF.PW_KIOSK),
                    ("DefaultDomainName", "REG_SZ", PF.AD_NETBIOS), ("Shell", "REG_SZ", r"C:\Program Files\LLCH\Kiosk\KioskShell.exe")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\LLCH\Kiosk",
         "values": [("HisClientPath", "REG_SZ", r"C:\Program Files\LLCH\Kiosk\his-selfservice.exe"), ("HisServer", "REG_SZ", "10.121.10.11"), ("HisPort", "REG_DWORD", 8443),
                    ("CardReaderCom", "REG_SZ", "COM4"), ("Location", "REG_SZ", "门诊楼一层自助机 07 号"),
                    ("ReleaseShare", "REG_SZ", "\\\\fs01.%s\\kiosk\\release" % DOM)]}])
    unc = "\\\\fs01.%s\\kiosk\\release" % DOM
    c.add("MS1", art, [
        P("credential", PF.PW_KIOSK, "Winlogon DefaultPassword", "自助机自动登录弱口令"),
        P("account", "kiosk", "Winlogon DefaultUserName"),
        P("ip", "10.121.10.11", "HKLM\\SOFTWARE\\LLCH\\Kiosk HisServer"),
        P("url", unc, "HKLM\\SOFTWARE\\LLCH\\Kiosk ReleaseShare（UNC 路径，注册表字符串值的反斜杠转义还原后按原值检索）"),
    ])


@gen("MS2")
def ms2(c: Ctx):
    nodes = [
        {"id": "inet", "label": "互联网出口\n%s / %s" % ("203.0.113.2", "198.51.100.34"), "shape": "ellipse", "x": 60, "y": 40},
        {"id": "fw", "label": "LLCH-FW-01\n10.121.254.5", "x": 60, "y": 170, "fill": "#F8CECC", "props": {"型号": "LL-FG-6000", "管理地址": "10.121.254.5", "SNMP": PF.SNMP_RO}},
        {"id": "core1", "label": "LLCH-CORE-SW01\n10.121.254.1", "x": 340, "y": 120, "props": {"型号": "LL-CE-8800", "管理地址": "10.121.254.1", "SNMP": PF.SNMP_RO, "位置": "A 列 03 柜"}},
        {"id": "core2", "label": "LLCH-CORE-SW02\n10.121.254.2", "x": 340, "y": 260, "props": {"型号": "LL-CE-8800", "管理地址": "10.121.254.2", "SNMP": PF.SNMP_RO, "位置": "B 列 03 柜"}},
        {"id": "yb", "label": "LLCH-RT-YB01\n医保专线路由器\n10.121.254.10", "x": 620, "y": 40, "props": {"管理地址": "10.121.254.10", "专网": PF.YB_PRIVATE_NET}},
        {"id": "dmz", "label": "互联网医院 DMZ\n10.121.40.0/24", "x": 620, "y": 170},
        {"id": "db", "label": "数据库区\n10.121.20.0/24", "x": 620, "y": 300},
        {"id": "acc", "label": "接入层（护士站 / 门诊）\n10.121.60.0/23  10.121.64.0/22", "x": 340, "y": 400}]
    edges = [{"source": "inet", "target": "fw", "label": "1G×2"}, {"source": "fw", "target": "core1", "label": "10G"}, {"source": "fw", "target": "core2", "label": "10G"},
             {"source": "core1", "target": "core2", "label": "M-LAG"}, {"source": "core1", "target": "yb"}, {"source": "core1", "target": "dmz"}, {"source": "core2", "target": "db"},
             {"source": "core1", "target": "acc", "dashed": True}]
    art = other.make_vsdx(nodes, edges, name="核心网络", title="医院核心网络拓扑图", author="陈思琪", last_modified_by="陈思琪", company=PF.ORG_FULL, manager="沈立",
                          keywords="拓扑;核心网络", description="2024-10 更新：新增医保专线与影像设备区", created=dt.datetime(2023, 3, 20, 9, 0), modified=dt.datetime(2024, 10, 22, 17, 20))
    c.add("MS2", art, [
        P("credential", PF.SNMP_RO, "形状 LLCH-CORE-SW01 形状数据 SNMP", "SNMP 只读团体字"),
        P("ip", "10.121.254.1", "形状 LLCH-CORE-SW01"),
        P("ip", "10.121.254.5", "形状 LLCH-FW-01"),
        P("ip", "203.0.113.2", "形状 互联网出口"),
        P("host", "LLCH-CORE-SW02", "形状标签"),
        P("cidr", PF.YB_PRIVATE_NET, "形状 LLCH-RT-YB01 形状数据"),
        P("person", "陈思琪", "文档属性 作者"),
        P("organization", PF.ORG_FULL, "文档属性 公司"),
    ])


@gen("MS3")
def ms3(c: Ctx):
    mods = [{"id": "m%d" % i, "label": "%s\n%s %s" % (m[0], m[3], m[1]), "x": 40 + 190 * (i % 3), "y": 330 + 130 * (i // 3),
             "props": {"ae_title": m[0], "ip": m[3], "mac": m[4], "type": m[1]}} for i, m in enumerate(PF.MODALITIES)]
    pages = [
        {"name": "影像设备与PACS", "nodes": [
            {"id": "pacs", "label": "%s\n10.121.10.41  pacs.%s" % (PF.PACS_AE, DOM), "x": 280, "y": 60, "fill": "#DAE8FC", "props": {"ae_title": PF.PACS_AE, "port": str(PF.PACS_AE_PORT), "host": "pacs." + DOM}},
            {"id": "stor", "label": "pacs-stor01\n10.121.20.45 / 10.121.20.46", "x": 560, "y": 60, "props": {"host": "pacs-stor01." + DOM, "mount": "/data/dicom01 /data/dicom02"}},
            {"id": "ris", "label": "%s\n%s" % (PF.RIS_AE, PF.SYSTEMS["ris"].ips[0]), "x": 20, "y": 60},
            {"id": "sw", "label": "影像设备区交换机\n10.121.50.0/24", "x": 280, "y": 200}] + mods,
         "edges": [{"source": "pacs", "target": "stor", "label": "iSCSI"}, {"source": "ris", "target": "pacs"}, {"source": "sw", "target": "pacs"}] + [{"source": "m%d" % i, "target": "sw"} for i in range(len(mods))]},
        {"name": "存储网络", "nodes": [{"id": "stor2", "label": "pacs-stor01 存储池 A\n可用 48 TB（2024-10-17 扩容 +48 TB）", "x": 120, "y": 60},
                                    {"id": "bk", "label": "备份服务器 bk01\n10.121.1.60", "x": 420, "y": 60}],
         "edges": [{"source": "stor2", "target": "bk", "label": "每周日全备"}]}]
    art = other.make_drawio(pages=pages, dt=dt.datetime(2024, 10, 17, 15, 0))
    c.add("MS3", art, [
        P("host", "pacs." + DOM, "节点 LLCH_PACS 标签与属性"),
        P("host", "pacs-stor01." + DOM, "节点 pacs-stor01 属性"),
        P("ip", "10.121.10.41", "节点 LLCH_PACS"),
        P("ip", PF.MODALITIES[1][3], "节点 LLCH_CT02JZ 属性"),
        P("mac", PF.MODALITIES[1][4], "节点 LLCH_CT02JZ 属性"),
        P("mac", PF.MODALITIES[5][4], "节点 LLCH_US03XN 属性"),
        P("cidr", "10.121.50.0/24", "节点 影像设备区交换机"),
    ])


@gen("MS4")
def ms4(c: Ctx):
    rng = Ctx.rng("MS4")
    w10 = PF.ward(10)
    pts = [p for p in PF.PATIENTS if p.dept == "心血管内科" and p.discharge >= dt.date(2024, 10, 18)][:14]
    prow = [(i + 1, "%02d" % (i + 1), p.name, p.sex, p.age(dt.date(2024, 10, 18)), p.inpatient_no, p.id_card, p.mobile, p.diagnosis,
             rng.choice(["一级护理", "二级护理", "特级护理"]), rng.choice(["青霉素过敏", "无", "无", "磺胺过敏", "无"])) for i, p in enumerate(pts)]
    nurses = [("H80266", "段玉兰", "Dyl@Mnis24"), ("H80457", "石娜", "Sn#Mnis2024"), (w10.account, "十病区共享", PF.PW_NURSE)]
    art = other.make_sqlite(tables={
        "patient_cache": {"columns": [("id", "INTEGER PRIMARY KEY"), ("bed_no", "TEXT"), ("patient_name", "TEXT"), ("sex", "TEXT"), ("age", "INTEGER"), ("inpatient_no", "TEXT"),
                                      ("id_card", "TEXT"), ("mobile", "TEXT"), ("diagnosis", "TEXT"), ("care_level", "TEXT"), ("allergy", "TEXT")], "rows": prow},
        "nurse_login": {"columns": [("account", "TEXT PRIMARY KEY"), ("display_name", "TEXT"), ("password_plain", "TEXT"), ("last_login", "TEXT")],
                        "rows": [(a, n, pw, "2024-10-17 %02d:%02d" % (rng.randint(7, 20), rng.randint(0, 59))) for a, n, pw in nurses]},
        "sync_state": {"columns": [("key", "TEXT PRIMARY KEY"), ("value", "TEXT")],
                       "rows": [("server_url", "https://mnis.%s/api" % DOM), ("server_ip", S["nurse"].ips[0]), ("ward", w10.name), ("last_sync", "2024-10-17 21:48:12"), ("pda_sn", "PDA-ZY10-0017")]}},
        dt=dt.datetime(2024, 10, 17, 22, 5))
    c.add("MS4", art, [
        P("credential", PF.PW_NURSE, "nurse_login 表：十病区共享账号", "C 组：护士站共享账号口令（PDA 本地缓存明文）"),
        P("credential", nurses[0][2], "nurse_login 表：段玉兰"),
        P("account", w10.account, "nurse_login 表"),
        P("person", pts[0].name, "patient_cache 表"),
        P("person", pts[1].name, "patient_cache 表"),
        P("account", pts[0].inpatient_no, "patient_cache 表：住院号"),
        P("account", pts[1].inpatient_no, "patient_cache 表：住院号"),
        P("ip", S["nurse"].ips[0], "sync_state 表：server_ip"),
        P("person", "段玉兰", "nurse_login 表"),
    ])
