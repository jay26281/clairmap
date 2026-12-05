"""密钥与证书：内部 CA、TLS 证书与私钥、医保客户端证书、p12 / pfx / jks、OpenSSH / PuTTY 密钥、known_hosts、authorized_keys、KeePass 口令库。"""
from __future__ import annotations

import datetime as dt
import random

from fmtkit import crypto
from fmtkit import kdbx as KD
from fmtkit import pki, pubkey, sshkeys

from . import profile as PF
from .common import P, Ctx, gen, opens
from .plan import BY_KEY

person = PF.person
DOM = PF.DOMAIN
ORG = PF.ORG_FULL
CA_CN = "LLCH Internal Root CA"
CA_MAIL = "pki-admin@" + DOM
T0 = dt.datetime(2022, 3, 8, 9, 0, 0)

_CACHE = {}


def _ca():
    """内部根 CA（各密钥证书文件共用同一个 CA，签发关系真实）。"""
    if "ca" not in _CACHE:
        rng = Ctx.rng("K1")
        _CACHE["ca"] = pki.ca_certificate(rng, subject=pki.make_name(CA_CN, o=ORG, ou="信息科", email=CA_MAIL), not_before=T0, days=3650 + 365)
    return _CACHE["ca"]


def _ca_plants():
    return [P("certificate", CA_CN, "证书主题 CN"), P("organization", ORG, "证书主题 O"), P("email", CA_MAIL, "证书主题 emailAddress"),
            P("account", "pki-admin", "主题邮箱中的 CA 管理员账号"), P("domain", DOM, "主题邮箱 emailAddress 的域名部分")]


# ----------------------------------------------------------------------------------------------------------------
@gen("K1")
def k1(c: Ctx):
    c.add("K1", _ca(), _ca_plants())


@gen("K2")
def k2(c: Ctx):
    c.add("K2", pki.convert_certificate(_ca(), encoding="der", ext="cer"), _ca_plants()[:3] + _ca_plants()[4:])


def _ih_server():
    if "ih" not in _CACHE:
        rng = Ctx.rng("K3")
        _CACHE["ih"] = pki.server_certificate(_ca(), rng, cn="ih." + DOM, o=ORG, ou="信息科", san=["ih." + DOM, "ih-api." + DOM, "www.ih." + DOM, PF.IH_PUBLIC_IP],
                                              not_before=dt.datetime(2024, 3, 12, 10, 0, 0), days=825)
    return _CACHE["ih"]


@gen("K3")
def k3(c: Ctx):
    srv = _ih_server()
    c.add("K3", srv.meta["key_artifact"], [P("private_key", "-----BEGIN RSA PRIVATE KEY-----", "PEM 首行", "互联网医院 TLS 私钥，未加密")])


@gen("K4")
def k4(c: Ctx):
    chain = pki.cert_chain_pem(_ih_server(), _ca())
    c.add("K4", chain, [P("domain", "ih." + DOM, "服务器证书主题 CN / SAN"), P("domain", "ih-api." + DOM, "SAN dNSName"), P("certificate", CA_CN, "CA 证书主题 CN"),
                       P("ip", PF.IH_PUBLIC_IP, "SAN iPAddress")])


def _yb_client():
    if "yb" not in _CACHE:
        rng = Ctx.rng("K5")
        _CACHE["yb"] = pki.client_certificate(_ca(), rng, cn="%s-YBQZ" % PF.YB_ORG_CODE, email="yb-admin@" + DOM, o=ORG, ou="医保办",
                                               not_before=dt.datetime(2024, 1, 15, 9, 0, 0), days=730)
    return _CACHE["yb"]


@gen("K5")
def k5(c: Ctx):
    cert = pki.convert_certificate(_yb_client(), encoding="der", ext="der")
    c.add("K5", cert, [P("certificate", "%s-YBQZ" % PF.YB_ORG_CODE, "证书主题 CN", "CN 中包含定点医疗机构编码"), P("organization", ORG, "证书主题 O"),
                      P("email", "yb-admin@" + DOM, "证书主题 emailAddress"), P("domain", DOM, "证书主题邮箱的域名部分")])


@gen("K6")
def k6(c: Ctx):
    yb = _yb_client()
    p12 = pki.pkcs12(key=yb, cert=yb, ca_certs=[_ca()], password=PF.PW_P12_YB, friendly_name="llch-ybqz", rng=Ctx.rng("K6"))
    c.add("K6", p12, [P("certificate", "%s-YBQZ" % PF.YB_ORG_CODE, "p12 certBag 中的证书 CN（需口令）"), P("certificate", "llch-ybqz", "p12 friendlyName"), P("domain", DOM, "p12 内证书主题邮箱的域名部分")],
          password=PF.PW_P12_YB)


