"""纯 Python AES（FIPS-197）与常用模式（ECB / CBC / CTR），以及 RC4、PKCS#7 填充。

只依赖标准库，速度较慢（约每秒数十 KB），足够加密测试样本。
    from fmtkit.aes import AES, cbc_encrypt, cbc_decrypt, ctr_crypt, ecb_encrypt, rc4
"""
from __future__ import annotations

__all__ = ["AES", "ecb_encrypt", "ecb_decrypt", "cbc_encrypt", "cbc_decrypt", "ctr_crypt",
           "pkcs7_pad", "pkcs7_unpad", "rc4"]


def _xtime(a: int) -> int:
    a <<= 1
    return (a ^ 0x1B) & 0xFF if a & 0x100 else a


def _build_tables():
    sbox = [0] * 256
    inv = [0] * 256
    p = q = 1
    sbox[0] = 0x63
    while True:
        p = p ^ ((p << 1) & 0xFF) ^ (0x1B if p & 0x80 else 0)
        q ^= q << 1
        q ^= q << 2
        q ^= q << 4
        q &= 0xFF
        if q & 0x80:
            q ^= 0x09
        x = q ^ ((q << 1) | (q >> 7)) & 0xFF ^ ((q << 2) | (q >> 6)) & 0xFF ^ ((q << 3) | (q >> 5)) & 0xFF \
            ^ ((q << 4) | (q >> 4)) & 0xFF
        sbox[p] = (x ^ 0x63) & 0xFF
        if p == 1:
            break
    for i, v in enumerate(sbox):
        inv[v] = i
    return sbox, inv


SBOX, INV_SBOX = _build_tables()


def _mul(a: int, b: int) -> int:
    r = 0
    while b:
        if b & 1:
            r ^= a
        a = _xtime(a)
        b >>= 1
    return r


# 预计算 T 表加速
_T = [[0] * 256 for _ in range(4)]
_TI = [[0] * 256 for _ in range(4)]
for _i in range(256):
    _s = SBOX[_i]
    _w = (_mul(_s, 2) << 24) | (_s << 16) | (_s << 8) | _mul(_s, 3)
    _si = INV_SBOX[_i]
    _wi = (_mul(_si, 14) << 24) | (_mul(_si, 9) << 16) | (_mul(_si, 13) << 8) | _mul(_si, 11)
    for _k in range(4):
        _T[_k][_i] = ((_w >> (8 * _k)) | (_w << (32 - 8 * _k))) & 0xFFFFFFFF
        _TI[_k][_i] = ((_wi >> (8 * _k)) | (_wi << (32 - 8 * _k))) & 0xFFFFFFFF


class AES:
    """AES 分组密码，key 为 16 / 24 / 32 字节。"""

    def __init__(self, key: bytes):
        if len(key) not in (16, 24, 32):
            raise ValueError("AES key must be 16/24/32 bytes")
        nk = len(key) // 4
        self.nr = nk + 6
        w = [int.from_bytes(key[4 * i:4 * i + 4], "big") for i in range(nk)]
        rcon = 1
        for i in range(nk, 4 * (self.nr + 1)):
            t = w[i - 1]
            if i % nk == 0:
                t = ((t << 8) | (t >> 24)) & 0xFFFFFFFF
                t = (SBOX[t >> 24] << 24) | (SBOX[(t >> 16) & 0xFF] << 16) | (SBOX[(t >> 8) & 0xFF] << 8) | SBOX[t & 0xFF]
                t ^= rcon << 24
                rcon = _xtime(rcon)
            elif nk > 6 and i % nk == 4:
                t = (SBOX[t >> 24] << 24) | (SBOX[(t >> 16) & 0xFF] << 16) | (SBOX[(t >> 8) & 0xFF] << 8) | SBOX[t & 0xFF]
            w.append(w[i - nk] ^ t)
        self.ek = [w[4 * r:4 * r + 4] for r in range(self.nr + 1)]
        # 解密轮密钥（等价逆密码）
        dk = [self.ek[self.nr]]
        for r in range(self.nr - 1, 0, -1):
            rk = []
            for x in self.ek[r]:
                rk.append(_TI[0][SBOX[x >> 24]] ^ _TI[1][SBOX[(x >> 16) & 0xFF]]
                          ^ _TI[2][SBOX[(x >> 8) & 0xFF]] ^ _TI[3][SBOX[x & 0xFF]])
            dk.append(rk)
        dk.append(self.ek[0])
        self.dk = dk

    def encrypt_block(self, block: bytes) -> bytes:
        T0, T1, T2, T3 = _T
        s = [int.from_bytes(block[4 * i:4 * i + 4], "big") ^ self.ek[0][i] for i in range(4)]
        for r in range(1, self.nr):
            k = self.ek[r]
            s = [T0[s[i] >> 24] ^ T1[(s[(i + 1) % 4] >> 16) & 0xFF] ^ T2[(s[(i + 2) % 4] >> 8) & 0xFF]
                 ^ T3[s[(i + 3) % 4] & 0xFF] ^ k[i] for i in range(4)]
        k = self.ek[self.nr]
        out = b""
        for i in range(4):
            v = (SBOX[s[i] >> 24] << 24) | (SBOX[(s[(i + 1) % 4] >> 16) & 0xFF] << 16) \
                | (SBOX[(s[(i + 2) % 4] >> 8) & 0xFF] << 8) | SBOX[s[(i + 3) % 4] & 0xFF]
            out += (v ^ k[i]).to_bytes(4, "big")
        return out

    def decrypt_block(self, block: bytes) -> bytes:
        T0, T1, T2, T3 = _TI
        s = [int.from_bytes(block[4 * i:4 * i + 4], "big") ^ self.dk[0][i] for i in range(4)]
        for r in range(1, self.nr):
            k = self.dk[r]
            s = [T0[s[i] >> 24] ^ T1[(s[(i + 3) % 4] >> 16) & 0xFF] ^ T2[(s[(i + 2) % 4] >> 8) & 0xFF]
                 ^ T3[s[(i + 1) % 4] & 0xFF] ^ k[i] for i in range(4)]
        k = self.dk[self.nr]
        out = b""
        for i in range(4):
            v = (INV_SBOX[s[i] >> 24] << 24) | (INV_SBOX[(s[(i + 3) % 4] >> 16) & 0xFF] << 16) \
                | (INV_SBOX[(s[(i + 2) % 4] >> 8) & 0xFF] << 8) | INV_SBOX[s[(i + 1) % 4] & 0xFF]
            out += (v ^ k[i]).to_bytes(4, "big")
        return out


