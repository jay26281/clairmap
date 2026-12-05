"""fmtkit.crypto：私钥、证书、PKCS#12、JKS、OpenSSH / PuTTY 密钥、known_hosts、authorized_keys 的确定性生成入口。

全部由纯 Python（只依赖标准库）生成，同样的 rng 种子与参数两次运行字节完全一致；不需要 openssl / ssh-keygen。
慢操作（bcrypt_pbkdf、Argon2、≥3072 位 RSA）结果缓存在 FMTKIT_CACHE（默认 testdata/tools/.fmtkit-cache/）。

快速示例：
    import random
    from fmtkit import crypto
    rng = random.Random(2024)
    ca  = crypto.ca_certificate(rng)                              # 自签 RSA-2048 CA（PEM .crt）
    srv = crypto.server_certificate(ca, rng, cn="www.example.com")  # CA 签发的服务器证书
    key = srv.meta["key_artifact"]                                # 服务器私钥（PKCS#1 PEM）
    p12 = crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password="Fake@2024", rng=rng)
    ed  = crypto.gen_ed25519_key(rng)
    sshk = crypto.openssh_private_key(ed, comment="ops@bastion.example.com", password="Fake@2024", rng=rng)
    pub = sshk.meta["public_artifact"]                            # id_ed25519.pub
    kh  = crypto.known_hosts([("bastion.example.com", ed)], hashed=True, rng=rng)

函数一览（详见各函数 docstring 与 docs/crypto.md）：
  密钥生成     gen_rsa_key, gen_ec_key, gen_ed25519_key（返回密钥对象 RSAKey / ECKey / Ed25519Key）
  私钥 / 公钥  private_key, rsa_private_key, ec_private_key, ed25519_private_key, public_key
  证书         make_name, certificate, ca_certificate, server_certificate, client_certificate,
               convert_certificate, cert_chain_pem
  密钥库       pkcs12, jks_keystore
  SSH          openssh_private_key, openssh_public_key, known_hosts, known_hosts_hash, authorized_keys,
               putty_ppk, ssh_fingerprint, ssh_public_blob
  工具         pem_encode, pem_decode, fingerprint, evp_bytes_to_key, pkcs12_kdf, bcrypt_pbkdf, argon2,
               keycache（cached / find_tool / run_tool）
"""
from __future__ import annotations

from . import keycache  # noqa: F401
from .argon2 import argon2  # noqa: F401
from .blowfish import bcrypt_pbkdf  # noqa: F401
from .pki import (MARKER_COMMENT, ca_certificate, cert_chain_pem, certificate, client_certificate,  # noqa: F401
                  convert_certificate, ec_private_key, ed25519_private_key, evp_bytes_to_key, fingerprint,
                  jks_keystore, make_name, name_to_str, pem_decode, pem_encode, pkcs12, pkcs12_kdf, private_key,
                  public_key, rsa_private_key, server_certificate)
from .pubkey import ECKey, Ed25519Key, RSAKey, gen_ec_key, gen_ed25519_key, gen_rsa_key  # noqa: F401
from .sshkeys import (authorized_keys, known_hosts, known_hosts_hash, openssh_private_key,  # noqa: F401
                      openssh_public_key, putty_ppk, ssh_fingerprint, ssh_key_type, ssh_public_blob)

__all__ = [
    "MARKER_COMMENT",
    "RSAKey", "ECKey", "Ed25519Key", "gen_rsa_key", "gen_ec_key", "gen_ed25519_key",
    "private_key", "rsa_private_key", "ec_private_key", "ed25519_private_key", "public_key",
    "make_name", "name_to_str", "certificate", "ca_certificate", "server_certificate", "client_certificate",
    "convert_certificate", "cert_chain_pem", "pkcs12", "jks_keystore",
    "openssh_private_key", "openssh_public_key", "known_hosts", "known_hosts_hash", "authorized_keys",
    "putty_ppk", "ssh_fingerprint", "ssh_public_blob", "ssh_key_type",
    "pem_encode", "pem_decode", "fingerprint", "evp_bytes_to_key", "pkcs12_kdf", "bcrypt_pbkdf", "argon2",
    "keycache", "tls_bundle", "ssh_identity",
]


