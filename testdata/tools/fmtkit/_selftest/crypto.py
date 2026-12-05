"""fmtkit.crypto 自测：私钥、证书、PKCS#12 / PFX、JKS、OpenSSH、known_hosts、authorized_keys、PuTTY ppk。

样本以虚构单位"澜川商业银行"（lanchuan-bank.example）为背景；加密文件的口令不写进 manifest，
由 selftest 汇总进"加密文件口令通知"文件作为 credential 埋设（validate 用它们作候选口令）。

    python3 -m fmtkit._selftest.crypto_check [输出目录]   # 生成 + 独立校验（openssl 交叉验证）
"""
from __future__ import annotations

import random

from .. import crypto
from ..conventions import TEST_MARKER
from ..manifest import planted as P

ORG = "澜川商业银行股份有限公司"
DOM = "lanchuan-bank.example"
PW = "Lc#Pki2026"          # 私钥 / p12 / pfx / JKS 密钥库口令（虚构）
PW_SSH = "Lc#Ssh2026"      # OpenSSH / ppk 私钥口令（虚构）
PW_JKS_DEFAULT = "changeit"  # JKS 信任库默认口令（默认 / 弱口令场景）

KEY_RISK = ["plaintext_credential"]
BEGIN_RSA = "-----BEGIN RSA PRIVATE KEY-----"
BEGIN_OSSH = "-----BEGIN OPENSSH PRIVATE KEY-----"


