"""PEM / DER 私钥、公钥、X.509 v3 证书、PKCS#12（p12 / pfx）、JKS 密钥库的纯 Python 确定性生成。

公共入口在 fmtkit.crypto（本模块的公共函数都从那里再导出）。实现要点：
- 私钥：PKCS#1（RSA PRIVATE KEY）、SEC1（EC PRIVATE KEY）、PKCS#8（PRIVATE KEY）；
  口令加密：传统 PEM（Proc-Type: 4,ENCRYPTED + DEK-Info: AES-128/192/256-CBC，EVP_BytesToKey MD5 一次迭代）、
  PKCS#8 ENCRYPTED PRIVATE KEY（PBES2 + PBKDF2-HMAC-SHA256 + AES-256-CBC，与 OpenSSL 3 默认一致）。
- 证书：X.509 v3，sha256WithRSAEncryption / ecdsa-with-SHA256 / Ed25519 签名；
  扩展 basicConstraints、keyUsage、extendedKeyUsage、subjectAltName、subjectKeyIdentifier、authorityKeyIdentifier。
- PKCS#12：AuthenticatedSafe = [证书 SafeContents（PBES2 加密或明文）, 明文 SafeContents{pkcs8ShroudedKeyBag}]，
  MAC = HMAC-SHA256，密钥用 PKCS#12 KDF（RFC 7292 附录 B，ID=3）派生；friendlyName / localKeyID 属性。
- JKS：魔数 0xFEEDFEED、版本 2；trustedCertEntry（tag 2）与 PrivateKeyEntry（tag 1，Sun KeyProtector）；
  末尾 SHA-1(口令 UTF-16BE + "Mighty Aphrodite" + 前面全部字节)。

测试标记：PEM 前加注释行（marker="comment"，OpenSSL 允许 BEGIN 行之前有任意文本）；证书主题默认含
OU=TEST SAMPLE - FICTIONAL DATA（UTF8String，DER / p12 / jks 中以明文字节出现）。
"""
from __future__ import annotations

import base64
import binascii
import datetime as _dt
import hashlib
import hmac
import ipaddress
import random
import re
from typing import Iterable, List, Optional, Sequence, Tuple, Union

from . import aes as _aes
from . import asn1
from .common import Artifact, DEFAULT_DT, DEFAULT_TZ, save as _save
from .conventions import TEST_MARKER, TEST_MARKER_LINE
from .pubkey import (ECKey, Ed25519Key, RSAKey, default_rng, gen_ec_key, gen_ed25519_key, gen_rsa_key,
                     randbytes)

__all__ = [
    "MARKER_COMMENT", "pem_encode", "pem_decode", "evp_bytes_to_key", "pkcs12_kdf",
    "private_key", "rsa_private_key", "ec_private_key", "ed25519_private_key", "public_key",
    "make_name", "name_to_str", "certificate", "ca_certificate", "server_certificate", "client_certificate",
    "convert_certificate", "cert_chain_pem", "pkcs12", "jks_keystore", "fingerprint",
]

MARKER_COMMENT = "# %s 【测试样本·虚拟数据】" % TEST_MARKER

KeyLike = Union[RSAKey, ECKey, Ed25519Key, Artifact]


# ---------------------------------------------------------------------------
# 小工具
# ---------------------------------------------------------------------------

def _as_key(k):
    if isinstance(k, Artifact):
        k = k.meta.get("key")
    if not isinstance(k, (RSAKey, ECKey, Ed25519Key)):
        raise TypeError("expected RSAKey / ECKey / Ed25519Key or an Artifact whose meta['key'] is one")
    return k


def _as_cert_der(c) -> bytes:
    if isinstance(c, Artifact):
        if "der" in c.meta and c.meta.get("label", "CERTIFICATE") == "CERTIFICATE":
            return c.meta["der"]
        c = c.data
    if isinstance(c, str):
        c = c.encode("utf-8")
    if b"-----BEGIN" in c:
        for label, _h, der in pem_decode(c):
            if label in ("CERTIFICATE", "X509 CERTIFICATE", "TRUSTED CERTIFICATE"):
                return der
        raise ValueError("no CERTIFICATE block in PEM")
    return bytes(c)


def _marker_lines(marker: str, marker_text: Optional[str], extra: Sequence[str] = ()) -> List[str]:
    if marker == "none":
        return []
    if marker != "comment":
        raise ValueError("marker must be 'comment' or 'none'")
    lines = [marker_text if marker_text is not None else MARKER_COMMENT]
    lines += ["# " + x for x in extra]
    return lines


def fingerprint(der: bytes, hash: str = "sha256") -> str:
    """OpenSSL 风格的指纹（大写十六进制，冒号分隔）。"""
    h = hashlib.new(hash, der).hexdigest().upper()
    return ":".join(h[i:i + 2] for i in range(0, len(h), 2))


def pem_encode(label: str, der: bytes, headers: Optional[Sequence[Tuple[str, str]]] = None,
               width: int = 64) -> str:
    """生成 PEM 块（LF 换行，每行 64 个 base64 字符，末尾带换行）。"""
    b64 = base64.b64encode(der).decode("ascii")
    out = ["-----BEGIN %s-----" % label]
    if headers:
        for k, v in headers:
            out.append("%s: %s" % (k, v))
        out.append("")
    out += [b64[i:i + width] for i in range(0, len(b64), width)]
    out.append("-----END %s-----" % label)
    return "\n".join(out) + "\n"


_PEM_RE = re.compile(r"-----BEGIN ([A-Z0-9 ]+)-----\r?\n(.*?)-----END \1-----", re.S)


def pem_decode(text: Union[str, bytes]) -> List[Tuple[str, dict, bytes]]:
    """解析文本中的全部 PEM 块，返回 [(label, headers, der)]（忽略块外文本）。"""
    if isinstance(text, bytes):
        text = text.decode("utf-8", "replace")
    out = []
    for m in _PEM_RE.finditer(text):
        body = m.group(2)
        headers = {}
        if ":" in body.split("\n", 1)[0]:
            head, _, body = body.partition("\n\n") if "\n\n" in body else body.partition("\r\n\r\n")
            for line in head.splitlines():
                k, _, v = line.partition(":")
                headers[k.strip()] = v.strip()
        der = base64.b64decode("".join(body.split()), validate=True)
        out.append((m.group(1), headers, der))
    return out


