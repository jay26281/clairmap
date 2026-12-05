"""OpenSSH 密钥（openssh-key-v1 私钥、.pub 公钥）、known_hosts、authorized_keys、PuTTY ppk 的纯 Python 生成。

公共入口在 fmtkit.crypto（本模块的公共函数都从那里再导出）。

- openssh-key-v1：magic "openssh-key-v1\\0"，ciphername / kdfname / kdfoptions / 公钥 / 私钥段；
  私钥段 = checkint×2 + 密钥 + 注释 + 1,2,3… 填充；加密时 kdf=bcrypt（bcrypt_pbkdf，盐 16 字节，默认 16 轮）、
  cipher=aes256-ctr（密钥 32 字节 + IV 16 字节由 bcrypt_pbkdf 一次派生）。
- 支持密钥类型：ssh-ed25519、ssh-rsa、ecdsa-sha2-nistp256。
- known_hosts：明文与哈希（|1|base64(salt)|base64(HMAC-SHA1(salt, host))）；非 22 端口写成 [host]:port。
- authorized_keys：可带选项（from="198.51.100.0/24",no-port-forwarding 等）。
- PuTTY ppk：v3（默认；未加密 MAC 用空密钥 HMAC-SHA256；加密用 Argon2id + AES-256-CBC）与 v2（HMAC-SHA1）。

测试标记：
- .pub / known_hosts / authorized_keys：首行 "# TEST SAMPLE - FICTIONAL DATA ..."（这些文件都把 # 开头的行当注释）；
- OpenSSH 私钥：OpenSSH 要求文件以 "-----BEGIN OPENSSH PRIVATE KEY-----" 开头，
  所以标记行放在 END 行之后（OpenSSH 解析时忽略 END 之后的内容）；
- ppk：PuTTY 文件头部顺序固定，标记放进 Comment 字段（"user@host TEST SAMPLE - FICTIONAL DATA"，受 MAC 保护）。
"""
from __future__ import annotations

import base64
import hashlib
import hmac
import random
from typing import Iterable, List, Optional, Sequence, Union

from . import aes as _aes
from . import keycache
from .argon2 import argon2 as _argon2
from .blowfish import bcrypt_pbkdf as _bcrypt_pbkdf
from .common import Artifact, save as _save
from .conventions import TEST_MARKER
from .pubkey import ECKey, Ed25519Key, RSAKey, default_rng, randbytes
from .pki import MARKER_COMMENT, _as_key

__all__ = [
    "ssh_string", "ssh_mpint", "ssh_public_blob", "ssh_key_type", "ssh_fingerprint",
    "openssh_private_key", "openssh_public_key", "known_hosts", "known_hosts_hash", "authorized_keys",
    "putty_ppk", "bcrypt_kdf", "ppk_argon2",
]

KeyLike = Union[RSAKey, ECKey, Ed25519Key, Artifact]


def ssh_string(b: Union[bytes, str]) -> bytes:
    """SSH wire 格式 string（uint32 长度 + 内容）。"""
    if isinstance(b, str):
        b = b.encode("utf-8")
    return len(b).to_bytes(4, "big") + bytes(b)


