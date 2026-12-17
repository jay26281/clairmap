"""opsfmt：运维与开发类配置文件的参数化写入函数（调用方只填业务数据）。

所有函数也可从 fmtkit.textfmt 导入。只依赖 Python 标准库；同样输入（含同种子 rng）两次调用字节相同。

覆盖的格式（函数 → 文件）：
    write_rdp                 .rdp（UTF-16LE + BOM + CRLF，password 51:b: DPAPI blob 结构正确、内容虚构）
    write_ovpn                .ovpn（内联 <ca>/<cert>/<key>/<tls-auth>/<auth-user-pass>）
    write_wireguard           wg0.conf（真实 X25519 密钥对）
    write_ssh_config          ~/.ssh/config
    write_tnsnames            tnsnames.ora
    write_odbc_ini            odbc.ini（unixODBC）
    write_cisco_ios           Cisco IOS running-config（type 5 MD5-crypt / type 7 / type 8 PBKDF2 / type 9 scrypt 真实算法）
    write_huawei_vrp          华为 VRP（cipher %^%#..%^%# / irreversible-cipher $1a$..$：格式正确的虚构密文）
    write_h3c_comware         H3C Comware 5/7（cipher $c$3$.. / hash $h$6$..：格式正确的虚构密文）
    write_fortigate           FortiGate FortiOS（管理员 ENC SH2/AK1 哈希真实构造；ENC 可逆字段按公开硬编码密钥真实加密）
    write_reg                 .reg（UTF-16LE + BOM + CRLF，"Windows Registry Editor Version 5.00"）
    write_plist               .plist（plistlib：XML 或二进制）
    write_ipynb               .ipynb（nbformat 4.5）
    write_har                 .har（HAR 1.2）
    write_postman_collection  .postman_collection.json（v2.1）
    write_openapi             openapi.yaml / openapi.json（OpenAPI 3.0.3）
    write_terraform / write_tfvars / write_tfstate   .tf / .tfvars / terraform.tfstate（v4）
    write_xshell_session      .xsh（UTF-16LE + BOM + CRLF；RC4 口令，真实算法）
    write_securecrt_session   SecureCRT 会话 .ini（Password V2 = AES-256-CBC，真实算法）
    write_mobaxterm_sessions  .mxtsessions（[Bookmarks] 格式）
    write_mobaxterm_ini       MobaXterm.ini（[Bookmarks] + [Passwords]，主密码模式 AES-CFB8，按公开分析实现）
    write_finalshell_conn     FinalShell xxx_connect_config.json（口令为格式正确的虚构密文）
    write_navicat_ncx         Navicat .ncx（Version 1.1，Navicat 12+ AES-128-CBC 真实加密）

每个函数返回 fmtkit.common.Artifact：texts 含主机、账号、明文口令、密文等所有出现在文件里的业务字符串；
meta["credentials"] 为 [{"field", "account", "plaintext", "stored", "algorithm", "real"}]，
其中 real=True 表示密文由真实算法算出（可由公开方法解密 / 校验），False 表示"格式正确的虚构密文"；
meta["plaintext_passwords"] 为所有明文口令列表（方便写 manifest）。

同时导出若干口令算法函数（md5_crypt、cisco_type7_encode/decode、cisco_type8/9、x25519、wg_keypair、
fortigate_ak1/sh2/enc_encrypt/enc_decrypt、navicat_encrypt/decrypt、securecrt_v2_encrypt/decrypt、
xshell_encrypt/decrypt、mobaxterm_encrypt/decrypt、dpapi_blob_fake ……）供调用方单独使用。
"""
from __future__ import annotations

import base64
import datetime as _dt
import hashlib
import ipaddress
import json
import plistlib
import random
import re
import struct
import urllib.parse
import uuid
from typing import Any, Iterable, Mapping, Optional, Sequence

from .common import (Artifact, DEFAULT_DT, DEFAULT_TZ, TEST_MARKER, TEST_MARKER_LINE, as_dt, save, xml_attr)

__all__ = [
    # 口令 / 密钥算法
    "md5_crypt", "cisco_type7_encode", "cisco_type7_decode", "cisco_type8", "cisco_type9", "cisco_salt",
    "x25519", "x25519_public", "wg_keypair", "fortigate_ak1", "fortigate_sh2", "fortigate_enc_encrypt",
    "fortigate_enc_decrypt", "navicat_encrypt", "navicat_decrypt", "securecrt_v2_encrypt",
    "securecrt_v2_decrypt", "xshell_encrypt", "xshell_decrypt", "mobaxterm_encrypt", "mobaxterm_decrypt",
    "dpapi_blob_fake", "huawei_cipher_fake", "huawei_irreversible_fake", "h3c_cipher_fake", "h3c_hash_fake",
    "finalshell_password_fake", "fake_pem", "openvpn_static_key",
    # HCL
    "HclExpr", "HclBlock", "hcl_value", "hcl_body",
    # 写入函数
    "write_rdp", "write_ovpn", "write_wireguard", "write_ssh_config", "write_tnsnames", "write_odbc_ini",
    "write_cisco_ios", "write_huawei_vrp", "write_h3c_comware", "write_fortigate", "write_reg",
    "write_plist", "write_ipynb", "write_har", "write_postman_collection", "write_openapi",
    "write_terraform", "write_tfvars", "write_tfstate", "write_xshell_session", "write_securecrt_session",
    "write_mobaxterm_sessions", "write_mobaxterm_ini", "write_finalshell_conn", "write_navicat_ncx",
    "WIN_SID_DEFAULT",
]

# 虚构的 Windows SID / 用户名（Xshell 口令密钥派生用）
WIN_SID_DEFAULT = "S-1-5-21-1004336348-1177238915-682003330-1001"
WIN_USER_DEFAULT = "lcbnk"

_ITOA64 = "./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
_B64STD = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"


# ---------------------------------------------------------------------------
# 小工具
# ---------------------------------------------------------------------------

def _rng(rng: Optional[random.Random], *parts) -> random.Random:
    """调用方给了 rng 就用它；否则用参数内容的 SHA-256 作种子（保证确定性）。"""
    if rng is not None:
        return rng
    h = hashlib.sha256("\x1f".join(str(p) for p in parts).encode("utf-8")).digest()
    return random.Random(int.from_bytes(h[:8], "big"))


def _rbytes(rng: random.Random, n: int) -> bytes:
    return bytes(rng.getrandbits(8) for _ in range(n))


def _cred(field: str, account: Optional[str], plaintext: Optional[str], stored: str, algorithm: str,
          real: bool, *, storage: Optional[str] = None) -> dict:
    info = {"field": field, "account": account, "plaintext": plaintext, "stored": stored,
            "algorithm": algorithm, "real": real}
    if storage is not None:
        info["storage"] = storage
    return info


def _finish(text: str, *, texts: Iterable, ext: str, encoding: str = "utf-8", crlf: bool = False,
            bom: Optional[bool] = None, path=None, creds: Sequence[dict] = (), meta: Optional[dict] = None,
            keep_all_texts: bool = False) -> Artifact:
    m = dict(meta or {})
    if creds:
        m["credentials"] = list(creds)
        m["plaintext_passwords"] = [c["plaintext"] for c in creds if c.get("plaintext")]
    ts = list(texts)
    for c in creds:
        ts += [c.get("account"), c.get("plaintext"), c.get("stored")]
    if not keep_all_texts:
        # 只保留真正出现在文件里的片段（原文，或 XML / JSON 转义后的形式）；
        # 哈希 / 加密字段的明文只在 meta["credentials"] 里，不算文件文本。
        ts = [t for t in ts if t is not None and _in_text(str(t), text)]
    return make_artifact(text, texts=ts, ext=ext, encoding=encoding, crlf=crlf, bom=bom, path=path, meta=m)


def _in_text(t: str, text: str) -> bool:
    if t in text:
        return True
    return xml_attr(t) in text or json.dumps(t, ensure_ascii=False)[1:-1] in text


def _s(v: Any) -> str:
    if v is None:
        return ""
    if isinstance(v, bool):
        return "true" if v else "false"
    return str(v)


def _iface(entry: Mapping):
    """从接口描述取 (ip, mask, prefixlen)。支持 {"ip": "10.0.0.1", "mask": "255.255.255.0"} 或
    {"address": "10.0.0.1/24"}（也接受 "ip": "10.0.0.1/24"）。"""
    a = entry.get("address") or entry.get("ip")
    if not a:
        return None
    if "/" in str(a):
        itf = ipaddress.ip_interface(str(a))
        return str(itf.ip), str(itf.network.netmask), itf.network.prefixlen
    mask = entry.get("mask", "255.255.255.255")
    net = ipaddress.ip_network("0.0.0.0/%s" % mask)
    return str(a), str(mask), net.prefixlen


def _addr(spec) -> Optional[tuple]:
    """ACL 地址：None/"any" → None；"10.0.0.5" → (ip, 32)；"10.0.0.0/24" → (net, 24)。"""
    if spec is None or str(spec).lower() in ("any", "all", "0.0.0.0/0"):
        return None
    n = ipaddress.ip_network(str(spec), strict=False)
    return str(n.network_address), n.prefixlen, str(n.netmask), str(n.hostmask)


def _ports(p) -> Optional[tuple]:
    if p is None or p == "":
        return None
    if isinstance(p, (list, tuple)):
        return ("range", int(p[0]), int(p[1]))
    s = str(p)
    if "-" in s:
        a, b = s.split("-", 1)
        return ("range", int(a), int(b))
    return ("eq", int(s))


def _marker_comment(prefix: str) -> str:
    return prefix + TEST_MARKER_LINE


# ---------------------------------------------------------------------------
# 口令算法：MD5-crypt / Cisco
# ---------------------------------------------------------------------------

def _to64(v: int, n: int) -> str:
    out = ""
    for _ in range(n):
        out += _ITOA64[v & 0x3F]
        v >>= 6
    return out


def md5_crypt(password: str, salt: str, magic: str = "$1$") -> str:
    """FreeBSD MD5-crypt（$1$salt$hash），与 openssl passwd -1、Cisco type 5 一致。

    password  明文
    salt      盐（最多 8 个 [./0-9A-Za-z] 字符；Cisco 习惯 4 个）
    返回      "$1$<salt>$<22 字符>"
    """
    pw = password.encode("utf-8")
    s = salt[:8].encode("ascii")
    mg = magic.encode("ascii")
    alt = hashlib.md5(pw + s + pw).digest()
    ctx = pw + mg + s
    n = len(pw)
    while n > 0:
        ctx += alt[:min(16, n)]
        n -= 16
    i = len(pw)
    while i:
        ctx += b"\x00" if i & 1 else pw[:1]
        i >>= 1
    fin = hashlib.md5(ctx).digest()
    for r in range(1000):
        c = pw if r & 1 else fin
        if r % 3:
            c += s
        if r % 7:
            c += pw
        c += fin if r & 1 else pw
        fin = hashlib.md5(c).digest()
    out = ""
    for a, b, c in ((0, 6, 12), (1, 7, 13), (2, 8, 14), (3, 9, 15), (4, 10, 5)):
        out += _to64((fin[a] << 16) | (fin[b] << 8) | fin[c], 4)
    out += _to64(fin[11], 2)
    return magic + salt[:8] + "$" + out


_CISCO7_XLAT = "dsfd;kfoA,.iyewrkldJKDHSUBsgvca69834ncxv9873254k;fg87"


def cisco_type7_encode(password: str, seed: int = 2) -> str:
    """Cisco type 7（可逆 Vigenère 变体，公开算法）。seed 0~15，结果形如 "0822455D0A16"。"""
    if not 0 <= seed <= 15:
        raise ValueError("seed 必须在 0..15")
    out = "%02d" % seed
    for i, ch in enumerate(password):
        out += "%02X" % (ord(ch) ^ ord(_CISCO7_XLAT[(seed + i) % len(_CISCO7_XLAT)]))
    return out


