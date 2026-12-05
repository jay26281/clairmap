"""运维连接配置、网络设备配置与远程工具会话：rdp / ovpn / WireGuard / ssh_config / tnsnames / odbc.ini，四种厂商风格的设备配置，Xshell / SecureCRT / MobaXterm / FinalShell / Navicat。"""
from __future__ import annotations

import datetime as dt

from fmtkit import opsfmt as O

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, mob, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL


def _stored(art, field_part, account=None):
    for c in art.meta["credentials"]:
        if field_part in c["field"] and (account is None or c.get("account") == account):
            return c["stored"]
    raise KeyError(field_part)


# ======================================================================= 远程桌面（UTF-16 + CRLF）
@gen("配置/远程桌面/核心批量服务器_coreapp01.rdp")
def _rdp(path):
    rng = R(path)
    art = O.write_rdp(full_address="10.12.10.18:3389", username="xujianing-adm", domain="LANCHUAN", password="Dom#Adm2026q3", gateway="rdgw." + DOM,
                      settings={"screen mode id": 2, "desktopwidth": 1920, "desktopheight": 1080, "drivestoredirect": "C:\\;", "prompt for credentials": 0},
                      description="核心批量文件交换服务器（Windows，与 coreapp01 同机柜），许嘉宁保存的域管理员连接", rng=rng)
    blob = art.meta["credentials"][0]["stored"]
    pl = [P("ip", "10.12.10.18", "full address"), P("account", "LANCHUAN\\xujianing-adm", "username"), P("host", "rdgw." + DOM, "gatewayhostname"),
          P("password_hash", blob, "password 51:b（DPAPI 密文）")]
    return Res(art, pl)


# ======================================================================= SSL VPN 客户端（陈立）
@gen("配置/vpn/lanchuan-sslvpn-chenli.ovpn")
def _ovpn(path):
    import random as _random

    from fmtkit import crypto

    import lcb_keys
    rng = R(path)
    pw = "Chenli#Vpn2026"
    pki = lcb_keys._pki()
    krng = _random.Random("finance-bank/ovpn/chenli-client-key")
    key_art = crypto.rsa_private_key(krng, key=crypto.gen_rsa_key(krng, 2048), format="pkcs8")
    cert = crypto.client_certificate(pki["ca"], rng, cn="chenli@" + DOM, o=FULL, ou="信息科技部 系统运维组", email="chenli@" + DOM)
    art = O.write_ovpn(remote=PF.VPN["ssl"], port=443, proto="tcp", auth_user_pass=("chenli", pw), cipher="AES-256-GCM", auth="SHA256",
                       ca=pki["ca"].data.decode(), cert=cert.data.decode(), key=key_art.data.decode(),
                       extra_lines=["route 10.12.0.0 255.255.0.0", "dhcp-option DNS %s" % PF.INFRA["dns1"]],
                       comments=["澜川银行 SSL VPN 客户端配置（陈立，2026-08 申请，用于夜间应急接入）", "服务端公网地址 %s，地址池 %s" % (PF.VPN["ssl_ip"], PF.VPN["pool"])], rng=rng)
    pl = [P("credential", pw, "<auth-user-pass> 内联块"), P("account", "chenli", "<auth-user-pass> 内联块"), P("host", PF.VPN["ssl"], "remote"),
          P("ip", PF.VPN["ssl_ip"], "头部注释"), P("cidr", PF.VPN["pool"], "头部注释"), P("private_key", "-----BEGIN PRIVATE KEY-----", "<key> 内联块", "陈立 VPN 客户端私钥（PKCS#8 未加密）"),
          P("private_key", "-----BEGIN OpenVPN Static key V1-----", "<tls-auth> 内联块")]
    return Res(art, pl)


# ======================================================================= WireGuard（发给恒通工程师，含私钥）
@gen("配置/vpn/wg-hengtong-atm.conf")
def _wg(path):
    rng = R(path)
    art = O.write_wireguard(interface={"address": "10.12.241.11/32", "dns": PF.INFRA["dns1"], "listen_port": 51821},
                            peers=[{"name": "LCB-WG-GW01 澜川银行 ATM 运维接入点", "endpoint": "%s:51820" % PF.VPN["wg"], "allowed_ips": ["10.12.31.0/24"],
                                    "preshared_key": True, "persistent_keepalive": 25}],
                            comments=["恒通自助秦朗 ATM 远程运维（2026-10-12 开通），仅允许访问 ATM 前置区 10.12.31.0/24", "接入点公网地址 %s" % PF.VPN["wg_ip"]], rng=rng)
    k = art.meta["keys"]
    pl = [P("private_key", k["interface"]["private_key"], "[Interface] PrivateKey"), P("credential", k["peer0"]["preshared_key"], "[Peer] PresharedKey"),
          P("host", PF.VPN["wg"], "Endpoint"), P("ip", "10.12.241.11", "Address"), P("cidr", "10.12.31.0/24", "AllowedIPs"), P("ip", PF.VPN["wg_ip"], "头部注释")]
    return Res(art, pl)


