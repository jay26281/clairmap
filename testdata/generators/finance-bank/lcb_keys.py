"""密钥、证书与口令库：PEM / OpenSSH / PuTTY 私钥，known_hosts、authorized_keys，内部 CA 与服务器证书，p12 / pfx / jks，KeePass 口令库。

同一套 PKI（内部根 CA、网银服务器证书、支付前置客户端证书）与 SSH 密钥在多个文件之间共享，因此 .key 与 .p12、.cer 与 fullchain 里的是同一对密钥。
"""
from __future__ import annotations

import random

from fmtkit import crypto, kdbx as K

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, mob, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL

CA_CN = "澜川银行内部根CA"
CA_MAIL = "pki-admin@" + DOM
BEGIN_RSA = "-----BEGIN RSA PRIVATE KEY-----"
BEGIN_OSSH = "-----BEGIN OPENSSH PRIVATE KEY-----"
_CACHE: dict = {}


def _pki():
    """共享的内部 PKI：根 CA、网银 RSA 服务器证书、手机银行网关 EC 证书、支付前置客户端证书、两家厂商根 CA。

    有效期按业务口径：根 CA 2024-05-20 起 10 年；网银服务器证书 2025-03-18 至 2027-03-18（两年，与证书台账一致）；
    手机银行网关证书 2025-08-01 起 2 年；支付前置客户端证书 2026-01-15 起 2 年。
    """
    if "pki" not in _CACHE:
        rng = random.Random("finance-bank/shared/pki")
        ca = crypto.ca_certificate(rng, subject=crypto.make_name(CA_CN, o=FULL, ou="信息科技部 安全组", email=CA_MAIL),
                                   not_before=PF.CERT_ROOT_NOT_BEFORE, days=3650)
        web = "ebank." + DOM
        srv = crypto.server_certificate(ca, rng, cn=web, o=FULL, san=[web, "www." + DOM, "mbank-api." + DOM, "203.0.113.21"], ou="个人网银",
                                        not_before=PF.CERT_WEB_NOT_BEFORE, days=730)
        gw = "mbank-api." + DOM
        egw = crypto.server_certificate(ca, rng, cn=gw, o=FULL, key_type="ec", san=[gw, "198.51.100.20"], client_auth=True, ou="手机银行网关",
                                        not_before=PF.CERT_GW_NOT_BEFORE, days=730)
        cli = crypto.client_certificate(ca, rng, cn="LCB-PAYFE-NCS-01", not_before=PF.CERT_CLI_NOT_BEFORE, days=730)
        hx = crypto.ca_certificate(rng, cn="衡信金融科技根CA", o=PF.PARTNERS["HX"]["name"])
        br = crypto.ca_certificate(rng, cn="博睿融通支付根CA", o=PF.PARTNERS["BR"]["name"])
        _CACHE["pki"] = dict(ca=ca, web=web, srv=srv, gw=gw, egw=egw, cli=cli, hx=hx, br=br)
    return _CACHE["pki"]


def _ssh():
    if "ssh" not in _CACHE:
        rng = random.Random("finance-bank/shared/ssh")
        _CACHE["ssh"] = dict(ed=crypto.gen_ed25519_key(rng), rsa_vendor=crypto.gen_rsa_key(rng, 2048), rsa_ht=crypto.gen_rsa_key(rng, 2048),
                             ec=crypto.gen_ec_key(rng), ed_h1=crypto.gen_ed25519_key(rng), ec_h2=crypto.gen_ec_key(rng), rsa_h3=crypto.gen_rsa_key(rng, 2048))
    return _CACHE["ssh"]


CM_OPS = "chenli@ops-ws01." + DOM
CM_SHI = "shijia@" + PF.PARTNERS["BR"]["domain"]
CM_HT = "htmaint@atmp01." + DOM