def cisco_type7_decode(enc: str) -> str:
    """解 Cisco type 7。"""
    seed = int(enc[:2])
    return "".join(chr(int(enc[2 + 2 * i:4 + 2 * i], 16) ^ ord(_CISCO7_XLAT[(seed + i) % len(_CISCO7_XLAT)]))
                   for i in range((len(enc) - 2) // 2))


def cisco_salt(rng: random.Random, n: int = 14) -> str:
    """生成 Cisco 风格盐（[./0-9A-Za-z]）。"""
    return "".join(rng.choice(_ITOA64) for _ in range(n))


def _cisco_b64(raw: bytes) -> str:
    std = base64.b64encode(raw).decode("ascii").rstrip("=")
    return std.translate(str.maketrans(_B64STD, _ITOA64))


def cisco_type8(password: str, salt: str) -> str:
    """Cisco type 8：PBKDF2-HMAC-SHA256，20000 次迭代，14 字符盐，Cisco base64 编码。"""
    dk = hashlib.pbkdf2_hmac("sha256", password.encode("utf-8"), salt.encode("ascii"), 20000, 32)
    return "$8$%s$%s" % (salt, _cisco_b64(dk))


def cisco_type9(password: str, salt: str) -> str:
    """Cisco type 9：scrypt（N=16384, r=1, p=1, 32 字节），14 字符盐，Cisco base64 编码。"""
    dk = hashlib.scrypt(password.encode("utf-8"), salt=salt.encode("ascii"), n=16384, r=1, p=1, dklen=32,
                        maxmem=64 * 1024 * 1024)
    return "$9$%s$%s" % (salt, _cisco_b64(dk))


def _cisco_secret(password: str, typ: int, rng: random.Random) -> str:
    if typ == 5:
        return md5_crypt(password, cisco_salt(rng, 4))
    if typ == 8:
        return cisco_type8(password, cisco_salt(rng, 14))
    if typ == 9:
        return cisco_type9(password, cisco_salt(rng, 14))
    raise ValueError("secret 类型只能是 5/8/9")


_CISCO_ALG = {0: "明文 (type 0)", 5: "MD5-crypt (Cisco type 5)", 7: "Cisco type 7 可逆编码",
              8: "PBKDF2-SHA256 (Cisco type 8)", 9: "scrypt (Cisco type 9)"}


# ---------------------------------------------------------------------------
# X25519 / WireGuard
# ---------------------------------------------------------------------------

_P25519 = 2 ** 255 - 19


def x25519(k: bytes, u: bytes) -> bytes:
    """RFC 7748 X25519 标量乘（纯 Python）。"""
    kb = bytearray(k)
    kb[0] &= 248
    kb[31] &= 127
    kb[31] |= 64
    kn = int.from_bytes(kb, "little")
    x1 = int.from_bytes(u, "little") & ((1 << 255) - 1)
    x2, z2, x3, z3, swap = 1, 0, x1, 1, 0
    p = _P25519
    for t in range(254, -1, -1):
        kt = (kn >> t) & 1
        swap ^= kt
        if swap:
            x2, x3, z2, z3 = x3, x2, z3, z2
        swap = kt
        a = (x2 + z2) % p
        aa = a * a % p
        b = (x2 - z2) % p
        bb = b * b % p
        e = (aa - bb) % p
        c = (x3 + z3) % p
        d = (x3 - z3) % p
        da = d * a % p
        cb = c * b % p
        x3 = (da + cb) ** 2 % p
        z3 = x1 * (da - cb) ** 2 % p
        x2 = aa * bb % p
        z2 = e * (aa + 121665 * e) % p
    if swap:
        x2, x3, z2, z3 = x3, x2, z3, z2
    return (x2 * pow(z2, p - 2, p) % p).to_bytes(32, "little")


def x25519_public(private_key_b64: str) -> str:
    """由 WireGuard base64 私钥算公钥（等价 `wg pubkey`）。"""
    return base64.b64encode(x25519(base64.b64decode(private_key_b64), (9).to_bytes(32, "little"))).decode()


def wg_keypair(rng: random.Random) -> tuple:
    """生成 WireGuard 密钥对 (私钥 b64, 公钥 b64)，私钥已按 `wg genkey` 做 clamp。"""
    k = bytearray(_rbytes(rng, 32))
    k[0] &= 248
    k[31] &= 127
    k[31] |= 64
    priv = base64.b64encode(bytes(k)).decode()
    return priv, x25519_public(priv)


# ---------------------------------------------------------------------------
# FortiGate
# ---------------------------------------------------------------------------

_FORTI_MAGIC = bytes.fromhex("a388ba2e424cb04a537930c13107cc3fa1329029a9815b70")
_FORTI_ENC_KEY = b"Mary had a littl"


def fortigate_ak1(password: str, salt: bytes) -> str:
    """FortiOS 管理员口令哈希 AK1（老版本）：'AK1' + base64(salt12 + SHA1(salt + pw + magic))。"""
    return "AK1" + base64.b64encode(salt[:12] + hashlib.sha1(salt[:12] + password.encode() + _FORTI_MAGIC)
                                    .digest()).decode()


def fortigate_sh2(password: str, salt: bytes) -> str:
    """FortiOS 管理员口令哈希 SH2（新版本）：'SH2' + base64(salt12 + SHA256(salt + pw + magic))。
    与 AK1 同构，按公开描述实现，未与真机核对。"""
    return "SH2" + base64.b64encode(salt[:12] + hashlib.sha256(salt[:12] + password.encode() + _FORTI_MAGIC)
                                    .digest()).decode()


def fortigate_enc_encrypt(plaintext: str, rng: random.Random) -> str:
    """FortiOS 可逆 "ENC" 字段（IPsec PSK、LDAP/RADIUS 口令等）。按 CVE-2019-6693 公开的硬编码密钥
    实现：AES-128-CBC，key="Mary had a littl"，IV = 4 字节随机 + 12 个 0，明文补 0 到 16 字节倍数，
    输出 base64(IV前4字节 + 密文)。适用于 FortiOS 6.2 之前的版本格式；新版本已换密钥。"""
    from .aes import cbc_encrypt
    iv4 = _rbytes(rng, 4)
    pt = plaintext.encode("utf-8")
    pt += b"\x00" * (16 - len(pt) % 16 if len(pt) % 16 else 0)
    if not pt:
        pt = b"\x00" * 16
    ct = cbc_encrypt(_FORTI_ENC_KEY, iv4 + b"\x00" * 12, pt, pad=False)
    return base64.b64encode(iv4 + ct).decode()


def fortigate_enc_decrypt(b64: str) -> str:
    """解 fortigate_enc_encrypt 的输出。"""
    from .aes import cbc_decrypt
    raw = base64.b64decode(b64)
    return cbc_decrypt(_FORTI_ENC_KEY, raw[:4] + b"\x00" * 12, raw[4:], unpad=False).rstrip(b"\x00").decode()


# ---------------------------------------------------------------------------
# Navicat / SecureCRT / Xshell / MobaXterm
# ---------------------------------------------------------------------------

_NAVICAT_KEY = b"libcckeylibcckey"
_NAVICAT_IV = b"libcciv libcciv "


def navicat_encrypt(password: str) -> str:
    """Navicat 12+ 口令：AES-128-CBC（公开 key/iv）+ PKCS#7，大写十六进制。"""
    from .aes import cbc_encrypt
    return cbc_encrypt(_NAVICAT_KEY, _NAVICAT_IV, password.encode("utf-8")).hex().upper()


def navicat_decrypt(hexstr: str) -> str:
    from .aes import cbc_decrypt
    return cbc_decrypt(_NAVICAT_KEY, _NAVICAT_IV, bytes.fromhex(hexstr)).decode("utf-8")


def securecrt_v2_encrypt(password: str, rng: random.Random, passphrase: str = "") -> str:
    """SecureCRT "Password V2"（7.3.3+，未设配置口令时 passphrase=""）：
    AES-256-CBC，key=SHA256(passphrase)，IV=16 个 0；明文 = len(4B LE) + pw + SHA256(pw) + 随机填充(1~16)。
    返回 "02:" + 小写十六进制。"""
    from .aes import cbc_encrypt
    pb = password.encode("utf-8")
    body = len(pb).to_bytes(4, "little") + pb + hashlib.sha256(pb).digest()
    body += _rbytes(rng, 16 - len(body) % 16)
    key = hashlib.sha256(passphrase.encode("utf-8")).digest()
    return "02:" + cbc_encrypt(key, b"\x00" * 16, body, pad=False).hex()


def securecrt_v2_decrypt(value: str, passphrase: str = "") -> str:
    from .aes import cbc_decrypt
    if value.startswith("02:"):
        value = value[3:]
    key = hashlib.sha256(passphrase.encode("utf-8")).digest()
    raw = cbc_decrypt(key, b"\x00" * 16, bytes.fromhex(value), unpad=False)
    n = int.from_bytes(raw[:4], "little")
    pw = raw[4:4 + n]
    if hashlib.sha256(pw).digest() != raw[4 + n:4 + n + 32]:
        raise ValueError("SecureCRT V2 校验失败")
    return pw.decode("utf-8")


def _rc4(key: bytes, data: bytes) -> bytes:
    from .aes import rc4
    return rc4(key, data)


def _xshell_key(version: float, win_user: str, win_sid: str) -> bytes:
    if version < 5.1:
        return hashlib.md5(b"!X@s#h$e%l^l&").digest()
    if version <= 5.2:
        return hashlib.sha256(win_sid.encode()).digest()
    if version < 7.0:
        return hashlib.sha256((win_user + win_sid).encode()).digest()
    return hashlib.sha256((win_user[::-1] + win_sid)[::-1].encode()).digest()


def xshell_encrypt(password: str, version: float = 6.0, win_user: str = WIN_USER_DEFAULT,
                   win_sid: str = WIN_SID_DEFAULT) -> str:
    """Xshell 会话口令（按 HyperSine 公开分析）：
    <5.1: RC4(key=MD5("!X@s#h$e%l^l&")) → base64；
    5.1~5.2: key=SHA256(SID)；5.2~7.0: key=SHA256(Windows 用户名 + SID)；
    ≥7.0: key=SHA256(reverse(reverse(用户名) + SID))（7.x 规则未在真机核对）；
    ≥5.1 时密文后追加 SHA256(明文)。win_user / win_sid 是虚构的 Windows 账户。"""
    pb = password.encode("utf-8")
    ct = _rc4(_xshell_key(version, win_user, win_sid), pb)
    if version >= 5.1:
        ct += hashlib.sha256(pb).digest()
    return base64.b64encode(ct).decode()


def xshell_decrypt(b64: str, version: float = 6.0, win_user: str = WIN_USER_DEFAULT,
                   win_sid: str = WIN_SID_DEFAULT) -> str:
    raw = base64.b64decode(b64)
    if version >= 5.1:
        raw, chk = raw[:-32], raw[-32:]
    pt = _rc4(_xshell_key(version, win_user, win_sid), raw)
    if version >= 5.1 and hashlib.sha256(pt).digest() != chk:
        raise ValueError("Xshell 校验失败")
    return pt.decode("utf-8")


def _cfb8(key: bytes, data: bytes, decrypt: bool) -> bytes:
    from .aes import AES
    a = AES(key)
    sr = a.encrypt_block(b"\x00" * 16)  # IV = AES-ECB(key, 0^16)
    out = bytearray()
    for b in data:
        ks = a.encrypt_block(sr)[0]
        o = b ^ ks
        out.append(o)
        sr = sr[1:] + bytes([b if decrypt else o])
    return bytes(out)


def mobaxterm_encrypt(password: str, master_password: str) -> str:
    """MobaXterm（设置了主密码时）[Passwords] 口令：key=SHA512(主密码)[:32]，IV=AES-ECB(key, 0^16)，
    AES-256-CFB8，base64。按 HyperSine 公开分析实现，未在真实 MobaXterm 上核对。"""
    key = hashlib.sha512(master_password.encode("utf-8")).digest()[:32]
    return base64.b64encode(_cfb8(key, password.encode("utf-8"), False)).decode()


def mobaxterm_decrypt(b64: str, master_password: str) -> str:
    key = hashlib.sha512(master_password.encode("utf-8")).digest()[:32]
    return _cfb8(key, base64.b64decode(b64), True).decode("utf-8")


# ---------------------------------------------------------------------------
# 格式正确的虚构密文
# ---------------------------------------------------------------------------

_DPAPI_PROVIDER = bytes.fromhex("d08c9ddf0115d1118c7a00c04fc297eb")


def dpapi_blob_fake(rng: random.Random, plaintext_len: int, description: str = "psw") -> bytes:
    """结构正确的 DPAPI blob（内容虚构，无法解密）：
    dwVersion=1, guidProvider=DF9D8CD0-1501-11D1-8C7A-00C04FC297EB, dwMasterKeyVersion=1, guidMasterKey(随机),
    dwFlags=0, szDescription(UTF-16LE+NUL), algCrypt=0x6610(AES-256), dwAlgCryptLen=256, salt(32),
    dwHmacKeyLen=0, algHash=0x800E(SHA-512), dwAlgHashLen=512, HMAC2 key(32), 数据(按 AES 块对齐), 签名(64)。"""
    desc = (description + "\x00").encode("utf-16-le")
    datalen = (plaintext_len // 16 + 1) * 16
    b = struct.pack("<I", 1) + _DPAPI_PROVIDER + struct.pack("<I", 1) + _rbytes(rng, 16)
    b += struct.pack("<II", 0, len(desc)) + desc
    b += struct.pack("<III", 0x6610, 256, 32) + _rbytes(rng, 32)
    b += struct.pack("<IIII", 0, 0x800E, 512, 32) + _rbytes(rng, 32)
    b += struct.pack("<I", datalen) + _rbytes(rng, datalen)
    b += struct.pack("<I", 64) + _rbytes(rng, 64)
    return b


_HW_CHARS = "".join(chr(c) for c in range(0x21, 0x7F) if chr(c) not in "?%$#\"")


def huawei_cipher_fake(rng: random.Random, password: str) -> str:
    """华为 VRP 可逆 "cipher" 口令：'%^%#' + 可打印字符 + '%^%#'（格式正确的虚构密文）。"""
    n = 36 + 4 * ((len(password.encode()) + 2) // 3)
    return "%^%#" + "".join(rng.choice(_HW_CHARS) for _ in range(n)) + "%^%#"


def huawei_irreversible_fake(rng: random.Random) -> str:
    """华为 VRP "irreversible-cipher" 口令：'$1a$' + 盐 + '$' + 摘要 + '$'（格式正确的虚构密文）。"""
    return "$1a$" + "".join(rng.choice(_HW_CHARS) for _ in range(12)) + "$" + \
        "".join(rng.choice(_HW_CHARS) for _ in range(44)) + "$"


def h3c_cipher_fake(rng: random.Random, password: str) -> str:
    """H3C Comware 可逆 "cipher" 口令：'$c$3$' + base64（格式正确的虚构密文）。"""
    return "$c$3$" + base64.b64encode(_rbytes(rng, len(password.encode()) + 16)).decode()


def h3c_hash_fake(rng: random.Random, password: str) -> str:
    """H3C Comware 7 "hash" 口令：'$h$6$' + base64(12 字节盐) + '$' + base64(64 字节)。
    摘要用 SHA-512(盐 + 明文) 计算，结构与长度正确，但不保证与真机算法一致（视为虚构密文）。"""
    salt = _rbytes(rng, 12)
    return "$h$6$%s$%s" % (base64.b64encode(salt).decode(),
                           base64.b64encode(hashlib.sha512(salt + password.encode()).digest()).decode())


def finalshell_password_fake(rng: random.Random, password: str) -> str:
    """FinalShell 口令：base64(8 字节头 + DES 块对齐密文)（格式正确的虚构密文；真实算法用 Java Random 派生
    DES 密钥，标准库无 DES，未实现）。"""
    n = 8 * (len(password.encode()) // 8 + 1)
    return base64.b64encode(_rbytes(rng, 8 + n)).decode()


def fake_pem(label: str, rng: random.Random, nbytes: int = 900) -> str:
    """生成 PEM 外形的虚构块（BEGIN/END 行 + 64 列 base64）。内容是随机字节，不是合法 DER；
    需要真实证书 / 私钥时请由调用方传入（例如 fmtkit 的证书模块或 openssl 生成）。"""
    b = base64.b64encode(_rbytes(rng, nbytes)).decode()
    lines = [b[i:i + 64] for i in range(0, len(b), 64)]
    return "-----BEGIN %s-----\n%s\n-----END %s-----" % (label, "\n".join(lines), label)


def openvpn_static_key(rng: random.Random) -> str:
    """OpenVPN 静态密钥（tls-auth / tls-crypt）：2048 bit，16 行 × 32 个十六进制字符。随机内容本身就是合法密钥。"""
    h = _rbytes(rng, 256).hex()
    body = "\n".join(h[i:i + 32] for i in range(0, 512, 32))
    return ("#\n# 2048 bit OpenVPN static key\n#\n-----BEGIN OpenVPN Static key V1-----\n%s\n"
            "-----END OpenVPN Static key V1-----" % body)


# ---------------------------------------------------------------------------
# RDP
# ---------------------------------------------------------------------------

_RDP_DEFAULTS = [
    ("screen mode id", 2), ("use multimon", 0), ("desktopwidth", 1920), ("desktopheight", 1080),
    ("session bpp", 32), ("winposstr", "0,3,0,0,800,600"), ("compression", 1), ("keyboardhook", 2),
    ("audiocapturemode", 0), ("videoplaybackmode", 1), ("connection type", 7), ("networkautodetect", 1),
    ("bandwidthautodetect", 1), ("displayconnectionbar", 1), ("enableworkspacereconnect", 0),
    ("disable wallpaper", 0), ("allow font smoothing", 0), ("allow desktop composition", 0),
    ("disable full window drag", 1), ("disable menu anims", 1), ("disable themes", 0),
    ("disable cursor setting", 0), ("bitmapcachepersistenable", 1), ("audiomode", 0),
    ("redirectprinters", 1), ("redirectcomports", 0), ("redirectsmartcards", 1), ("redirectclipboard", 1),
    ("redirectposdevices", 0), ("autoreconnection enabled", 1), ("authentication level", 2),
    ("prompt for credentials", 0), ("negotiate security layer", 1), ("remoteapplicationmode", 0),
    ("alternate shell", ""), ("shell working directory", ""), ("gatewayhostname", ""),
    ("gatewayusagemethod", 4), ("gatewaycredentialssource", 4), ("gatewayprofileusagemethod", 0),
    ("promptcredentialonce", 0), ("use redirection server name", 0), ("rdgiskdcproxy", 0),
    ("kdcproxyname", ""), ("drivestoredirect", ""),
]


def _rdp_line(name: str, v: Any) -> str:
    if isinstance(v, bool):
        return "%s:i:%d" % (name, int(v))
    if isinstance(v, int):
        return "%s:i:%d" % (name, v)
    if isinstance(v, (bytes, bytearray)):
        return "%s:b:%s" % (name, bytes(v).hex().upper())
    return "%s:s:%s" % (name, v)


def write_rdp(*, full_address: str, username: Optional[str] = None, password: Optional[str] = None,
              domain: Optional[str] = None, gateway: Optional[str] = None, settings: Optional[Mapping] = None,
              description: Optional[str] = None, rng: Optional[random.Random] = None, path=None) -> Artifact:
    """写远程桌面连接文件 .rdp（UTF-16LE + BOM + CRLF，与 mstsc 另存为一致）。

    full_address  "主机[:端口]"，如 "10.20.1.15:3389"
    username      用户名；给了 domain 时写成 "DOMAIN\\user"
    password      明文口令；给出时写 "password 51:b:<DPAPI blob 十六进制大写>"。DPAPI 由 Windows
                  用户主密钥保护，这里的 blob 结构正确、内容虚构（格式正确的虚构密文，无法解密）
    gateway       RD 网关主机名
    settings      追加/覆盖的设置 {名: 值}（int→:i:，str→:s:，bytes→:b:）
    description   可选说明；测试标记写在 "description:s:" 设置中（mstsc 会忽略不认识的设置）
    rng           随机源（DPAPI blob 随机内容）
    返回          Artifact(ext="rdp")；meta["credentials"] 含明文与 blob
    """
    r = _rng(rng, "rdp", full_address, username, password)
    user = ("%s\\%s" % (domain, username)) if (domain and username) else username
    items = dict(_RDP_DEFAULTS)
    items["full address"] = full_address
    if gateway:
        items["gatewayhostname"] = gateway
        items["gatewayusagemethod"] = 1
    if user:
        items["username"] = user
    if settings:
        items.update(settings)
    creds = []
    if password is not None:
        blob = dpapi_blob_fake(r, len(password.encode("utf-16-le")))
        items["password 51"] = blob
        creds.append(_cred("password 51:b", user, password, blob.hex().upper(),
                           "DPAPI（CryptProtectData，结构正确、内容虚构）", False))
    items["description"] = TEST_MARKER_LINE + ((" " + description) if description else "")
    lines = [_rdp_line(k, v) for k, v in items.items()]
    texts = [full_address, user, gateway, description, full_address.split(":")[0]]
    return _finish("\r\n".join(lines) + "\r\n", texts=texts, ext="rdp", encoding="utf-16-le", crlf=True,
                   path=path, creds=creds)


# ---------------------------------------------------------------------------
# OpenVPN
# ---------------------------------------------------------------------------

def write_ovpn(*, remote: str, port: int = 1194, proto: str = "udp", dev: str = "tun",
               ca: Optional[str] = None, cert: Optional[str] = None, key: Optional[str] = None,
               tls_auth: Optional[str] = None, tls_auth_direction: int = 1,
               auth_user_pass: Optional[tuple] = None, auth_user_pass_file: Optional[str] = None,
               cipher: str = "AES-256-GCM", auth: str = "SHA256", extra_lines: Sequence[str] = (),
               comments: Sequence[str] = (), rng: Optional[random.Random] = None, path=None) -> Artifact:
    """写 OpenVPN 客户端配置 .ovpn（内联证书块）。

    remote/port/proto/dev  服务器地址、端口、udp/tcp、tun/tap
    ca/cert/key            PEM 文本；为 None 时生成 PEM 外形的虚构块（fake_pem，非合法 DER）
                           key 传 False 表示不写 <key>（仅用户名口令认证）
    tls_auth               OpenVPN 静态密钥文本；None 时生成（随机，本身合法）；False 不写
    auth_user_pass         (用户名, 口令)：写内联 <auth-user-pass> 块（OpenVPN 2.4+/2.6 支持）
    auth_user_pass_file    改为写 "auth-user-pass 文件名"
    cipher/auth            数据通道算法
    extra_lines            追加指令
    comments               头部 "#" 注释（TEST_MARKER_LINE 自动作为第一条）
    返回                   Artifact(ext="ovpn")；meta["fake_pem"] 列出用虚构内容生成的块
    """
    r = _rng(rng, "ovpn", remote, port)
    fake = []
    if ca is None:
        ca, _ = fake_pem("CERTIFICATE", r, 860), fake.append("ca")
    if cert is None:
        cert, _ = fake_pem("CERTIFICATE", r, 900), fake.append("cert")
    if key is None:
        key, _ = fake_pem("PRIVATE KEY", r, 1218), fake.append("key")
    if tls_auth is None:
        tls_auth = openvpn_static_key(r)
    lines = [_marker_comment("# ")] + ["# " + c for c in comments]
    lines += ["client", "dev " + dev, "proto " + proto, "remote %s %d" % (remote, port), "resolv-retry infinite",
              "nobind", "persist-key", "persist-tun", "remote-cert-tls server", "cipher " + cipher,
              "data-ciphers AES-256-GCM:AES-128-GCM:CHACHA20-POLY1305", "auth " + auth, "verb 3"]
    if tls_auth:
        lines.append("key-direction %d" % tls_auth_direction)
    creds = []
    if auth_user_pass_file:
        lines.append("auth-user-pass " + auth_user_pass_file)
    lines += list(extra_lines)
    if auth_user_pass:
        lines += ["<auth-user-pass>", auth_user_pass[0], auth_user_pass[1], "</auth-user-pass>"]
        creds.append(_cred("<auth-user-pass>", auth_user_pass[0], auth_user_pass[1], auth_user_pass[1],
                           "明文", True))
    for tag, body in (("ca", ca), ("cert", cert), ("key", key), ("tls-auth", tls_auth)):
        if body:
            lines += ["<%s>" % tag, body.strip("\n"), "</%s>" % tag]
    texts = [remote, str(port), auth_user_pass_file] + list(comments) + list(extra_lines)
    for body in (ca, cert, key, tls_auth):
        if body:
            texts += [ln for ln in body.split("\n") if ln.startswith("-----")]
    return _finish("\n".join(lines) + "\n", texts=texts, ext="ovpn", path=path, creds=creds,
                   meta={"fake_pem": fake})


# ---------------------------------------------------------------------------
# WireGuard
# ---------------------------------------------------------------------------

def write_wireguard(*, interface: Mapping, peers: Sequence[Mapping], comments: Sequence[str] = (),
                    rng: Optional[random.Random] = None, path=None) -> Artifact:
    """写 WireGuard 配置（wg-quick 格式，如 wg0.conf）。

    interface  {"private_key": b64（省略则生成）, "address": "10.8.0.2/24" 或列表, "dns": 字符串或列表,
                "listen_port": int, "mtu": int, "post_up"/"post_down": 命令}
    peers      [{"name": 注释名, "public_key": b64 或 "private_key": b64（由其推公钥）或都省略（生成）,
                 "preshared_key": b64 或 True（生成）, "endpoint": "vpn.example.com:51820",
                 "allowed_ips": "10.8.0.0/24" 或列表, "persistent_keepalive": int}]
    返回       Artifact(ext="conf")；meta["keys"] 含所有私钥 / 公钥（真实 X25519 计算）
    """
    r = _rng(rng, "wg", json.dumps(interface, sort_keys=True, default=str))
    keys = {}
    priv = interface.get("private_key")
    if not priv:
        priv, pub = wg_keypair(r)
    else:
        pub = x25519_public(priv)
    keys["interface"] = {"private_key": priv, "public_key": pub}

    def lst(v):
        return ", ".join(v) if isinstance(v, (list, tuple)) else str(v)
    lines = [_marker_comment("# ")] + ["# " + c for c in comments] + ["[Interface]", "PrivateKey = " + priv]
    texts = [priv, pub] + list(comments)
    for k, name in (("address", "Address"), ("listen_port", "ListenPort"), ("dns", "DNS"), ("mtu", "MTU"),
                    ("post_up", "PostUp"), ("post_down", "PostDown")):
        if interface.get(k) is not None:
            lines.append("%s = %s" % (name, lst(interface[k])))
            texts.append(lst(interface[k]))
    for i, p in enumerate(peers):
        lines.append("")
        if p.get("name"):
            lines.append("# " + p["name"])
            texts.append(p["name"])
        lines.append("[Peer]")
        ppub = p.get("public_key")
        ppriv = p.get("private_key")
        if not ppub:
            if ppriv:
                ppub = x25519_public(ppriv)
            else:
                ppriv, ppub = wg_keypair(r)
        lines.append("PublicKey = " + ppub)
        psk = p.get("preshared_key")
        if psk is True:
            psk = base64.b64encode(_rbytes(r, 32)).decode()
        if psk:
            lines.append("PresharedKey = " + psk)
        keys["peer%d" % i] = {"public_key": ppub, "private_key": ppriv, "preshared_key": psk}
        texts += [ppub, psk]
        for k, name in (("allowed_ips", "AllowedIPs"), ("endpoint", "Endpoint"),
                        ("persistent_keepalive", "PersistentKeepalive")):
            if p.get(k) is not None:
                lines.append("%s = %s" % (name, lst(p[k])))
                texts.append(lst(p[k]))
    return _finish("\n".join(lines) + "\n", texts=texts, ext="conf", path=path, meta={"keys": keys})


# ---------------------------------------------------------------------------
# ssh_config / tnsnames.ora / odbc.ini
# ---------------------------------------------------------------------------

_SSH_KEYS = {"hostname": "HostName", "user": "User", "port": "Port", "identity_file": "IdentityFile",
             "proxy_jump": "ProxyJump", "proxy_command": "ProxyCommand", "forward_agent": "ForwardAgent",
             "local_forward": "LocalForward", "remote_forward": "RemoteForward",
             "strict_host_key_checking": "StrictHostKeyChecking", "user_known_hosts_file": "UserKnownHostsFile",
             "server_alive_interval": "ServerAliveInterval", "identities_only": "IdentitiesOnly"}


def write_ssh_config(*, hosts: Sequence[Mapping], global_options: Optional[Mapping] = None,
                     comments: Sequence[str] = (), path=None) -> Artifact:
    """写 OpenSSH 客户端配置（~/.ssh/config）。

    hosts           [{"host": 别名（可含通配）, "hostname", "user", "port", "identity_file", "proxy_jump",
                      "local_forward", ……（见 _SSH_KEYS，也可直接用 OpenSSH 选项名）, "comment": 写在 Host 前的注释}]
                    值为 bool → yes/no；值为 list → 同一选项多行
    global_options  写在最前（Host * 之前）的全局选项
    comments        头部注释（TEST_MARKER_LINE 自动作为第一条）
    返回            Artifact(ext="config")
    """
    lines = [_marker_comment("# ")] + ["# " + c for c in comments]
    texts: list = list(comments)

    def opt(k, v, pad):
        name = _SSH_KEYS.get(k, k)
        vals = v if isinstance(v, (list, tuple)) else [v]
        for x in vals:
            sx = ("yes" if x else "no") if isinstance(x, bool) else str(x)
            lines.append("%s%s %s" % (pad, name, sx))
            texts.append(sx)
    for k, v in (global_options or {}).items():
        opt(k, v, "")
    for h in hosts:
        lines.append("")
        if h.get("comment"):
            for c in str(h["comment"]).split("\n"):
                lines.append("# " + c)
                texts.append(c)
        lines.append("Host " + h["host"])
        texts.append(h["host"])
        for k, v in h.items():
            if k in ("host", "comment") or v is None:
                continue
            opt(k, v, "    ")
    return _finish("\n".join(lines) + "\n", texts=texts, ext="config", path=path)


def write_tnsnames(*, entries: Sequence[Mapping], comments: Sequence[str] = (), path=None) -> Artifact:
    """写 Oracle tnsnames.ora。

    entries  [{"alias": 网络服务名, "host": 主机, "port": 1521, "protocol": "TCP",
               "service_name": 服务名 或 "sid": SID, "server": "DEDICATED",
               "hosts": [(主机, 端口), ...]（RAC/多地址，覆盖 host/port）, "failover": bool, "load_balance": bool}]
    返回     Artifact(ext="ora")
    """
    lines = [_marker_comment("# ")] + ["# " + c for c in comments]
    texts: list = list(comments)
    for e in entries:
        addrs = e.get("hosts") or [(e["host"], e.get("port", 1521))]
        proto = e.get("protocol", "TCP")
        lines += ["", "%s =" % e["alias"], "  (DESCRIPTION ="]
        if len(addrs) > 1:
            lines.append("    (ADDRESS_LIST =")
            for h, p in addrs:
                lines.append("      (ADDRESS = (PROTOCOL = %s)(HOST = %s)(PORT = %s))" % (proto, h, p))
            if e.get("load_balance"):
                lines.append("      (LOAD_BALANCE = yes)")
            if e.get("failover"):
                lines.append("      (FAILOVER = yes)")
            lines.append("    )")
        else:
            h, p = addrs[0]
            lines.append("    (ADDRESS = (PROTOCOL = %s)(HOST = %s)(PORT = %s))" % (proto, h, p))
        lines.append("    (CONNECT_DATA =")
        lines.append("      (SERVER = %s)" % e.get("server", "DEDICATED"))
        if e.get("service_name"):
            lines.append("      (SERVICE_NAME = %s)" % e["service_name"])
        if e.get("sid"):
            lines.append("      (SID = %s)" % e["sid"])
        lines += ["    )", "  )"]
        texts += [e["alias"], e.get("service_name"), e.get("sid")] + [str(h) for h, _ in addrs] + \
            [str(p) for _, p in addrs]
    return _finish("\n".join(lines) + "\n", texts=texts, ext="ora", path=path)


def write_odbc_ini(*, dsns: Sequence[Mapping], comments: Sequence[str] = (), path=None) -> Artifact:
    """写 unixODBC odbc.ini。

    dsns  [{"name": DSN 名, "driver": 驱动名或 .so 路径, "description", "server", "port", "database",
            "uid": 用户, "pwd": 口令, "extra": {其他键: 值}}]
          首节 [ODBC Data Sources] 列出 "DSN = 描述"
    返回  Artifact(ext="ini")；口令为明文（odbc.ini 本身即明文存储）
    """
    lines = ["; " + TEST_MARKER_LINE] + ["; " + c for c in comments] + ["[ODBC Data Sources]"]
    texts: list = list(comments)
    creds = []
    for d in dsns:
        lines.append("%s = %s" % (d["name"], d.get("description") or d.get("driver")))
    for d in dsns:
        lines += ["", "[%s]" % d["name"]]
        for k, name in (("description", "Description"), ("driver", "Driver"), ("server", "Server"),
                        ("port", "Port"), ("database", "Database"), ("uid", "UID"), ("pwd", "PWD")):
            if d.get(k) is not None:
                lines.append("%s = %s" % (name, d[k]))
                texts.append(str(d[k]))
        for k, v in (d.get("extra") or {}).items():
            lines.append("%s = %s" % (k, _s(v)))
            texts += [k, _s(v)]
        texts.append(d["name"])
        if d.get("pwd"):
            creds.append(_cred("[%s] PWD" % d["name"], d.get("uid"), d["pwd"], d["pwd"], "明文", True))
    return _finish("\n".join(lines) + "\n", texts=texts, ext="ini", path=path, creds=creds)


# ---------------------------------------------------------------------------
# 网络设备配置
# ---------------------------------------------------------------------------

def _cisco_addr(spec) -> str:
    a = _addr(spec)
    if a is None:
        return "any"
    if a[1] == 32:
        return "host " + a[0]
    return "%s %s" % (a[0], a[3])


def _cisco_port(p) -> str:
    pp = _ports(p)
    if not pp:
        return ""
    return " eq %d" % pp[1] if pp[0] == "eq" else " range %d %d" % (pp[1], pp[2])


def write_cisco_ios(*, hostname: str, users: Sequence[Mapping] = (), enable_secret: Optional[str] = None,
                    enable_secret_type: int = 9, enable_password: Optional[str] = None,
                    interfaces: Sequence[Mapping] = (), acls: Sequence[Mapping] = (),
                    snmp: Sequence[Mapping] = (), vty_password: Optional[str] = None,
                    vty_acl: Optional[str] = None, domain: Optional[str] = None,
                    ntp_servers: Sequence[str] = (), logging_hosts: Sequence[str] = (),
                    tacacs: Optional[Mapping] = None, banner: Optional[str] = None, version: str = "15.2",
                    service_password_encryption: bool = True, extra_lines: Sequence[str] = (),
                    dt: Optional[_dt.datetime] = None, rng: Optional[random.Random] = None, path=None) -> Artifact:
    """写 Cisco IOS running-config 风格配置（.cfg）。

    hostname            主机名
    users               [{"name", "password", "privilege": 15, "type": 5/8/9（secret）或 7/0（password）}]
                        默认 type 9
    enable_secret       明文；按 enable_secret_type（5/8/9）写 "enable secret <type> <hash>"
    enable_password     明文；service_password_encryption 时写 "enable password 7 <type7>"，否则 type 0
    interfaces          [{"name": "GigabitEthernet0/1", "description", "address": "10.1.1.1/24"
                          或 "ip"+"mask", "shutdown": bool, "vlan": int（子接口 encapsulation dot1Q）}]
    acls                [{"name": "MGMT" 或 "number": 10/101, "type": "extended"/"standard",
                          "rules": [{"action": "permit"/"deny", "protocol": "ip/tcp/udp/icmp", "src", "dst",
                                     "src_port", "dst_port": 22 / "1000-2000", "log": bool, "remark"}]}]
                        地址写 "any" / "10.0.0.5" / "10.0.0.0/24"
    snmp                [{"community", "access": "RO"/"RW", "acl"}]
    vty_password        line vty 口令（type 7 或明文）；vty_acl 写 access-class
    tacacs              {"name", "address", "key"}（key 按 type 7 写）
    banner              banner motd 内容（测试标记总会写在其中）
    dt                  "Last configuration change" 时间
    rng                 盐 / type 7 种子随机源
    返回                Artifact(ext="cfg")；meta["credentials"] 中 type 5/7/8/9 均为真实算法（real=True）
    """
    r = _rng(rng, "cisco", hostname)
    d = as_dt(dt)
    creds = []
    texts: list = [hostname]
    L = ["!", "! " + TEST_MARKER_LINE,
         "! Last configuration change at %s CST %s by admin" % (d.strftime("%H:%M:%S"), d.strftime("%a %b %d %Y")),
         "!", "version " + version, "service timestamps debug datetime msec",
         "service timestamps log datetime msec"]
    L.append("service password-encryption" if service_password_encryption else "no service password-encryption")
    L += ["!", "hostname " + hostname, "!", "boot-start-marker", "boot-end-marker", "!"]
    if enable_secret is not None:
        h = _cisco_secret(enable_secret, enable_secret_type, r)
        L.append("enable secret %d %s" % (enable_secret_type, h))
        creds.append(_cred("enable secret", "enable", enable_secret, h, _CISCO_ALG[enable_secret_type], True))
    if enable_password is not None:
        if service_password_encryption:
            h = cisco_type7_encode(enable_password, r.randint(0, 15))
            L.append("enable password 7 " + h)
            creds.append(_cred("enable password", "enable", enable_password, h, _CISCO_ALG[7], True))
        else:
            L.append("enable password " + enable_password)
            creds.append(_cred("enable password", "enable", enable_password, enable_password, _CISCO_ALG[0], True))
    L.append("!")
    if tacacs or users:
        L += ["aaa new-model", "aaa authentication login default local", "aaa authorization exec default local",
              "!"]
    if domain:
        L += ["ip domain name " + domain, "!"]
        texts.append(domain)
    for u in users:
        t = int(u.get("type", 9))
        priv = int(u.get("privilege", 15))
        if t in (5, 8, 9):
            h = _cisco_secret(u["password"], t, r)
            L.append("username %s privilege %d secret %d %s" % (u["name"], priv, t, h))
        elif t == 7 or (t == 0 and service_password_encryption):
            h = cisco_type7_encode(u["password"], r.randint(0, 15))
            t = 7
            L.append("username %s privilege %d password 7 %s" % (u["name"], priv, h))
        else:
            h = u["password"]
            L.append("username %s privilege %d password 0 %s" % (u["name"], priv, h))
        creds.append(_cred("username %s" % u["name"], u["name"], u["password"], h, _CISCO_ALG[t], True))
    L.append("!")
    for it in interfaces:
        L.append("interface " + it["name"])
        texts.append(it["name"])
        if it.get("description"):
            L.append(" description " + it["description"])
            texts.append(it["description"])
        if it.get("vlan"):
            L.append(" encapsulation dot1Q %d" % int(it["vlan"]))
        a = _iface(it)
        if a:
            L.append(" ip address %s %s" % (a[0], a[1]))
            texts += [a[0], a[1]]
        else:
            L.append(" no ip address")
        if it.get("acl_in"):
            L.append(" ip access-group %s in" % it["acl_in"])
        L.append(" shutdown" if it.get("shutdown") else " no shutdown")
        L.append("!")
    for acl in acls:
        ident = str(acl.get("name") or acl.get("number"))
        texts.append(ident)
        numbered = acl.get("name") is None
        std = acl.get("type") == "standard" or (numbered and 1 <= int(ident) <= 99)
        if not numbered:
            L.append("ip access-list %s %s" % ("standard" if std else "extended", ident))
        for rule in acl.get("rules", ()):
            if rule.get("remark"):
                body = "remark " + rule["remark"]
                texts.append(rule["remark"])
                L.append((" " + body) if not numbered else "access-list %s %s" % (ident, body))
            if not rule.get("action"):
                continue
            if std:
                body = "%s %s" % (rule["action"], _cisco_addr(rule.get("src")))
            else:
                proto = rule.get("protocol", "ip")
                body = "%s %s %s%s %s%s" % (rule["action"], proto, _cisco_addr(rule.get("src")),
                                            _cisco_port(rule.get("src_port")), _cisco_addr(rule.get("dst")),
                                            _cisco_port(rule.get("dst_port")))
            if rule.get("log"):
                body += " log"
            L.append((" " + body) if not numbered else "access-list %s %s" % (ident, body))
            texts += [str(rule.get(k)) for k in ("src", "dst") if rule.get(k)]
        L.append("!")
    for s in snmp:
        line = "snmp-server community %s %s" % (s["community"], s.get("access", "RO"))
        if s.get("acl"):
            line += " " + str(s["acl"])
        L.append(line)
        texts.append(s["community"])
        creds.append(_cred("snmp-server community", None, s["community"], s["community"], "明文团体字", True))
    for n in ntp_servers:
        L.append("ntp server " + n)
        texts.append(n)
    for lh in logging_hosts:
        L.append("logging host " + lh)
        texts.append(lh)
    if tacacs:
        k7 = cisco_type7_encode(tacacs["key"], r.randint(0, 15))
        L += ["tacacs server " + tacacs.get("name", "TACACS1"), " address ipv4 " + tacacs["address"],
              " key 7 " + k7]
        texts += [tacacs.get("name", "TACACS1"), tacacs["address"]]
        creds.append(_cred("tacacs key", None, tacacs["key"], k7, _CISCO_ALG[7], True))
    L.append("!")
    L += list(extra_lines)
    texts += list(extra_lines)
    L += ["banner motd ^C", TEST_MARKER_LINE] + ([banner] if banner else []) + ["^C", "!"]
    texts.append(banner)
    L += ["line con 0", " logging synchronous", "line vty 0 4"]
    if vty_acl:
        L.append(" access-class %s in" % vty_acl)
    if vty_password is not None:
        h = cisco_type7_encode(vty_password, r.randint(0, 15)) if service_password_encryption else vty_password
        L.append(" password %s%s" % ("7 " if service_password_encryption else "", h))
        creds.append(_cred("line vty password", None, vty_password, h,
                           _CISCO_ALG[7 if service_password_encryption else 0], True))
    L += [" login local" if users else " login", " transport input ssh", "!", "end"]
    return _finish("\n".join(L) + "\n", texts=texts, ext="cfg", path=path, creds=creds,
                   meta={"vendor": "cisco-ios"})


def _hw_addr(spec, kw: str) -> str:
    a = _addr(spec)
    if a is None:
        return ""
    return " %s %s %s" % (kw, a[0], "0" if a[1] == 32 else a[3])


def _hw_port(p, kw: str) -> str:
    pp = _ports(p)
    if not pp:
        return ""
    return " %s eq %d" % (kw, pp[1]) if pp[0] == "eq" else " %s range %d %d" % (kw, pp[1], pp[2])


def _vrp_acl_rules(acl: Mapping, start: int, step: int, texts: list, remark_kw: str = "description") -> list:
    out = []
    num = int(acl.get("number", 3000))
    basic = 2000 <= num <= 2999
    rid = start
    for rule in acl.get("rules", ()):
        if not rule.get("action"):
            continue
        if basic:
            body = "%s%s" % (rule["action"], _hw_addr(rule.get("src"), "source"))
        else:
            body = "%s %s%s%s%s%s" % (rule["action"], rule.get("protocol", "ip"),
                                       _hw_addr(rule.get("src"), "source"), _hw_addr(rule.get("dst"), "destination"),
                                       _hw_port(rule.get("src_port"), "source-port"),
                                       _hw_port(rule.get("dst_port"), "destination-port"))
        if rule.get("log"):
            body += " logging"
        out.append(" rule %d %s" % (rid, body))
        rid += step
        texts += [str(rule.get(k)) for k in ("src", "dst") if rule.get(k)]
        if rule.get("remark"):
            out.append(" rule %d %s %s" % (rid - step, remark_kw, rule["remark"]))
            texts.append(rule["remark"])
    return out


def write_huawei_vrp(*, sysname: str, users: Sequence[Mapping] = (), super_password: Optional[str] = None,
                     super_level: int = 15, interfaces: Sequence[Mapping] = (), acls: Sequence[Mapping] = (),
                     snmp: Sequence[Mapping] = (), vty_acl: Optional[int] = None,
                     ntp_servers: Sequence[str] = (), extra_lines: Sequence[str] = (),
                     version: str = "V200R010C00SPC600", dt: Optional[_dt.datetime] = None,
                     rng: Optional[random.Random] = None, path=None) -> Artifact:
    """写华为 VRP（display current-configuration 风格）配置。

    sysname         设备名
    users           [{"name", "password", "privilege": 15, "service_types": ["ssh", "terminal"],
                      "store": "irreversible"（默认，irreversible-cipher $1a$..$）或 "cipher"（%^%#..%^%#）}]
    super_password  明文；写 "super password level <super_level> cipher %^%#..%^%#"
    interfaces      [{"name": "GigabitEthernet0/0/1", "description", "address": "10.1.1.1/24", "shutdown"}]
    acls            [{"number": 2000（基本）/3000（高级）, "rules": [{"action","protocol","src","dst","dst_port",
                      "src_port","log","remark"}]}]，规则号 5、10、15……
    snmp            [{"community", "access": "read"/"write", "acl": 2000}]（团体字以 cipher 存储）
    vty_acl         user-interface vty 入方向 ACL 号
    version/dt      头部 "!Software Version" 与 "!Last configuration was updated at" 时间
    说明            华为 cipher / irreversible-cipher 为私有算法，这里生成"格式正确的虚构密文"（real=False），
                    明文在 meta["credentials"] 中
    返回            Artifact(ext="cfg")
    """
    r = _rng(rng, "huawei", sysname)
    d = as_dt(dt)
    creds = []
    texts: list = [sysname]
    L = ["!Software Version " + version,
         "!Last configuration was updated at %s+08:00" % d.strftime("%Y-%m-%d %H:%M:%S"),
         "!" + TEST_MARKER_LINE, "#", "sysname " + sysname, "#", "header login information \"%s\"" % TEST_MARKER_LINE,
         "#"]
    if super_password is not None:
        c = huawei_cipher_fake(r, super_password)
        L += ["super password level %d cipher %s" % (super_level, c), "#"]
        creds.append(_cred("super password", "super", super_password, c, "华为可逆 cipher（虚构密文）", False))
    for n in ntp_servers:
        L.append("ntp-service unicast-server " + n)
        texts.append(n)
    if ntp_servers:
        L.append("#")
    for acl in acls:
        L.append("acl number %d" % int(acl.get("number", 3000)))
        texts.append(str(acl.get("number", 3000)))
        L += _vrp_acl_rules(acl, 5, 5, texts)
        L.append("#")
    L.append("aaa")
    L += [" authentication-scheme default", " authorization-scheme default", " accounting-scheme default",
          " domain default", " domain default_admin"]
    for u in users:
        if u.get("store", "irreversible") == "cipher":
            c, alg = huawei_cipher_fake(r, u["password"]), "华为可逆 cipher（虚构密文）"
            L.append(" local-user %s password cipher %s" % (u["name"], c))
        else:
            c, alg = huawei_irreversible_fake(r), "华为 irreversible-cipher（虚构密文）"
            L.append(" local-user %s password irreversible-cipher %s" % (u["name"], c))
        L.append(" local-user %s privilege level %d" % (u["name"], int(u.get("privilege", 15))))
        L.append(" local-user %s service-type %s" % (u["name"], " ".join(u.get("service_types", ["terminal", "ssh"]))))
        creds.append(_cred("local-user %s" % u["name"], u["name"], u["password"], c, alg, False))
    L.append("#")
    for it in interfaces:
        L.append("interface " + it["name"])
        texts.append(it["name"])
        if it.get("description"):
            L.append(" description " + it["description"])
            texts.append(it["description"])
        a = _iface(it)
        if a:
            L.append(" ip address %s %s" % (a[0], a[1]))
            texts += [a[0], a[1]]
        if it.get("acl_in"):
            L.append(" traffic-filter inbound acl %s" % it["acl_in"])
        if it.get("shutdown"):
            L.append(" shutdown")
        L.append("#")
    if snmp:
        L.append("snmp-agent")
        for s in snmp:
            c = huawei_cipher_fake(r, s["community"])
            acc = "write" if s.get("access", "read").lower() in ("write", "rw") else "read"
            L.append("snmp-agent community %s cipher %s%s" % (acc, c, (" acl %s" % s["acl"]) if s.get("acl") else ""))
            creds.append(_cred("snmp-agent community " + acc, None, s["community"], c,
                               "华为可逆 cipher（虚构密文）", False))
        L += ["snmp-agent sys-info version v2c v3", "#"]
    L += ["stelnet server enable", "#"]
    L += list(extra_lines)
    texts += list(extra_lines)
    if extra_lines:
        L.append("#")
    L += ["user-interface con 0", " authentication-mode aaa", "user-interface vty 0 4"]
    if vty_acl:
        L.append(" acl %s inbound" % vty_acl)
    L += [" authentication-mode aaa", " protocol inbound ssh", "#", "return"]
    return _finish("\n".join(L) + "\n", texts=texts, ext="cfg", path=path, creds=creds,
                   meta={"vendor": "huawei-vrp"})


def write_h3c_comware(*, sysname: str, users: Sequence[Mapping] = (), super_password: Optional[str] = None,
                      super_role: str = "network-admin", super_level: int = 3, interfaces: Sequence[Mapping] = (),
                      acls: Sequence[Mapping] = (), snmp: Sequence[Mapping] = (), comware: int = 7,
                      vty_acl: Optional[int] = None, extra_lines: Sequence[str] = (),
                      version: Optional[str] = None, rng: Optional[random.Random] = None, path=None) -> Artifact:
    """写 H3C Comware（display current-configuration 风格）配置。

    sysname         设备名
    users           [{"name", "password", "role": "network-admin"（V7）/"level": 3（V5）,
                      "service_types": ["ssh", "terminal"], "store": "hash"（V7 默认，$h$6$..）/"cipher"（$c$3$..）/"simple"}]
    super_password  明文；V7 写 "super password role <super_role> hash $h$6$.."，V5 写 "super password level 3 cipher $c$3$.."
    interfaces      同 write_huawei_vrp；acls 同（V7 写 "acl advanced/basic N"，V5 写 "acl number N"），规则号 0、5、10……
    snmp            [{"community", "access": "read"/"write", "acl"}]（团体字以 cipher $c$3$ 存储）
    comware         7 或 5
    说明            H3C cipher/hash 为私有算法，生成"格式正确的虚构密文"（real=False）
    返回            Artifact(ext="cfg")
    """
    r = _rng(rng, "h3c", sysname)
    v7 = int(comware) >= 7
    creds = []
    texts: list = [sysname]
    ver = version or ("7.1.064, Release 0427P22" if v7 else "5.20.99, Release 1808P07")
    L = ["#", "# " + TEST_MARKER_LINE, "#", " version " + ver, "#", " sysname " + sysname, "#"]
    for it in interfaces:
        L.append("interface " + it["name"])
        texts.append(it["name"])
        if it.get("description"):
            L.append(" description " + it["description"])
            texts.append(it["description"])
        a = _iface(it)
        if a:
            L.append(" ip address %s %s" % (a[0], a[1]))
            texts += [a[0], a[1]]
        if it.get("acl_in"):
            L.append(" packet-filter %s inbound" % it["acl_in"])
        if it.get("shutdown"):
            L.append(" shutdown")
        L.append("#")
    if snmp:
        L.append(" snmp-agent")
        for s in snmp:
            c = h3c_cipher_fake(r, s["community"])
            acc = "write" if s.get("access", "read").lower() in ("write", "rw") else "read"
            L.append(" snmp-agent community %s cipher %s%s" % (acc, c, (" acl %s" % s["acl"]) if s.get("acl") else ""))
            creds.append(_cred("snmp-agent community " + acc, None, s["community"], c,
                               "H3C 可逆 cipher $c$3$（虚构密文）", False))
        L += [" snmp-agent sys-info version v2c v3", "#"]
    for acl in acls:
        num = int(acl.get("number", 3000))
        texts.append(str(num))
        if v7:
            L.append("acl %s %d" % ("basic" if 2000 <= num <= 2999 else "advanced", num))
        else:
            L.append("acl number %d" % num)
        L += _vrp_acl_rules(acl, 0, 5, texts, "comment")
        L.append("#")
    L += [" header motd %", TEST_MARKER_LINE, "%", "#"]
    L += ["line class vty", " user-role network-operator", "#", "line vty 0 63"] if v7 else ["user-interface vty 0 4"]
    L += [" authentication-mode scheme", " protocol inbound ssh"]
    if vty_acl:
        L.append(" acl %s inbound" % vty_acl)
    L.append("#")
    if super_password is not None:
        if v7:
            c = h3c_hash_fake(r, super_password)
            L += [" super password role %s hash %s" % (super_role, c), "#"]
            creds.append(_cred("super password", "super", super_password, c, "H3C hash $h$6$（虚构密文）", False))
        else:
            c = h3c_cipher_fake(r, super_password)
            L += [" super password level %d cipher %s" % (super_level, c), "#"]
            creds.append(_cred("super password", "super", super_password, c, "H3C cipher $c$3$（虚构密文）", False))
    for u in users:
        store = u.get("store", "hash" if v7 else "cipher")
        L.append(("local-user %s class manage" % u["name"]) if v7 else ("local-user %s" % u["name"]))
        if store == "hash" and v7:
            c, alg = h3c_hash_fake(r, u["password"]), "H3C hash $h$6$（虚构密文）"
            L.append(" password hash " + c)
        elif store == "simple":
            c, alg = u["password"], "明文 simple"
            L.append(" password simple " + c)
        else:
            c, alg = h3c_cipher_fake(r, u["password"]), "H3C cipher $c$3$（虚构密文）"
            L.append(" password cipher " + c)
        L.append(" service-type " + " ".join(u.get("service_types", ["ssh", "terminal"])))
        if v7:
            L.append(" authorization-attribute user-role " + u.get("role", "network-admin"))
        else:
            L.append(" authorization-attribute level %d" % int(u.get("level", 3)))
        L.append("#")
        creds.append(_cred("local-user %s" % u["name"], u["name"], u["password"], c, alg, store == "simple"))
    L += [" ssh server enable", "#"]
    L += list(extra_lines)
    texts += list(extra_lines)
    if extra_lines:
        L.append("#")
    L.append("return")
    return _finish("\n".join(L) + "\n", texts=texts, ext="cfg", path=path, creds=creds,
                   meta={"vendor": "h3c-comware%d" % (7 if v7 else 5)})


def _fq(s: Any) -> str:
    return '"' + str(s).replace("\\", "\\\\").replace('"', '\\"') + '"'


def write_fortigate(*, hostname: str, admins: Sequence[Mapping] = (), interfaces: Sequence[Mapping] = (),
                    acls: Sequence[Mapping] = (), snmp: Sequence[Mapping] = (),
                    ipsec: Sequence[Mapping] = (), ldap: Sequence[Mapping] = (), hash_format: str = "SH2",
                    model: str = "FGT60F", fos_version: str = "7.0.12", build: str = "0523",
                    extra_lines: Sequence[str] = (), rng: Optional[random.Random] = None, path=None) -> Artifact:
    """写 FortiGate FortiOS 配置（show full-configuration 风格，.conf）。

    hostname     设备名
    admins       [{"name", "password", "profile": "super_admin", "trusthosts": ["10.0.0.0/24", ...]}]
                 口令写 "set password ENC SH2<base64>"（hash_format="AK1" 写老格式）——FortiGate 没有
                 enable/super 口令，super_admin 管理员即最高权限
    interfaces   [{"name": "port1", "address": "10.0.0.1/24", "allowaccess": ["ping","https","ssh"],
                   "alias", "description", "role": "lan"/"wan"}]
    acls         [{"name": 策略名, "srcintf", "dstintf", "rules": [{"action","protocol","src","dst","dst_port"}]}]
                 转换为 firewall address / service custom / policy
    snmp         [{"community", "hosts": ["10.0.0.50", ...]}]（FortiOS 团体字为明文）
    ipsec        [{"name", "interface", "remote_gw", "psk"}]（PSK 写 "set psksecret ENC <base64>"）
    ldap         [{"name", "server", "dn", "username", "password"}]（口令写 ENC）
    说明         管理员哈希按公开构造 SHA256/SHA1(盐+口令+magic) 计算；ENC 可逆字段按 CVE-2019-6693 公开的
                 硬编码 AES 密钥真实加密（real=True，可用 fortigate_enc_decrypt 解回）
    返回         Artifact(ext="conf")
    """
    r = _rng(rng, "forti", hostname)
    creds = []
    texts: list = [hostname]
    L = ["#config-version=%s-%s-FW-build%s-230213:opmode=0:vdom=0:user=admin" % (model, fos_version, build),
         "#conf_file_ver=%d" % r.randint(10 ** 14, 10 ** 15 - 1), "#buildno=" + build, "#global_vdom=1",
         "#" + TEST_MARKER_LINE,
         "config system global", "    set admintimeout 30", "    set alias %s" % _fq(model),
         "    set hostname %s" % _fq(hostname), "    set timezone 55", "end"]
    if admins:
        L.append("config system admin")
        for a in admins:
            salt = _rbytes(r, 12)
            h = fortigate_ak1(a["password"], salt) if hash_format.upper() == "AK1" else fortigate_sh2(a["password"], salt)
            L += ["    edit " + _fq(a["name"]), "        set accprofile " + _fq(a.get("profile", "super_admin")),
                  "        set vdom \"root\""]
            for i, th in enumerate(a.get("trusthosts", ()), 1):
                n = ipaddress.ip_network(th, strict=False)
                L.append("        set trusthost%d %s %s" % (i, n.network_address, n.netmask))
                texts.append(str(n.network_address))
            L += ["        set password ENC " + h, "    next"]
            creds.append(_cred("system admin %s" % a["name"], a["name"], a["password"], "ENC " + h,
                               "FortiOS %s 哈希（按公开构造计算）" % hash_format.upper(), True))
        L.append("end")
    if interfaces:
        L.append("config system interface")
        for it in interfaces:
            L += ["    edit " + _fq(it["name"]), "        set vdom \"root\""]
            texts.append(it["name"])
            a = _iface(it)
            if a:
                L.append("        set ip %s %s" % (a[0], a[1]))
                texts += [a[0], a[1]]
            if it.get("allowaccess"):
                L.append("        set allowaccess " + " ".join(it["allowaccess"]))
            L.append("        set type physical")
            for k in ("alias", "description"):
                if it.get(k):
                    L.append("        set %s %s" % (k, _fq(it[k])))
                    texts.append(it[k])
            if it.get("role"):
                L.append("        set role " + it["role"])
            L.append("    next")
        L.append("end")
    # 地址对象 / 服务 / 策略
    addr_names: dict = {}
    services: dict = {}
    for acl in acls:
        for rule in acl.get("rules", ()):
            for k in ("src", "dst"):
                a = _addr(rule.get(k))
                if a and str(rule.get(k)) not in addr_names:
                    addr_names[str(rule.get(k))] = ("h-%s" % a[0]) if a[1] == 32 else ("n-%s_%d" % (a[0], a[1]))
            pp = _ports(rule.get("dst_port"))
            if pp:
                proto = rule.get("protocol", "tcp").upper()
                rng_s = str(pp[1]) if pp[0] == "eq" else "%d-%d" % (pp[1], pp[2])
                services.setdefault("%s-%s" % (proto, rng_s), (proto.lower(), rng_s))
    if addr_names:
        L.append("config firewall address")
        for spec, name in addr_names.items():
            a = _addr(spec)
            L += ["    edit " + _fq(name), "        set subnet %s %s" % (a[0], a[2]), "    next"]
            texts += [name, a[0]]
        L.append("end")
    if services:
        L.append("config firewall service custom")
        for name, (proto, prange) in services.items():
            L += ["    edit " + _fq(name), "        set %s-portrange %s" % ("udp" if proto == "udp" else "tcp", prange),
                  "    next"]
        L.append("end")
    if acls:
        L.append("config firewall policy")
        pid = 1
        for acl in acls:
            for rule in acl.get("rules", ()):
                if not rule.get("action"):
                    continue
                pp = _ports(rule.get("dst_port"))
                svc = "ALL"
                if pp:
                    svc = "%s-%s" % (rule.get("protocol", "tcp").upper(),
                                     str(pp[1]) if pp[0] == "eq" else "%d-%d" % (pp[1], pp[2]))
                elif rule.get("protocol") == "icmp":
                    svc = "ALL_ICMP"
                L += ["    edit %d" % pid, "        set name " + _fq("%s-%d" % (acl.get("name", "policy"), pid)),
                      "        set srcintf " + _fq(acl.get("srcintf", "port1")),
                      "        set dstintf " + _fq(acl.get("dstintf", "port2")),
                      "        set action " + ("accept" if rule["action"] in ("permit", "accept") else "deny"),
                      "        set srcaddr " + _fq(addr_names.get(str(rule.get("src")), "all")),
                      "        set dstaddr " + _fq(addr_names.get(str(rule.get("dst")), "all")),
                      "        set schedule \"always\"", "        set service " + _fq(svc)]
                if rule.get("log"):
                    L.append("        set logtraffic all")
                L.append("        set comments " + _fq(rule.get("remark") or TEST_MARKER_LINE))
                if rule.get("remark"):
                    texts.append(rule["remark"])
                L.append("    next")
                pid += 1
            texts.append(acl.get("name", "policy"))
        L.append("end")
    if snmp:
        L.append("config system snmp community")
        for i, s in enumerate(snmp, 1):
            L += ["    edit %d" % i, "        set name " + _fq(s["community"]), "        config hosts"]
            for j, h in enumerate(s.get("hosts", ()), 1):
                L += ["            edit %d" % j, "                set ip %s 255.255.255.255" % h, "            next"]
                texts.append(h)
            L += ["        end", "    next"]
            creds.append(_cred("snmp community", None, s["community"], s["community"], "明文团体字", True))
        L.append("end")
    if ipsec:
        L.append("config vpn ipsec phase1-interface")
        for v in ipsec:
            enc = fortigate_enc_encrypt(v["psk"], r)
            L += ["    edit " + _fq(v["name"]), "        set interface " + _fq(v.get("interface", "wan1")),
                  "        set peertype any", "        set net-device disable",
                  "        set proposal aes256-sha256", "        set remote-gw " + v["remote_gw"],
                  "        set psksecret ENC " + enc, "    next"]
            texts += [v["name"], v["remote_gw"]]
            creds.append(_cred("ipsec %s psksecret" % v["name"], None, v["psk"], "ENC " + enc,
                               "FortiOS 可逆 ENC（AES-128-CBC，CVE-2019-6693 公开密钥）", True,
                               storage="obfuscated"))
        L.append("end")
    if ldap:
        L.append("config user ldap")
        for v in ldap:
            enc = fortigate_enc_encrypt(v["password"], r)
            L += ["    edit " + _fq(v["name"]), "        set server " + _fq(v["server"]),
                  "        set cnid \"sAMAccountName\"", "        set dn " + _fq(v["dn"]),
                  "        set type regular", "        set username " + _fq(v["username"]),
                  "        set password ENC " + enc, "    next"]
            texts += [v["name"], v["server"], v["dn"], v["username"]]
            creds.append(_cred("user ldap %s password" % v["name"], v["username"], v["password"], "ENC " + enc,
                               "FortiOS 可逆 ENC（AES-128-CBC，CVE-2019-6693 公开密钥）", True,
                               storage="obfuscated"))
        L.append("end")
    L += list(extra_lines)
    texts += list(extra_lines)
    return _finish("\n".join(L) + "\n", texts=texts, ext="conf", path=path, creds=creds,
                   meta={"vendor": "fortigate"})


# ---------------------------------------------------------------------------
# .reg
# ---------------------------------------------------------------------------

_REG_TYPES = {"REG_SZ": 1, "REG_EXPAND_SZ": 2, "REG_BINARY": 3, "REG_DWORD": 4, "REG_MULTI_SZ": 7,
              "REG_QWORD": 11, "REG_NONE": 0}


def _reg_quote(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def _reg_hex(prefix: str, data: bytes) -> str:
    """regedit 风格十六进制值，按 80 列折行（行尾 ",\\"，续行缩进两个空格）。"""
    out = prefix
    line_len = len(prefix)
    for i, b in enumerate(data):
        out += "%02x" % b
        line_len += 2
        if i < len(data) - 1:
            out += ","
            line_len += 1
            if line_len >= 77:
                out += "\\\r\n  "
                line_len = 2
    return out


def _reg_value_line(name: str, typ: str, value: Any) -> str:
    nm = "@" if name in ("", "@", None) else _reg_quote(name)
    head = nm + "="
    typ = typ.upper()
    if typ == "REG_SZ":
        s = str(value)
        if any(c in s for c in "\r\n\x00"):
            return _reg_hex(head + "hex(1):", (s + "\x00").encode("utf-16-le"))
        return head + _reg_quote(s)
    if typ == "REG_DWORD":
        return head + "dword:%08x" % (int(value) & 0xFFFFFFFF)
    if typ == "REG_QWORD":
        return _reg_hex(head + "hex(b):", struct.pack("<Q", int(value) & 0xFFFFFFFFFFFFFFFF))
    if typ == "REG_EXPAND_SZ":
        return _reg_hex(head + "hex(2):", (str(value) + "\x00").encode("utf-16-le"))
    if typ == "REG_MULTI_SZ":
        vals = [value] if isinstance(value, str) else list(value)
        return _reg_hex(head + "hex(7):", "".join(v + "\x00" for v in vals).encode("utf-16-le") + b"\x00\x00")
    if typ == "REG_BINARY":
        return _reg_hex(head + "hex:", bytes(value))
    if typ == "REG_NONE":
        return _reg_hex(head + "hex(0):", bytes(value or b""))
    raise ValueError("未知注册表类型 %s" % typ)


def _reg_infer(v: Any) -> str:
    if isinstance(v, bool):
        return "REG_DWORD"
    if isinstance(v, int):
        return "REG_DWORD" if 0 <= v <= 0xFFFFFFFF else "REG_QWORD"
    if isinstance(v, (bytes, bytearray)):
        return "REG_BINARY"
    if isinstance(v, (list, tuple)):
        return "REG_MULTI_SZ"
    return "REG_SZ"


def write_reg(*, keys: Sequence[Mapping], marker_value: str = "TestSampleMarker", path=None) -> Artifact:
    """写 Windows 注册表导出文件 .reg（regedit 5.00 格式，UTF-16LE + BOM + CRLF）。

    keys          [{"path": "HKEY_LOCAL_MACHINE\\SOFTWARE\\...", "delete": bool（写 [-路径]）,
                    "values": [(名, 类型, 值)] 或 {名: 值}（类型自动推断：str→REG_SZ, int→REG_DWORD,
                    bytes→REG_BINARY, list→REG_MULTI_SZ）}]
                  名为 "" 或 "@" 表示默认值；类型：REG_SZ / REG_EXPAND_SZ（hex(2)）/ REG_MULTI_SZ（hex(7)）/
                  REG_DWORD（dword:）/ REG_QWORD（hex(b)）/ REG_BINARY（hex:）/ REG_NONE（hex(0)）；
                  含换行的 REG_SZ 按 regedit 行为写成 hex(1)。值 None 表示删除该值（"名"=-）。
    marker_value  在第一个非删除键中追加 "<marker_value>"=TEST_MARKER_LINE
    返回          Artifact(ext="reg")；texts = 键路径、值名、字符串值（hex 编码的字符串值也给出原文）
    """
    lines = ["Windows Registry Editor Version 5.00", ""]
    texts: list = []
    placed = False
    for k in keys:
        if k.get("delete"):
            lines += ["[-%s]" % k["path"], ""]
            texts.append(k["path"])
            continue
        lines.append("[%s]" % k["path"])
        texts.append(k["path"])
        vals = k.get("values") or []
        if isinstance(vals, Mapping):
            vals = [(n, _reg_infer(v), v) for n, v in vals.items()]
        for item in vals:
            n, t, v = item if len(item) == 3 else (item[0], _reg_infer(item[1]), item[1])
            if v is None:
                lines.append("%s=-" % ("@" if n in ("", "@") else _reg_quote(n)))
            else:
                lines.append(_reg_value_line(n, t, v))
            texts.append(n)
            if isinstance(v, str):
                texts.append(v)
            elif isinstance(v, (list, tuple)):
                texts += [str(x) for x in v]
            elif isinstance(v, int) and not isinstance(v, bool):
                texts.append("%08x" % (v & 0xFFFFFFFF) if t.upper() == "REG_DWORD" else str(v))
        if not placed:
            lines.append(_reg_value_line(marker_value, "REG_SZ", TEST_MARKER_LINE))
            texts.append(marker_value)
            placed = True
        lines.append("")
    if not placed:
        raise ValueError(".reg 至少需要一个非删除键来放置测试标记")
    # hex(1)/hex(2)/hex(7) 中的字符串只能经 .reg 解析后得到，仍算可抽取文本，故不过滤
    return _finish("\r\n".join(lines) + "\r\n", texts=texts, ext="reg", encoding="utf-16-le", crlf=True, path=path,
                   keep_all_texts=True)


# ---------------------------------------------------------------------------
# plist / ipynb / HAR / Postman / OpenAPI
# ---------------------------------------------------------------------------

def write_plist(obj: Mapping, *, fmt: str = "xml", marker_key: str = "TestSampleMarker", sort_keys: bool = True,
                path=None) -> Artifact:
    """写 Apple Property List（plistlib）。

    obj         dict（值可为 str/int/float/bool/bytes/datetime/list/dict）
    fmt         "xml"（<?xml ...?><!DOCTYPE plist ...>）或 "binary"（bplist00）
    marker_key  若 obj 中没有测试标记，加入 {marker_key: TEST_MARKER_LINE}
    sort_keys   键排序（plistlib 默认 True，输出确定）
    返回        Artifact(ext="plist")；texts = 所有字符串键值与数字（binary 时这些字符串以 ASCII 或
                UTF-16BE 存在文件中，需按 plist 解析后才能抽取）
    """
    d = dict(obj)
    if TEST_MARKER not in json.dumps(d, ensure_ascii=False, default=str):
        d[marker_key] = TEST_MARKER_LINE
    f = plistlib.FMT_BINARY if fmt == "binary" else plistlib.FMT_XML
    data = plistlib.dumps(d, fmt=f, sort_keys=sort_keys)
    texts = _uniq(_strings(d))
    art = Artifact(data=data, texts=texts, ext="plist",
                   meta={"plist_format": "binary" if f == plistlib.FMT_BINARY else "xml",
                         "encoding": "binary" if f == plistlib.FMT_BINARY else "utf-8"})
    save(art, path)
    return art


def _strings(o: Any) -> list:
    out: list = []
    if isinstance(o, Mapping):
        for k, v in o.items():
            out.append(str(k))
            out += _strings(v)
    elif isinstance(o, (list, tuple)):
        for v in o:
            out += _strings(v)
    elif isinstance(o, str):
        out.append(o)
    elif isinstance(o, (int, float)) and not isinstance(o, bool):
        out.append(str(o))
    return out


def _nb_lines(s: str) -> list:
    return str(s).splitlines(keepends=True)


def write_ipynb(*, cells: Sequence[Mapping], kernel: str = "python3", language: str = "python",
                language_version: str = "3.11.4", metadata: Optional[Mapping] = None, path=None,
                meta_key: str = "lcbnk") -> Artifact:
    """写 Jupyter Notebook（nbformat 4.5，Jupyter 风格：indent=1、键排序、源码按行拆分）。

    cells   [{"type": "markdown"/"code"/"raw", "source": 文本, "execution_count": int（code）,
              "outputs": [{"type": "stream", "name": "stdout"/"stderr", "text": 文本}
                          | {"type": "execute_result", "data": {"text/plain": 文本, ...}}
                          | {"type": "display_data", "data": {...}}
                          | {"type": "error", "ename", "evalue", "traceback": [行]}]}]
            每个 cell 自动生成确定的 id（"cell-0001" ……）
    kernel/language/language_version  kernelspec 与 language_info
    metadata  追加到 notebook 级 metadata
    meta_key  notebook 级 metadata 里放测试标记的键名，默认 "lcbnk"（保持旧输出不变）；不是澜川银行的行业应改成
              中性名，如 "test_sample"。校验与抽取只看标记文字，不看键名
    说明    测试标记写在第一个 markdown cell（若没有则插入）与 metadata[meta_key] 中
    返回    Artifact(ext="ipynb")
    """
    out_cells = []
    texts: list = []
    cl = list(cells)
    if not any(TEST_MARKER in str(c.get("source", "")) for c in cl):
        cl.insert(0, {"type": "markdown", "source": TEST_MARKER_LINE})
    for i, c in enumerate(cl, 1):
        t = c.get("type", "code")
        src = str(c.get("source", ""))
        texts += src.split("\n")
        cell: dict = {"cell_type": t, "id": "cell-%04d" % i, "metadata": dict(c.get("metadata", {})),
                      "source": _nb_lines(src)}
        if t == "code":
            cell["execution_count"] = c.get("execution_count")
            outs = []
            for o in c.get("outputs", ()):
                ot = o.get("type", "stream")
                if ot == "stream":
                    outs.append({"name": o.get("name", "stdout"), "output_type": "stream",
                                 "text": _nb_lines(o.get("text", ""))})
                    texts += str(o.get("text", "")).split("\n")
                elif ot in ("execute_result", "display_data"):
                    data = {k: (_nb_lines(v) if isinstance(v, str) and not k.startswith("image/") else v)
                            for k, v in o.get("data", {}).items()}
                    od = {"data": data, "metadata": dict(o.get("metadata", {})), "output_type": ot}
                    if ot == "execute_result":
                        od["execution_count"] = o.get("execution_count", c.get("execution_count"))
                    outs.append(od)
                    for v in o.get("data", {}).values():
                        if isinstance(v, str):
                            texts += v.split("\n")
                elif ot == "error":
                    outs.append({"ename": o.get("ename", "Exception"), "evalue": o.get("evalue", ""),
                                 "output_type": "error", "traceback": list(o.get("traceback", []))})
                    texts += [o.get("ename", ""), o.get("evalue", "")] + list(o.get("traceback", []))
                else:
                    raise ValueError("未知输出类型 %s" % ot)
            cell["outputs"] = outs
        out_cells.append(cell)
    md = {"kernelspec": {"display_name": "Python 3 (ipykernel)" if language == "python" else kernel,
                         "language": language, "name": kernel},
          "language_info": {"name": language, "version": language_version},
          meta_key: {"note": TEST_MARKER_LINE}}
    if language == "python":
        md["language_info"].update({"codemirror_mode": {"name": "ipython", "version": 3},
                                    "file_extension": ".py", "mimetype": "text/x-python",
                                    "nbconvert_exporter": "python", "pygments_lexer": "ipython3"})
    if metadata:
        md.update(metadata)
    nb = {"cells": out_cells, "metadata": md, "nbformat": 4, "nbformat_minor": 5}
    s = json.dumps(nb, indent=1, sort_keys=True, ensure_ascii=False) + "\n"
    return _finish(s, texts=texts, ext="ipynb", path=path)


def _har_headers(h) -> list:
    if not h:
        return []
    return [{"name": k, "value": str(v)} for k, v in (h.items() if isinstance(h, Mapping) else h)]


_HAR_TIMING_KEYS = ("blocked", "dns", "connect", "ssl", "send", "wait", "receive")


def write_har(*, entries: Sequence[Mapping], creator: str = "WebInspector", creator_version: str = "537.36",
              browser: Optional[tuple] = ("Chrome", "124.0.6367.119"), page_title: Optional[str] = None,
              dt: Optional[_dt.datetime] = None, path=None,
              timings: Optional[Mapping] = None, page_timings: Optional[Mapping] = None) -> Artifact:
    """写 HTTP Archive（HAR 1.2）。

    entries  [{"method": "POST", "url": "https://api.example.com/login?x=1",
               "request_headers": {名: 值} 或 [(名, 值)], "request_body": 文本, "request_mime": "application/json",
               "status": 200, "status_text": "OK", "response_headers": ..., "response_body": 文本,
               "response_mime": "application/json", "dt": datetime（默认 dt + i 秒）, "time": 毫秒,
               "timings": {各段毫秒，见下，只写要改的段},
               "cookies": [{"name","value"}], "server_ip": "203.0.113.10"}]
    creator/browser  log.creator / log.browser
    page_title       给出时生成 pages[0] 并让各 entry 引用 "page_1"
    dt               起始时间（naive 按 +08:00）
    timings          每个 entry 的 timings 的覆盖值，键取自 blocked / dns / connect / ssl / send / wait / receive；
                     entry 里自带的 "timings" 再覆盖它。默认（None）保持旧输出：blocked / dns / connect / ssl 为 -1，
                     send 1.0、receive 2.0、wait = time - 3.0。没给 wait 时 wait = time - blocked / dns / connect / send /
                     receive 里非负各段之和，使 time 与各段之和一致（HAR 约定 ssl 已含在 connect 内，不重复计）；
                     全部给出而与 time 不符时由调用方负责
    page_timings     pages[0].pageTimings 的覆盖值（onContentLoad、onLoad，毫秒；可带其他键），默认两项都是 -1
    说明             测试标记写在 log.comment
    返回             Artifact(ext="har")
    """
    base = as_dt(dt)
    if base.tzinfo is None:
        base = base.replace(tzinfo=DEFAULT_TZ)
    texts: list = []
    out = []
    for i, e in enumerate(entries):
        t0 = e.get("dt") or (base + _dt.timedelta(seconds=i))
        if t0.tzinfo is None:
            t0 = t0.replace(tzinfo=DEFAULT_TZ)
        u = urllib.parse.urlsplit(e["url"])
        qs = [{"name": k, "value": v} for k, v in urllib.parse.parse_qsl(u.query, keep_blank_values=True)]
        req_h = _har_headers(e.get("request_headers"))
        resp_body = e.get("response_body", "")
        resp_h = _har_headers(e.get("response_headers"))
        total = float(e.get("time", 120.0))
        req = {"method": e.get("method", "GET"), "url": e["url"], "httpVersion": e.get("http_version", "HTTP/1.1"),
               "cookies": list(e.get("cookies", [])), "headers": req_h, "queryString": qs,
               "headersSize": -1, "bodySize": len(str(e.get("request_body", "")).encode()) if e.get("request_body") else 0}
        if e.get("request_body") is not None:
            req["postData"] = {"mimeType": e.get("request_mime", "application/json"), "text": e["request_body"]}
            texts.append(e["request_body"])
        resp = {"status": int(e.get("status", 200)), "statusText": e.get("status_text", "OK"),
                "httpVersion": e.get("http_version", "HTTP/1.1"), "cookies": list(e.get("response_cookies", [])),
                "headers": resp_h,
                "content": {"size": len(str(resp_body).encode()), "mimeType": e.get("response_mime", "application/json"),
                            "text": resp_body},
                "redirectURL": e.get("redirect_url", ""), "headersSize": -1, "bodySize": len(str(resp_body).encode())}
        tm = {"blocked": -1, "dns": -1, "connect": -1, "ssl": -1, "send": 1.0, "receive": 2.0}
        tm.update(timings or {})
        tm.update(e.get("timings") or {})
        bad = set(tm) - set(_HAR_TIMING_KEYS)
        if bad:
            raise ValueError("HAR timings 的键只能是 %s，收到 %s" % ("/".join(_HAR_TIMING_KEYS), ", ".join(sorted(bad))))
        if "wait" not in tm:
            tm["wait"] = total - sum(max(tm[k], 0) for k in ("blocked", "dns", "connect", "send", "receive"))
        ent = {"startedDateTime": t0.isoformat(timespec="milliseconds"), "time": total, "request": req,
               "response": resp, "cache": {},
               "timings": {k: tm[k] for k in _HAR_TIMING_KEYS}}
        if e.get("server_ip"):
            ent["serverIPAddress"] = e["server_ip"]
            texts.append(e["server_ip"])
        if page_title:
            ent["pageref"] = "page_1"
        out.append(ent)
        texts += [e["url"], u.hostname, resp_body] + [h["value"] for h in req_h + resp_h] + [q["value"] for q in qs]
        texts += [c.get("value") for c in e.get("cookies", [])]
    log: dict = {"version": "1.2", "creator": {"name": creator, "version": creator_version}}
    if browser:
        log["browser"] = {"name": browser[0], "version": browser[1]}
    if page_title:
        pt = {"onContentLoad": -1, "onLoad": -1}
        pt.update(page_timings or {})
        log["pages"] = [{"startedDateTime": base.isoformat(timespec="milliseconds"), "id": "page_1",
                         "title": page_title, "pageTimings": pt}]
        texts.append(page_title)
    log["entries"] = out
    log["comment"] = TEST_MARKER_LINE
    s = json.dumps({"log": log}, indent=2, ensure_ascii=False) + "\n"
    return _finish(s, texts=texts, ext="har", path=path)


_PM_AUTH = ("basic", "bearer", "apikey", "oauth2", "digest", "noauth", "awsv4", "ntlm", "hawk", "oauth1")


def _pm_auth(a: Optional[Mapping], texts: list) -> Optional[dict]:
    if not a:
        return None
    t = a.get("type", "noauth")
    if t in a and isinstance(a[t], list):  # 已是 Postman 原生结构
        for kv in a[t]:
            texts.append(_s(kv.get("value")))
        return dict(a)
    if t == "basic":
        kv = [("password", a.get("password", "")), ("username", a.get("username", ""))]
    elif t == "bearer":
        kv = [("token", a.get("token", ""))]
    elif t == "apikey":
        kv = [("value", a.get("value", "")), ("key", a.get("key", "X-API-Key")), ("in", a.get("in", "header"))]
    elif t == "oauth2":
        kv = [("accessToken", a.get("access_token", "")), ("tokenType", a.get("token_type", "Bearer")),
              ("addTokenTo", "header")]
    elif t == "noauth":
        return {"type": "noauth"}
    else:
        kv = [(k, v) for k, v in a.items() if k != "type"]
    texts += [_s(v) for _, v in kv]
    return {"type": t, t: [{"key": k, "value": v, "type": "string"} for k, v in kv]}


def _pm_url(raw: str) -> dict:
    out: dict = {"raw": raw}
    rest = raw
    query = ""
    if "?" in rest:
        rest, query = rest.split("?", 1)
    if rest.startswith("{{"):
        end = rest.index("}}") + 2
        host, p = rest[:end], rest[end:]
        out["host"] = [host]
    else:
        u = urllib.parse.urlsplit(rest)
        out["protocol"] = u.scheme
        out["host"] = (u.hostname or "").split(".")
        if u.port:
            out["port"] = str(u.port)
        p = u.path
    segs = [s for s in p.split("/") if s]
    if segs:
        out["path"] = segs
    if query:
        out["query"] = [{"key": k, "value": v} for k, v in urllib.parse.parse_qsl(query, keep_blank_values=True)]
    return out


def write_postman_collection(*, name: str, requests: Sequence[Mapping], auth: Optional[Mapping] = None,
                             variables: Optional[Mapping] = None, description: Optional[str] = None,
                             rng: Optional[random.Random] = None, path=None) -> Artifact:
    """写 Postman Collection v2.1。

    name        集合名
    requests    [{"name", "method", "url": "{{base_url}}/api/v1/users?page=1" 或完整 URL,
                  "headers": {名: 值}, "body": dict/list（raw JSON）或 str（raw 文本）,
                  "form": {名: 值}（urlencoded，与 body 二选一）, "auth": 见下, "description"}]
                或文件夹 {"name", "items": [...]}（可嵌套）
    auth        集合级认证：{"type": "bearer", "token"} / {"type": "basic", "username", "password"} /
                {"type": "apikey", "key", "value", "in": "header"/"query"} / {"type": "oauth2", "access_token"}
    variables   集合变量 {名: 值}
    description 集合说明（测试标记总会写入）
    rng         _postman_id 随机源（默认由 name 派生）
    返回        Artifact(ext="postman_collection.json")
    """
    r = _rng(rng, "postman", name)
    texts: list = [name, description]

    def mk(items):
        nonlocal texts
        out = []
        for it in items:
            if "items" in it:
                out.append({"name": it["name"], "item": mk(it["items"])})
                texts.append(it["name"])
                continue
            req: dict = {"method": it.get("method", "GET").upper(),
                         "header": [{"key": k, "value": _s(v), "type": "text"} for k, v in
                                    (it.get("headers") or {}).items()]}
            ra = _pm_auth(it.get("auth"), texts)
            if ra:
                req["auth"] = ra
            if it.get("form") is not None:
                req["body"] = {"mode": "urlencoded", "urlencoded": [{"key": k, "value": _s(v), "type": "text"}
                                                                    for k, v in it["form"].items()]}
                texts += [_s(v) for v in it["form"].values()] + list(it["form"].keys())
            elif it.get("body") is not None:
                b = it["body"]
                if isinstance(b, (dict, list)):
                    raw = json.dumps(b, indent=4, ensure_ascii=False)
                    req["body"] = {"mode": "raw", "raw": raw, "options": {"raw": {"language": "json"}}}
                    texts += _strings(b)
                else:
                    req["body"] = {"mode": "raw", "raw": str(b)}
                    texts.append(str(b))
            req["url"] = _pm_url(it["url"])
            if it.get("description"):
                req["description"] = it["description"]
                texts.append(it["description"])
            texts += [it["name"], it["url"]] + [_s(v) for v in (it.get("headers") or {}).values()]
            out.append({"name": it["name"], "request": req, "response": []})
        return out
    info = {"_postman_id": str(uuid.UUID(int=r.getrandbits(128), version=4)), "name": name,
            "description": TEST_MARKER_LINE + (("\n\n" + description) if description else ""),
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}
    coll: dict = {"info": info, "item": mk(requests)}
    ca = _pm_auth(auth, texts)
    if ca:
        coll["auth"] = ca
    if variables:
        coll["variable"] = [{"key": k, "value": _s(v), "type": "string"} for k, v in variables.items()]
        texts += list(variables.keys()) + [_s(v) for v in variables.values()]
    s = json.dumps(coll, indent="\t", ensure_ascii=False) + "\n"
    return _finish(s, texts=texts, ext="postman_collection.json", path=path)


def _schema_of(v: Any) -> dict:
    if isinstance(v, bool):
        return {"type": "boolean"}
    if isinstance(v, int):
        return {"type": "integer"}
    if isinstance(v, float):
        return {"type": "number"}
    if isinstance(v, Mapping):
        return {"type": "object", "properties": {k: _schema_of(x) for k, x in v.items()}}
    if isinstance(v, (list, tuple)):
        return {"type": "array", "items": _schema_of(v[0]) if v else {}}
    return {"type": "string"}


def write_openapi(*, title: str, version: str = "1.0.0", servers: Sequence = (), endpoints: Sequence[Mapping] = (),
                  security_schemes: Optional[Mapping] = None, global_security: Optional[Sequence[str]] = None,
                  description: Optional[str] = None, fmt: str = "yaml", paths: Optional[Mapping] = None,
                  path=None) -> Artifact:
    """写 OpenAPI 3.0.3 文档（YAML 或 JSON，同一数据两种格式语义完全一致）。

    title/version     info.title / info.version
    servers           ["https://api.example.com/v1"] 或 [{"url", "description"}]
    endpoints         [{"path": "/users/{id}", "method": "get", "summary", "description", "tags": [...],
                        "operation_id", "parameters": [{"name", "in": "path/query/header", "required",
                        "type": "string", "example"}], "request_example": 对象, "responses":
                        {"200": {"description", "example": 对象}}, "security": ["bearerAuth"]}]
                      请求 / 响应 schema 由 example 自动推断
    security_schemes  components.securitySchemes 原样写入，如 {"bearerAuth": {"type": "http", "scheme": "bearer"}}
    global_security   顶层 security 方案名列表
    description       info.description（测试标记总会写入；YAML 还会写首行注释）
    fmt               "yaml" 或 "json"
    paths             直接提供 OpenAPI paths 对象（与 endpoints 合并，后者覆盖）
    返回              Artifact(ext="yaml"/"json")；meta["document"] 为文档对象（便于两种格式对比）
    """
    doc: dict = {"openapi": "3.0.3",
                 "info": {"title": title, "version": version,
                          "description": TEST_MARKER_LINE + (("\n" + description) if description else "")}}
    if servers:
        doc["servers"] = [s if isinstance(s, Mapping) else {"url": s} for s in servers]
    if global_security:
        doc["security"] = [{n: []} for n in global_security]
    ps: dict = json.loads(json.dumps(paths or {}))
    for ep in endpoints:
        op: dict = {}
        for k, name in (("summary", "summary"), ("description", "description"), ("tags", "tags"),
                        ("operation_id", "operationId")):
            if ep.get(k):
                op[name] = ep[k]
        if ep.get("parameters"):
            op["parameters"] = []
            for p in ep["parameters"]:
                pd = {"name": p["name"], "in": p.get("in", "query"),
                      "required": bool(p.get("required", p.get("in") == "path")),
                      "schema": {"type": p.get("type", "string")}}
                if p.get("example") is not None:
                    pd["example"] = p["example"]
                if p.get("description"):
                    pd["description"] = p["description"]
                op["parameters"].append(pd)
        if ep.get("request_example") is not None:
            ex = ep["request_example"]
            op["requestBody"] = {"required": True, "content": {"application/json": {
                "schema": _schema_of(ex), "example": ex}}}
        resps = {}
        for code, rv in (ep.get("responses") or {"200": {"description": "OK"}}).items():
            rd = {"description": rv.get("description", "OK")}
            if rv.get("example") is not None:
                rd["content"] = {"application/json": {"schema": _schema_of(rv["example"]), "example": rv["example"]}}
            resps[str(code)] = rd
        op["responses"] = resps
        if ep.get("security") is not None:
            op["security"] = [{n: []} for n in ep["security"]]
        ps.setdefault(ep["path"], {})[ep.get("method", "get").lower()] = op
    doc["paths"] = ps
    if security_schemes:
        doc["components"] = {"securitySchemes": json.loads(json.dumps(security_schemes))}
    texts = _strings(doc)
    if fmt == "json":
        s = json.dumps(doc, indent=2, ensure_ascii=False) + "\n"
        ext = "json"
    else:
        s = "# " + TEST_MARKER_LINE + "\n" + yaml_dump(doc)
        ext = "yaml"
    art = _finish(s, texts=texts, ext=ext, path=path, meta={"document": doc})
    return art


# ---------------------------------------------------------------------------
# Terraform（HCL 2）
# ---------------------------------------------------------------------------

class HclExpr(str):
    """原样输出的 HCL 表达式（不加引号），如 HclExpr("var.region")、HclExpr("aws_vpc.main.id")、HclExpr("string")。"""


class HclBlock:
    """HCL 块：HclBlock("resource", "aws_instance", "web", body={...})。

    body 为 dict：值是 HclBlock 或 HclBlock 列表时生成嵌套块，否则生成属性（"键 = 值"）。
    """

    def __init__(self, type: str, *labels: str, body: Optional[Mapping] = None):
        self.type = type
        self.labels = labels
        self.body = dict(body or {})


_HCL_IDENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_-]*$")


def _hcl_str(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n").replace("\r", "\\r") \
        .replace("\t", "\\t").replace("${", "$${").replace("%{", "%%{") + '"'


def hcl_value(v: Any, indent: int = 0) -> str:
    """把 Python 值转成 HCL 表达式文本（字符串加引号并转义 ${ → $${；dict→对象；list→元组）。"""
    pad = "  " * indent
    if isinstance(v, HclExpr):
        return str(v)
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return repr(v)
    if isinstance(v, str):
        return _hcl_str(v)
    if isinstance(v, Mapping):
        if not v:
            return "{}"
        keys = [k if _HCL_IDENT.match(str(k)) else _hcl_str(str(k)) for k in v]
        w = max(len(k) for k in keys)
        inner = ["%s  %s = %s" % (pad, k.ljust(w), hcl_value(x, indent + 1)) for k, x in zip(keys, v.values())]
        return "{\n" + "\n".join(inner) + "\n" + pad + "}"
    if isinstance(v, (list, tuple)):
        items = [hcl_value(x, indent + 1) for x in v]
        one = "[" + ", ".join(items) + "]"
        if len(one) <= 80 and "\n" not in one:
            return one
        return "[\n" + "".join("%s  %s,\n" % (pad, it) for it in items) + pad + "]"
    raise TypeError("不支持的 HCL 值：%r" % type(v))


def hcl_body(body: Mapping, indent: int = 0) -> list:
    """把块体 dict 转成 HCL 行列表（连续单行属性按 terraform fmt 规则对齐等号）。"""
    pad = "  " * indent
    lines: list = []
    group: list = []

    def flush():
        if group:
            w = max(len(k) for k, _ in group)
            for k, val in group:
                lines.append("%s%s = %s" % (pad, k.ljust(w), val))
            group.clear()
    for k, v in body.items():
        if isinstance(v, HclBlock) or (isinstance(v, (list, tuple)) and v and all(isinstance(x, HclBlock) for x in v)):
            flush()
            for b in (v if isinstance(v, (list, tuple)) else [v]):
                if lines:
                    lines.append("")
                lines += _hcl_block(b, indent)
            continue
        key = k if _HCL_IDENT.match(str(k)) else _hcl_str(str(k))
        val = hcl_value(v, indent)
        if "\n" in val:
            flush()
            lines.append("%s%s = %s" % (pad, key, val))
        else:
            group.append((key, val))
    flush()
    return lines


def _hcl_block(b: HclBlock, indent: int = 0) -> list:
    pad = "  " * indent
    head = pad + b.type + "".join(" " + _hcl_str(l) for l in b.labels)
    if not b.body:
        return [head + " {}"]
    return [head + " {"] + hcl_body(b.body, indent + 1) + [pad + "}"]


def _hcl_texts(o: Any) -> list:
    if isinstance(o, HclBlock):
        return list(o.labels) + [o.type] + _hcl_texts(o.body)
    if isinstance(o, Mapping):
        out = []
        for k, v in o.items():
            out.append(str(k))
            out += _hcl_texts(v)
        return out
    if isinstance(o, (list, tuple)):
        return [x for v in o for x in _hcl_texts(v)]
    if isinstance(o, HclExpr):
        return [str(o)]
    if isinstance(o, str):
        return [o]
    if isinstance(o, (int, float)) and not isinstance(o, bool):
        return [repr(o)]
    return []


def write_terraform(*, blocks: Sequence[HclBlock], comments: Sequence[str] = (), path=None) -> Artifact:
    """写 Terraform 配置 .tf（HCL 2 原生语法）。

    blocks    HclBlock 列表，如
              HclBlock("provider", "aws", body={"region": "cn-north-1", "access_key": "AKIA...", "secret_key": "..."})
              HclBlock("variable", "db_password", body={"type": HclExpr("string"), "sensitive": True,
                       "default": "Fake@2024"})
              HclBlock("resource", "aws_db_instance", "main", body={"password": HclExpr("var.db_password"),
                       "tags": {"Owner": "ops"}, "lifecycle": HclBlock("lifecycle", body={...})})
    comments  头部 "#" 注释（TEST_MARKER_LINE 自动作为第一条）
    说明      字符串中的 "${" 会转义为 "$${"；需要插值 / 引用时用 HclExpr
    返回      Artifact(ext="tf")
    """
    L = ["# " + TEST_MARKER_LINE] + ["# " + c for c in comments]
    for b in blocks:
        L.append("")
        L += _hcl_block(b)
    return _finish("\n".join(L) + "\n", texts=_hcl_texts(list(blocks)) + list(comments), ext="tf", path=path)


def write_tfvars(variables: Mapping, *, comments: Sequence[str] = (), path=None) -> Artifact:
    """写 terraform.tfvars（变量赋值）。variables 为 {变量名: 值}，值可为标量 / list / dict / HclExpr。"""
    L = ["# " + TEST_MARKER_LINE] + ["# " + c for c in comments] + hcl_body(variables)
    return _finish("\n".join(L) + "\n", texts=_hcl_texts(variables) + list(comments), ext="tfvars", path=path)


def _tf_type(v: Any):
    if isinstance(v, bool):
        return "bool"
    if isinstance(v, (int, float)):
        return "number"
    if isinstance(v, str):
        return "string"
    if isinstance(v, Mapping):
        return ["object", {k: _tf_type(x) for k, x in v.items()}]
    if isinstance(v, (list, tuple)):
        return ["tuple", [_tf_type(x) for x in v]]
    return "dynamic"


def write_tfstate(*, resources: Sequence[Mapping], outputs: Optional[Mapping] = None,
                  terraform_version: str = "1.5.7", serial: int = 1, lineage: Optional[str] = None,
                  rng: Optional[random.Random] = None, path=None) -> Artifact:
    """写 terraform.tfstate（state 格式 version 4）。

    resources  [{"type": "alicloud_db_instance", "name": "main", "provider": "aws"（简写，展开为
                 provider["registry.terraform.io/hashicorp/aws"]）或完整串, "mode": "managed"/"data",
                 "module": "module.db"（可选）, "attributes": {...}（实例属性，口令等明文就在这里）,
                 "sensitive": ["password"]（写入 sensitive_attributes）, "index_key": 0/"a"（可选）,
                 "dependencies": [...], "schema_version": 0}]
    outputs    {名: 值} 或 {名: {"value": 值, "sensitive": bool}}；会额外加 test_sample_marker 输出放测试标记
    lineage    默认由 rng 生成 UUID
    返回       Artifact(ext="tfstate")
    """
    r = _rng(rng, "tfstate", serial, len(resources))
    outs: dict = {}
    for k, v in (outputs or {}).items():
        if isinstance(v, Mapping) and "value" in v:
            o = {"value": v["value"], "type": _tf_type(v["value"])}
            if v.get("sensitive"):
                o["sensitive"] = True
        else:
            o = {"value": v, "type": _tf_type(v)}
        outs[k] = o
    outs["test_sample_marker"] = {"value": TEST_MARKER_LINE, "type": "string"}
    res = []
    for rs in resources:
        prov = rs.get("provider", rs["type"].split("_")[0])
        if not prov.startswith("provider["):
            prov = 'provider["registry.terraform.io/hashicorp/%s"]' % prov
        inst: dict = {}
        if rs.get("index_key") is not None:
            inst["index_key"] = rs["index_key"]
        inst["schema_version"] = int(rs.get("schema_version", 0))
        inst["attributes"] = rs.get("attributes", {})
        inst["sensitive_attributes"] = [[{"type": "get_attr", "value": a}] for a in rs.get("sensitive", ())]
        inst["private"] = base64.b64encode(b'{"schema_version":"%d"}' % inst["schema_version"]).decode()
        if rs.get("dependencies"):
            inst["dependencies"] = list(rs["dependencies"])
        ent: dict = {}
        if rs.get("module"):
            ent["module"] = rs["module"]
        ent.update({"mode": rs.get("mode", "managed"), "type": rs["type"], "name": rs["name"], "provider": prov,
                    "instances": [inst]})
        res.append(ent)
    st = {"version": 4, "terraform_version": terraform_version, "serial": int(serial),
          "lineage": lineage or str(uuid.UUID(int=r.getrandbits(128), version=4)), "outputs": outs,
          "resources": res, "check_results": None}
    s = json.dumps(st, indent=2, ensure_ascii=False) + "\n"
    return _finish(s, texts=_strings(st), ext="tfstate", path=path)


# ---------------------------------------------------------------------------
# 终端 / 数据库客户端会话文件
# ---------------------------------------------------------------------------

def write_xshell_session(*, host: str, username: str, password: Optional[str] = None, port: int = 22,
                         protocol: str = "SSH", description: Optional[str] = None, version: str = "7.0",
                         win_user: str = WIN_USER_DEFAULT, win_sid: str = WIN_SID_DEFAULT,
                         user_key: str = "", path=None) -> Artifact:
    """写 Xshell 会话文件 .xsh（INI，UTF-16LE + BOM + CRLF，与 Xshell 6/7 一致）。

    host/port/protocol  连接参数（protocol: SSH / TELNET / RLOGIN / SFTP / SERIAL）
    username/password   登录账号；password 经 xshell_encrypt（RC4，真实算法）后写 Password=
    version             会话文件版本（"5.0" 用 MD5 常量密钥，"6.x" 用 SHA256(Windows 用户名 + SID)，
                        "7.x" 用 7.0 规则，见 xshell_encrypt）
    win_user/win_sid    虚构 Windows 账户（密钥派生用，写入 meta）
    user_key            公钥认证的密钥名（UserKey=）
    description         写入 [SessionInfo] Description（测试标记总会写入）
    返回                Artifact(ext="xsh")；meta["credentials"][0]["real"]=True
    """
    ver = float(version.split(".")[0] + "." + (version.split(".") + ["0"])[1])
    lines = ["[SessionInfo]", "Version=" + version,
             "Description=" + TEST_MARKER_LINE + ((" " + description) if description else ""),
             "[CONNECTION]", "Host=" + host, "Port=%d" % port, "Protocol=" + protocol, "AutoReconnect=0",
             "AutoReconnectInterval=30", "FtpPort=21", "KeepAliveInterval=60",
             "[CONNECTION:AUTHENTICATION]", "UserName=" + username]
    creds = []
    enc = ""
    if password is not None:
        enc = xshell_encrypt(password, ver, win_user, win_sid)
        creds.append(_cred("[CONNECTION:AUTHENTICATION] Password", username, password, enc,
                           "Xshell RC4（%s 规则）" % version, True))
    lines += ["Password=" + enc, "Passphrase=", "UserKey=" + user_key, "Method=%d" % (1 if user_key else 0),
              "UseInitScript=0", "Delegation=0", "TelnetLoginPrompt=ogin:", "TelnetPasswordPrompt=assword:",
              "[CONNECTION:SSH]", "ForwardX11=0", "Compression=0", "LaunchAuthAgent=1",
              "[TERMINAL]", "Type=xterm", "Rows=24", "Cols=80", "ScrollbackSize=10240",
              "[TERMINAL:WINDOW]", "FontFace=Consolas", "FontSize=10", "CharsetName=UTF-8"]
    return _finish("\r\n".join(lines) + "\r\n", texts=[host, str(port), username, description, user_key],
                   ext="xsh", encoding="utf-16-le", crlf=True, path=path, creds=creds,
                   meta={"win_user": win_user, "win_sid": win_sid, "xshell_version": version})


def write_securecrt_session(*, host: str, username: str, password: Optional[str] = None, port: int = 22,
                            protocol: str = "SSH2", description: Optional[str] = None, passphrase: str = "",
                            emulation: str = "Xterm", rng: Optional[random.Random] = None, path=None) -> Artifact:
    """写 SecureCRT 会话文件（Config/Sessions/<名>.ini；UTF-8 + BOM + CRLF）。

    host/port/protocol  连接参数（protocol: SSH2 / SSH1 / Telnet / RDP ……）
    username/password   password 写 S:"Password V2"=02:<hex>（securecrt_v2_encrypt，真实算法）
    passphrase          SecureCRT 配置口令（默认空，即未设置）
    description         写 Z:"Description" 多行字符串（测试标记总在第一行）
    返回                Artifact(ext="ini")
    """
    r = _rng(rng, "securecrt", host, username, password)
    desc_lines = [TEST_MARKER_LINE] + (description.split("\n") if description else [])
    L = ['S:"Username"=' + username]
    creds = []
    if password is not None:
        enc = securecrt_v2_encrypt(password, r, passphrase)
        L.append('S:"Password V2"=' + enc)
        creds.append(_cred('S:"Password V2"', username, password, enc, "SecureCRT V2 AES-256-CBC", True))
    L += ['D:"Session Password Saved"=%08x' % (1 if password is not None else 0),
          'S:"Hostname"=' + host, 'S:"Protocol Name"=' + protocol, 'D:"[%s] Port"=%08x' % (protocol, port),
          'S:"Firewall Name"=None', 'S:"Emulation"=' + emulation, 'D:"Rows"=00000018', 'D:"Cols"=00000050',
          'S:"Output Transformer Name"=UTF-8', 'D:"Is Session"=00000001',
          'Z:"Description"=%08x' % len(desc_lines)] + [" " + d for d in desc_lines]
    return _finish("\r\n".join(L) + "\r\n", texts=[host, username, description, "%08x" % port] + desc_lines,
                   ext="ini", encoding="utf-8-sig", crlf=True, path=path, creds=creds)


def _moba_line(s: Mapping) -> str:
    font = ("MobaFont%10%0%0%-1%15%236,236,236%30,30,30%180,180,192%0%-1%0%%xterm%-1%-1%_Std_Colors_0_%80%24%0"
            "%1%-1%<none>%%0%0%-1")
    t = s.get("type", "ssh").lower()
    h, u = s["host"], s.get("username", "")
    if t == "rdp":
        p = s.get("port", 3389)
        return "#91#4%%%s%%%d%%%s%%0%%-1%%-1%%-1%%-1%%0%%0%%-1%%%%%%%%%%%%0%%0%%%%-1%%%%-1%%-1%%0%%-1%%0%%-1#%s#0# #-1" % (
            h, p, u, font)
    if t == "telnet":
        p = s.get("port", 23)
        return "#98#1%%%s%%%d%%%s%%%%2%%%%%%%%%%0%%0%%%%1080%%#%s#0# #-1" % (h, p, u, font)
    p = s.get("port", 22)
    return "#109#0%%%s%%%d%%%s%%%%-1%%-1%%%%%%%%%%0%%0%%0%%%%%%-1%%0%%0%%0%%%%1080%%%%0%%0%%1#%s#0# #-1" % (
        h, p, u, font)


def _moba_bookmarks(sessions: Sequence[Mapping], folder: str) -> list:
    L = ["[Bookmarks]", "SubRep=", "ImgNum=42"]
    if folder:
        L += ["", "[Bookmarks_1]", "SubRep=" + folder, "ImgNum=41"]
    for s in sessions:
        L.append("%s=%s" % (s.get("name") or "%s (%s)" % (s["host"], s.get("username", "")), _moba_line(s)))
    return L


def write_mobaxterm_sessions(*, sessions: Sequence[Mapping], folder: str = "", encoding: str = "utf-8",
                             path=None) -> Artifact:
    """写 MobaXterm 会话导出文件 .mxtsessions（[Bookmarks] 格式，CRLF）。

    sessions  [{"name": 会话名, "type": "ssh"/"rdp"/"telnet", "host", "port", "username"}]
    folder    非空时放进 [Bookmarks_1] 子目录
    encoding  MobaXterm 按系统 ANSI 代码页读写；中文 Windows 可传 "gbk"
    说明      会话串按公开样例的字段顺序拼装（#图标#类型%主机%端口%用户%…#字体参数#0# #-1），口令不在此文件中
    返回      Artifact(ext="mxtsessions")
    """
    L = ["; " + TEST_MARKER_LINE] + _moba_bookmarks(sessions, folder)
    texts = [folder] + [x for s in sessions for x in (s.get("name"), s["host"], s.get("username"), str(s.get("port", "")))]
    return _finish("\r\n".join(L) + "\r\n", texts=texts, ext="mxtsessions", encoding=encoding, crlf=True,
                   path=path)


def write_mobaxterm_ini(*, sessions: Sequence[Mapping], master_password: str, folder: str = "",
                        encoding: str = "utf-8", path=None) -> Artifact:
    """写 MobaXterm.ini（便携版配置）：[Misc] + [Bookmarks] + [Passwords]。

    sessions         同 write_mobaxterm_sessions，另加 "password"
    master_password  MobaXterm 主密码（虚构）；[Passwords] 中 "ssh22:user@host=<base64>" 用 mobaxterm_encrypt
                     （AES-256-CFB8，key=SHA512(主密码)[:32]，按 HyperSine 公开分析实现，未在真机核对）
    返回             Artifact(ext="ini")；meta["master_password"] 为主密码
    """
    L = ["; " + TEST_MARKER_LINE, "[Misc]", "PasswordsInRegistry=0", "SessionP=0", ""]
    L += _moba_bookmarks(sessions, folder)
    L += ["", "[Passwords]"]
    creds = []
    texts = [folder, master_password]
    for s in sessions:
        texts += [s.get("name"), s["host"], s.get("username"), str(s.get("port", ""))]
        if s.get("password") is None:
            continue
        t = s.get("type", "ssh").lower()
        port = s.get("port", {"ssh": 22, "rdp": 3389, "telnet": 23}.get(t, 22))
        key = "%s%d:%s@%s" % (t, port, s.get("username", ""), s["host"])
        enc = mobaxterm_encrypt(s["password"], master_password)
        L.append("%s=%s" % (key, enc))
        texts.append(key)
        creds.append(_cred("[Passwords] " + key, s.get("username"), s["password"], enc,
                           "MobaXterm 主密码模式 AES-256-CFB8（按公开分析实现）", True))
    return _finish("\r\n".join(L) + "\r\n", texts=texts, ext="ini", encoding=encoding, crlf=True, path=path,
                   creds=creds, meta={"master_password": master_password})


def write_finalshell_conn(*, name: str, host: str, username: str, password: Optional[str] = None, port: int = 22,
                          description: Optional[str] = None, conn_id: Optional[str] = None,
                          dt: Optional[_dt.datetime] = None, rng: Optional[random.Random] = None,
                          path=None) -> Artifact:
    """写 FinalShell 连接配置（conn/<id>_connect_config.json）。

    name/host/port/username  连接参数
    password    明文；写入 "password" 字段的是格式正确的虚构密文（finalshell_password_fake，real=False）
    description 写入 "description"（测试标记总会写入）
    conn_id     连接 id（默认由 rng 生成 32 位小写十六进制）；建议文件名 f"{conn_id}_connect_config.json"
    dt          创建时间（毫秒时间戳字段）
    返回        Artifact(ext="json")；meta["conn_id"]、meta["suggested_name"]
    """
    r = _rng(rng, "finalshell", name, host)
    cid = conn_id or "%032x" % r.getrandbits(128)
    d = as_dt(dt)
    if d.tzinfo is None:
        d = d.replace(tzinfo=DEFAULT_TZ)
    ms = int(d.timestamp() * 1000)
    creds = []
    enc = ""
    if password is not None:
        enc = finalshell_password_fake(r, password)
        creds.append(_cred("password", username, password, enc, "FinalShell DES（格式正确的虚构密文）", False))
    obj = {"forwarding_auto_reconnect": False, "custom_size": False, "delete_time": 0, "secret_key_id": "",
           "user_name": username, "conection_type": 100, "from_proxy": False, "host": host, "port": port,
           "name": name, "password": enc, "save_password": password is not None, "authentication_type": 1,
           "id": cid, "create_time": ms, "last_connect_time": ms, "terminal_encoding": "UTF-8",
           "description": TEST_MARKER_LINE + ((" " + description) if description else "")}
    s = json.dumps(obj, ensure_ascii=False, separators=(",", ":")) + "\n"
    return _finish(s, texts=[name, host, username, str(port), description, cid], ext="json", path=path,
                   creds=creds, meta={"conn_id": cid, "suggested_name": "%s_connect_config.json" % cid})


_NCX_TYPES = {"mysql": ("MYSQL", 3306), "mariadb": ("MARIADB", 3306), "postgresql": ("POSTGRESQL", 5432),
              "oracle": ("ORACLE", 1521), "sqlserver": ("SQLSERVER", 1433), "sqlite": ("SQLITE", 0),
              "mongodb": ("MONGODB", 27017)}


_NCX_DIRS = {"MYSQL": "MySQL", "MARIADB": "MariaDB", "POSTGRESQL": "PostgreSQL", "ORACLE": "Oracle",
             "SQLSERVER": "SQL Server", "SQLITE": "SQLite", "MONGODB": "MongoDB"}


def write_navicat_ncx(*, connections: Sequence[Mapping], path=None, win_user: str = WIN_USER_DEFAULT) -> Artifact:
    """写 Navicat 连接导出文件 .ncx（XML，<Connections Ver="1.1">）。

    connections  [{"name": 连接名, "type": "mysql"/"mariadb"/"postgresql"/"oracle"/"sqlserver"/"sqlite"/"mongodb",
                   "host", "port"（默认按类型）, "username", "password", "database"（初始库 / Oracle 服务名）,
                   "ssh": {"host", "port", "username", "password"}（可选 SSH 隧道）}]
    win_user     SettingsSavePath（C:\\Users\\<win_user>\\Documents\\Navicat\\…）里的 Windows 用户名，默认 WIN_USER_DEFAULT
                 （"lcbnk"，保持旧输出不变）；不是澜川银行的行业应传入本单位画像里的人员账号
    说明         Password / SSH_Password 用 Navicat 12+ 算法真实加密（AES-128-CBC，key "libcckeylibcckey"，
                 iv "libcciv libcciv "，PKCS#7，大写十六进制；navicat_decrypt 可解回）
    返回         Artifact(ext="ncx")
    """
    creds = []
    texts: list = []
    rows = []
    for c in connections:
        ctype, dport = _NCX_TYPES.get(c.get("type", "mysql").lower(), (c.get("type", "MYSQL").upper(), 0))
        pw = c.get("password")
        enc = navicat_encrypt(pw) if pw else ""
        ssh = c.get("ssh") or {}
        ssh_enc = navicat_encrypt(ssh["password"]) if ssh.get("password") else ""
        attrs = [("ConnectionName", c["name"]), ("ProjectUUID", ""), ("ConnType", ctype),
                 ("OraConnType", "BASIC" if ctype == "ORACLE" else ""), ("ServiceProvider", "Default"),
                 ("Host", c.get("host", "")), ("Port", str(c.get("port", dport))),
                 ("Database", c.get("database", "") if ctype != "ORACLE" else ""),
                 ("OraServiceNameType", "ServiceName" if ctype == "ORACLE" else ""),
                 ("TNS", ""), ("MSSQLAuthenMode", "SQLServer" if ctype == "SQLSERVER" else ""),
                 ("MSSQLAuthenWindowsDomain", ""), ("DatabaseFileName", c.get("file", "")),
                 ("UserName", c.get("username", "")), ("Password", enc), ("SavePassword", "true" if pw else "false"),
                 ("SettingsSavePath", "C:\\Users\\%s\\Documents\\Navicat\\%s\\Servers\\%s" % (
                     win_user, _NCX_DIRS.get(ctype, ctype.title()), c["name"])),
                 ("SessionLimit", "0"), ("Encoding", "65001"), ("Keepalive", "false"), ("KeepaliveInterval", "240"),
                 ("MySQLCharacterSet", "true"), ("Compression", "false"), ("AutoConnect", "false"),
                 ("OraRole", ""), ("OraOSAuthentication", "false"), ("SQLiteEncrypt", "false"),
                 ("SQLiteEncryptPassword", ""), ("UseSSL", "false"),
                 ("SSH", "true" if ssh else "false"), ("SSH_Host", ssh.get("host", "")),
                 ("SSH_Port", str(ssh.get("port", 22))), ("SSH_UserName", ssh.get("username", "")),
                 ("SSH_AuthenMethod", "PASSWORD"), ("SSH_Password", ssh_enc),
                 ("SSH_SavePassword", "true" if ssh_enc else "false"), ("SSH_PrivateKey", ""),
                 ("SSH_Passphrase", ""), ("SSH_SavePassphrase", "false"), ("SSH_Compress", "false"),
                 ("HTTP", "false"), ("HTTP_URL", ""), ("HTTP_PA", ""), ("HTTP_PA_UserName", ""),
                 ("HTTP_PA_Password", ""), ("HTTP_PA_SavePassword", "false"), ("HTTP_EQ", "false"),
                 ("HTTP_CA", "false"), ("HTTP_CA_ClientKey", ""), ("HTTP_CA_ClientCert", ""),
                 ("HTTP_CA_PEMPassPhrase", ""), ("HTTP_Proxy", "false"), ("HTTP_Proxy_Host", ""),
                 ("HTTP_Proxy_Port", "0"), ("HTTP_Proxy_UserName", ""), ("HTTP_Proxy_Password", ""),
                 ("HTTP_Proxy_SavePassword", "false")]
        if ctype == "ORACLE":
            attrs.insert(8, ("ServiceName", c.get("database", "")))
        rows.append("  <Connection " + " ".join('%s="%s"' % (k, xml_attr(v)) for k, v in attrs) + "/>")
        texts += [c["name"], c.get("host"), c.get("username"), c.get("database"), str(c.get("port", dport)),
                  ssh.get("host"), ssh.get("username")]
        if pw:
            creds.append(_cred("Connection[%s]/@Password" % c["name"], c.get("username"), pw, enc,
                               "Navicat 12+ AES-128-CBC", True))
        if ssh_enc:
            creds.append(_cred("Connection[%s]/@SSH_Password" % c["name"], ssh.get("username"), ssh["password"],
                               ssh_enc, "Navicat 12+ AES-128-CBC", True))
    text = '<?xml version="1.0" encoding="UTF-8"?>\r\n<!-- %s -->\r\n<Connections Ver="1.1">\r\n%s\r\n</Connections>\r\n' % (
        TEST_MARKER_LINE, "\r\n".join(rows))
    return _finish(text, texts=texts, ext="ncx", crlf=True, path=path, creds=creds)


# ---------------------------------------------------------------------------
# 必须放在文件末尾：导入 textfmt 的核心函数（见 textfmt.py 末尾的说明）
# ---------------------------------------------------------------------------
from .textfmt import make_artifact, yaml_dump, _uniq  # noqa: E402