# ======================================================================= ssh config（罗晨）
@gen("配置/ssh/config")
def _ssh_config(path):
    art = O.write_ssh_config(
        global_options={"ServerAliveInterval": 30, "ServerAliveCountMax": 4, "HashKnownHosts": "yes"},
        hosts=[{"host": "jump", "hostname": "bastion." + DOM, "user": "luochen", "port": 2222, "comment": "堡垒机，先登这里再跳转；本地口令备忘 Luo#Jump2026（别人别用）"},
               {"host": "os-ctl01", "hostname": "10.12.60.11", "user": "root", "proxy_jump": "jump", "identity_file": "~/.ssh/id_ed25519_cloud", "comment": "私有云控制节点，root 免密"},
               {"host": "os-ctl02", "hostname": "10.12.60.12", "user": "root", "proxy_jump": "jump", "identity_file": "~/.ssh/id_ed25519_cloud"},
               {"host": "mq01", "hostname": "10.12.30.21", "user": "mqadmin", "proxy_jump": "jump", "comment": "支付前置 MQ 节点"},
               {"host": "tpl-build", "hostname": "10.12.14.40", "user": "root", "proxy_jump": "jump", "local_forward": "8081 127.0.0.1:8081", "comment": "模板镜像构建机"},
               {"host": "*.lanchuan-bank.example", "user": "luochen", "identity_file": "~/.ssh/id_ed25519"}],
        comments=["罗晨运维终端 ~/.ssh/config（中间件与云平台）"])
    pl = [P("credential", "Luo#Jump2026", "Host jump 前的注释"), P("host", "bastion." + DOM, "Host jump HostName"), P("account", "luochen", "User"), P("account", "root", "Host os-ctl01 User"),
          P("ip", "10.12.60.11", "Host os-ctl01"), P("ip", "10.12.30.21", "Host mq01"), P("ip", "10.12.14.40", "Host tpl-build"), P("account", "mqadmin", "Host mq01 User")]
    return Res(art, pl)


# ======================================================================= tnsnames.ora（DBA 终端）
@gen("配置/oracle/tnsnames.ora")
def _tns(path):
    core, tl, loan, pay, crs = S["CORE"], S["TELLER"], S["LOAN"], S["PAYFE"], S["CREDIT"]
    art = O.write_tnsnames(
        entries=[{"alias": "COREDB", "service_name": "COREDB", "hosts": [(core["db_hosts"][0], 1521), (core["db_hosts"][1], 1521)], "load_balance": True, "failover": True},
                 {"alias": "COREDB_SCAN", "host": core["db_scan"], "port": 1521, "service_name": "COREDB"},
                 {"alias": "COREDR", "host": PF.DR["scan"], "port": 1521, "service_name": "COREDR"},
                 {"alias": "TLRDB", "host": tl["db_hosts"][0], "port": 1521, "service_name": "TLRDB"},
                 {"alias": "LOANDB", "host": loan["db_hosts"][0], "port": 1521, "service_name": "LOANDB"},
                 {"alias": "PAYDB", "host": pay["db_hosts"][0], "port": 1521, "service_name": "PAYDB"},
                 {"alias": "CRSDB", "host": crs["db_hosts"][0], "port": 1521, "service_name": "CRSDB"}],
        comments=["何文斌 DBA 终端 tnsnames.ora（2026-10 更新，新增 COREDR 灾备别名）", "只读核对账号：core_ro / Core#Ro2026q4（仅 core 模式下 SELECT），用于演练时比对主备数据",
                  "柜面库只读账号 tlr_ro / Tlr#Ro2026q4；信贷库只读账号 loan_ro / Loan#Ro2026q4"])
    pl = [P("credential", "Core#Ro2026q4", "头部注释"), P("account", "core_ro", "头部注释"), P("credential", "Tlr#Ro2026q4", "头部注释"), P("account", "tlr_ro", "头部注释"),
          P("credential", "Loan#Ro2026q4", "头部注释"), P("host", core["db_scan"], "COREDB_SCAN"), P("host", PF.DR["scan"], "COREDR"), P("ip", core["db_hosts"][0], "COREDB 地址列表"),
          P("ip", tl["db_hosts"][0], "TLRDB"), P("ip", loan["db_hosts"][0], "LOANDB"), P("ip", pay["db_hosts"][0], "PAYDB")]
    return Res(art, pl)