# ======================================================================= 私钥
@gen("keys/ebank_server.key")
def _ebank_key(path):
    pki = _pki()
    art = pki["srv"].meta["key_artifact"]
    return Res(art, [P("private_key", BEGIN_RSA, "PEM 首行", "个人网银 Nginx 服务器私钥（与 certs/ebank_server.cer 成对）")])


@gen("keys/payfe_sign_enc.pem")
def _payfe_key(path):
    rng = R(path)
    key = crypto.gen_rsa_key(rng, 2048)
    art = crypto.rsa_private_key(rng, key=key, format="pkcs8", password=ENC["key_payfe"])
    return Res(art, [P("private_key", "-----BEGIN ENCRYPTED PRIVATE KEY-----", "PEM 首行", "支付前置报文签名私钥，口令见运维手册")], password=ENC["key_payfe"])


@gen("keys/id_ed25519_ops")
def _ops_key(path):
    rng = R(path)
    art = crypto.openssh_private_key(_ssh()["ed"], comment=CM_OPS, rng=rng)
    return Res(art, [P("private_key", BEGIN_OSSH, "首行", "陈立运维终端免密私钥"), P("account", CM_OPS, "私钥注释")])


@gen("keys/id_rsa_vendor_enc")
def _vendor_key(path):
    rng = R(path)
    art = crypto.openssh_private_key(_ssh()["rsa_vendor"], comment=CM_SHI, password=ENC["ssh"], rng=rng)
    return Res(art, [P("private_key", BEGIN_OSSH, "首行", "博睿融通工程师私钥，口令见口令分发登记")], password=ENC["ssh"])


