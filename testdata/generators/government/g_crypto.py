"""密钥与证书：政务服务网 / 统一身份认证 / 电子印章 / 电子证照的证书与私钥，运维 SSH 密钥、known_hosts、authorized_keys、PuTTY ppk。

证书与密钥全部来自 pkiobj（模块内缓存、固定种子），同一条证书链在多个文件里一致。
"""
from __future__ import annotations

from fmtkit import crypto
from fmtkit.common import Artifact

from . import pkiobj
from . import profile as PF
from .common import P, rng
from .profile import CRED, DOMAIN, ORG, SVC, SYSTEMS, VENDORS

BEGIN_RSA = "-----BEGIN RSA PRIVATE KEY-----"
BEGIN_OSSH = "-----BEGIN OPENSSH PRIVATE KEY-----"
BEGIN_PK8 = "-----BEGIN ENCRYPTED PRIVATE KEY-----"


def c01_zwfw_key(c):
    path = "证书/政务服务网/zwfw.linlan-data.example.key"
    art = pkiobj.zwfw_cert().meta["key_artifact"]
    c.add(path, art, [P("private_key", BEGIN_RSA, "PEM 首行（RSA-2048，PKCS#1，未加密）")])


def c02_zwfw_crt(c):
    path = "证书/政务服务网/zwfw.linlan-data.example.crt"
    art = pkiobj.zwfw_cert()
    zw = SYSTEMS["zwfw"]["domain"]
    pl = [P("domain", zw, "证书主题 CN / SAN dNSName"), P("domain", "api." + DOMAIN, "SAN dNSName（API 网关）"),
          P("ip", PF.PUBLIC["zwfw"], "SAN iPAddress（门户公网映射地址）"),
          P("certificate", pkiobj.ROOT_CN, "颁发者 CN（政务内部根 CA）"), P("organization", ORG, "证书主题 O")]
    c.add(path, art, pl)


def c03_root_cer(c):
    path = "证书/根证书/临澜政务内部根CA.cer"
    art = crypto.convert_certificate(pkiobj.root_ca(), encoding="der", ext="cer")
    pl = [P("certificate", pkiobj.ROOT_CN, "证书主题 CN"), P("organization", ORG, "证书主题 O"),
          P("email", pkiobj.ROOT_MAIL, "证书主题 emailAddress（CA 管理员邮箱）"),
          P("account", "ca-admin", "主题邮箱中的 CA 管理员账号")]
    c.add(path, art, pl)


def c04_seal_sign_der(c):
    path = "证书/电子印章/seal-sign.der"
    art = crypto.convert_certificate(pkiobj.seal_sign_cert(), encoding="der", ext="der")
    pl = [P("certificate", pkiobj.HY_CN, "颁发者 CN（衡印认证政务服务 CA）"),
          P("domain", "signsvr.seal." + DOMAIN, "证书主题 CN / SAN"), P("organization", ORG, "证书主题 O")]
    c.add(path, art, pl)


def c05_ids_fullchain(c):
    path = "证书/统一身份认证/ids-fullchain.pem"
    art = crypto.cert_chain_pem(pkiobj.ids_cert(), pkiobj.root_ca())
    pl = [P("domain", SYSTEMS["ids"]["domain"], "第 1 张证书 CN / SAN"), P("domain", "sso." + DOMAIN, "第 1 张证书 SAN"),
          P("certificate", pkiobj.ROOT_CN, "第 2 张证书（根 CA）CN")]
    c.add(path, art, pl)


def c06_ids_p12(c):
    path = "证书/统一身份认证/ids.linlan-data.example.p12"
    r = rng(path)
    ids = pkiobj.ids_cert()
    art = crypto.pkcs12(key=ids, cert=ids, ca_certs=[pkiobj.root_ca()], password=CRED["p12_ids"],
                        cert_encryption="none", rng=r)
    pl = [P("domain", SYSTEMS["ids"]["domain"], "明文 certBag 中的证书 CN"),
          P("certificate", pkiobj.ROOT_CN, "明文 certBag 中的根 CA 证书 CN")]
    c.add(path, art, pl, password=CRED["p12_ids"])


def c07_seal_pfx(c):
    path = "证书/电子印章/seal-server.pfx"
    r = rng(path)
    srv = pkiobj.seal_server_cert()
    art = crypto.pkcs12(key=srv, cert=srv, ca_certs=[pkiobj.hengyin_ca()], password=CRED["pfx_seal"],
                        cert_encryption="leaf", rng=r, ext="pfx")
    pl = [P("certificate", pkiobj.HY_CN, "明文 certBag 中的 CA 证书 CN"),
          P("domain", SYSTEMS["seal"]["domain"], "加密 certBag 中的终端证书 CN")]
    c.add(path, art, pl, password=CRED["pfx_seal"])