# ======================================================================= odbc.ini（报表服务器）
@gen("配置/odbc/odbc.ini")
def _odbc(path):
    edw, aml, atm = S["EDW"], S["AML"], S["ATMP"]
    art = O.write_odbc_ini(
        dsns=[{"name": "EDW_GP", "driver": "/usr/lib64/psqlodbcw.so", "description": "数据仓库 Greenplum 6（报表取数）", "server": edw["db_hosts"][0], "port": 5432, "database": edw["db_name"],
               "uid": edw["db_user"], "pwd": edw["db_pw"]},
              {"name": "AML_PG", "driver": "/usr/lib64/psqlodbcw.so", "description": "反洗钱库只读副本", "server": aml["db_hosts"][0], "port": 5432, "database": aml["db_name"],
               "uid": "aml_rpt", "pwd": "Lcb#RptAml26"},
              {"name": "ATM_MSSQL", "driver": "ODBC Driver 17 for SQL Server", "description": "ATM 前置库报表账号", "server": atm["db_hosts"][0], "port": 1433, "database": atm["db_name"],
               "uid": "atm_rpt", "pwd": "Lcb#RptAtm26"}],
        comments=["报表服务器 rpt01（10.12.13.35）unixODBC 配置，由数据仓库组孙梓涵维护"])
    pl = [P("credential", edw["db_pw"], "DSN EDW_GP PWD"), P("credential", "Lcb#RptAml26", "DSN AML_PG PWD"), P("credential", "Lcb#RptAtm26", "DSN ATM_MSSQL PWD"),
          P("account", edw["db_user"], "DSN EDW_GP UID"), P("account", "aml_rpt", "DSN AML_PG UID"), P("ip", edw["db_hosts"][0], "DSN EDW_GP"), P("ip", aml["db_hosts"][0], "DSN AML_PG"),
          P("ip", "10.12.13.35", "头部注释"), P("person", "孙梓涵", "头部注释")]
    return Res(art, pl)


# ======================================================================= 网络设备配置
@gen("网络设备/LCB-WAN-RTR01_running-config.cfg")
def _cisco(path):
    rng = R(path)
    brs = PF.BRANCHES
    ifs = [{"name": "GigabitEthernet0/0/%d" % i, "description": "TO-%s-%s" % (b[0], b[1]), "address": "10.12.120.%d/30" % (1 + 4 * i)} for i, b in enumerate(brs)]
    ifs.append({"name": "GigabitEthernet0/1/0", "description": "TO-LCB-CORE-SW01", "address": "10.12.0.31/24"})
    art = O.write_cisco_ios(
        hostname="LCB-WAN-RTR01", users=[{"name": "tangyue", "password": "Tang#Wan2026", "privilege": 15, "type": 9}, {"name": "netops", "password": "NetOps#Wan2026", "privilege": 15, "type": 5}],
        enable_secret="Enable#Wan2026", enable_secret_type=9, interfaces=ifs,
        acls=[{"name": "MGMT-ACCESS", "type": "extended", "rules": [{"action": "permit", "protocol": "tcp", "src": "10.12.1.0/24", "dst": "any", "dst_port": 22, "remark": "运维管理区"},
                                                                    {"action": "permit", "protocol": "tcp", "src": "10.12.100.0/24", "dst": "any", "dst_port": 22},
                                                                    {"action": "deny", "protocol": "ip", "src": "any", "dst": "any", "log": True}]}],
        snmp=[{"community": CRED["snmp_ro"], "access": "RO", "acl": "MGMT-ACCESS"}, {"community": CRED["snmp_rw"], "access": "RW", "acl": "MGMT-ACCESS"}],
        vty_password="Vty#Wan2026", vty_acl="MGMT-ACCESS", domain=DOM, ntp_servers=[PF.INFRA["ntp"]], logging_hosts=[PF.INFRA["syslog"]],
        tacacs={"name": "LCB-TAC1", "address": PF.INFRA["tacacs"], "key": CRED["tacacs_key"]}, banner="澜川银行广域网路由器，未经授权禁止访问，所有操作均被审计",
        dt=D(2026, 10, 16, 18, 5), rng=rng)
    pl = [P("credential", CRED["snmp_ro"], "snmp-server community RO", "监控 SNMP 只读团体字"), P("credential", CRED["snmp_rw"], "snmp-server community RW"),
          P("password_hash", _stored(art, "enable secret"), "enable secret 9"), P("password_hash", _stored(art, "username tangyue"), "username tangyue secret 9"),
          P("password_hash", _stored(art, "username netops"), "username netops secret 5"),
          P("password_hash", _stored(art, "tacacs key"), "tacacs-server key 7（可逆编码）"),
          P("password_hash", _stored(art, "line vty password"), "line vty password 7（可逆编码）"),
          P("account", "tangyue", "username"), P("account", "netops", "username"), P("host", "LCB-WAN-RTR01", "hostname"),
          P("ip", PF.INFRA["tacacs"], "tacacs server"), P("ip", PF.INFRA["syslog"], "logging host"),
          P("ip", "10.12.0.31", "GigabitEthernet0/1/0"), P("domain", DOM, "ip domain name")]
    return Res(art, pl)


