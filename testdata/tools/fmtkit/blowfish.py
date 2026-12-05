"""纯 Python Blowfish 与 OpenBSD bcrypt_pbkdf（OpenSSH 私钥口令加密用的 KDF）。

    from fmtkit.blowfish import Blowfish, bcrypt_pbkdf
    Blowfish(b"key").encrypt_block(b"8bytes!!")
    key_iv = bcrypt_pbkdf(b"passphrase", salt16, 48, rounds=16)

实现严格按 OpenBSD lib/libc/crypt/bcrypt_pbkdf.c 与 blowfish.c：
- 初始 P 数组与 S 盒是 π 的十六进制小数位（首次使用时用 Machin 公式计算，不硬编码常量表，
  用 Schneier 的标准测试向量校验）；
- bcrypt_hash：Blowfish_expandstate(salt, pass) 后 64 次 expand0state(salt)、expand0state(pass)，
  再把 "OxychromaticBlowfishSwatDynamite" 做 64 次 ECB 加密，输出按 32 位字小端拷出；
- bcrypt_pbkdf：口令与盐先做 SHA-512，按 OpenBSD 的“非线性”字节重排输出。

速度：每次 bcrypt_hash 约 0.2~0.4 秒（纯 Python），rounds=16、输出 48 字节时约 32 次 bcrypt_hash。
调用方（fmtkit.sshkeys）会把结果缓存到 fmtkit.keycache。
"""
from __future__ import annotations

import hashlib
from typing import List, Optional, Tuple

__all__ = ["Blowfish", "bcrypt_hash", "bcrypt_pbkdf", "pi_hex_digits"]

_M = 0xFFFFFFFF
_INIT: Optional[Tuple[List[int], List[List[int]]]] = None