def pkcs7_pad(data: bytes, bs: int = 16) -> bytes:
    n = bs - len(data) % bs
    return data + bytes([n]) * n


def pkcs7_unpad(data: bytes, bs: int = 16) -> bytes:
    n = data[-1]
    if not 1 <= n <= bs or data[-n:] != bytes([n]) * n:
        raise ValueError("bad PKCS#7 padding")
    return data[:-n]


def ecb_encrypt(key: bytes, data: bytes) -> bytes:
    """无填充 ECB；len(data) 必须是 16 的倍数。"""
    a = AES(key)
    return b"".join(a.encrypt_block(data[i:i + 16]) for i in range(0, len(data), 16))


def ecb_decrypt(key: bytes, data: bytes) -> bytes:
    a = AES(key)
    return b"".join(a.decrypt_block(data[i:i + 16]) for i in range(0, len(data), 16))


def cbc_encrypt(key: bytes, iv: bytes, data: bytes, pad: bool = True) -> bytes:
    """CBC 加密；pad=True 时先做 PKCS#7 填充。"""
    a = AES(key)
    if pad:
        data = pkcs7_pad(data)
    if len(data) % 16:
        raise ValueError("data not block aligned")
    out, prev = [], iv
    for i in range(0, len(data), 16):
        prev = a.encrypt_block(bytes(x ^ y for x, y in zip(data[i:i + 16], prev)))
        out.append(prev)
    return b"".join(out)


def cbc_decrypt(key: bytes, iv: bytes, data: bytes, unpad: bool = True) -> bytes:
    a = AES(key)
    out, prev = [], iv
    for i in range(0, len(data), 16):
        blk = data[i:i + 16]
        out.append(bytes(x ^ y for x, y in zip(a.decrypt_block(blk), prev)))
        prev = blk
    res = b"".join(out)
    return pkcs7_unpad(res) if unpad else res


def ctr_crypt(key: bytes, nonce_counter: bytes, data: bytes) -> bytes:
    """CTR 模式（16 字节初始计数块，大端整体 +1）。加解密相同。"""
    a = AES(key)
    ctr = int.from_bytes(nonce_counter, "big")
    out = bytearray()
    for i in range(0, len(data), 16):
        ks = a.encrypt_block(ctr.to_bytes(16, "big"))
        ctr = (ctr + 1) % (1 << 128)
        chunk = data[i:i + 16]
        out += bytes(x ^ y for x, y in zip(chunk, ks))
    return bytes(out)


def rc4(key: bytes, data: bytes) -> bytes:
    S = list(range(256))
    j = 0
    for i in range(256):
        j = (j + S[i] + key[i % len(key)]) & 0xFF
        S[i], S[j] = S[j], S[i]
    i = j = 0
    out = bytearray()
    for b in data:
        i = (i + 1) & 0xFF
        j = (j + S[i]) & 0xFF
        S[i], S[j] = S[j], S[i]
        out.append(b ^ S[(S[i] + S[j]) & 0xFF])
    return bytes(out)