@gen("网络设备/LCB-CORE-SW01_current-config.cfg")
def _huawei(path):
    rng = R(path)
    ifs = [{"name": "Vlanif10", "description": "CORE-BIZ-GW", "address": "10.12.10.1/24"}, {"name": "Vlanif20", "description": "ORACLE-DB-GW", "address": "10.12.20.1/24"},
           {"name": "Vlanif30", "description": "PAYFE-GW", "address": "10.12.30.1/24"}, {"name": "MEth0/0/1", "description": "MGMT", "address": "10.12.0.1/24"}]
    art = O.write_huawei_vrp(
        sysname="LCB-CORE-SW01", users=[{"name": "songzixuan", "password": "Song#Core2026", "privilege": 15, "service_types": ["ssh", "terminal"], "store": "cipher"},
                                       {"name": "monitor", "password": "Mon#Core2026ro", "privilege": 1, "service_types": ["ssh"], "store": "irreversible"}],
        super_password="Super#Core2026", interfaces=ifs,
        acls=[{"number": 2000, "rules": [{"action": "permit", "src": "10.12.1.0/24"}, {"action": "permit", "src": "10.12.100.0/24"}, {"action": "deny", "src": "any"}]}],
        snmp=[{"community": CRED["snmp_ro"], "access": "read", "acl": 2000}], vty_acl=2000, ntp_servers=[PF.INFRA["ntp"]],
        extra_lines=["#", "info-center loghost %s" % PF.INFRA["syslog"], "#"], dt=D(2026, 10, 16, 18, 20), rng=rng)
    pl = [P("password_hash", art.meta["credentials"][0]["stored"], "local-user songzixuan password cipher"),
          P("account", "songzixuan", "local-user"), P("host", "LCB-CORE-SW01", "sysname"), P("ip", "10.12.0.1", "MEth0/0/1"), P("ip", "10.12.30.1", "Vlanif30"),
          P("ip", PF.INFRA["ntp"], "ntp-service"), P("ip", PF.INFRA["syslog"], "info-center loghost")]
    return Res(art, pl)