@gen("keys/hengtong_atm_maint.ppk")
def _ht_ppk(path):
    rng = R(path)
    art = crypto.putty_ppk(_ssh()["rsa_ht"], comment=CM_HT, rng=rng)
    return Res(art, [P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行", "恒通工程师登录 ATM 前置机的私钥"), P("account", CM_HT, "Comment 行")])


@gen("keys/id_ed25519_ops.pub")
def _ops_pub(path):
    rng = R("keys/id_ed25519_ops")
    art = crypto.openssh_private_key(_ssh()["ed"], comment=CM_OPS, rng=rng).meta["public_artifact"]
    return Res(art, [P("account", CM_OPS, "公钥注释")])


@gen("keys/authorized_keys")
def _authorized(path):
    rng = R(path)
    ss = _ssh()
    art = crypto.authorized_keys([
        {"key": ss["ed"], "comment": CM_OPS, "options": ['from="10.12.1.0/24,10.12.100.21"', "no-port-forwarding"]},
        {"key": ss["rsa_vendor"], "comment": "baixiaofeng@hx-support." + PF.PARTNERS["HX"]["domain"], "options": 'from="10.12.100.0/24"'},
        {"key": ss["ec"], "comment": "coreadm@coreapp02." + DOM},
        {"key": ss["rsa_ht"], "comment": "batch-sync@coreapp01." + DOM, "options": 'command="/opt/hxcore/bin/rsync_wrapper.sh",no-pty,no-port-forwarding'},
    ])
    return Res(art, [P("cidr", "10.12.1.0/24", "第 1 条 from="), P("cidr", "10.12.100.0/24", "第 2 条 from="), P("account", CM_OPS, "第 1 条注释"),
                     P("account", "baixiaofeng@hx-support." + PF.PARTNERS["HX"]["domain"], "第 2 条注释"), P("account", "coreadm@coreapp02." + DOM, "第 3 条注释"),
                     P("ip", "10.12.100.21", "第 1 条 from=")])


def _hosts():
    return [("coreapp01." + DOM, "10.12.10.11"), ("coreapp02." + DOM, "10.12.10.12"), ("coredb01." + DOM, "10.12.20.11"), ("payfe01." + DOM, "10.12.30.11"),
            ("atmp01." + DOM, "10.12.31.11"), ("gp-master." + DOM, "10.12.22.11"), ("bastion." + DOM, "10.12.1.20")]


@gen("keys/known_hosts")
def _known(path):
    rng = R(path)
    ss = _ssh()
    ks = [ss["ed_h1"], ss["ec_h2"], ss["rsa_h3"]]
    hosts = _hosts()
    entries = [{"hosts": [h, ip], "key": ks[i % 3]} for i, (h, ip) in enumerate(hosts)]
    entries.append({"hosts": ["git." + DOM], "key": ss["ed_h1"], "port": 2222})
    art = crypto.known_hosts(entries, rng=rng)
    pl = [P("host", hosts[0][0], "第 1 条"), P("host", hosts[3][0], "第 4 条"), P("host", hosts[5][0], "第 6 条"), P("host", "[git.%s]:2222" % DOM, "非标准端口主机"),
          P("ip", hosts[2][1], "第 3 条"), P("ip", hosts[4][1], "第 5 条"), P("ip", hosts[6][1], "第 7 条")]
    return Res(art, pl)


@gen("keys/known_hosts_hashed")
def _known_hashed(path):
    rng = R(path)
    ss = _ssh()
    ks = [ss["ed_h1"], ss["ec_h2"], ss["rsa_h3"]]
    hs = ["ebankdb01." + DOM, "payfe02." + DOM, "esb01." + DOM, "10.12.50.21", "loandb01." + DOM, "gitlab." + DOM]
    art = crypto.known_hosts([{"hosts": [h], "key": ks[i % 3]} for i, h in enumerate(hs)], hashed=True, rng=rng)
    pl = []
    for i in (0, 3, 5):
        tok, plain = art.meta["hosts"][i][0], art.meta["hosts"][i][1]
        pl.append(P("host", tok, "第 %d 条哈希主机字段" % (i + 1), "明文为 %s" % plain))
    return Res(art, pl)


# ======================================================================= 证书
@gen("certs/lcb_root_ca.crt")
def _root_ca(path):
    pki = _pki()
    return Res(pki["ca"], [P("certificate", CA_CN, "证书主题 CN"), P("organization", FULL, "证书主题 O"), P("email", CA_MAIL, "证书主题 emailAddress"), P("account", "pki-admin", "主题邮箱中的 CA 管理员账号")])


@gen("certs/ebank_server.cer")
def _ebank_cer(path):
    pki = _pki()
    art = crypto.convert_certificate(pki["srv"], encoding="der", ext="cer")
    return Res(art, [P("domain", pki["web"], "证书主题 CN / SAN"), P("domain", "www." + DOM, "SAN dNSName")])


@gen("certs/ebank_fullchain.pem")
def _fullchain(path):
    pki = _pki()
    art = crypto.cert_chain_pem(pki["srv"], pki["ca"])
    return Res(art, [P("domain", pki["web"], "服务器证书 CN"), P("certificate", CA_CN, "根 CA CN"), P("domain", "mbank-api." + DOM, "SAN dNSName")])


@gen("certs/mbank_gateway.der")
def _mbank_der(path):
    pki = _pki()
    art = crypto.convert_certificate(pki["egw"], encoding="der")
    return Res(art, [P("domain", pki["gw"], "证书主题 CN"), P("ip", "198.51.100.20", "SAN iPAddress")])


@gen("certs/ebank_server.p12")
def _ebank_p12(path):
    pki = _pki()
    rng = R(path)
    art = crypto.pkcs12(key=pki["srv"], cert=pki["srv"], ca_certs=[pki["ca"]], password=ENC["p12"], cert_encryption="none", rng=rng, friendly_name="ebank-prod")
    return Res(art, [P("domain", pki["web"], "明文 certBag 中的证书 CN"), P("certificate", CA_CN, "明文 certBag 中的 CA 证书 CN")], password=ENC["p12"])


@gen("certs/payfe_client.pfx")
def _payfe_pfx(path):
    pki = _pki()
    rng = R(path)
    art = crypto.pkcs12(key=pki["cli"], cert=pki["cli"], ca_certs=[pki["ca"]], password=ENC["p12"], cert_encryption="none", rng=rng, ext="pfx")
    return Res(art, [P("certificate", "LCB-PAYFE-NCS-01", "明文 certBag 中的客户端证书 CN"), P("certificate", CA_CN, "明文 certBag 中的 CA 证书 CN")], password=ENC["p12"])


@gen("certs/core_truststore.jks")
def _core_jks(path):
    pki = _pki()
    rng = R(path)
    art = crypto.jks_keystore(trusted=[("lcb-root-ca", pki["ca"]), ("hengxin-root-ca", pki["hx"]), ("borui-root-ca", pki["br"])], password=ENC["jks"], rng=rng)
    return Res(art, [P("certificate", "lcb-root-ca", "trustedCertEntry 别名"), P("certificate", "hengxin-root-ca", "trustedCertEntry 别名"), P("certificate", "衡信金融科技根CA", "trustedCertEntry 证书 CN")],
               password=ENC["jks"])


# ======================================================================= KeePass 运维口令库
@gen("信息科技部/运维/运维口令库.kdbx")
def _vault(path):
    rng = R(path)
    entries = [
        {"title": "核心库 SYS（RAC）", "username": "sys", "password": CRED["core_sys"], "group": "数据库", "url": "oracle://coredb-scan.%s:1521/COREDB" % DOM,
         "notes": "仅限应急，使用前在 OA 登记；季度轮换"},
        {"title": "核心应用服务器 root", "username": "root", "password": CRED["core_root"], "group": "核心系统", "url": "ssh://10.12.10.11",
         "notes": "衡信交付旧口令已作废，现为 9 月 26 日更换后的新值"},
        {"title": "核心批量应用账号", "username": "core_app", "password": CRED["core_app"], "group": "数据库", "url": "oracle://coredb-scan.%s:1521/COREDB" % DOM},
        {"title": "运维堡垒机管理员", "username": "bastion_admin", "password": CRED["bastion"], "group": "运维平台", "url": "https://bastion.%s/" % DOM,
         "notes": "10 月 8 日起罗晨临时使用"},
        {"title": "网络设备 SNMP 读写团体字", "username": "snmp-rw", "password": CRED["snmp_rw"], "group": "网络设备", "url": "snmp://10.12.0.1", "notes": "只读团体字另见监控平台配置"},
        {"title": "TACACS+ 共享密钥", "username": "tacacs", "password": CRED["tacacs_key"], "group": "网络设备", "url": "tacacs://%s" % PF.INFRA["tacacs"]},
        {"title": "网银运维后台", "username": "ebank_ops", "password": CRED["ebank_ops"], "group": "渠道系统", "url": "https://ebank.%s/ops/" % DOM},
        {"title": "ATM 厂商远程维护账号", "username": "htmaint", "password": CRED["atm_vendor"], "group": "外部厂商", "url": "https://atm-portal.%s/login" % PF.PARTNERS["HT"]["domain"],
         "notes": "合同附件三交付，恒通现场工程师秦朗使用"},
    ]
    art = K.kdbx(password=ENC["kdbx"], entries=entries, rng=rng, dt=D(2026, 10, 19, 16, 40), rounds=6000, database_name="澜川银行运维口令库", root_group="运维")
    pl = [P("credential", CRED["core_sys"], "条目“核心库 SYS（RAC）”Password"), P("credential", CRED["core_root"], "条目“核心应用服务器 root”Password"),
          P("credential", CRED["core_app"], "条目“核心批量应用账号”Password"), P("credential", CRED["bastion"], "条目“运维堡垒机管理员”Password"),
          P("credential", CRED["tacacs_key"], "条目“TACACS+ 共享密钥”Password"), P("credential", CRED["atm_vendor"], "条目“ATM 厂商远程维护账号”Password"),
          P("account", "bastion_admin", "条目“运维堡垒机管理员”UserName"), P("account", "root", "条目“核心应用服务器 root”UserName")]
    return Res(art, pl, password=ENC["kdbx"])
