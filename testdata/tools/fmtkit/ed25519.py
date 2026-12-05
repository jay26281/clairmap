"""纯 Python Ed25519（RFC 8032 §5.1），只依赖 hashlib。

    from fmtkit import ed25519
    pub = ed25519.public_from_seed(seed32)
    sig = ed25519.sign(seed32, b"msg")
    ok = ed25519.verify(pub, b"msg", sig)

速度：每次签名 / 验签约数毫秒，足够生成测试数据。不追求常数时间（仅用于测试数据）。
"""
from __future__ import annotations

import hashlib

__all__ = ["public_from_seed", "sign", "verify", "secret_expand", "P", "L"]

P = 2 ** 255 - 19
L = 2 ** 252 + 27742317777372353535851937790883648493
_D = -121665 * pow(121666, P - 2, P) % P
_SQRT_M1 = pow(2, (P - 1) // 4, P)


def _sha512(b: bytes) -> bytes:
    return hashlib.sha512(b).digest()


def _sha512_modq(b: bytes) -> int:
    return int.from_bytes(_sha512(b), "little") % L


def _add(Pt, Q):
    A = (Pt[1] - Pt[0]) * (Q[1] - Q[0]) % P
    B = (Pt[1] + Pt[0]) * (Q[1] + Q[0]) % P
    C = 2 * Pt[3] * Q[3] * _D % P
    Dd = 2 * Pt[2] * Q[2] % P
    E, F, G, H = B - A, Dd - C, Dd + C, B + A
    return (E * F % P, G * H % P, F * G % P, E * H % P)


def _mul(s: int, Pt):
    Q = (0, 1, 1, 0)  # 中性元
    while s > 0:
        if s & 1:
            Q = _add(Q, Pt)
        Pt = _add(Pt, Pt)
        s >>= 1
    return Q


def _equal(Pt, Q) -> bool:
    if (Pt[0] * Q[2] - Q[0] * Pt[2]) % P != 0:
        return False
    return (Pt[1] * Q[2] - Q[1] * Pt[2]) % P == 0


def _recover_x(y: int, sign: int):
    if y >= P:
        return None
    x2 = (y * y - 1) * pow(_D * y * y + 1, P - 2, P) % P
    if x2 == 0:
        return None if sign else 0
    x = pow(x2, (P + 3) // 8, P)
    if (x * x - x2) % P != 0:
        x = x * _SQRT_M1 % P
    if (x * x - x2) % P != 0:
        return None
    if (x & 1) != sign:
        x = P - x
    return x


_GY = 4 * pow(5, P - 2, P) % P
_GX = _recover_x(_GY, 0)
G = (_GX, _GY, 1, _GX * _GY % P)


def _compress(Pt) -> bytes:
    zinv = pow(Pt[2], P - 2, P)
    x = Pt[0] * zinv % P
    y = Pt[1] * zinv % P
    return (y | ((x & 1) << 255)).to_bytes(32, "little")


def _decompress(s: bytes):
    if len(s) != 32:
        raise ValueError("bad point length")
    y = int.from_bytes(s, "little")
    sign = y >> 255
    y &= (1 << 255) - 1
    x = _recover_x(y, sign)
    if x is None:
        return None
    return (x, y, 1, x * y % P)


def secret_expand(seed: bytes):
    """RFC 8032：由 32 字节种子得到 (标量 a, prefix)。"""
    if len(seed) != 32:
        raise ValueError("Ed25519 seed must be 32 bytes")
    h = _sha512(seed)
    a = int.from_bytes(h[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    return a, h[32:]


def public_from_seed(seed: bytes) -> bytes:
    """由 32 字节私钥种子推导 32 字节公钥。"""
    a, _ = secret_expand(seed)
    return _compress(_mul(a, G))


def sign(seed: bytes, msg: bytes) -> bytes:
    """Ed25519 签名，返回 64 字节（R || S）。"""
    a, prefix = secret_expand(seed)
    A = _compress(_mul(a, G))
    r = _sha512_modq(prefix + msg)
    Rs = _compress(_mul(r, G))
    h = _sha512_modq(Rs + A + msg)
    s = (r + h * a) % L
    return Rs + s.to_bytes(32, "little")


def verify(public: bytes, msg: bytes, signature: bytes) -> bool:
    """Ed25519 验签。"""
    if len(public) != 32 or len(signature) != 64:
        return False
    A = _decompress(public)
    if A is None:
        return False
    Rs = signature[:32]
    R = _decompress(Rs)
    if R is None:
        return False
    s = int.from_bytes(signature[32:], "little")
    if s >= L:
        return False
    h = _sha512_modq(Rs + public + msg)
    sB = _mul(s, G)
    hA = _mul(h, A)
    return _equal(sB, _add(R, hA))