@gen("网络设备/LCB-DC-AGG01_current-config.cfg")
def _h3c(path):
    rng = R(path)
    ifs = [{"name": "Vlan-interface50", "description": "DMZ-GW", "address": "10.12.50.2/24"}, {"name": "Vlan-interface31", "description": "ATM-FRONT-GW", "address": "10.12.31.2/24"},
           {"name": "M-GigabitEthernet0/0/0", "description": "MGMT", "address": "10.12.0.11/24"}]
    art = O.write_h3c_comware(
        sysname="LCB-DC-AGG01", users=[{"name": "tangyue", "password": "Tang#Agg2026", "role": "network-admin", "service_types": ["ssh", "terminal"], "store": "hash"},
                                      {"name": "cfgbackup", "password": "CfgBak#Agg2026", "role": "network-operator", "service_types": ["ftp"], "store": "simple"}],
        super_password="Super#Agg2026", interfaces=ifs,
        acls=[{"number": 2000, "rules": [{"action": "permit", "src": "10.12.1.0/24"}, {"action": "deny", "src": "any"}]}],
        snmp=[{"community": "AggMon#Ro26", "access": "read", "acl": 2000}], vty_acl=2000, extra_lines=["#", "ftp server enable", "#", "ntp-service unicast-server %s" % PF.INFRA["ntp"]], rng=rng)
    pl = [P("credential", "CfgBak#Agg2026", "local-user cfgbackup password simple", "配置备份 FTP 账号明文口令"), P("account", "cfgbackup", "local-user"), P("account", "tangyue", "local-user"),
          P("host", "LCB-DC-AGG01", "sysname"), P("ip", "10.12.0.11", "M-GigabitEthernet0/0/0"), P("ip", "10.12.31.2", "Vlan-interface31"), P("ip", PF.INFRA["ntp"], "ntp-service")]
    return Res(art, pl)


@gen("网络设备/LCB-FW-DMZ01_full-config.conf")
def _forti(path):
    rng = R(path)
    ifs = [{"name": "port1", "address": "10.12.0.21/24", "allowaccess": ["ping", "https", "ssh"], "alias": "MGMT", "role": "lan"},
           {"name": "port2", "address": "203.0.113.2/28", "allowaccess": ["ping"], "alias": "WAN-TELECOM", "role": "wan"},
           {"name": "port3", "address": "198.51.100.2/28", "allowaccess": ["ping"], "alias": "WAN-UNICOM", "role": "wan"},
           {"name": "port4", "address": "10.12.50.1/24", "allowaccess": ["ping"], "alias": "DMZ-EBANK", "role": "dmz"}]
    art = O.write_fortigate(
        hostname="LCB-FW-DMZ01", admins=[{"name": "fwadmin", "password": "Fw#Dmz2026admin", "profile": "super_admin", "trusthosts": ["10.12.1.0/24", "10.12.100.0/24"]},
                                         {"name": "audit_ro", "password": "Audit#Ro2026", "profile": "super_admin", "trusthosts": ["10.12.1.0/24"]}],
        interfaces=ifs,
        acls=[{"name": "EBANK-IN", "srcintf": "port2", "dstintf": "port4", "rules": [{"action": "accept", "protocol": "tcp", "src": "all", "dst": "203.0.113.21", "dst_port": 443}]},
              {"name": "MBANK-IN", "srcintf": "port3", "dstintf": "port4", "rules": [{"action": "accept", "protocol": "tcp", "src": "all", "dst": "203.0.113.22", "dst_port": 443}]}],
        snmp=[{"community": CRED["snmp_ro"], "hosts": [PF.INFRA["monitor"]]}],
        ipsec=[{"name": "TO-BRANCH-0108", "interface": "port2", "remote_gw": "192.0.2.108", "psk": "Ipsec#Br0108-2026"}],
        ldap=[{"name": "LCB-LDAP", "server": S["IAM"]["ldap_ip"], "dn": "dc=lanchuan-bank,dc=example", "username": S["IAM"]["bind_dn"], "password": S["IAM"]["bind_pw"]}],
        model="FG600E", fos_version="7.0.14", build="0601", rng=rng)
    pl = [P("credential", CRED["snmp_ro"], "config system snmp community", "监控 SNMP 只读团体字"), P("account", "fwadmin", "config system admin"), P("host", "LCB-FW-DMZ01", "set hostname"),
          P("ip", "10.12.0.21", "port1"), P("ip", "203.0.113.2", "port2"), P("ip", "198.51.100.2", "port3"), P("ip", PF.INFRA["monitor"], "snmp 主机"), P("ip", S["IAM"]["ldap_ip"], "config user ldap"),
          P("password_hash", art.meta["credentials"][0]["stored"], "set password ENC")]
    return Res(art, pl)


# ======================================================================= 远程工具会话
@gen("远程工具/Xshell/Sessions/coreapp01_root.xsh")
def _xsh(path):
    art = O.write_xshell_session(host="10.12.10.11", username="root", password=CRED["core_root"], description="核心应用服务器 coreapp01 root 会话，许嘉宁", version="7.0")
    pl = [P("account", "root", "[CONNECTION:AUTHENTICATION] UserName"), P("ip", "10.12.10.11", "[CONNECTION] Host"), P("password_hash", art.meta["credentials"][0]["stored"], "[CONNECTION:AUTHENTICATION] Password（RC4）")]
    return Res(art, pl)