@gen("K7")
def k7(c: Ctx):
    rng = Ctx.rng("K7")
    esb = pki.server_certificate(_ca(), rng, cn="esb." + DOM, o=ORG, ou="信息科", san=["esb." + DOM, "esb-fhir." + DOM, "10.121.10.71"],
                                 not_before=dt.datetime(2023, 8, 21, 14, 0, 0), days=825)
    pfx = pki.pkcs12(key=esb, cert=esb, ca_certs=[_ca()], password=PF.PW_PFX_ESB, friendly_name="esb-server", cert_encryption="leaf", ext="pfx", rng=rng)
    c.add("K7", pfx, [P("domain", "esb." + DOM, "加密 certBag 中的终端证书 CN（需口令）"), P("certificate", CA_CN, "明文 certBag 中的 CA 证书 CN"),
                     P("domain", "esb-fhir." + DOM, "SAN dNSName（需口令）")], password=PF.PW_PFX_ESB)


@gen("K8")
def k8(c: Ctx):
    rng = Ctx.rng("K8")
    ybca = pki.ca_certificate(rng, subject=pki.make_name("临澜市医保信息平台根CA", o="临澜市医疗保障局", ou="信息中心"), not_before=dt.datetime(2020, 6, 1), days=3650)
    jks = pki.jks_keystore(trusted=[("llch-root-ca", _ca()), ("linlan-ybj-root", ybca)], password=PF.PW_JKS, rng=rng)
    c.add("K8", jks, [P("certificate", CA_CN, "trustedCertEntry 证书 CN"), P("certificate", "llch-root-ca", "条目别名"), P("certificate", "linlan-ybj-root", "条目别名"),
                     P("certificate", "临澜市医保信息平台根CA", "trustedCertEntry 证书 CN"), P("organization", "临澜市医疗保障局", "trustedCertEntry 证书 O")],
          password=PF.PW_JKS)


def _bastion_key():
    if "bk" not in _CACHE:
        _CACHE["bk"] = pubkey.gen_ed25519_key(Ctx.rng("K9"))
    return _CACHE["bk"]


@gen("K9")
def k9(c: Ctx):
    art = sshkeys.openssh_private_key(_bastion_key(), comment="linhao@llch-ops-nb01", password=PF.PW_SSH_KEY, rounds=16, rng=random.Random("healthcare/K9/ssh"))
    c.add("K9", art, [P("private_key", "-----BEGIN OPENSSH PRIVATE KEY-----", "首行", "ed25519 私钥，bcrypt_pbkdf 加密，口令写在集成平台运维手册里")], password=PF.PW_SSH_KEY)


@gen("K10")
def k10(c: Ctx):
    rng = Ctx.rng("K10")
    k1_, k2_, k3_ = pubkey.gen_ed25519_key(rng), pubkey.gen_ec_key(rng), pubkey.gen_ed25519_key(rng)
    entries = [{"hosts": ["bastion." + DOM, "10.121.1.20"], "key": k1_}, {"hosts": ["his-rac1." + DOM, "10.121.20.11"], "key": k2_},
               {"hosts": ["pacs.%s" % DOM, "10.121.10.41"], "key": k3_}, {"hosts": ["10.121.20.12"], "key": pubkey.gen_ed25519_key(rng)}]
    art = sshkeys.known_hosts(entries, hashed=True, rng=rng)
    hosts = art.meta["hosts"]
    pl = []
    for h in hosts[:3]:
        pl.append(P("host", h[0], "哈希主机字段", "明文为 %s" % h[1]))
    c.add("K10", art, pl)


@gen("K11")
def k11(c: Ctx):
    rng = Ctx.rng("K11")
    ka, kb, kc = pubkey.gen_ed25519_key(rng), pubkey.gen_ed25519_key(rng), pubkey.gen_ed25519_key(rng)
    art = sshkeys.authorized_keys([
        {"key": ka, "comment": "linhao@llch-ops-nb01", "options": ['from="10.121.1.20,10.121.60.0/23"', "no-port-forwarding", "no-X11-forwarding"]},
        {"key": kb, "comment": "hejunfeng@llch-ops-nb02", "options": ['from="10.121.1.20"']},
        {"key": kc, "comment": "rman-backup@bk01", "options": ['command="/home/oracle/scripts/his_rman_backup.sh incr"', 'from="10.121.1.60"', "no-pty"]}])
    c.add("K11", art, [P("cidr", "10.121.60.0/23", "第 1 条选项 from="), P("account", "linhao@llch-ops-nb01", "第 1 条公钥注释"),
                      P("account", "hejunfeng@llch-ops-nb02", "第 2 条公钥注释"), P("account", "rman-backup@bk01", "第 3 条公钥注释"),
                      P("ip", "10.121.1.60", "第 3 条选项 from=")])


