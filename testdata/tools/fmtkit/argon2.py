"""纯 Python Argon2（RFC 9106，版本 0x13；Argon2d / Argon2i / Argon2id），只依赖 hashlib.blake2b。

    from fmtkit.argon2 import argon2
    tag = argon2("id", password, salt, time_cost=1, memory_kib=1024, parallelism=1, tag_len=80)

用于 PuTTY ppk v3 加密私钥的密钥派生（Key-Derivation: Argon2id）。
纯 Python 很慢：每 1 KiB 块约 1~2 毫秒，即 memory_kib=8192、passes=1 约 10~20 秒。
调用方（fmtkit.sshkeys）会把结果缓存到 fmtkit.keycache。用 RFC 9106 §5 的测试向量校验。
"""
from __future__ import annotations

import hashlib
from typing import List

__all__ = ["argon2", "blake2b_long", "TYPES"]

TYPES = {"d": 0, "i": 1, "id": 2}
_M64 = 0xFFFFFFFFFFFFFFFF
_M32 = 0xFFFFFFFF
_SYNC = 4


def _le32(n: int) -> bytes:
    return n.to_bytes(4, "little")


def blake2b_long(data: bytes, outlen: int) -> bytes:
    """RFC 9106 的变长哈希 H'。"""
    if outlen <= 64:
        return hashlib.blake2b(_le32(outlen) + data, digest_size=outlen).digest()
    r = (outlen + 31) // 32 - 2
    v = hashlib.blake2b(_le32(outlen) + data, digest_size=64).digest()
    out = [v[:32]]
    for _ in range(1, r):
        v = hashlib.blake2b(v, digest_size=64).digest()
        out.append(v[:32])
    last = outlen - 32 * r
    out.append(hashlib.blake2b(v, digest_size=last).digest())
    return b"".join(out)


def _round(v: List[int], i0, i1, i2, i3, i4, i5, i6, i7, i8, i9, i10, i11, i12, i13, i14, i15) -> None:
    def G(a, b, c, d):
        va, vb, vc, vd = v[a], v[b], v[c], v[d]
        va = (va + vb + 2 * (va & _M32) * (vb & _M32)) & _M64
        x = vd ^ va
        vd = ((x >> 32) | (x << 32)) & _M64
        vc = (vc + vd + 2 * (vc & _M32) * (vd & _M32)) & _M64
        x = vb ^ vc
        vb = ((x >> 24) | (x << 40)) & _M64
        va = (va + vb + 2 * (va & _M32) * (vb & _M32)) & _M64
        x = vd ^ va
        vd = ((x >> 16) | (x << 48)) & _M64
        vc = (vc + vd + 2 * (vc & _M32) * (vd & _M32)) & _M64
        x = vb ^ vc
        vb = ((x >> 63) | (x << 1)) & _M64
        v[a], v[b], v[c], v[d] = va, vb, vc, vd

    G(i0, i4, i8, i12)
    G(i1, i5, i9, i13)
    G(i2, i6, i10, i14)
    G(i3, i7, i11, i15)
    G(i0, i5, i10, i15)
    G(i1, i6, i11, i12)
    G(i2, i7, i8, i13)
    G(i3, i4, i9, i14)


_ROW_IDX = [tuple(range(16 * i, 16 * i + 16)) for i in range(8)]
_COL_IDX = [tuple(j for k in range(8) for j in (2 * i + 16 * k, 2 * i + 16 * k + 1)) for i in range(8)]


def _fill_block(prev: List[int], ref: List[int], cur: List[int], with_xor: bool) -> List[int]:
    R = [a ^ b for a, b in zip(prev, ref)]
    tmp = [a ^ b for a, b in zip(R, cur)] if with_xor else list(R)
    for idx in _ROW_IDX:
        _round(R, *idx)
    for idx in _COL_IDX:
        _round(R, *idx)
    return [a ^ b for a, b in zip(tmp, R)]


def _block_from_bytes(b: bytes) -> List[int]:
    return [int.from_bytes(b[8 * i:8 * i + 8], "little") for i in range(128)]


def _block_to_bytes(w: List[int]) -> bytes:
    return b"".join(x.to_bytes(8, "little") for x in w)