def pi_hex_digits(n: int) -> str:
    """返回 π 小数部分的前 n 个十六进制数字（Machin 公式，纯整数运算）。"""
    guard = 64
    bits = 4 * n + guard
    one = 1 << bits

    def atan_inv(x: int) -> int:
        x2 = x * x
        term = one // x
        total = term
        k = 1
        sign = -1
        while term:
            term //= x2
            total += sign * (term // (2 * k + 1))
            sign = -sign
            k += 1
        return total

    pi = 16 * atan_inv(5) - 4 * atan_inv(239)
    frac = (pi - 3 * one) >> guard
    return "%0*x" % (n, frac)


def _init_state():
    global _INIT
    if _INIT is None:
        hx = pi_hex_digits(8 * (18 + 1024))
        words = [int(hx[8 * i:8 * i + 8], 16) for i in range(18 + 1024)]
        P = words[:18]
        S = [words[18 + 256 * k:18 + 256 * (k + 1)] for k in range(4)]
        # 健全性：Schneier 公布的首尾常量
        assert P[0] == 0x243F6A88 and P[17] == 0x8979FB1B and S[0][0] == 0xD1310BA6
        _INIT = (P, S)
    P, S = _INIT
    return list(P), [list(s) for s in S]


def _stream_words(data: bytes, count: int, start: int = 0) -> Tuple[List[int], int]:
    """OpenBSD Blowfish_stream2word：循环读取 data，每 4 字节组成大端 32 位字。"""
    out = []
    j = start
    n = len(data)
    for _ in range(count):
        w = 0
        for _k in range(4):
            if j >= n:
                j = 0
            w = (w << 8) | data[j]
            j += 1
        out.append(w)
    return out, j


def _make_enc(P: List[int], S: List[List[int]]):
    S0, S1, S2, S3 = S

    def enc(l: int, r: int):
        p = P
        l ^= p[0]
        r ^= ((((S0[l >> 24] + S1[(l >> 16) & 255]) ^ S2[(l >> 8) & 255]) + S3[l & 255]) & _M) ^ p[1]
        l ^= ((((S0[r >> 24] + S1[(r >> 16) & 255]) ^ S2[(r >> 8) & 255]) + S3[r & 255]) & _M) ^ p[2]
        r ^= ((((S0[l >> 24] + S1[(l >> 16) & 255]) ^ S2[(l >> 8) & 255]) + S3[l & 255]) & _M) ^ p[3]
        l ^= ((((S0[r >> 24] + S1[(r >> 16) & 255]) ^ S2[(r >> 8) & 255]) + S3[r & 255]) & _M) ^ p[4]
        r ^= ((((S0[l >> 24] + S1[(l >> 16) & 255]) ^ S2[(l >> 8) & 255]) + S3[l & 255]) & _M) ^ p[5]
        l ^= ((((S0[r >> 24] + S1[(r >> 16) & 255]) ^ S2[(r >> 8) & 255]) + S3[r & 255]) & _M) ^ p[6]
        r ^= ((((S0[l >> 24] + S1[(l >> 16) & 255]) ^ S2[(l >> 8) & 255]) + S3[l & 255]) & _M) ^ p[7]
        l ^= ((((S0[r >> 24] + S1[(r >> 16) & 255]) ^ S2[(r >> 8) & 255]) + S3[r & 255]) & _M) ^ p[8]
        r ^= ((((S0[l >> 24] + S1[(l >> 16) & 255]) ^ S2[(l >> 8) & 255]) + S3[l & 255]) & _M) ^ p[9]
        l ^= ((((S0[r >> 24] + S1[(r >> 16) & 255]) ^ S2[(r >> 8) & 255]) + S3[r & 255]) & _M) ^ p[10]
        r ^= ((((S0[l >> 24] + S1[(l >> 16) & 255]) ^ S2[(l >> 8) & 255]) + S3[l & 255]) & _M) ^ p[11]
        l ^= ((((S0[r >> 24] + S1[(r >> 16) & 255]) ^ S2[(r >> 8) & 255]) + S3[r & 255]) & _M) ^ p[12]
        r ^= ((((S0[l >> 24] + S1[(l >> 16) & 255]) ^ S2[(l >> 8) & 255]) + S3[l & 255]) & _M) ^ p[13]
        l ^= ((((S0[r >> 24] + S1[(r >> 16) & 255]) ^ S2[(r >> 8) & 255]) + S3[r & 255]) & _M) ^ p[14]
        r ^= ((((S0[l >> 24] + S1[(l >> 16) & 255]) ^ S2[(l >> 8) & 255]) + S3[l & 255]) & _M) ^ p[15]
        l ^= ((((S0[r >> 24] + S1[(r >> 16) & 255]) ^ S2[(r >> 8) & 255]) + S3[r & 255]) & _M) ^ p[16]
        return r ^ p[17], l

    return enc


def _expand0(P: List[int], S: List[List[int]], enc, key_words: List[int]) -> None:
    """Blowfish_expand0state（标准 Blowfish 密钥编排即此函数作用于初始状态）。"""
    for i in range(18):
        P[i] ^= key_words[i]
    l = r = 0
    for i in range(0, 18, 2):
        l, r = enc(l, r)
        P[i] = l
        P[i + 1] = r
    for box in S:
        for k in range(0, 256, 2):
            l, r = enc(l, r)
            box[k] = l
            box[k + 1] = r


def _expandstate(P: List[int], S: List[List[int]], enc, data: bytes, key_words: List[int]) -> None:
    """Blowfish_expandstate(state, data, key)：带“盐”数据流的密钥编排（eksblowfish）。"""
    for i in range(18):
        P[i] ^= key_words[i]
    dw, _ = _stream_words(data, 18 + 1024)
    j = 0
    l = r = 0
    for i in range(0, 18, 2):
        l ^= dw[j]
        r ^= dw[j + 1]
        j += 2
        l, r = enc(l, r)
        P[i] = l
        P[i + 1] = r
    for box in S:
        for k in range(0, 256, 2):
            l ^= dw[j]
            r ^= dw[j + 1]
            j += 2
            l, r = enc(l, r)
            box[k] = l
            box[k + 1] = r


class Blowfish:
    """标准 Blowfish（64 位分组，ECB 单块接口），key 为 1~72 字节。"""

    def __init__(self, key: bytes):
        if not 1 <= len(key) <= 72:
            raise ValueError("Blowfish key must be 1..72 bytes")
        self.P, self.S = _init_state()
        self._enc = _make_enc(self.P, self.S)
        kw, _ = _stream_words(key, 18)
        _expand0(self.P, self.S, self._enc, kw)

    def encrypt_block(self, block: bytes) -> bytes:
        """加密一个 8 字节分组（大端字序）。"""
        l = int.from_bytes(block[:4], "big")
        r = int.from_bytes(block[4:8], "big")
        l, r = self._enc(l, r)
        return l.to_bytes(4, "big") + r.to_bytes(4, "big")

    def decrypt_block(self, block: bytes) -> bytes:
        """解密一个 8 字节分组。"""
        P, (S0, S1, S2, S3) = self.P, self.S
        l = int.from_bytes(block[:4], "big")
        r = int.from_bytes(block[4:8], "big")
        l ^= P[17]
        for i in range(16, 0, -2):
            r ^= ((((S0[l >> 24] + S1[(l >> 16) & 255]) ^ S2[(l >> 8) & 255]) + S3[l & 255]) & _M) ^ P[i]
            l ^= ((((S0[r >> 24] + S1[(r >> 16) & 255]) ^ S2[(r >> 8) & 255]) + S3[r & 255]) & _M) ^ P[i - 1]
        l, r = r ^ P[0], l
        return l.to_bytes(4, "big") + r.to_bytes(4, "big")


_MAGIC = b"OxychromaticBlowfishSwatDynamite"


def bcrypt_hash(sha2pass: bytes, sha2salt: bytes) -> bytes:
    """OpenBSD bcrypt_pbkdf.c 中的 bcrypt_hash（输入均为 64 字节 SHA-512 摘要），返回 32 字节。"""
    P, S = _init_state()
    enc = _make_enc(P, S)
    pass_words, _ = _stream_words(sha2pass, 18)
    salt_words, _ = _stream_words(sha2salt, 18)
    _expandstate(P, S, enc, sha2salt, pass_words)
    for _ in range(64):
        _expand0(P, S, enc, salt_words)
        _expand0(P, S, enc, pass_words)
    cdata, _ = _stream_words(_MAGIC, 8)
    for _ in range(64):
        for i in range(0, 8, 2):
            cdata[i], cdata[i + 1] = enc(cdata[i], cdata[i + 1])
    # 32 位字以小端拷出（OpenBSD 的实现如此）
    return b"".join(w.to_bytes(4, "little") for w in cdata)


def bcrypt_pbkdf(password: bytes, salt: bytes, keylen: int, rounds: int) -> bytes:
    """OpenBSD bcrypt_pbkdf(pass, salt, keylen, rounds)。

    password  口令字节（OpenSSH 直接使用口令的原始字节）
    salt      盐（OpenSSH 用 16 字节）
    keylen    输出长度（aes256-ctr 需要 32 字节密钥 + 16 字节 IV = 48）
    rounds    轮数（ssh-keygen 默认 16）
    返回 keylen 字节。
    """
    if isinstance(password, str):
        password = password.encode("utf-8")
    if rounds < 1 or not password or not salt or keylen <= 0 or keylen > 32 * 32 or len(salt) > 1 << 20:
        raise ValueError("bcrypt_pbkdf: bad parameters")
    hsize = 32
    stride = (keylen + hsize - 1) // hsize
    amt = (keylen + stride - 1) // stride
    sha2pass = hashlib.sha512(password).digest()
    key = bytearray(keylen)
    remaining = keylen
    count = 1
    while remaining > 0:
        sha2salt = hashlib.sha512(salt + count.to_bytes(4, "big")).digest()
        tmp = bcrypt_hash(sha2pass, sha2salt)
        out = bytearray(tmp)
        for _ in range(1, rounds):
            sha2salt = hashlib.sha512(tmp).digest()
            tmp = bcrypt_hash(sha2pass, sha2salt)
            for j in range(hsize):
                out[j] ^= tmp[j]
        a = min(amt, remaining)
        i = 0
        while i < a:
            dest = i * stride + (count - 1)
            if dest >= keylen:
                break
            key[dest] = out[i]
            i += 1
        remaining -= i
        count += 1
    return bytes(key)