def run(mb, rng: random.Random) -> None:
    def add(path, art, fmt, scenario, planted, risks, features=(), password=None):
        mb.add(path, art, format=fmt, scenario=scenario, planted=planted, risks=risks, features=list(features),
               password=password)

    # ---------------- 私钥 PEM ----------------
    rsa = crypto.gen_rsa_key(rng, 2048)
    add("crypto/rsa_pkcs1.pem", crypto.rsa_private_key(rng, key=rsa), "key_pem",
        "网银前置机 TLS 私钥（PKCS#1，未加密），随部署包放在应用目录",
        [P("private_key", BEGIN_RSA, "PEM 首行")], KEY_RISK)
    add("crypto/rsa_pkcs8.key", crypto.rsa_private_key(rng, key=rsa, format="pkcs8", ext="key"), "key_pem",
        "同一私钥的 PKCS#8 版本（.key），被拷贝到 Nginx 配置目录",
        [P("private_key", "-----BEGIN PRIVATE KEY-----", "PEM 首行")], KEY_RISK)
    for bits, cipher in (("128", "aes-128-cbc"), ("256", "aes-256-cbc")):
        add("crypto/rsa_pkcs1_aes%s.pem" % bits, crypto.rsa_private_key(rng, key=rsa, password=PW, cipher=cipher),
            "key_pem", "加密私钥（PKCS#1 传统加密 AES-%s-CBC），口令另行明文发送" % bits,
            [P("private_key", BEGIN_RSA, "PEM 首行"), P("private_key", "DEK-Info: AES-%s-CBC," % bits, "PEM 头")],
            KEY_RISK, ["password_required"], PW)
    add("crypto/rsa_pkcs8_encrypted.pem", crypto.rsa_private_key(rng, key=rsa, format="pkcs8", password=PW), "key_pem",
        "加密私钥（PKCS#8 PBES2 / PBKDF2-HMAC-SHA256 / AES-256-CBC），口令另行明文发送",
        [P("private_key", "-----BEGIN ENCRYPTED PRIVATE KEY-----", "PEM 首行")], KEY_RISK, ["password_required"], PW)
    ec = crypto.gen_ec_key(rng)
    add("crypto/ec_p256.pem", crypto.ec_private_key(rng, key=ec), "key_pem",
        "手机银行网关 EC P-256 私钥（SEC1，未加密）",
        [P("private_key", "-----BEGIN EC PRIVATE KEY-----", "PEM 首行")], KEY_RISK)
    add("crypto/ec_p256_pkcs8_encrypted.pem", crypto.ec_private_key(rng, key=ec, format="pkcs8", password=PW), "key_pem",
        "手机银行网关 EC 私钥（PKCS#8 加密）",
        [P("private_key", "-----BEGIN ENCRYPTED PRIVATE KEY-----", "PEM 首行")], KEY_RISK, ["password_required"], PW)
    add("crypto/ed25519_pkcs8.pem", crypto.ed25519_private_key(rng), "key_pem",
        "签名服务 Ed25519 私钥（PKCS#8 / RFC 8410）",
        [P("private_key", "-----BEGIN PRIVATE KEY-----", "PEM 首行")], KEY_RISK)

    # ---------------- 证书 ----------------
    ca_cn = "澜川银行测试根CA"
    ca_mail = "pki-admin@" + DOM
    ca = crypto.ca_certificate(rng, subject=crypto.make_name(ca_cn, o=ORG, ou="信息科技部", email=ca_mail))
    cap = [P("certificate", ca_cn, "证书主题 CN"), P("organization", ORG, "证书主题 O"),
           P("email", ca_mail, "证书主题 emailAddress"), P("account", "pki-admin", "主题邮箱中的 CA 管理员账号")]
    CA_RISK = ["privileged_account_exposure"]
    add("crypto/ca.crt", ca, "crt", "内部根 CA 证书（PEM），主题中写有 CA 管理员邮箱", cap, CA_RISK)
    add("crypto/ca.pem", crypto.convert_certificate(ca, encoding="pem", ext="pem"), "pem",
        "内部根 CA 证书（PEM，.pem 扩展名，供客户端导入）", cap, CA_RISK)
    add("crypto/ca.cer", crypto.convert_certificate(ca, encoding="der", ext="cer"), "cer",
        "内部根 CA 证书（DER，.cer，Windows 证书导入用）", cap, CA_RISK)
    add("crypto/ca.der", crypto.convert_certificate(ca, encoding="der", ext="der"), "der",
        "内部根 CA 证书（DER，.der，Java 信任库导入用）", cap, CA_RISK)
    add("crypto/ca.key", ca.meta["key_artifact"], "key_pem", "内部根 CA 私钥（PKCS#1，未加密）与证书放在同一目录",
        [P("private_key", BEGIN_RSA, "PEM 首行")], KEY_RISK)

    web = "ebank." + DOM
    portal = "portal." + DOM
    srv = crypto.server_certificate(ca, rng, cn=web, o=ORG, san=[web, portal, "192.0.2.10", "2001:db8::10"])
    sp = [P("domain", web, "证书主题 CN / SAN"), P("domain", portal, "SAN dNSName")]
    SRV_RISK = []      # 服务器证书只暴露域名与地址，不属于 GRF-002 的 7 种风险；作为反例保留
    add("crypto/server.crt", srv, "crt", "网银门户服务器证书（PEM），SAN 暴露内部门户域名",
        sp + [P("ip", "192.0.2.10", "SAN iPAddress（PEM 前注释行）")], SRV_RISK)
    add("crypto/server.der", crypto.convert_certificate(srv, encoding="der"), "der",
        "网银门户服务器证书（DER）", sp, SRV_RISK)
    add("crypto/server.key", srv.meta["key_artifact"], "key_pem", "网银门户服务器私钥（PKCS#1，未加密）",
        [P("private_key", BEGIN_RSA, "PEM 首行")], KEY_RISK)
    add("crypto/fullchain.pem", crypto.cert_chain_pem(srv, ca), "pem", "网银门户证书链（服务器证书 + 根 CA）",
        sp[:1] + cap[:1], SRV_RISK)

    eca_cn = "澜川银行 ECC 根CA"
    eca = crypto.ca_certificate(rng, key_type="ec", subject=crypto.make_name(eca_cn, o=ORG, email=ca_mail))
    add("crypto/ca_ec.crt", eca, "crt", "ECC 根 CA 证书（ecdsa-with-SHA256）",
        [P("certificate", eca_cn, "证书主题 CN"), P("account", "pki-admin", "主题邮箱中的 CA 管理员账号")], CA_RISK)
    mob = "mbank." + DOM
    esrv = crypto.server_certificate(eca, rng, cn=mob, o=ORG, san=[mob, "198.51.100.20"], client_auth=True)
    add("crypto/server_ec.crt", esrv, "crt", "手机银行网关 P-256 服务器证书（同时允许客户端认证）",
        [P("domain", mob, "证书主题 CN")], SRV_RISK)
    add("crypto/server_ec.key", esrv.meta["key_artifact"], "key_pem", "手机银行网关 EC 私钥（SEC1，未加密）",
        [P("private_key", "-----BEGIN EC PRIVATE KEY-----", "PEM 首行")], KEY_RISK)

    # ---------------- PKCS#12 ----------------
    P12F = ["password_required"]
    P12KEY = P("private_key", "-----BEGIN PRIVATE KEY-----", "pkcs8ShroudedKeyBag 用口令解开后的私钥 PEM 首行")
    p = crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password=PW, cert_encryption="none", rng=rng)
    add("crypto/server.p12", p, "p12", "网银门户证书与私钥打包（p12，证书包明文），口令与私钥口令相同",
        [P("domain", web, "明文 certBag 中的证书 CN"), P12KEY], ["password_reuse"], P12F, PW)
    p = crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password=PW, cert_encryption="leaf", rng=rng, ext="pfx")
    add("crypto/server.pfx", p, "pfx", "IIS 导入用 PFX（终端证书与私钥加密，CA 证书明文）",
        [P("certificate", ca_cn, "明文 certBag 中的 CA 证书 CN"), P("domain", web, "加密 certBag 中的终端证书 CN"),
         P12KEY], ["password_reuse"], P12F, PW)
    p = crypto.pkcs12(key=esrv, cert=esrv, ca_certs=[eca], password=PW, cert_encryption="none", rng=rng)
    add("crypto/server_ec.p12", p, "p12", "手机银行网关证书打包（EC P-256 私钥 + 证书链）",
        [P("domain", mob, "明文证书 CN"), P12KEY], ["password_reuse"], P12F, PW)

    # ---------------- JKS ----------------
    j = crypto.jks_keystore(trusted=[("lanchuan-root", ca), ("lanchuan-ecc-root", eca)], password=PW_JKS_DEFAULT,
                            rng=rng)
    add("crypto/truststore.jks", j, "jks", "核心系统 Java 信任库（trustedCertEntry ×2），使用 JKS 默认口令",
        [P("certificate", ca_cn, "trustedCertEntry 证书 CN"), P("certificate", "lanchuan-root", "条目别名")],
        ["default_or_weak_password"], ["password_required"], PW_JKS_DEFAULT)
    j = crypto.jks_keystore(private=[("tomcat", srv, [srv, ca])], password=PW, rng=rng)
    add("crypto/keystore.jks", j, "jks", "Tomcat 密钥库（PrivateKeyEntry + 证书链），口令与 p12 相同",
        [P("domain", web, "证书链中的 CN"), P("certificate", "tomcat", "私钥条目别名")],
        ["password_reuse"], ["password_required"], PW)

    # ---------------- OpenSSH ----------------
    ed = crypto.gen_ed25519_key(rng)
    cm_ed = "ops@bastion." + DOM
    a = crypto.openssh_private_key(ed, comment=cm_ed, rng=rng)
    add("crypto/id_ed25519", a, "key_openssh", "堡垒机运维账号 ed25519 私钥（未加密 OpenSSH 格式）",
        [P("private_key", BEGIN_OSSH, "首行")], KEY_RISK)
    add("crypto/id_ed25519.pub", a.meta["public_artifact"], "ssh_pub", "堡垒机运维私钥对应的 OpenSSH 公钥",
        [P("account", cm_ed, "公钥注释 user@host")], ["privileged_account_exposure"])
    add("crypto/id_ed25519_enc", crypto.openssh_private_key(ed, comment=cm_ed, password=PW_SSH, rng=rng), "key_openssh",
        "堡垒机运维私钥（bcrypt_pbkdf 16 轮 + aes256-ctr 加密），口令另行明文发送",
        [P("private_key", BEGIN_OSSH, "首行")], KEY_RISK, ["password_required"], PW_SSH)
    rs = crypto.gen_rsa_key(rng, 2048)
    cm_rsa = "deploy@ci01." + DOM
    a = crypto.openssh_private_key(rs, comment=cm_rsa, rng=rng)
    add("crypto/id_rsa", a, "key_openssh", "CI 发布账号 RSA 2048 私钥（未加密）",
        [P("private_key", BEGIN_OSSH, "首行")], KEY_RISK)
    add("crypto/id_rsa.pub", a.meta["public_artifact"], "ssh_pub", "CI 发布账号公钥",
        [P("account", cm_rsa, "公钥注释 user@host")], ["privileged_account_exposure"])
    add("crypto/id_rsa_enc", crypto.openssh_private_key(rs, comment=cm_rsa, password=PW_SSH, rng=rng), "key_openssh",
        "CI 发布账号私钥（口令加密）", [P("private_key", BEGIN_OSSH, "首行")], KEY_RISK, ["password_required"], PW_SSH)
    ecs = crypto.gen_ec_key(rng)
    a_ec = crypto.openssh_private_key(ecs, comment="backup@nas01." + DOM, rng=rng)
    add("crypto/id_ecdsa", a_ec, "key_openssh", "备份 NAS 免密登录用 ECDSA P-256 私钥（未加密）",
        [P("private_key", BEGIN_OSSH, "首行")], KEY_RISK)

    # ---------------- known_hosts / authorized_keys ----------------
    hk1, hk2 = crypto.gen_ed25519_key(rng), crypto.gen_ec_key(rng)
    bastion, git = "bastion." + DOM, "git." + DOM
    entries = [
        {"hosts": [bastion, "203.0.113.5"], "key": hk1},
        {"hosts": [git], "key": hk2, "port": 2222},
        {"hosts": ["10.12.30.40"], "key": rs},
    ]
    add("crypto/known_hosts", crypto.known_hosts(entries, rng=rng), "known_hosts",
        "运维终端 known_hosts（明文主机名），暴露内部主机清单",
        [P("host", bastion, "第 1 条主机名"), P("host", "[%s]:2222" % git, "非标准端口主机"),
         P("ip", "10.12.30.40", "内网主机 IP")], [])
    a = crypto.known_hosts(entries, hashed=True, rng=rng)
    first = a.meta["hosts"][0]
    add("crypto/known_hosts_hashed", a, "known_hosts", "known_hosts（HashKnownHosts 哈希主机名）",
        [P("host", first[0], "哈希主机字段", "明文为 %s" % first[1])], [])
    a = crypto.known_hosts([dict(entries[0], hashed=True), dict(entries[2], hashed=False)], rng=rng)
    first = a.meta["hosts"][0]
    add("crypto/known_hosts_mixed", a, "known_hosts",
        "known_hosts（早先 ssh-keygen -H 哈希过，之后又手工追加了一条明文 IP）",
        [P("host", first[0], "第 1 行哈希主机字段", "明文为 %s" % first[1]), P("ip", "10.12.30.40", "末行明文 IP")], [])
    a = crypto.authorized_keys([
        {"key": ed, "comment": cm_ed, "options": ['from="10.12.9.0/24"', "no-port-forwarding", "no-X11-forwarding"]},
        {"key": rs, "comment": cm_rsa, "options": 'command="/usr/local/bin/backup.sh",no-pty'},
        {"key": ecs, "comment": "backup@nas01." + DOM},
    ])
    add("crypto/authorized_keys", a, "authorized_keys", "核心库 root 账号的 authorized_keys（含 from= 等选项）",
        [P("cidr", "10.12.9.0/24", "选项 from="), P("account", cm_rsa, "公钥注释")], ["privileged_account_exposure"])

    # ---------------- PuTTY ppk ----------------
    add("crypto/id_ed25519.ppk", crypto.putty_ppk(ed, comment=cm_ed, rng=rng), "ppk",
        "Windows 运维终端 PuTTY ppk v3（ed25519，未加密）",
        [P("private_key", "PuTTY-User-Key-File-3: ssh-ed25519", "首行"), P("account", cm_ed, "Comment")],
        KEY_RISK + ["privileged_account_exposure"])
    add("crypto/id_rsa.ppk", crypto.putty_ppk(rs, comment=cm_rsa, rng=rng), "ppk", "CI 发布账号 PuTTY ppk v3（RSA，未加密）",
        [P("private_key", "PuTTY-User-Key-File-3: ssh-rsa", "首行")], KEY_RISK)
    add("crypto/id_ed25519_enc.ppk", crypto.putty_ppk(ed, comment=cm_ed, password=PW_SSH, rng=rng), "ppk",
        "PuTTY ppk v3（Argon2id + AES-256-CBC 加密），口令与 OpenSSH 私钥相同",
        [P("private_key", "Key-Derivation: Argon2id", "文件头")], KEY_RISK, ["password_required"], PW_SSH)
    add("crypto/id_ecdsa_v2_enc.ppk", crypto.putty_ppk(a_ec, password=PW_SSH, version=2, rng=rng), "ppk",
        "PuTTY ppk v2（旧格式，ECDSA，口令加密）",
        [P("private_key", "PuTTY-User-Key-File-2: ecdsa-sha2-nistp256", "首行")], KEY_RISK, ["password_required"], PW_SSH)
    assert TEST_MARKER