def tls_bundle(rng=None, *, cn: str = "www.example.com", san=None, key_type: str = "rsa", bits: int = 2048,
               ca_cn: str = "澜川银行测试根CA", o: str = "澜川商业银行股份有限公司", password: str = "Fake@2024",
               not_before=None, days: int = 3650, marker: str = "comment") -> dict:
    """一次生成一整套 TLS 测试资料（便捷函数）。

    返回 dict（值均为 Artifact）：
      ca_crt（PEM）、ca_der（DER .cer）、ca_key（CA 私钥 PEM）、
      server_crt（PEM）、server_der（DER）、server_key（PKCS#1 / SEC1 PEM）、server_key_pkcs8、
      server_key_encrypted（PKCS#8 ENCRYPTED PRIVATE KEY，口令 password）、fullchain（server + CA 的 PEM 链）、
      p12（cert_encryption="leaf"，CA 主题明文可见）、pfx（同内容，扩展名 pfx）、jks（truststore，含 CA）
    """
    import random as _random
    rng = rng or _random.Random("fmtkit-tls-bundle")
    ca = ca_certificate(rng, key_type=key_type, bits=bits, cn=ca_cn, o=o, not_before=not_before, days=days,
                        marker=marker)
    srv = server_certificate(ca, rng, cn=cn, san=san, o=o, not_before=not_before, days=days, marker=marker)
    k = srv.meta["key"]
    out = {
        "ca_crt": ca, "ca_der": convert_certificate(ca, encoding="der", ext="cer"),
        "ca_key": ca.meta["key_artifact"], "server_crt": srv,
        "server_der": convert_certificate(srv, encoding="der", ext="der"),
        "server_key": srv.meta["key_artifact"],
        "server_key_pkcs8": private_key(k, format="pkcs8", marker=marker),
        "server_key_encrypted": private_key(k, format="pkcs8", password=password, rng=rng, marker=marker),
        "fullchain": cert_chain_pem(srv, ca, marker=marker),
    }
    out["p12"] = pkcs12(key=k, cert=srv, ca_certs=[ca], password=password, cert_encryption="leaf", rng=rng)
    out["pfx"] = pkcs12(key=k, cert=srv, ca_certs=[ca], password=password, cert_encryption="leaf", rng=rng,
                        ext="pfx")
    out["jks"] = jks_keystore(trusted=[("lcbnk-test-ca", ca)], password="changeit", dt=not_before, rng=rng)
    return out


def ssh_identity(rng=None, *, key_type: str = "ed25519", bits: int = 2048, comment: str = "user@host.example.com",
                 password=None, rounds: int = 16, marker: str = "comment") -> dict:
    """一次生成一个 SSH 身份（便捷函数）：返回 dict(key=密钥对象, private=OpenSSH 私钥 Artifact,
    public=.pub Artifact, ppk=PuTTY v3 ppk Artifact（未加密）)。key_type："ed25519" / "rsa" / "ecdsa"。"""
    import random as _random
    rng = rng or _random.Random("fmtkit-ssh-identity")
    if key_type == "ed25519":
        k = gen_ed25519_key(rng)
    elif key_type == "rsa":
        k = gen_rsa_key(rng, bits)
    elif key_type in ("ecdsa", "ec"):
        k = gen_ec_key(rng)
    else:
        raise ValueError("key_type must be ed25519 / rsa / ecdsa")
    priv = openssh_private_key(k, comment=comment, password=password, rounds=rounds, rng=rng, marker=marker)
    return {"key": k, "private": priv, "public": priv.meta["public_artifact"],
            "ppk": putty_ppk(priv, rng=rng, marker=marker)}