@gen("远程工具/SecureCRT/Sessions/payfe01.ini")
def _securecrt(path):
    rng = R(path)
    art = O.write_securecrt_session(host="10.12.30.11", username="payops", password="PayOps#Host2026", description="支付前置 payfe01 应用节点，蒋鹏", rng=rng)
    pl = [P("account", "payops", "Username"), P("ip", "10.12.30.11", "Hostname"), P("password_hash", art.meta["credentials"][0]["stored"], 'S:"Password V2"'), P("person", "蒋鹏", "Description")]
    return Res(art, pl)


@gen("远程工具/MobaXterm/MobaXterm.ini")
def _moba(path):
    sess = [{"name": "核心应用01", "type": "ssh", "host": "10.12.10.11", "port": 22, "username": "coreadm", "password": "Hx#CoreAdm2026"},
            {"name": "网银应用01", "type": "ssh", "host": "10.12.50.21", "port": 22, "username": "ebank_ops", "password": CRED["ebank_ops"]},
            {"name": "ATM前置01", "type": "rdp", "host": "10.12.31.11", "port": 3389, "username": "administrator", "password": "AtmFe#Admin2026"},
            {"name": "报表服务器", "type": "ssh", "host": "10.12.13.35", "port": 22, "username": "rptadm", "password": "Rpt#Host2026"}]
    art = O.write_mobaxterm_ini(sessions=sess, master_password="Moba#Master2026", folder="生产环境")
    pl = [P("account", "coreadm", "[Bookmarks_1] 核心应用01"), P("account", "administrator", "[Bookmarks_1] ATM前置01"), P("ip", "10.12.10.11", "[Bookmarks_1]"), P("ip", "10.12.50.21", "[Bookmarks_1]"),
          P("ip", "10.12.31.11", "[Bookmarks_1]"), P("password_hash", art.meta["credentials"][0]["stored"], "[Passwords] ssh22:coreadm@10.12.10.11"), P("ip", "10.12.13.35", "[Bookmarks_1]")]
    return Res(art, pl)


@gen("远程工具/FinalShell/conn/finalshell_atmp01.json")
def _finalshell(path):
    rng = R(path)
    art = O.write_finalshell_conn(name="ATM前置应用 atmp01", host="10.12.31.11", username="atmadmin", password="AtmAdm#Ssh2026", description="谢玲维护的 ATM 前置机连接", dt=D(2026, 9, 12, 14, 30), rng=rng)
    pl = [P("account", "atmadmin", "user_name"), P("ip", "10.12.31.11", "host"), P("password_hash", art.meta["credentials"][0]["stored"], "password（FinalShell 密文）"), P("person", "谢玲", "description")]
    return Res(art, pl)


@gen("远程工具/Navicat/connections_prod.ncx")
def _navicat(path):
    core, eb, aml = S["CORE"], S["EBANK"], S["AML"]
    conns = [{"name": "核心库-COREDB", "type": "oracle", "host": core["db_scan"], "port": 1521, "username": "core_app", "password": CRED["core_app"], "database": "COREDB"},
             {"name": "网银库-ebankdb", "type": "mysql", "host": eb["db_hosts"][0], "port": 3306, "username": eb["db_user"], "password": eb["db_pw"], "database": eb["db_name"]},
             {"name": "反洗钱库-amldb", "type": "postgresql", "host": aml["db_hosts"][0], "port": 5432, "username": aml["db_user"], "password": aml["db_pw"], "database": aml["db_name"],
              "ssh": {"host": "bastion." + DOM, "port": 2222, "username": "hewenbin", "password": "He#Jump2026"}}]
    art = O.write_navicat_ncx(connections=conns)
    pl = [P("account", "core_app", "Connection 核心库-COREDB"), P("account", eb["db_user"], "Connection 网银库-ebankdb"), P("host", core["db_scan"], "Connection 核心库-COREDB"),
          P("ip", eb["db_hosts"][0], "Connection 网银库-ebankdb"), P("ip", aml["db_hosts"][0], "Connection 反洗钱库-amldb"), P("account", "hewenbin", "SSH_UserName")]
    cr = art.meta.get("credentials") or []
    if cr:
        pl.append(P("password_hash", cr[0]["stored"], "Connection 核心库-COREDB Password（可逆密文）"))
    return Res(art, pl)