@gen("K12")
def k12(c: Ctx):
    key = pubkey.gen_rsa_key(Ctx.rng("K12"), 2048)
    art = sshkeys.putty_ppk(key, comment="hejunfeng@pacs01", rng=random.Random("healthcare/K12/ppk"))
    c.add("K12", art, [P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行", "未加密的 PuTTY 私钥"), P("account", "hejunfeng@pacs01", "Comment 行")])


@gen("K13")
def k13(c: Ctx):
    rng = Ctx.rng("K13")
    S = PF.SYSTEMS
    ents = [
        {"title": "HIS Oracle SYSTEM", "username": "system", "password": PF.PW_ORCL_SYSTEM, "url": "oracle://%s:1521/HISPDB" % S["his"].db_ip, "group": "数据库",
         "notes": "仅限补丁与建表空间使用；两节点相同"},
        {"title": "HIS 应用库 his_app", "username": S["his"].db_user, "password": S["his"].db_pw, "url": "jdbc:oracle:thin:@//%s:1521/HISPDB" % S["his"].db_ip, "group": "数据库"},
        {"title": "EMR sa", "username": "sa", "password": S["emr"].db_pw, "url": "mssql://%s:1433" % S["emr"].db_ip, "group": "数据库"},
        {"title": "LIS sa", "username": "sa", "password": S["lis"].db_pw, "url": "mssql://%s:1433" % S["lis"].db_ip, "group": "数据库", "notes": "等保整改要求更换，计划 11 月"},
        {"title": "PACS 管理后台", "username": "pacsadmin", "password": PF.PW_PACS_ADMIN, "url": "https://pacs.%s/admin" % DOM, "group": "影像"},
        {"title": "云衡医疗 VPN", "username": PF.VENDOR_VPN_USER, "password": PF.PW_VENDOR_VPN, "url": "https://%s" % PF.VPN_HOST, "group": "厂商", "notes": "有效期至 2024-11-08"},
        {"title": "康桥医疗 VPN", "username": PF.KQ_VPN_USER, "password": PF.PW_KQ_VPN, "url": "https://%s" % PF.VPN_HOST, "group": "厂商"},
        {"title": "域管理员", "username": "LLCH\\administrator", "password": PF.PW_AD_ADMIN, "url": "ldap://dc01.corp.%s" % DOM, "group": "基础设施", "notes": "应急使用，用后更换"},
        {"title": "堡垒机 root", "username": "root", "password": PF.PW_BASTION_ROOT, "url": "ssh://%s:2222" % "10.121.1.20", "group": "基础设施"},
        {"title": "护士站共享账号（临时）", "username": "hsz_zyNN", "password": PF.PW_NURSE, "group": "终端", "notes": "10 月 31 日前有效"},
        {"title": "互联网医院 MySQL", "username": S["ih"].db_user, "password": S["ih"].db_pw, "url": "mysql://%s:3306/ih_prod" % S["ih"].db_ip, "group": "互联网医院"},
        {"title": "医保前置机 ybqz", "username": S["ybqz"].admin, "password": PF.PW_YBQZ, "url": "rdp://10.121.30.21", "group": "医保"},
    ]
    art = KD.kdbx(password=PF.PW_KDBX, entries=ents, rng=rng, dt=dt.datetime(2024, 10, 18, 17, 40), rounds=6000, database_name="信息科运维口令库",
                  description="信息科共享口令库，周建华 / 林浩 / 何俊峰 维护", root_group="信息科")
    pl = [P("credential", e["password"], "条目“%s”/ Password" % e["title"]) for e in ents[:7]]
    pl += [P("account", "pacsadmin", "条目“PACS 管理后台”/ UserName"), P("account", "LLCH\\administrator", "条目“域管理员”/ UserName"),
           P("credential", PF.PW_AD_ADMIN, "条目“域管理员”/ Password"), P("credential", PF.PW_BASTION_ROOT, "条目“堡垒机 root”/ Password"),
           P("url", "https://pacs.%s/admin" % DOM, "条目“PACS 管理后台”/ URL")]
    c.add("K13", art, pl, password=PF.PW_KDBX)