def argon2(variant: str, password: bytes, salt: bytes, *, time_cost: int, memory_kib: int,
           parallelism: int = 1, tag_len: int = 32, secret: bytes = b"", ad: bytes = b"") -> bytes:
    """计算 Argon2 标签。

    variant      "d" / "i" / "id"
    password     口令字节（P）
    salt         盐（S，≥8 字节）
    time_cost    迭代次数 t（PuTTY 文件中的 Argon2-Passes）
    memory_kib   内存块数 m（KiB；PuTTY 文件中的 Argon2-Memory），≥ 8*parallelism
    parallelism  并行度 p（PuTTY 文件中的 Argon2-Parallelism）
    tag_len      输出长度（PuTTY ppk v3 用 80：32 字节 AES 密钥 + 16 字节 IV + 32 字节 MAC 密钥）
    secret / ad  可选密钥 K 与附加数据 X（PuTTY 都为空）
    """
    y = TYPES[variant]
    p, t, m = parallelism, time_cost, memory_kib
    if p < 1 or t < 1 or m < 8 * p:
        raise ValueError("argon2: bad parameters")
    h0 = hashlib.blake2b(
        _le32(p) + _le32(tag_len) + _le32(m) + _le32(t) + _le32(0x13) + _le32(y)
        + _le32(len(password)) + password + _le32(len(salt)) + salt
        + _le32(len(secret)) + secret + _le32(len(ad)) + ad, digest_size=64).digest()
    mp = 4 * p * (m // (4 * p))
    q = mp // p
    seg = q // _SYNC
    mem: List[List[int]] = [None] * mp  # type: ignore[list-item]
    for lane in range(p):
        mem[lane * q] = _block_from_bytes(blake2b_long(h0 + _le32(0) + _le32(lane), 1024))
        mem[lane * q + 1] = _block_from_bytes(blake2b_long(h0 + _le32(1) + _le32(lane), 1024))
    zero = [0] * 128
    for r in range(t):
        for sl in range(_SYNC):
            for lane in range(p):
                indep = (y == 1) or (y == 2 and r == 0 and sl < _SYNC // 2)
                addr: List[int] = []
                inp = None
                start = 0
                if r == 0 and sl == 0:
                    start = 2
                if indep:
                    inp = [r, lane, sl, mp, t, y] + [0] * 122

                    def next_addresses():
                        inp[6] += 1
                        a = _fill_block(zero, inp, zero, False)
                        return _fill_block(zero, a, zero, False)

                    if start == 2:
                        addr = next_addresses()
                for i in range(start, seg):
                    cur = lane * q + sl * seg + i
                    prev = cur - 1 if (cur % q) != 0 else cur + q - 1
                    if indep:
                        if i % 128 == 0 and not (start == 2 and i == 2 and addr):
                            addr = next_addresses()
                        pr = addr[i % 128]
                    else:
                        pr = mem[prev][0]
                    j1 = pr & _M32
                    ref_lane = (pr >> 32) % p
                    if r == 0 and sl == 0:
                        ref_lane = lane
                    same = ref_lane == lane
                    if r == 0:
                        if sl == 0:
                            area = i - 1
                        elif same:
                            area = sl * seg + i - 1
                        else:
                            area = sl * seg + (-1 if i == 0 else 0)
                    else:
                        if same:
                            area = q - seg + i - 1
                        else:
                            area = q - seg + (-1 if i == 0 else 0)
                    rel = (j1 * j1) >> 32
                    rel = area - 1 - ((area * rel) >> 32)
                    st = 0 if r == 0 else (0 if sl == _SYNC - 1 else (sl + 1) * seg)
                    ref_idx = (st + rel) % q
                    ref = mem[ref_lane * q + ref_idx]
                    if r == 0:
                        mem[cur] = _fill_block(mem[prev], ref, zero, False)
                    else:
                        mem[cur] = _fill_block(mem[prev], ref, mem[cur], True)
    final = list(mem[q - 1])
    for lane in range(1, p):
        blk = mem[lane * q + q - 1]
        final = [a ^ b for a, b in zip(final, blk)]
    return blake2b_long(_block_to_bytes(final), tag_len)