def ssh_mpint(n: int) -> bytes:
    """SSH wire 格式 mpint（二进制补码大端，最高位为 1 时前补 0；0 编码为空串）。"""
    if n == 0:
        return ssh_string(b"")
    if n < 0:
        raise ValueError("negative mpint not supported")
    return ssh_string(n.to_bytes(n.bit_length() // 8 + 1, "big"))


def ssh_key_type(key: KeyLike) -> str:
    """密钥的 SSH 类型名：ssh-ed25519 / ssh-rsa / ecdsa-sha2-nistp256。"""
    k = _as_key(key)
    if isinstance(k, Ed25519Key):
        return "ssh-ed25519"
    if isinstance(k, RSAKey):
        return "ssh-rsa"
    if isinstance(k, ECKey) and k.curve.name == "P-256":
        return "ecdsa-sha2-nistp256"
    raise ValueError("unsupported key for SSH")


def ssh_public_blob(key: KeyLike) -> bytes:
    """SSH 公钥 blob（.pub 第二列 base64 的内容）。"""
    k = _as_key(key)
    t = ssh_key_type(k)
    if t == "ssh-ed25519":
        return ssh_string(t) + ssh_string(k.pub)
    if t == "ssh-rsa":
        return ssh_string(t) + ssh_mpint(k.e) + ssh_mpint(k.n)
    return ssh_string(t) + ssh_string("nistp256") + ssh_string(k.public_point())


def ssh_fingerprint(key: KeyLike, hash: str = "sha256") -> str:
    """ssh-keygen -l 风格指纹："SHA256:<base64 无填充>" 或 "MD5:aa:bb:..."。"""
    blob = ssh_public_blob(key)
    if hash == "md5":
        h = hashlib.md5(blob).hexdigest()
        return "MD5:" + ":".join(h[i:i + 2] for i in range(0, 32, 2))
    return "SHA256:" + base64.b64encode(hashlib.sha256(blob).digest()).decode("ascii").rstrip("=")


def _private_fields(k) -> bytes:
    t = ssh_key_type(k)
    if t == "ssh-ed25519":
        return ssh_string(t) + ssh_string(k.pub) + ssh_string(k.seed + k.pub)
    if t == "ssh-rsa":
        return (ssh_string(t) + ssh_mpint(k.n) + ssh_mpint(k.e) + ssh_mpint(k.d) + ssh_mpint(k.qi)
                + ssh_mpint(k.p) + ssh_mpint(k.q))
    return ssh_string(t) + ssh_string("nistp256") + ssh_string(k.public_point()) + ssh_mpint(k.d)


def bcrypt_kdf(password: str, salt: bytes, keylen: int, rounds: int, cache: Optional[bool] = None) -> bytes:
    """bcrypt_pbkdf（带 fmtkit.keycache 缓存；cache=None 跟随全局设置）。"""
    pw = password.encode("utf-8")
    return keycache.cached("bcrypt_pbkdf", {"pw": pw, "salt": salt, "keylen": keylen, "rounds": rounds},
                           lambda: _bcrypt_pbkdf(pw, salt, keylen, rounds), enabled=cache,
                           validate=lambda b: len(b) == keylen)


def _marker(marker: str, marker_text: Optional[str]) -> List[str]:
    if marker == "none":
        return []
    if marker != "comment":
        raise ValueError("marker must be 'comment' or 'none'")
    return [marker_text if marker_text is not None else MARKER_COMMENT]


def openssh_private_key(key: KeyLike, *, comment: str = "user@host.example.com", password: Optional[str] = None,
                        rounds: int = 16, salt: Optional[bytes] = None, checkint: Optional[int] = None,
                        rng: Optional[random.Random] = None, marker: str = "comment",
                        marker_text: Optional[str] = None, cache: Optional[bool] = None, path=None) -> Artifact:
    """OpenSSH 新格式私钥（"BEGIN OPENSSH PRIVATE KEY"，ssh-keygen 7.8+ 默认格式）。

    key        Ed25519Key / RSAKey / ECKey(P-256)，或其 Artifact
    comment    密钥注释（形如 user@host）
    password   口令；None 为不加密（cipher=none, kdf=none）；给出时 kdf=bcrypt、cipher=aes256-ctr
    rounds     bcrypt_pbkdf 轮数（ssh-keygen 默认 16；纯 Python 约 0.4 秒/轮·块，16 轮约 13 秒，结果会缓存）
    salt       bcrypt 盐（默认从 rng 取 16 字节）
    checkint   两个相同的 32 位校验整数（默认从 rng 取）
    marker     "comment"（默认：在 END 行之后追加 "# TEST SAMPLE - FICTIONAL DATA ..." 行）或 "none"
    cache      bcrypt_pbkdf 结果缓存（None 跟随 FMTKIT_CACHE 设置）
    返回 Artifact：texts=[BEGIN 行, 标记行, 全文]，meta={key, kind, comment, password, rounds, fingerprint,
    public_artifact（.pub 的 Artifact）, public_line, cipher, kdf}
    """
    k = _as_key(key)
    rng = rng or default_rng("openssh_private_key")
    if checkint is None:
        checkint = rng.getrandbits(32)
    pub = ssh_public_blob(k)
    priv = checkint.to_bytes(4, "big") * 2 + _private_fields(k) + ssh_string(comment)
    if password is None:
        cipher, kdf, kdfopts, bs = "none", "none", b"", 8
    else:
        cipher, kdf, bs = "aes256-ctr", "bcrypt", 16
        if salt is None:
            salt = randbytes(rng, 16)
        kdfopts = ssh_string(salt) + rounds.to_bytes(4, "big")
    i = 1
    while len(priv) % bs:
        priv += bytes([i & 0xFF])
        i += 1
    if password is not None:
        kiv = bcrypt_kdf(password, salt, 48, rounds, cache)
        priv = _aes.ctr_crypt(kiv[:32], kiv[32:48], priv)
    blob = (b"openssh-key-v1\x00" + ssh_string(cipher) + ssh_string(kdf) + ssh_string(kdfopts)
            + (1).to_bytes(4, "big") + ssh_string(pub) + ssh_string(priv))
    b64 = base64.b64encode(blob).decode("ascii")
    lines = ["-----BEGIN OPENSSH PRIVATE KEY-----"] + [b64[j:j + 70] for j in range(0, len(b64), 70)]
    lines.append("-----END OPENSSH PRIVATE KEY-----")
    mlines = _marker(marker, marker_text)
    text = "\n".join(lines + mlines) + "\n"
    pubart = openssh_public_key(k, comment=comment, marker=marker, marker_text=marker_text)
    meta = {"key": k, "kind": k.kind, "type": ssh_key_type(k), "comment": comment, "password": password,
            "rounds": rounds if password is not None else None, "cipher": cipher, "kdf": kdf,
            "salt": salt if password is not None else None, "checkint": checkint,
            "fingerprint": ssh_fingerprint(k), "fingerprint_md5": ssh_fingerprint(k, "md5"),
            "public_artifact": pubart, "public_line": pubart.meta["line"]}
    a = Artifact(data=text.encode("ascii" if not mlines else "utf-8"),
                 texts=[lines[0]] + mlines + [lines[-1], text], ext="", meta=meta)
    _save(a, path)
    return a


def _pub_line(k, comment: Optional[str]) -> str:
    s = ssh_key_type(k) + " " + base64.b64encode(ssh_public_blob(k)).decode("ascii")
    return s + (" " + comment if comment else "")


def openssh_public_key(key: KeyLike, *, comment: Optional[str] = "user@host.example.com", marker: str = "comment",
                       marker_text: Optional[str] = None, path=None) -> Artifact:
    """OpenSSH 公钥（.pub，一行 "<type> <base64> <comment>"；marker="comment" 时首行为 # 注释）。"""
    k = _as_key(key)
    line = _pub_line(k, comment)
    mlines = _marker(marker, marker_text)
    text = "\n".join(mlines + [line]) + "\n"
    meta = {"key": k, "type": ssh_key_type(k), "comment": comment, "line": line,
            "fingerprint": ssh_fingerprint(k), "blob": ssh_public_blob(k)}
    a = Artifact(data=text.encode("utf-8"), texts=mlines + [line] + ([comment] if comment else []),
                 ext="pub", meta=meta)
    _save(a, path)
    return a


def known_hosts_hash(host: str, salt: bytes) -> str:
    """OpenSSH 哈希主机名：|1|base64(salt)|base64(HMAC-SHA1(key=salt, msg=host))。"""
    mac = hmac.new(salt, host.encode("utf-8"), hashlib.sha1).digest()
    return "|1|%s|%s" % (base64.b64encode(salt).decode("ascii"), base64.b64encode(mac).decode("ascii"))


def _host_token(h: str, port: Optional[int]) -> str:
    if port and port != 22 and not h.startswith("["):
        return "[%s]:%d" % (h, port)
    return h


def known_hosts(entries: Sequence, *, hashed: bool = False, rng: Optional[random.Random] = None,
                marker: str = "comment", marker_text: Optional[str] = None, path=None) -> Artifact:
    """known_hosts 文件。

    entries  列表，每项为 (hosts, key) 元组或 dict：
             {"hosts": "srv1.example.com" 或 ["srv1.example.com", "198.51.100.10"], "key": 密钥 / 公钥 Artifact,
              "port": 2222（可选，写成 [host]:2222）, "marker": "@cert-authority" / "@revoked"（可选）,
              "comment": "..."（可选，行尾注释）, "hashed": True / False（可选，只对这一条覆盖全局 hashed，
              用来写"已哈希的旧条目 + 后来手工追加的明文 IP"这种混合文件）}
    hashed   True：每个主机名单独一行，写成 |1|salt|hash（salt 20 字节，从 rng 取；与 ssh-keygen -H 一致）
    返回 Artifact：texts=[标记行, 每一行, 明文主机名（只有未哈希的条目才出现在文件中）...]；
    meta={lines, hosts（[(主机标记, 明文主机, salt)]）, hashed（全部一致时为 bool，混合时为 "mixed"）}
    """
    rng = rng or default_rng("known_hosts")
    lines: List[str] = []
    hosts_meta = []
    texts = []
    modes = set()
    for e in entries:
        if isinstance(e, dict):
            hs, key = e["hosts"], e["key"]
            port, mk, cm = e.get("port"), e.get("marker"), e.get("comment")
            h_this = bool(e.get("hashed", hashed))
        else:
            hs, key = e[0], e[1]
            port = mk = cm = None
            h_this = hashed
        modes.add(h_this)
        if isinstance(hs, str):
            hs = [hs]
        k = _as_key(key)
        keypart = _pub_line(k, None)
        toks = [_host_token(h, port) for h in hs]
        groups = [[t] for t in toks] if h_this else [toks]
        for g in groups:
            if h_this:
                salt = randbytes(rng, 20)
                field = known_hosts_hash(g[0], salt)
                hosts_meta.append((field, g[0], salt))
            else:
                field = ",".join(g)
                hosts_meta += [(t, t, None) for t in g]
                texts += g
            line = ((mk + " ") if mk else "") + field + " " + keypart + ((" " + cm) if cm else "")
            lines.append(line)
            if cm:
                texts.append(cm)
    mlines = _marker(marker, marker_text)
    text = "\n".join(mlines + lines) + "\n"
    a = Artifact(data=text.encode("utf-8"), texts=mlines + lines + texts, ext="",
                 meta={"lines": lines, "hosts": hosts_meta,
                       "hashed": "mixed" if len(modes) > 1 else (modes.pop() if modes else hashed)})
    _save(a, path)
    return a


def authorized_keys(entries: Sequence, *, marker: str = "comment", marker_text: Optional[str] = None,
                    path=None) -> Artifact:
    """authorized_keys 文件。

    entries  列表，每项为 dict {"key": 密钥/Artifact, "comment": "user@host", "options": 'from="..",no-pty'
             或 ['from="198.51.100.0/24"', "no-port-forwarding"]}，或 (key, comment[, options]) 元组
    返回 Artifact：texts=[标记行, 每一行, 注释, 选项...]；meta={lines}
    """
    lines, texts = [], []
    for e in entries:
        if isinstance(e, dict):
            key, cm, opts = e["key"], e.get("comment"), e.get("options")
        else:
            key, cm = e[0], (e[1] if len(e) > 1 else None)
            opts = e[2] if len(e) > 2 else None
        if cm is None and isinstance(key, Artifact):
            cm = key.meta.get("comment")
        k = _as_key(key)
        if opts and not isinstance(opts, str):
            opts = ",".join(opts)
        line = ((opts + " ") if opts else "") + _pub_line(k, cm)
        lines.append(line)
        if cm:
            texts.append(cm)
        if opts:
            texts.append(opts)
    mlines = _marker(marker, marker_text)
    text = "\n".join(mlines + lines) + "\n"
    a = Artifact(data=text.encode("utf-8"), texts=mlines + lines + texts, ext="", meta={"lines": lines})
    _save(a, path)
    return a


# ---------------------------------------------------------------------------
# PuTTY ppk
# ---------------------------------------------------------------------------

def _ppk_private_blob(k) -> bytes:
    t = ssh_key_type(k)
    if t == "ssh-ed25519":
        return ssh_string(k.seed)
    if t == "ssh-rsa":
        return ssh_mpint(k.d) + ssh_mpint(k.p) + ssh_mpint(k.q) + ssh_mpint(k.qi)
    return ssh_mpint(k.d)


def ppk_argon2(password: str, salt: bytes, memory: int, passes: int, parallelism: int, flavour: str = "Argon2id",
               cache: Optional[bool] = None) -> bytes:
    """PuTTY ppk v3 的 Argon2 派生（输出 80 字节：AES 密钥 32 + IV 16 + MAC 密钥 32），带缓存。"""
    variant = {"Argon2id": "id", "Argon2i": "i", "Argon2d": "d"}[flavour]
    pw = password.encode("utf-8")
    return keycache.cached(
        "argon2", {"v": variant, "pw": pw, "salt": salt, "m": memory, "t": passes, "p": parallelism, "len": 80},
        lambda: _argon2(variant, pw, salt, time_cost=passes, memory_kib=memory, parallelism=parallelism,
                        tag_len=80), enabled=cache, validate=lambda b: len(b) == 80)


def _wrap64(b: bytes) -> List[str]:
    s = base64.b64encode(b).decode("ascii")
    return [s[i:i + 64] for i in range(0, len(s), 64)]


def putty_ppk(key: KeyLike, *, comment: Optional[str] = None, password: Optional[str] = None, version: int = 3,
              argon2_flavour: str = "Argon2id", argon2_memory: int = 8192, argon2_passes: int = 3,
              argon2_parallelism: int = 1, salt: Optional[bytes] = None, rng: Optional[random.Random] = None,
              marker: str = "comment", cache: Optional[bool] = None, path=None) -> Artifact:
    """PuTTY 私钥文件（.ppk）。

    key           Ed25519Key / RSAKey / ECKey(P-256)，或 openssh_private_key() 的 Artifact（沿用其注释）
    comment       注释；默认取 OpenSSH Artifact 的注释，否则 "user@host.example.com"
    password      口令；None 为 "Encryption: none"
    version       3（默认，PuTTY 0.75+）或 2（旧格式：HMAC-SHA1，口令用 SHA-1 派生）
    argon2_*      v3 加密时的 Argon2 参数（写入文件头 Argon2-Memory / Passes / Parallelism）；
                  纯 Python 约 0.3 秒 / 1024 KiB·轮，默认 8192 KiB × 3 轮约 7 秒（结果缓存）
    salt          Argon2 盐（默认从 rng 取 16 字节）
    marker        "comment"（默认：Comment 字段追加 " TEST SAMPLE - FICTIONAL DATA"）或 "none"
    规则：v3 未加密时 MAC 密钥为空串（HMAC-SHA256(key=b"")），私钥 blob 不填充；
         加密时 blob 按 16 字节对齐，填充为未填充 blob 的 SHA-1 前若干字节（与 PuTTY 相同），
         MAC 覆盖 string(算法) string(加密类型) string(注释) string(公钥 blob) string(填充后的私钥 blob 明文)。
    返回 Artifact：texts=[首行, Comment 行, 注释, 全文]；meta={key, comment, password, version, mac, argon2 参数}
    """
    k = _as_key(key)
    rng = rng or default_rng("putty_ppk")
    if comment is None:
        comment = key.meta.get("comment") if isinstance(key, Artifact) and key.meta.get("comment") else \
            "user@host.example.com"
    if marker == "comment" and TEST_MARKER not in comment:
        comment = comment + " " + TEST_MARKER
    elif marker not in ("comment", "none"):
        raise ValueError("marker must be 'comment' or 'none'")
    alg = ssh_key_type(k)
    pub = ssh_public_blob(k)
    priv = _ppk_private_blob(k)
    enc = "aes256-cbc" if password is not None else "none"
    if password is not None:
        padded_len = (len(priv) + 15) // 16 * 16
        priv_padded = priv + hashlib.sha1(priv).digest()[:padded_len - len(priv)]
    else:
        priv_padded = priv
    macdata = ssh_string(alg) + ssh_string(enc) + ssh_string(comment) + ssh_string(pub) + ssh_string(priv_padded)
    kdf_lines: List[str] = []
    if version == 3:
        if password is not None:
            if salt is None:
                salt = randbytes(rng, 16)
            km = ppk_argon2(password, salt, argon2_memory, argon2_passes, argon2_parallelism, argon2_flavour, cache)
            ckey, iv, mkey = km[:32], km[32:48], km[48:80]
            kdf_lines = ["Key-Derivation: " + argon2_flavour, "Argon2-Memory: %d" % argon2_memory,
                         "Argon2-Passes: %d" % argon2_passes, "Argon2-Parallelism: %d" % argon2_parallelism,
                         "Argon2-Salt: " + salt.hex()]
        else:
            ckey = iv = None
            mkey = b""
        mac = hmac.new(mkey, macdata, hashlib.sha256).hexdigest()
    elif version == 2:
        pw = (password or "").encode("utf-8")
        mkey = hashlib.sha1(b"putty-private-key-file-mac-key" + pw).digest()
        mac = hmac.new(mkey, macdata, hashlib.sha1).hexdigest()
        if password is not None:
            ckey = (hashlib.sha1(b"\x00\x00\x00\x00" + pw).digest() + hashlib.sha1(b"\x00\x00\x00\x01" + pw).digest())[:32]
            iv = b"\x00" * 16
        else:
            ckey = iv = None
    else:
        raise ValueError("version must be 2 or 3")
    priv_out = _aes.cbc_encrypt(ckey, iv, priv_padded, pad=False) if password is not None else priv_padded
    pl, vl = _wrap64(pub), _wrap64(priv_out)
    lines = ["PuTTY-User-Key-File-%d: %s" % (version, alg), "Encryption: " + enc, "Comment: " + comment,
             "Public-Lines: %d" % len(pl)] + pl + kdf_lines + ["Private-Lines: %d" % len(vl)] + vl + \
            ["Private-MAC: " + mac]
    text = "\n".join(lines) + "\n"
    meta = {"key": k, "type": alg, "comment": comment, "password": password, "version": version, "mac": mac,
            "encryption": enc}
    if version == 3 and password is not None:
        meta.update({"argon2_flavour": argon2_flavour, "argon2_memory": argon2_memory,
                     "argon2_passes": argon2_passes, "argon2_parallelism": argon2_parallelism, "salt": salt})
    a = Artifact(data=text.encode("utf-8"), texts=[lines[0], lines[2], comment, text], ext="ppk", meta=meta)
    _save(a, path)
    return a