def c08_seal_enc_key(c):
    path = "证书/电子印章/seal-server_enc.key"
    r = rng(path)
    srv = pkiobj.seal_server_cert()
    art = crypto.rsa_private_key(r, key=srv.meta["key"], format="pkcs8", password=CRED["pfx_seal"], ext="key")
    c.add(path, art, [P("private_key", BEGIN_PK8, "PEM 首行（PKCS#8，PBES2 口令加密）")], password=CRED["pfx_seal"])


def c09_dzzz_jks(c):
    path = "证书/电子证照/dzzz-truststore.jks"
    r = rng(path)
    art = crypto.jks_keystore(trusted=[("linlan-root", pkiobj.root_ca()), ("hengyin-gov-ca", pkiobj.hengyin_ca())],
                              password=CRED["jks"], rng=r)
    pl = [P("certificate", pkiobj.ROOT_CN, "trustedCertEntry linlan-root 的证书 CN"),
          P("certificate", pkiobj.HY_CN, "trustedCertEntry hengyin-gov-ca 的证书 CN")]
    c.add(path, art, pl, password=CRED["jks"])


def c10_bastion_ed25519(c):
    path = "证书/ssh/id_ed25519_bastion"
    r = rng(path)
    cm = "ops@bastion01." + DOMAIN
    art = crypto.openssh_private_key(pkiobj.bastion_key(), comment=cm, rng=r)
    pl = [P("private_key", BEGIN_OSSH, "首行（未加密）"), P("account", cm, "私钥内注释 user@host")]
    c.add(path, art, pl)


def c11_backup_pub(c):
    path = "证书/ssh/id_rsa_backup.pub"
    cm = "backup@cms-web01." + DOMAIN
    art = crypto.openssh_public_key(pkiobj.backup_rsa(), comment=cm)
    c.add(path, art, [P("account", cm, "公钥注释 user@host")])


def c12_authorized_keys(c):
    path = "证书/ssh/authorized_keys"
    cm_bastion = "ops@bastion01." + DOMAIN
    cm_backup = "backup@cms-web01." + DOMAIN
    cm_vendor = "jiaxiaofeng@" + VENDORS["qinghuang"]["domain"]
    art = crypto.authorized_keys([
        {"key": pkiobj.bastion_key(), "comment": cm_bastion,
         "options": ['from="%s"' % PF.NET["ops"], "no-port-forwarding", "no-X11-forwarding"]},
        {"key": pkiobj.backup_rsa(), "comment": cm_backup,
         "options": 'from="%s",command="/opt/sjgx/bin/dump_and_ship.sh",no-pty' % SVC["nas"]},
        {"key": pkiobj.vendor_key(), "comment": cm_vendor},
    ])
    pl = [P("cidr", PF.NET["ops"], "第 1 条选项 from="), P("account", cm_bastion, "第 1 条注释"),
          P("account", cm_vendor, "第 3 条注释（厂商驻场工程师）")]
    c.add(path, art, pl)


def c13_known_hosts(c):
    path = "证书/ssh/known_hosts"
    r = rng(path)
    hk = pkiobj.host_keys()
    h_db, h_zw = "sjgx-db01." + DOMAIN, "zwfw-app01." + DOMAIN
    a1 = crypto.known_hosts([{"hosts": h_db, "key": hk[h_db]}, {"hosts": h_zw, "key": hk[h_zw]}], hashed=True, rng=r)
    ip_cms = SYSTEMS["cms"]["ip"]
    a2 = crypto.known_hosts([{"hosts": ip_cms, "key": hk["cms-web01." + DOMAIN]},
                             {"hosts": SVC["nas"], "key": hk["bastion01." + DOMAIN]}], marker="none")
    art = Artifact(data=a1.data + a2.data, texts=list(a1.texts) + list(a2.texts), ext="",
                   meta={"hosts": a1.meta["hosts"] + a2.meta["hosts"]})
    first, second = a1.meta["hosts"][0], a1.meta["hosts"][1]
    pl = [P("host", first[0], "第 1 条哈希主机字段", "明文为 %s" % first[1]),
          P("host", second[0], "第 2 条哈希主机字段", "明文为 %s" % second[1]),
          P("ip", ip_cms, "第 3 条明文 IP（网站群 Web 主机）")]
    c.add(path, art, pl)


def c14_vendor_ppk(c):
    path = "证书/ssh/qinghuang_vendor.ppk"
    r = rng(path)
    cm = "jiaxiaofeng@" + VENDORS["qinghuang"]["domain"]
    art = crypto.putty_ppk(pkiobj.vendor_key(), comment=cm, rng=r)
    pl = [P("private_key", "PuTTY-User-Key-File-3: ssh-ed25519", "首行（未加密）"), P("account", cm, "Comment 行")]
    c.add(path, art, pl)


def run(c):
    for fn in (c01_zwfw_key, c02_zwfw_crt, c03_root_cer, c04_seal_sign_der, c05_ids_fullchain, c06_ids_p12,
               c07_seal_pfx, c08_seal_enc_key, c09_dzzz_jks, c10_bastion_ed25519, c11_backup_pub,
               c12_authorized_keys, c13_known_hosts, c14_vendor_ppk):
        fn(c)