def evp_bytes_to_key(password: bytes, salt: bytes, key_len: int, iv_len: int = 0, md: str = "md5",
                     count: int = 1) -> Tuple[bytes, bytes]:
    """OpenSSL EVP_BytesToKey（传统 PEM 加密用 MD5、count=1、salt=IV 前 8 字节）。"""
    out = b""
    prev = b""
    while len(out) < key_len + iv_len:
        d = prev + password + salt
        for _ in range(count):
            d = hashlib.new(md, d).digest()
        prev = d
        out += d
    return out[:key_len], out[key_len:key_len + iv_len]


def pkcs12_kdf(password: str, salt: bytes, id_byte: int, iterations: int, n: int, hash: str = "sha256") -> bytes:
    """RFC 7292 附录 B.2 的 PKCS#12 密钥派生（password 按 BMPString + 双零结尾编码）。"""
    h = getattr(hashlib, hash)
    u = h().digest_size
    v = h().block_size
    pw = (password.encode("utf-16-be") + b"\x00\x00") if password is not None else b""
    D = bytes([id_byte]) * v

    def rep(x: bytes) -> bytes:
        if not x:
            return b""
        ln = v * ((len(x) + v - 1) // v)
        return (x * (ln // len(x) + 1))[:ln]

    I = bytearray(rep(salt) + rep(pw))
    out = b""
    while len(out) < n:
        A = D + bytes(I)
        for _ in range(iterations):
            A = h(A).digest()
        out += A
        if len(out) >= n:
            break
        B = (A * (v // u + 1))[:v]
        bi = int.from_bytes(B, "big") + 1
        for j in range(0, len(I), v):
            x = (int.from_bytes(I[j:j + v], "big") + bi) % (1 << (8 * v))
            I[j:j + v] = x.to_bytes(v, "big")
    return out[:n]


_CIPHERS = {"aes-128-cbc": (16, "aes128-CBC", "AES-128-CBC"),
            "aes-192-cbc": (24, "aes192-CBC", "AES-192-CBC"),
            "aes-256-cbc": (32, "aes256-CBC", "AES-256-CBC")}


def _cipher(name: str):
    try:
        return _CIPHERS[name.lower()]
    except KeyError:
        raise ValueError("cipher must be one of %s" % ", ".join(_CIPHERS)) from None


def _pbes2_encrypt(plain: bytes, password: bytes, rng: random.Random, iterations: int = 2048,
                   cipher: str = "aes-256-cbc", prf: str = "sha256", salt_len: int = 16) -> Tuple[bytes, bytes]:
    """PBES2(PBKDF2-HMAC-<prf>, AES-CBC) 加密，返回 (AlgorithmIdentifier DER, 密文)。"""
    klen, oid_name, _ = _cipher(cipher)
    salt = randbytes(rng, salt_len)
    iv = randbytes(rng, 16)
    key = hashlib.pbkdf2_hmac(prf, password, salt, iterations, klen)
    ct = _aes.cbc_encrypt(key, iv, plain)
    prf_alg = asn1.seq(asn1.oid("hmacWith" + prf.upper()), asn1.null())
    kdf_params = [asn1.octet(salt), asn1.integer(iterations)]
    if prf != "sha1":
        kdf_params.append(prf_alg)
    algid = asn1.seq(
        asn1.oid("pbes2"),
        asn1.seq(
            asn1.seq(asn1.oid("pbkdf2"), asn1.seq(*kdf_params)),
            asn1.seq(asn1.oid(oid_name), asn1.octet(iv)),
        ),
    )
    return algid, ct


def _pw(password) -> bytes:
    return password.encode("utf-8") if isinstance(password, str) else bytes(password)


def _finish(data: bytes, texts: list, ext: str, meta: dict, path) -> Artifact:
    a = Artifact(data=data, texts=texts, ext=ext, meta=meta)
    _save(a, path)
    return a


# ---------------------------------------------------------------------------
# 私钥 / 公钥
# ---------------------------------------------------------------------------

def private_key(key: KeyLike, *, format: str = "traditional", password: Optional[str] = None,
                cipher: str = "aes-256-cbc", iterations: int = 2048, prf: str = "sha256",
                encoding: str = "pem", rng: Optional[random.Random] = None, marker: str = "comment",
                marker_text: Optional[str] = None, ext: Optional[str] = None, path=None) -> Artifact:
    """把私钥编码为 PEM / DER 文件。

    key          RSAKey / ECKey / Ed25519Key（或其 Artifact）
    format       "traditional"：RSA→PKCS#1“RSA PRIVATE KEY”，EC→SEC1“EC PRIVATE KEY”（Ed25519 无此格式）；
                 "pkcs1" / "sec1" 是 traditional 的别名；"pkcs8"：“PRIVATE KEY” / “ENCRYPTED PRIVATE KEY”
    password     口令；None 表示不加密
    cipher       "aes-128-cbc" / "aes-192-cbc" / "aes-256-cbc"（默认）
                 traditional 加密：Proc-Type: 4,ENCRYPTED、DEK-Info: <CIPHER>,<IV>，密钥 = EVP_BytesToKey(MD5, 口令, IV[:8])
                 pkcs8 加密：PBES2 + PBKDF2-HMAC-<prf> + AES-CBC
    iterations   PBKDF2 迭代次数（OpenSSL 3 默认 2048）
    prf          PBKDF2 的 HMAC 哈希（默认 sha256）
    encoding     "pem"（默认）或 "der"（DER 无法放测试标记）
    rng          random.Random，用于盐与 IV
    marker       "comment"（默认，在 BEGIN 行前加一行 "# TEST SAMPLE - FICTIONAL DATA ..."）或 "none"
    marker_text  自定义标记行全文（默认 MARKER_COMMENT）
    ext          扩展名（默认 pem 为 "pem"、der 为 "der"）
    path         给出时同时写盘
    返回 Artifact：texts=[标记行, BEGIN 行, 头部行..., PEM 全文]；
    meta={key, kind, bits, format, label, password, cipher, der（PEM 内的 DER）, params, public_artifact, spki_sha256}
    """
    k = _as_key(key)
    rng = rng or default_rng("private_key")
    fmt = {"pkcs1": "traditional", "sec1": "traditional"}.get(format, format)
    headers = None
    if fmt == "traditional":
        if isinstance(k, RSAKey):
            label, der = "RSA PRIVATE KEY", k.pkcs1_der()
        elif isinstance(k, ECKey):
            label, der = "EC PRIVATE KEY", k.sec1_der()
        else:
            raise ValueError("Ed25519 has no traditional format; use format='pkcs8'")
        if password is not None:
            if encoding != "pem":
                raise ValueError("traditional encryption exists only in PEM")
            klen, _, dek = _cipher(cipher)
            iv = randbytes(rng, 16)
            ckey, _ = evp_bytes_to_key(_pw(password), iv[:8], klen)
            der = _aes.cbc_encrypt(ckey, iv, der)
            headers = [("Proc-Type", "4,ENCRYPTED"), ("DEK-Info", "%s,%s" % (dek, iv.hex().upper()))]
    elif fmt == "pkcs8":
        der = k.pkcs8_der()
        label = "PRIVATE KEY"
        if password is not None:
            algid, ct = _pbes2_encrypt(der, _pw(password), rng, iterations, cipher, prf)
            der = asn1.seq(algid, asn1.octet(ct))
            label = "ENCRYPTED PRIVATE KEY"
    else:
        raise ValueError("format must be traditional/pkcs1/sec1/pkcs8")
    pub = public_key(k, marker=marker, marker_text=marker_text)
    meta = {"key": k, "kind": k.kind, "bits": k.bits, "format": fmt if fmt == "pkcs8" else
            ("pkcs1" if k.kind == "rsa" else "sec1"), "label": label, "password": password,
            "cipher": cipher if password is not None else None, "der": der, "params": k.params(),
            "public_artifact": pub, "spki_sha256": hashlib.sha256(k.spki_der()).hexdigest()}
    if encoding == "der":
        return _finish(der, [], ext or "der", meta, path)
    pem = pem_encode(label, der, headers)
    mlines = _marker_lines(marker, marker_text)
    text = "".join(x + "\n" for x in mlines) + pem
    texts = mlines + ["-----BEGIN %s-----" % label] + ["%s: %s" % h for h in (headers or [])] + [pem]
    meta["pem"] = pem
    return _finish(text.encode("utf-8"), texts, ext or "pem", meta, path)


def rsa_private_key(rng: Optional[random.Random] = None, *, bits: int = 2048, key: Optional[RSAKey] = None,
                    format: str = "pkcs1", password: Optional[str] = None, cipher: str = "aes-256-cbc",
                    iterations: int = 2048, encoding: str = "pem", marker: str = "comment",
                    marker_text: Optional[str] = None, ext: Optional[str] = None, path=None) -> Artifact:
    """生成（或编码给定的）RSA 私钥文件。

    rng      random.Random（素数生成种子、盐、IV 都从中取）
    bits     模长，默认 2048（可选 1024 / 3072 / 4096）
    key      已有 RSAKey（给出时不再生成）
    format   "pkcs1"（BEGIN RSA PRIVATE KEY，默认）或 "pkcs8"（BEGIN PRIVATE KEY）
    password 口令（pkcs1 → Proc-Type/DEK-Info 传统加密；pkcs8 → ENCRYPTED PRIVATE KEY）
    其余参数见 private_key()。返回 Artifact（meta['key'] 为 RSAKey）。
    """
    rng = rng or default_rng("rsa_private_key")
    k = key or gen_rsa_key(rng, bits)
    return private_key(k, format=format, password=password, cipher=cipher, iterations=iterations,
                       encoding=encoding, rng=rng, marker=marker, marker_text=marker_text, ext=ext, path=path)


def ec_private_key(rng: Optional[random.Random] = None, *, key: Optional[ECKey] = None, format: str = "sec1",
                   password: Optional[str] = None, cipher: str = "aes-256-cbc", iterations: int = 2048,
                   encoding: str = "pem", marker: str = "comment", marker_text: Optional[str] = None,
                   ext: Optional[str] = None, path=None) -> Artifact:
    """生成（或编码给定的）P-256 EC 私钥文件。format："sec1"（BEGIN EC PRIVATE KEY，默认）或 "pkcs8"。
    其余参数见 private_key()。"""
    rng = rng or default_rng("ec_private_key")
    k = key or gen_ec_key(rng)
    return private_key(k, format=format, password=password, cipher=cipher, iterations=iterations,
                       encoding=encoding, rng=rng, marker=marker, marker_text=marker_text, ext=ext, path=path)


def ed25519_private_key(rng: Optional[random.Random] = None, *, key: Optional[Ed25519Key] = None,
                        password: Optional[str] = None, iterations: int = 2048, encoding: str = "pem",
                        marker: str = "comment", marker_text: Optional[str] = None, ext: Optional[str] = None,
                        path=None) -> Artifact:
    """生成（或编码给定的）Ed25519 私钥（PKCS#8 / RFC 8410，可选 PBES2 加密）。"""
    rng = rng or default_rng("ed25519_private_key")
    k = key or gen_ed25519_key(rng)
    return private_key(k, format="pkcs8", password=password, iterations=iterations, encoding=encoding,
                       rng=rng, marker=marker, marker_text=marker_text, ext=ext, path=path)


def public_key(key: KeyLike, *, format: str = "spki", encoding: str = "pem", marker: str = "comment",
               marker_text: Optional[str] = None, ext: Optional[str] = None, path=None) -> Artifact:
    """公钥文件。format："spki"（BEGIN PUBLIC KEY，默认）或 "pkcs1"（BEGIN RSA PUBLIC KEY，仅 RSA）。"""
    k = _as_key(key)
    if format == "pkcs1":
        if not isinstance(k, RSAKey):
            raise ValueError("pkcs1 public key only for RSA")
        label, der = "RSA PUBLIC KEY", k.pkcs1_public_der()
    else:
        label, der = "PUBLIC KEY", k.spki_der()
    meta = {"key": k, "kind": k.kind, "label": label, "der": der}
    if encoding == "der":
        return _finish(der, [], ext or "der", meta, path)
    pem = pem_encode(label, der)
    mlines = _marker_lines(marker, marker_text)
    meta["pem"] = pem
    return _finish(("".join(x + "\n" for x in mlines) + pem).encode("utf-8"),
                   mlines + ["-----BEGIN %s-----" % label, pem], ext or "pem", meta, path)


# ---------------------------------------------------------------------------
# X.509
# ---------------------------------------------------------------------------

_NAME_ORDER = ["C", "ST", "L", "O", "OU", "CN", "emailAddress"]


def make_name(cn: str, *, o: Optional[str] = "澜川商业银行股份有限公司", ou: Optional[Union[str, Sequence[str]]] = None,
              c: Optional[str] = "CN", st: Optional[str] = None, l: Optional[str] = None,
              email: Optional[str] = None, marker_ou: bool = True) -> List[Tuple[str, str]]:
    """构造证书主题 / 颁发者名称（[(属性, 值)]，按 C, ST, L, O, OU..., CN, emailAddress 顺序）。

    marker_ou=True 时追加 OU=TEST SAMPLE - FICTIONAL DATA（UTF8String，作为二进制格式中的测试标记）。
    """
    out: List[Tuple[str, str]] = []
    if c:
        out.append(("C", c))
    if st:
        out.append(("ST", st))
    if l:
        out.append(("L", l))
    if o:
        out.append(("O", o))
    ous = [ou] if isinstance(ou, str) else list(ou or [])
    if marker_ou and TEST_MARKER not in ous:
        ous.append(TEST_MARKER)
    for x in ous:
        out.append(("OU", x))
    out.append(("CN", cn))
    if email:
        out.append(("emailAddress", email))
    return out


def _norm_name(name) -> List[Tuple[str, str]]:
    if isinstance(name, dict):
        items = []
        for k in _NAME_ORDER:
            v = name.get(k)
            if v is None:
                continue
            for x in ([v] if isinstance(v, str) else v):
                items.append((k, x))
        for k, v in name.items():
            if k not in _NAME_ORDER:
                for x in ([v] if isinstance(v, str) else v):
                    items.append((k, x))
        return items
    if isinstance(name, str):
        return make_name(name)
    return [(k, v) for k, v in name]


def _name_der(name: List[Tuple[str, str]]) -> bytes:
    rdns = []
    for k, v in name:
        if k == "C":
            val = asn1.printable(v)
        elif k in ("emailAddress", "DC"):
            val = asn1.ia5(v)
        elif k == "serialNumber":
            val = asn1.printable(v)
        else:
            val = asn1.utf8(v)
        rdns.append(asn1.set_of(asn1.seq(asn1.oid(k), val)))
    return asn1.seq(*rdns)


def name_to_str(name, sep: str = ", ") -> str:
    """名称转字符串（OpenSSL 风格顺序：C=CN, O=..., OU=..., CN=...）。"""
    return sep.join("%s=%s" % (k, v) for k, v in _norm_name(name))


def _key_usage_der(usages: Sequence[str]) -> bytes:
    bits = {"digitalSignature": 0, "nonRepudiation": 1, "contentCommitment": 1, "keyEncipherment": 2,
            "dataEncipherment": 3, "keyAgreement": 4, "keyCertSign": 5, "cRLSign": 6,
            "encipherOnly": 7, "decipherOnly": 8}
    v = 0
    for u in usages:
        v |= 1 << (15 - bits[u])
    raw = v.to_bytes(2, "big")
    if raw[1] == 0:
        raw = raw[:1]
    last = raw[-1]
    unused = 0
    while unused < 8 and not (last >> unused) & 1:
        unused += 1
    if last == 0:
        raw, unused = b"", 0
    return asn1.bitstring(raw, unused)


def _general_names(names: Sequence[str]) -> Tuple[bytes, List[str]]:
    parts, disp = [], []
    for s in names:
        if s.startswith("DNS:"):
            kind, val = "dns", s[4:]
        elif s.startswith("IP:"):
            kind, val = "ip", s[3:]
        elif s.startswith("email:"):
            kind, val = "email", s[6:]
        elif s.startswith("URI:"):
            kind, val = "uri", s[4:]
        else:
            try:
                ipaddress.ip_address(s)
                kind, val = "ip", s
            except ValueError:
                if "://" in s:
                    kind, val = "uri", s
                elif "@" in s:
                    kind, val = "email", s
                else:
                    kind, val = "dns", s
        if kind == "dns":
            parts.append(asn1.tlv(0x82, val.encode("ascii")))
            disp.append("DNS:" + val)
        elif kind == "ip":
            ip = ipaddress.ip_address(val)
            parts.append(asn1.tlv(0x87, ip.packed))
            disp.append("IP:" + str(ip))
        elif kind == "email":
            parts.append(asn1.tlv(0x81, val.encode("ascii")))
            disp.append("email:" + val)
        else:
            parts.append(asn1.tlv(0x86, val.encode("ascii")))
            disp.append("URI:" + val)
    return asn1.seq(*parts), disp


def _ext(oid_name: str, value: bytes, critical: bool = False) -> bytes:
    items = [asn1.oid(oid_name)]
    if critical:
        items.append(asn1.boolean(True))
    items.append(asn1.octet(value))
    return asn1.seq(*items)


def _aware(dt: Optional[_dt.datetime]) -> _dt.datetime:
    dt = dt or DEFAULT_DT
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=DEFAULT_TZ)
    return dt.astimezone(_dt.timezone.utc)


def _serial(rng: random.Random) -> int:
    while True:
        b = bytearray(randbytes(rng, 16))
        b[0] &= 0x7F
        v = int.from_bytes(b, "big")
        if v >> 120:
            return v


def _cert_texts(subject, issuer, san_disp, marker_lines) -> List[str]:
    t = list(marker_lines)
    t += [v for _, v in subject]
    t.append(name_to_str(subject))
    t.append(name_to_str(issuer))
    t += [v for _, v in issuer if v not in t]
    for s in san_disp:
        t.append(s)
        t.append(s.split(":", 1)[1])
    return t


def certificate(*, subject, key: KeyLike, issuer: Optional[Artifact] = None, issuer_key: Optional[KeyLike] = None,
                serial: Optional[int] = None, not_before: Optional[_dt.datetime] = None,
                not_after: Optional[_dt.datetime] = None, days: int = 3650, is_ca: bool = False,
                path_len: Optional[int] = None, san: Sequence[str] = (), key_usage: Optional[Sequence[str]] = None,
                ext_key_usage: Optional[Sequence[str]] = None, ski: bool = True, aki: bool = True,
                hash: str = "sha256", encoding: str = "pem", ext: Optional[str] = None, marker: str = "comment",
                marker_text: Optional[str] = None, comment_subject: bool = True,
                rng: Optional[random.Random] = None, path=None) -> Artifact:
    """通用 X.509 v3 证书生成器（CA 签发或自签）。

    subject        主题：make_name() 的结果 [(属性, 值)]、dict（如 {"CN": "...", "O": "..."}）或字符串（作为 CN）
    key            主题密钥（RSAKey / ECKey / Ed25519Key 或私钥 Artifact）
    issuer         颁发者证书 Artifact（由本模块生成，含 meta['subject'/'key'/'ski']）；None 表示自签
    issuer_key     颁发者私钥；默认 issuer.meta['key']，自签时为 key
    serial         序列号（正整数）；None 时从 rng 取 16 字节（最高位清零）
    not_before     生效时间（默认 DEFAULT_DT；naive 按 +08:00）；not_after 默认 not_before + days
    days           有效天数（默认 3650，即约 10 年）
    is_ca/path_len basicConstraints（critical）
    san            subjectAltName 列表：可写 "DNS:x" / "IP:x" / "email:x" / "URI:x"，或裸值自动识别
    key_usage      keyUsage 名称列表；默认 CA=[keyCertSign, cRLSign, digitalSignature]，
                   RSA 终端=[digitalSignature, keyEncipherment]，EC / Ed25519 终端=[digitalSignature]
    ext_key_usage  EKU 名称列表（如 ["serverAuth", "clientAuth"]）；None 表示不加
    ski / aki      是否加 subjectKeyIdentifier（SHA-1 of subjectPublicKey）/ authorityKeyIdentifier
    hash           签名哈希（RSA / ECDSA 用；默认 sha256 → sha256WithRSAEncryption / ecdsa-with-SHA256）
    encoding       "pem"（默认）或 "der"
    ext            扩展名：pem 默认 "crt"，der 默认 "der"（可用 crt / cer / pem / der）
    marker         "comment"（PEM 前加测试标记行与 Subject / Issuer / SAN 注释行）或 "none"
    comment_subject marker="comment" 时是否额外输出 "# Subject: ..." 等行（便于纯文本检索 CN）
    返回 Artifact：meta={der, pem, key, key_artifact, subject, issuer, subject_str, issuer_str, serial, serial_hex,
    not_before, not_after, sha256_fingerprint, sha1_fingerprint, ski, san, is_ca, sig_alg, issuer_artifact}
    """
    rng = rng or default_rng("certificate")
    k = _as_key(key)
    subj = _norm_name(subject)
    if issuer is None:
        iss_name = subj
        ikey = _as_key(issuer_key) if issuer_key is not None else k
        iss_ski = None
    else:
        iss_name = issuer.meta["subject"]
        ikey = _as_key(issuer_key if issuer_key is not None else issuer.meta["key"])
        iss_ski = issuer.meta.get("ski")
    if serial is None:
        serial = _serial(rng)
    nb = _aware(not_before)
    na = _aware(not_after) if not_after is not None else nb + _dt.timedelta(days=days)
    my_ski = hashlib.sha1(k.public_key_bits()).digest()
    if issuer is None:
        iss_ski = my_ski
    if key_usage is None:
        if is_ca:
            key_usage = ["digitalSignature", "keyCertSign", "cRLSign"]
        elif isinstance(k, RSAKey):
            key_usage = ["digitalSignature", "keyEncipherment"]
        else:
            key_usage = ["digitalSignature"]
    exts = []
    bc = [asn1.boolean(True)] if is_ca else []
    if is_ca and path_len is not None:
        bc.append(asn1.integer(path_len))
    exts.append(_ext("basicConstraints", asn1.seq(*bc), critical=True))
    if key_usage:
        exts.append(_ext("keyUsage", _key_usage_der(key_usage), critical=True))
    if ext_key_usage:
        exts.append(_ext("extKeyUsage", asn1.seq(*[asn1.oid(x) for x in ext_key_usage])))
    san_disp: List[str] = []
    if san:
        gn, san_disp = _general_names(list(san))
        exts.append(_ext("subjectAltName", gn))
    if ski:
        exts.append(_ext("subjectKeyIdentifier", asn1.octet(my_ski)))
    if aki and iss_ski is not None:
        exts.append(_ext("authorityKeyIdentifier", asn1.seq(asn1.implicit_prim(0, iss_ski))))
    sig_alg = ikey.sig_alg_id(hash)
    tbs = asn1.seq(
        asn1.explicit(0, asn1.integer(2)),
        asn1.integer(serial),
        sig_alg,
        _name_der(iss_name),
        asn1.seq(asn1.x509_time(nb), asn1.x509_time(na)),
        _name_der(subj),
        k.spki_der(),
        asn1.explicit(3, asn1.seq(*exts)),
    )
    sig = ikey.sign_x509(tbs, hash)
    der = asn1.seq(tbs, sig_alg, asn1.bitstring(sig))
    sig_name = asn1.oid_name(asn1.decode(sig_alg)[0].as_oid())
    key_art = private_key(k, marker=marker, marker_text=marker_text, rng=random.Random(serial),
                          format="traditional" if not isinstance(k, Ed25519Key) else "pkcs8")
    meta = {
        "der": der, "key": k, "key_artifact": key_art, "subject": subj, "issuer": iss_name,
        "subject_str": name_to_str(subj), "issuer_str": name_to_str(iss_name), "serial": serial,
        "serial_hex": "%X" % serial, "not_before": nb, "not_after": na,
        "sha256_fingerprint": fingerprint(der, "sha256"), "sha1_fingerprint": fingerprint(der, "sha1"),
        "ski": my_ski, "san": san_disp, "is_ca": is_ca, "sig_alg": sig_name, "issuer_artifact": issuer,
        "label": "CERTIFICATE", "cn": dict(subj).get("CN"),
    }
    return _render_cert(meta, encoding, ext, marker, marker_text, comment_subject, path)


def _render_cert(meta: dict, encoding: str, ext: Optional[str], marker: str, marker_text: Optional[str],
                 comment_subject: bool, path) -> Artifact:
    der = meta["der"]
    pem = pem_encode("CERTIFICATE", der)
    meta = dict(meta)
    meta["pem"] = pem
    meta["encoding"] = encoding
    if encoding == "der":
        texts = _cert_texts(meta["subject"], meta["issuer"], meta["san"], [])
        return _finish(der, texts, ext or "der", meta, path)
    extra = []
    if marker == "comment" and comment_subject:
        extra = ["Subject: " + meta["subject_str"], "Issuer: " + meta["issuer_str"]]
        if meta["san"]:
            extra.append("SAN: " + ", ".join(meta["san"]))
        extra.append("SHA256 Fingerprint: " + meta["sha256_fingerprint"])
    mlines = _marker_lines(marker, marker_text, extra)
    text = "".join(x + "\n" for x in mlines) + pem
    texts = _cert_texts(meta["subject"], meta["issuer"], meta["san"], mlines) + [pem]
    return _finish(text.encode("utf-8"), texts, ext or "crt", meta, path)


def convert_certificate(cert: Artifact, *, encoding: str = "der", ext: Optional[str] = None,
                        marker: str = "comment", marker_text: Optional[str] = None, comment_subject: bool = True,
                        path=None) -> Artifact:
    """把本模块生成的证书 Artifact 换一种编码 / 扩展名输出（如 PEM .crt → DER .cer）。"""
    return _render_cert(cert.meta, encoding, ext, marker, marker_text, comment_subject, path)


def cert_chain_pem(*certs: Artifact, marker: str = "comment", marker_text: Optional[str] = None,
                   ext: str = "pem", path=None) -> Artifact:
    """把多张证书拼成 PEM 证书链 / CA bundle（如 fullchain.pem），每张前带 Subject 注释行。"""
    parts, texts = [], []
    mlines = _marker_lines(marker, marker_text)
    for c in certs:
        meta = c.meta
        if marker == "comment":
            parts.append("# Subject: %s\n# Issuer: %s\n" % (meta["subject_str"], meta["issuer_str"]))
        parts.append(meta["pem"])
        texts += _cert_texts(meta["subject"], meta["issuer"], meta["san"], []) + [meta["pem"]]
    text = "".join(x + "\n" for x in mlines) + "".join(parts)
    return _finish(text.encode("utf-8"), mlines + texts, ext, {"certs": list(certs)}, path)


def _gen_key(key_type: str, rng: random.Random, bits: int):
    if key_type == "rsa":
        return gen_rsa_key(rng, bits)
    if key_type in ("ec", "ecdsa", "p256"):
        return gen_ec_key(rng)
    if key_type == "ed25519":
        return gen_ed25519_key(rng)
    raise ValueError("key_type must be rsa / ec / ed25519")


def ca_certificate(rng: Optional[random.Random] = None, *, key: Optional[KeyLike] = None, key_type: str = "rsa",
                   bits: int = 2048, cn: str = "澜川银行测试根CA", o: Optional[str] = "澜川商业银行股份有限公司",
                   ou: Optional[Union[str, Sequence[str]]] = None, c: Optional[str] = "CN", st: Optional[str] = None,
                   l: Optional[str] = None, subject=None, serial: Optional[int] = None,
                   not_before: Optional[_dt.datetime] = None, days: int = 3650, path_len: Optional[int] = None,
                   hash: str = "sha256", encoding: str = "pem", ext: Optional[str] = None, marker: str = "comment",
                   marker_text: Optional[str] = None, path=None) -> Artifact:
    """自签 CA 证书。

    key / key_type / bits  CA 密钥：给定 key，或按 key_type（"rsa" 默认 / "ec" / "ed25519"）与 bits 生成
    cn, o, ou, c, st, l    主题字段（默认 C=CN, O=澜川商业银行股份有限公司, OU=TEST SAMPLE - FICTIONAL DATA, CN=澜川银行测试根CA）
    subject                直接给出完整主题（覆盖上面字段）
    其余参数见 certificate()。返回 Artifact（meta['key'] 为 CA 私钥，meta['key_artifact'] 为其 PEM）。
    """
    rng = rng or default_rng("ca_certificate")
    k = _as_key(key) if key is not None else _gen_key(key_type, rng, bits)
    subj = subject if subject is not None else make_name(cn, o=o, ou=ou, c=c, st=st, l=l)
    return certificate(subject=subj, key=k, serial=serial, not_before=not_before, days=days, is_ca=True,
                       path_len=path_len, hash=hash, encoding=encoding, ext=ext, marker=marker,
                       marker_text=marker_text, rng=rng, path=path)


def server_certificate(ca: Artifact, rng: Optional[random.Random] = None, *, key: Optional[KeyLike] = None,
                       key_type: Optional[str] = None, bits: int = 2048, cn: str = "www.example.com",
                       san: Optional[Sequence[str]] = None, o: Optional[str] = "澜川商业银行股份有限公司",
                       ou: Optional[Union[str, Sequence[str]]] = None, c: Optional[str] = "CN",
                       st: Optional[str] = None, l: Optional[str] = None, subject=None,
                       serial: Optional[int] = None, not_before: Optional[_dt.datetime] = None, days: int = 3650,
                       client_auth: bool = False, hash: str = "sha256", encoding: str = "pem",
                       ext: Optional[str] = None, marker: str = "comment", marker_text: Optional[str] = None,
                       path=None) -> Artifact:
    """由 CA 签发的 TLS 服务器证书。

    ca        ca_certificate() 的返回值
    key_type  None 时与 CA 密钥同类型；也可 "rsa" / "ec" / "ed25519"
    cn        CN（默认 www.example.com，应使用保留域名）
    san       SAN 列表；默认 [cn, "api.example.com", "192.0.2.10", "2001:db8::10"]
    client_auth  True 时 EKU 同时含 clientAuth
    其余参数见 certificate()。签名算法由 CA 密钥决定（RSA→sha256WithRSAEncryption，EC→ecdsa-with-SHA256）。
    """
    rng = rng or default_rng("server_certificate")
    if key is not None:
        k = _as_key(key)
    else:
        kt = key_type or _as_key(ca).kind
        k = _gen_key(kt, rng, bits)
    subj = subject if subject is not None else make_name(cn, o=o, ou=ou, c=c, st=st, l=l)
    if san is None:
        san = [cn, "api.example.com", "192.0.2.10", "2001:db8::10"]
    eku = ["serverAuth"] + (["clientAuth"] if client_auth else [])
    return certificate(subject=subj, key=k, issuer=ca, serial=serial, not_before=not_before, days=days,
                       san=san, ext_key_usage=eku, hash=hash, encoding=encoding, ext=ext, marker=marker,
                       marker_text=marker_text, rng=rng, path=path)


def client_certificate(ca: Artifact, rng: Optional[random.Random] = None, *, cn: str = "zhangsan@example.com",
                       email: Optional[str] = "zhangsan@example.com", key: Optional[KeyLike] = None,
                       key_type: Optional[str] = None, bits: int = 2048, o: Optional[str] = "澜川商业银行股份有限公司",
                       ou: Optional[Union[str, Sequence[str]]] = None, c: Optional[str] = "CN",
                       san: Optional[Sequence[str]] = None, serial: Optional[int] = None,
                       not_before: Optional[_dt.datetime] = None, days: int = 3650, hash: str = "sha256",
                       encoding: str = "pem", ext: Optional[str] = None, marker: str = "comment",
                       marker_text: Optional[str] = None, path=None) -> Artifact:
    """由 CA 签发的客户端 / 个人证书（EKU clientAuth + emailProtection，SAN 默认 email）。"""
    rng = rng or default_rng("client_certificate")
    k = _as_key(key) if key is not None else _gen_key(key_type or _as_key(ca).kind, rng, bits)
    subj = make_name(cn, o=o, ou=ou, c=c, email=email)
    if san is None:
        san = ["email:" + email] if email else []
    return certificate(subject=subj, key=k, issuer=ca, serial=serial, not_before=not_before, days=days,
                       san=san, ext_key_usage=["clientAuth", "emailProtection"], hash=hash, encoding=encoding,
                       ext=ext, marker=marker, marker_text=marker_text, rng=rng, path=path)


# ---------------------------------------------------------------------------
# PKCS#12
# ---------------------------------------------------------------------------

def _attrs(friendly: Optional[str], local_id: Optional[bytes]) -> List[bytes]:
    out = []
    if friendly is not None:
        out.append(asn1.seq(asn1.oid("friendlyName"), asn1.set_of(asn1.bmp(friendly))))
    if local_id is not None:
        out.append(asn1.seq(asn1.oid("localKeyID"), asn1.set_of(asn1.octet(local_id))))
    return out


def _safebag(bag_oid: str, value: bytes, attrs: List[bytes]) -> bytes:
    items = [asn1.oid(bag_oid), asn1.explicit(0, value)]
    if attrs:
        items.append(asn1.set_of(*attrs))
    return asn1.seq(*items)


def _certbag(der: bytes, attrs: List[bytes]) -> bytes:
    return _safebag("certBag", asn1.seq(asn1.oid("x509Certificate"), asn1.explicit(0, asn1.octet(der))), attrs)


def _data_ci(content: bytes) -> bytes:
    return asn1.seq(asn1.oid("data"), asn1.explicit(0, asn1.octet(content)))


def _enc_data_ci(content: bytes, password: bytes, rng, iterations: int, cipher: str) -> bytes:
    algid, ct = _pbes2_encrypt(content, password, rng, iterations, cipher)
    eci = asn1.seq(asn1.oid("data"), algid, asn1.implicit_prim(0, ct))
    return asn1.seq(asn1.oid("encryptedData"), asn1.explicit(0, asn1.seq(asn1.integer(0), eci)))


def pkcs12(*, key: KeyLike, cert, ca_certs: Sequence = (), password: str = "Fake@2024",
           friendly_name: Optional[str] = None, cert_encryption: str = "all", iterations: int = 2048,
           mac_iterations: int = 2048, mac_hash: str = "sha256", cipher: str = "aes-256-cbc",
           local_key_id: Optional[bytes] = None, ext: str = "p12", rng: Optional[random.Random] = None,
           path=None) -> Artifact:
    """PKCS#12 / PFX 文件（OpenSSL 3 默认结构，可被 openssl pkcs12 读取）。

    key              私钥（RSA / EC / Ed25519）
    cert             终端证书（证书 Artifact、DER 或 PEM 字节）
    ca_certs         CA / 中间证书列表
    password         口令（同时用于密钥包加密、证书包加密和 MAC）
    friendly_name    friendlyName（BMPString）；默认取证书 CN
    cert_encryption  "all"（默认，全部证书放进 PBES2 加密的 encryptedData，与 OpenSSL 3 一致）
                     "leaf"（终端证书加密，CA 证书明文：CA 主题中的 OU=TEST SAMPLE - FICTIONAL DATA 以明文可见）
                     "none"（全部证书明文，证书中的 CN / OU 可直接检索）
    iterations       PBKDF2 迭代次数（默认 2048）；mac_iterations MAC 的 PKCS#12 KDF 迭代次数（默认 2048）
    mac_hash         MAC 哈希（默认 sha256 → HMAC-SHA256）
    cipher           PBES2 内层算法（默认 aes-256-cbc）
    local_key_id     localKeyID；默认为终端证书 DER 的 SHA-1（与 OpenSSL 一致）
    ext              "p12"（默认）或 "pfx"
    返回 Artifact：texts=[friendlyName, 明文证书中的主题字段...]；meta={password, friendly_name, local_key_id,
    key, cert_der, ca_ders, cert_encryption, plain_texts（不需口令即可从字节中看到的字符串）}
    """
    if cert_encryption not in ("all", "leaf", "none"):
        raise ValueError("cert_encryption must be all / leaf / none")
    if not password:
        raise ValueError("password required")
    rng = rng or default_rng("pkcs12")
    k = _as_key(key)
    cder = _as_cert_der(cert)
    cas = [_as_cert_der(x) for x in ca_certs]
    if local_key_id is None:
        local_key_id = hashlib.sha1(cder).digest()
    cert_info = _quick_cert_info(cder)
    if friendly_name is None:
        friendly_name = cert_info["cn"] or "key"
    pw = _pw(password)
    attrs = _attrs(friendly_name, local_key_id)
    leaf_bag = _certbag(cder, attrs)
    ca_bags = [_certbag(d, []) for d in cas]
    cis = []
    plain_texts: List[str] = []
    if cert_encryption == "all":
        cis.append(_enc_data_ci(asn1.seq(leaf_bag, *ca_bags), pw, rng, iterations, cipher))
    elif cert_encryption == "leaf":
        cis.append(_enc_data_ci(asn1.seq(leaf_bag), pw, rng, iterations, cipher))
        if ca_bags:
            cis.append(_data_ci(asn1.seq(*ca_bags)))
            for d in cas:
                plain_texts += _quick_cert_info(d)["values"]
    else:
        cis.append(_data_ci(asn1.seq(leaf_bag, *ca_bags)))
        plain_texts += cert_info["values"]
        for d in cas:
            plain_texts += _quick_cert_info(d)["values"]
    algid, ct = _pbes2_encrypt(k.pkcs8_der(), pw, rng, iterations, cipher)
    keybag = _safebag("pkcs8ShroudedKeyBag", asn1.seq(algid, asn1.octet(ct)), attrs)
    cis.append(_data_ci(asn1.seq(keybag)))
    auth_safe = asn1.seq(*cis)
    mac_salt = randbytes(rng, 8)
    hf = getattr(hashlib, mac_hash)
    mkey = pkcs12_kdf(password, mac_salt, 3, mac_iterations, hf().digest_size, mac_hash)
    mac = hmac.new(mkey, auth_safe, hf).digest()
    mac_data = asn1.seq(asn1.seq(asn1.seq(asn1.oid(mac_hash), asn1.null()), asn1.octet(mac)),
                        asn1.octet(mac_salt), asn1.integer(mac_iterations))
    pfx = asn1.seq(asn1.integer(3), _data_ci(auth_safe), mac_data)
    seen = []
    for t in plain_texts:
        if t not in seen:
            seen.append(t)
    texts = [friendly_name] + seen
    meta = {"password": password, "friendly_name": friendly_name, "local_key_id": local_key_id, "key": k,
            "cert_der": cder, "ca_ders": cas, "cert_encryption": cert_encryption, "plain_texts": seen,
            "mac_hash": mac_hash, "iterations": iterations, "mac_iterations": mac_iterations,
            "cn": cert_info["cn"]}
    return _finish(pfx, texts, ext, meta, path)


def _quick_cert_info(der: bytes) -> dict:
    """从证书 DER 中取主题 CN 与各字符串字段（供 texts 使用）。"""
    n = asn1.decode(der)
    tbs = n[0]
    idx = 1 if tbs[0].tag == 0xA0 else 0
    subj = tbs[idx + 4]
    issuer = tbs[idx + 2]
    vals, cn = [], None
    for nm in (subj, issuer):
        for rdn in nm:
            for atv in rdn:
                try:
                    v = atv[1].as_str()
                except asn1.ASN1Error:
                    continue
                if nm is subj and atv[0].as_oid() == asn1.OID["CN"]:
                    cn = v
                if v not in vals:
                    vals.append(v)
    return {"cn": cn, "values": vals}


# ---------------------------------------------------------------------------
# JKS
# ---------------------------------------------------------------------------

def _java_utf(s: str) -> bytes:
    out = bytearray()
    for ch in s:
        c = ord(ch)
        if c > 0xFFFF:  # 补充平面：按 UTF-16 代理对逐个编码（Java modified UTF-8）
            hi = 0xD800 + ((c - 0x10000) >> 10)
            lo = 0xDC00 + ((c - 0x10000) & 0x3FF)
            for u in (hi, lo):
                out += bytes([0xE0 | (u >> 12), 0x80 | ((u >> 6) & 0x3F), 0x80 | (u & 0x3F)])
        elif 0 < c < 0x80:
            out.append(c)
        elif c < 0x800:
            out += bytes([0xC0 | (c >> 6), 0x80 | (c & 0x3F)])
        else:
            out += bytes([0xE0 | (c >> 12), 0x80 | ((c >> 6) & 0x3F), 0x80 | (c & 0x3F)])
    if len(out) > 0xFFFF:
        raise ValueError("string too long")
    return len(out).to_bytes(2, "big") + bytes(out)


def _jks_protect(plain: bytes, password: str, rng: random.Random) -> bytes:
    pw = password.encode("utf-16-be")
    salt = randbytes(rng, 20)
    digest = salt
    stream = b""
    while len(stream) < len(plain):
        digest = hashlib.sha1(pw + digest).digest()
        stream += digest
    enc = bytes(a ^ b for a, b in zip(plain, stream))
    check = hashlib.sha1(pw + plain).digest()
    return salt + enc + check


def jks_keystore(*, trusted: Sequence[Tuple[str, object]] = (),
                 private: Sequence[Tuple[str, KeyLike, Sequence]] = (), password: str = "changeit",
                 key_password: Optional[str] = None, dt: Optional[_dt.datetime] = None,
                 rng: Optional[random.Random] = None, ext: str = "jks", path=None) -> Artifact:
    """Java JKS 密钥库（魔数 0xFEEDFEED，版本 2）。

    trusted       [(别名, 证书)]：trustedCertEntry（tag 2）；证书为 Artifact / DER / PEM
    private       [(别名, 私钥, [证书链...])]：PrivateKeyEntry（tag 1），私钥以 PKCS#8 经 Sun KeyProtector
                  （OID 1.3.6.1.4.1.42.2.17.1.1，SHA-1 流异或）保护
    password      密钥库口令（默认 "changeit"，keytool 的默认值）；用于末尾完整性摘要
    key_password  私钥保护口令（默认与 password 相同）
    dt            条目创建时间（默认 DEFAULT_DT；naive 按 +08:00；写成 Java 毫秒时间戳）
    别名会转成小写（与 keytool 一致）。
    返回 Artifact：texts=[别名..., 证书中的主题字段...]；meta={password, aliases, entries}
    """
    rng = rng or default_rng("jks")
    ts = int(_aware(dt).timestamp() * 1000)
    body = bytearray()
    entries = []
    texts: List[str] = []
    n = len(trusted) + len(private)
    body += (0xFEEDFEED).to_bytes(4, "big") + (2).to_bytes(4, "big") + n.to_bytes(4, "big")
    kpw = key_password if key_password is not None else password
    for alias, key, chain in private:
        k = _as_key(key)
        a = alias.lower()
        prot = _jks_protect(k.pkcs8_der(), kpw, rng)
        epki = asn1.seq(asn1.seq(asn1.oid("sunJKSKeyProtector"), asn1.null()), asn1.octet(prot))
        body += (1).to_bytes(4, "big") + _java_utf(a) + ts.to_bytes(8, "big")
        body += len(epki).to_bytes(4, "big") + epki
        ders = [_as_cert_der(c) for c in chain]
        body += len(ders).to_bytes(4, "big")
        for d in ders:
            body += _java_utf("X.509") + len(d).to_bytes(4, "big") + d
            texts += [v for v in _quick_cert_info(d)["values"] if v not in texts]
        entries.append({"alias": a, "type": "PrivateKeyEntry", "key": k, "chain": ders})
        texts.insert(0, a)
    for alias, cert in trusted:
        a = alias.lower()
        d = _as_cert_der(cert)
        body += (2).to_bytes(4, "big") + _java_utf(a) + ts.to_bytes(8, "big")
        body += _java_utf("X.509") + len(d).to_bytes(4, "big") + d
        entries.append({"alias": a, "type": "trustedCertEntry", "cert": d})
        texts.insert(0, a)
        texts += [v for v in _quick_cert_info(d)["values"] if v not in texts]
    digest = hashlib.sha1(password.encode("utf-16-be") + b"Mighty Aphrodite" + bytes(body)).digest()
    data = bytes(body) + digest
    meta = {"password": password, "key_password": kpw, "aliases": [e["alias"] for e in entries],
            "entries": entries, "timestamp_ms": ts}
    return _finish(data, texts, ext, meta, path)
