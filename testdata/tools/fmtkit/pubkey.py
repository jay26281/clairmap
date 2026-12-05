"""纯 Python 公钥算法：RSA（确定性素数生成、PKCS#1 v1.5 签名）、NIST P-256（ECDSA，RFC 6979 确定性 k）、
Ed25519（RFC 8032，见 fmtkit.ed25519）。以及这些密钥的 DER 编码（PKCS#1 / SEC1 / PKCS#8 / SPKI）。

    from fmtkit.pubkey import gen_rsa_key, gen_ec_key, gen_ed25519_key
    k = gen_rsa_key(random.Random(1), bits=2048)
    k.pkcs1_der(); k.spki_der(); k.sign(b"msg")

所有随机性来自调用方传入的 random.Random（不传时用固定种子），同样输入得到同样密钥。
"""
from __future__ import annotations

import hashlib
import hmac
import json
import math
import random
from typing import Optional, Tuple, Union

from . import asn1
from . import ed25519 as _ed
from . import keycache

__all__ = [
    "RSAKey", "ECKey", "Ed25519Key", "gen_rsa_key", "gen_ec_key", "gen_ed25519_key",
    "is_probable_prime", "P256", "rfc6979_k", "default_rng", "randbytes", "AnyKey",
]


def default_rng(tag: str) -> random.Random:
    """rng 为 None 时使用的确定性随机源（按用途 tag 区分）。"""
    return random.Random("fmtkit-crypto-default:" + tag)


def randbytes(rng: random.Random, n: int) -> bytes:
    """从 rng 取 n 个字节（与 Python 版本无关的确定方式）。"""
    if n <= 0:
        return b""
    return rng.getrandbits(8 * n).to_bytes(n, "little")


_HASHES = {
    "sha1": (hashlib.sha1, "sha1"),
    "sha256": (hashlib.sha256, "sha256"),
    "sha384": (hashlib.sha384, "sha384"),
    "sha512": (hashlib.sha512, "sha512"),
}


def _hash(name: str, data: bytes) -> bytes:
    return _HASHES[name][0](data).digest()


# ---------------------------------------------------------------------------
# 素数
# ---------------------------------------------------------------------------

_SMALL_PRIMES = []
_sieve = bytearray([1]) * 2000
for _i in range(2, 2000):
    if _sieve[_i]:
        _SMALL_PRIMES.append(_i)
        for _j in range(_i * _i, 2000, _i):
            _sieve[_j] = 0
del _sieve
_SMALL_PROD = math.prod(_SMALL_PRIMES)


def is_probable_prime(n: int, rounds: int = 40, rng: Optional[random.Random] = None) -> bool:
    """Miller-Rabin 素性测试（rounds 轮随机底数；先做小素数试除）。"""
    if n < 2:
        return False
    for p in _SMALL_PRIMES:
        if n == p:
            return True
        if n % p == 0:
            return False
    rng = rng or random.Random(n)
    d, s = n - 1, 0
    while d % 2 == 0:
        d //= 2
        s += 1
    for _ in range(rounds):
        a = rng.randrange(2, n - 1)
        x = pow(a, d, n)
        if x == 1 or x == n - 1:
            continue
        for _ in range(s - 1):
            x = x * x % n
            if x == n - 1:
                break
        else:
            return False
    return True


def _gen_prime(bits: int, e: int, rng: random.Random) -> int:
    while True:
        n = rng.getrandbits(bits) | (3 << (bits - 2)) | 1  # 最高两位置 1，保证 p*q 恰为 2*bits 位
        if math.gcd(n, _SMALL_PROD) != 1:
            continue
        if math.gcd(n - 1, e) != 1:
            continue
        if is_probable_prime(n, 40, rng):
            return n


# ---------------------------------------------------------------------------
# RSA
# ---------------------------------------------------------------------------

_DIGESTINFO = {
    "sha1": bytes.fromhex("3021300906052b0e03021a05000414"),
    "sha256": bytes.fromhex("3031300d060960864801650304020105000420"),
    "sha384": bytes.fromhex("3041300d060960864801650304020205000430"),
    "sha512": bytes.fromhex("3051300d060960864801650304020305000440"),
}


def _i2b(n: int, ln: int) -> bytes:
    return n.to_bytes(ln, "big")


class RSAKey:
    """RSA 私钥（含 CRT 参数）。

    属性：n, e, d, p, q, dp, dq, qi（qi = q^-1 mod p），bits，kind="rsa"
    """

    kind = "rsa"

    def __init__(self, n: int, e: int, d: int, p: int, q: int):
        if p * q != n:
            raise ValueError("p*q != n")
        self.n, self.e, self.d, self.p, self.q = n, e, d, p, q
        self.dp = d % (p - 1)
        self.dq = d % (q - 1)
        self.qi = pow(q, -1, p)

    @property
    def bits(self) -> int:
        return self.n.bit_length()

    @property
    def size(self) -> int:
        return (self.n.bit_length() + 7) // 8

    @classmethod
    def from_primes(cls, p: int, q: int, e: int = 65537) -> "RSAKey":
        """由两个素数构造（p > q；d = e^-1 mod lcm(p-1, q-1)）。"""
        if p < q:
            p, q = q, p
        lam = (p - 1) * (q - 1) // math.gcd(p - 1, q - 1)
        d = pow(e, -1, lam)
        return cls(p * q, e, d, p, q)

    def raw_private(self, m: int) -> int:
        """CRT 加速的 m^d mod n。"""
        m1 = pow(m, self.dp, self.p)
        m2 = pow(m, self.dq, self.q)
        h = self.qi * (m1 - m2) % self.p
        return m2 + h * self.q

    def sign(self, msg: bytes, hash: str = "sha256") -> bytes:
        """RSASSA-PKCS1-v1_5 签名（对 msg 先做 hash）。"""
        t = _DIGESTINFO[hash] + _hash(hash, msg)
        k = self.size
        if len(t) + 11 > k:
            raise ValueError("RSA key too short")
        em = b"\x00\x01" + b"\xff" * (k - len(t) - 3) + b"\x00" + t
        s = self.raw_private(int.from_bytes(em, "big"))
        if pow(s, self.e, self.n) != int.from_bytes(em, "big"):
            raise RuntimeError("RSA CRT fault check failed")
        return _i2b(s, k)

    def verify(self, msg: bytes, sig: bytes, hash: str = "sha256") -> bool:
        """RSASSA-PKCS1-v1_5 验签。"""
        k = self.size
        if len(sig) != k:
            return False
        em = _i2b(pow(int.from_bytes(sig, "big"), self.e, self.n), k)
        t = _DIGESTINFO[hash] + _hash(hash, msg)
        return em == b"\x00\x01" + b"\xff" * (k - len(t) - 3) + b"\x00" + t

    # ---- DER 编码 ----
    def pkcs1_der(self) -> bytes:
        """RSAPrivateKey（PKCS#1，“BEGIN RSA PRIVATE KEY”的内容）。"""
        return asn1.seq(*[asn1.integer(x) for x in
                          (0, self.n, self.e, self.d, self.p, self.q, self.dp, self.dq, self.qi)])

    def pkcs1_public_der(self) -> bytes:
        """RSAPublicKey（PKCS#1，“BEGIN RSA PUBLIC KEY”的内容）。"""
        return asn1.seq(asn1.integer(self.n), asn1.integer(self.e))

    def alg_id(self) -> bytes:
        return asn1.seq(asn1.oid("rsaEncryption"), asn1.null())

    def spki_der(self) -> bytes:
        """SubjectPublicKeyInfo（“BEGIN PUBLIC KEY”的内容）。"""
        return asn1.seq(self.alg_id(), asn1.bitstring(self.pkcs1_public_der()))

    def public_key_bits(self) -> bytes:
        """SPKI 中 BIT STRING 的内容（用于 subjectKeyIdentifier）。"""
        return self.pkcs1_public_der()

    def pkcs8_der(self) -> bytes:
        """PrivateKeyInfo（PKCS#8，“BEGIN PRIVATE KEY”的内容）。"""
        return asn1.seq(asn1.integer(0), self.alg_id(), asn1.octet(self.pkcs1_der()))

    def sig_alg_id(self, hash: str = "sha256") -> bytes:
        return asn1.seq(asn1.oid(hash + "WithRSAEncryption"), asn1.null())

    def sign_x509(self, tbs: bytes, hash: str = "sha256") -> bytes:
        return self.sign(tbs, hash)

    def params(self) -> dict:
        return {"n": self.n, "e": self.e, "d": self.d, "p": self.p, "q": self.q,
                "dp": self.dp, "dq": self.dq, "qi": self.qi, "bits": self.bits}

    def __repr__(self) -> str:
        return "RSAKey(bits=%d, n=%x...)" % (self.bits, self.n >> (self.bits - 32))


def gen_rsa_key(rng: Optional[random.Random] = None, bits: int = 2048, e: int = 65537,
                cache: Optional[bool] = None) -> RSAKey:
    """确定性生成 RSA 私钥。

    rng    random.Random；只从中取 256 位作为素数生成种子（因此可缓存）。None 时用固定种子。
    bits   模长（1024 / 2048 / 3072 / 4096；默认 2048）
    e      公钥指数（默认 65537）
    cache  None：bits ≥ 3072 时使用 fmtkit.keycache；True/False 强制
    返回 RSAKey。
    """
    if bits < 512 or bits % 2:
        raise ValueError("bits must be even and >= 512")
    rng = rng or default_rng("rsa")
    seed = rng.getrandbits(256)

    def compute() -> bytes:
        r = random.Random(seed)
        while True:
            p = _gen_prime(bits // 2, e, r)
            q = _gen_prime(bits // 2, e, r)
            if abs(p - q) >> (bits // 2 - 100) == 0:
                continue
            if (p * q).bit_length() != bits:
                continue
            return json.dumps({"p": "%x" % max(p, q), "q": "%x" % min(p, q)}).encode("ascii")

    def valid(b: bytes) -> bool:
        try:
            d = json.loads(b.decode("ascii"))
            p, q = int(d["p"], 16), int(d["q"], 16)
            return (p * q).bit_length() == bits and is_probable_prime(p, 8) and is_probable_prime(q, 8)
        except Exception:
            return False

    use_cache = (bits >= 3072) if cache is None else cache
    data = keycache.cached("rsa", {"seed": seed, "bits": bits, "e": e, "v": 1}, compute,
                           enabled=None if use_cache else False, validate=valid)
    d = json.loads(data.decode("ascii"))
    return RSAKey.from_primes(int(d["p"], 16), int(d["q"], 16), e)


# ---------------------------------------------------------------------------
# P-256 / ECDSA
# ---------------------------------------------------------------------------

class _Curve:
    def __init__(self, name, oid_name, p, a, b, gx, gy, n, hash):
        self.name, self.oid_name = name, oid_name
        self.p, self.a, self.b, self.gx, self.gy, self.n = p, a, b, gx, gy, n
        self.size = (p.bit_length() + 7) // 8
        self.hash = hash
        assert (gy * gy - (gx ** 3 + a * gx + b)) % p == 0, "base point not on curve"

    # Jacobian 坐标
    def _dbl(self, P):
        X, Y, Z = P
        if Y == 0 or Z == 0:
            return (0, 1, 0)
        p = self.p
        YY = Y * Y % p
        S = 4 * X * YY % p
        ZZ = Z * Z % p
        M = (3 * X * X + self.a * ZZ * ZZ) % p
        X3 = (M * M - 2 * S) % p
        Y3 = (M * (S - X3) - 8 * YY * YY) % p
        Z3 = 2 * Y * Z % p
        return (X3, Y3, Z3)

    def _add(self, P, Q):
        if P[2] == 0:
            return Q
        if Q[2] == 0:
            return P
        p = self.p
        X1, Y1, Z1 = P
        X2, Y2, Z2 = Q
        Z1Z1 = Z1 * Z1 % p
        Z2Z2 = Z2 * Z2 % p
        U1 = X1 * Z2Z2 % p
        U2 = X2 * Z1Z1 % p
        S1 = Y1 * Z2 * Z2Z2 % p
        S2 = Y2 * Z1 * Z1Z1 % p
        if U1 == U2:
            if S1 != S2:
                return (0, 1, 0)
            return self._dbl(P)
        H = (U2 - U1) % p
        R = (S2 - S1) % p
        HH = H * H % p
        HHH = H * HH % p
        V = U1 * HH % p
        X3 = (R * R - HHH - 2 * V) % p
        Y3 = (R * (V - X3) - S1 * HHH) % p
        Z3 = H * Z1 * Z2 % p
        return (X3, Y3, Z3)

    def mul(self, k: int, point: Optional[Tuple[int, int]] = None) -> Optional[Tuple[int, int]]:
        """标量乘 k·P（P 默认为基点），返回仿射坐标 (x, y)；无穷远点返回 None。"""
        if point is None:
            point = (self.gx, self.gy)
        R = (0, 1, 0)
        Q = (point[0], point[1], 1)
        k %= self.n
        for bit in bin(k)[2:]:
            R = self._dbl(R)
            if bit == "1":
                R = self._add(R, Q)
        return self._affine(R)

    def add(self, P1, P2):
        A = (P1[0], P1[1], 1) if P1 else (0, 1, 0)
        B = (P2[0], P2[1], 1) if P2 else (0, 1, 0)
        return self._affine(self._add(A, B))

    def _affine(self, P):
        if P[2] == 0:
            return None
        p = self.p
        zi = pow(P[2], -1, p)
        zi2 = zi * zi % p
        return (P[0] * zi2 % p, P[1] * zi2 * zi % p)

    def on_curve(self, pt) -> bool:
        x, y = pt
        return (y * y - (x ** 3 + self.a * x + self.b)) % self.p == 0


P256 = _Curve(
    "P-256", "prime256v1",
    p=0xffffffff00000001000000000000000000000000ffffffffffffffffffffffff,
    a=0xffffffff00000001000000000000000000000000fffffffffffffffffffffffc,
    b=0x5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b,
    gx=0x6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296,
    gy=0x4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5,
    n=0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551,
    hash="sha256",
)
_CURVES = {"P-256": P256, "prime256v1": P256, "nistp256": P256, "secp256r1": P256}


def _bits2int(b: bytes, qlen: int) -> int:
    v = int.from_bytes(b, "big")
    blen = 8 * len(b)
    if blen > qlen:
        v >>= blen - qlen
    return v


def rfc6979_k(x: int, h1: bytes, q: int, hash: str = "sha256"):
    """RFC 6979 §3.2 确定性 k 生成器（生成器函数，逐个产出候选 k）。"""
    hf = _HASHES[hash][0]
    qlen = q.bit_length()
    rlen = (qlen + 7) // 8
    hlen = hf().digest_size

    def int2octets(v: int) -> bytes:
        return v.to_bytes(rlen, "big")

    z1 = _bits2int(h1, qlen)
    z2 = z1 - q
    bx = int2octets(x) + int2octets(z1 if z2 < 0 else z2)
    V = b"\x01" * hlen
    K = b"\x00" * hlen
    K = hmac.new(K, V + b"\x00" + bx, hf).digest()
    V = hmac.new(K, V, hf).digest()
    K = hmac.new(K, V + b"\x01" + bx, hf).digest()
    V = hmac.new(K, V, hf).digest()
    while True:
        T = b""
        while len(T) < rlen:
            V = hmac.new(K, V, hf).digest()
            T += V
        k = _bits2int(T[:rlen], qlen)
        if 1 <= k < q:
            yield k
        K = hmac.new(K, V + b"\x00", hf).digest()
        V = hmac.new(K, V, hf).digest()


class ECKey:
    """椭圆曲线私钥（目前支持 P-256）。属性：curve, d, x, y, kind="ec"。"""

    kind = "ec"

    def __init__(self, d: int, curve=P256):
        if isinstance(curve, str):
            curve = _CURVES[curve]
        if not 1 <= d < curve.n:
            raise ValueError("private scalar out of range")
        self.curve = curve
        self.d = d
        self.x, self.y = curve.mul(d)

    @property
    def bits(self) -> int:
        return self.curve.n.bit_length()

    def public_point(self) -> bytes:
        """未压缩公钥点 04 || X || Y。"""
        s = self.curve.size
        return b"\x04" + self.x.to_bytes(s, "big") + self.y.to_bytes(s, "big")

    def sign_rs(self, msg: bytes, hash: str = "sha256") -> Tuple[int, int]:
        """ECDSA 签名（RFC 6979 确定性 k），返回 (r, s)。"""
        n = self.curve.n
        h1 = _hash(hash, msg)
        e = _bits2int(h1, n.bit_length())
        for k in rfc6979_k(self.d, h1, n, hash):
            R = self.curve.mul(k)
            r = R[0] % n
            if r == 0:
                continue
            s = pow(k, -1, n) * (e + r * self.d) % n
            if s == 0:
                continue
            return r, s
        raise RuntimeError("unreachable")

    def sign(self, msg: bytes, hash: str = "sha256") -> bytes:
        """ECDSA 签名，返回 DER 编码的 ECDSA-Sig-Value（SEQUENCE{r, s}）。"""
        r, s = self.sign_rs(msg, hash)
        return asn1.seq(asn1.integer(r), asn1.integer(s))

    def verify_rs(self, msg: bytes, r: int, s: int, hash: str = "sha256") -> bool:
        n = self.curve.n
        if not (1 <= r < n and 1 <= s < n):
            return False
        e = _bits2int(_hash(hash, msg), n.bit_length())
        w = pow(s, -1, n)
        P = self.curve.add(self.curve.mul(e * w % n), self.curve.mul(r * w % n, (self.x, self.y)))
        return P is not None and P[0] % n == r

    def verify(self, msg: bytes, sig_der: bytes, hash: str = "sha256") -> bool:
        node = asn1.decode(sig_der)
        return self.verify_rs(msg, node[0].as_int(), node[1].as_int(), hash)

    # ---- DER ----
    def sec1_der(self, include_params: bool = True, include_public: bool = True) -> bytes:
        """ECPrivateKey（SEC1 / RFC 5915，“BEGIN EC PRIVATE KEY”的内容）。"""
        items = [asn1.integer(1), asn1.octet(self.d.to_bytes(self.curve.size, "big"))]
        if include_params:
            items.append(asn1.explicit(0, asn1.oid(self.curve.oid_name)))
        if include_public:
            items.append(asn1.explicit(1, asn1.bitstring(self.public_point())))
        return asn1.seq(*items)

    def alg_id(self) -> bytes:
        return asn1.seq(asn1.oid("id-ecPublicKey"), asn1.oid(self.curve.oid_name))

    def spki_der(self) -> bytes:
        return asn1.seq(self.alg_id(), asn1.bitstring(self.public_point()))

    def public_key_bits(self) -> bytes:
        return self.public_point()

    def pkcs8_der(self) -> bytes:
        """PrivateKeyInfo；内层 ECPrivateKey 省略 parameters（与 OpenSSL 输出一致）。"""
        return asn1.seq(asn1.integer(0), self.alg_id(), asn1.octet(self.sec1_der(include_params=False)))

    def sig_alg_id(self, hash: str = "sha256") -> bytes:
        return asn1.seq(asn1.oid("ecdsa-with-" + hash.upper()))

    def sign_x509(self, tbs: bytes, hash: str = "sha256") -> bytes:
        return self.sign(tbs, hash)

    def params(self) -> dict:
        return {"curve": self.curve.name, "d": self.d, "x": self.x, "y": self.y}

    def __repr__(self) -> str:
        return "ECKey(%s, x=%x...)" % (self.curve.name, self.x >> 224)


def gen_ec_key(rng: Optional[random.Random] = None, curve: str = "P-256") -> ECKey:
    """确定性生成 EC 私钥（目前只支持 P-256 / prime256v1）。"""
    rng = rng or default_rng("ec")
    c = _CURVES[curve]
    while True:
        d = rng.getrandbits(c.n.bit_length())
        if 1 <= d < c.n:
            return ECKey(d, c)


# ---------------------------------------------------------------------------
# Ed25519
# ---------------------------------------------------------------------------

class Ed25519Key:
    """Ed25519 私钥。属性：seed（32 字节私钥种子）、pub（32 字节公钥）、kind="ed25519"。"""

    kind = "ed25519"
    bits = 256

    def __init__(self, seed: bytes):
        if len(seed) != 32:
            raise ValueError("seed must be 32 bytes")
        self.seed = bytes(seed)
        self.pub = _ed.public_from_seed(self.seed)

    def sign(self, msg: bytes, hash: str = "") -> bytes:
        """Ed25519 签名（64 字节）；hash 参数被忽略（Ed25519 内置 SHA-512）。"""
        return _ed.sign(self.seed, msg)

    def verify(self, msg: bytes, sig: bytes, hash: str = "") -> bool:
        return _ed.verify(self.pub, msg, sig)

    def alg_id(self) -> bytes:
        return asn1.seq(asn1.oid("Ed25519"))

    def spki_der(self) -> bytes:
        return asn1.seq(self.alg_id(), asn1.bitstring(self.pub))

    def public_key_bits(self) -> bytes:
        return self.pub

    def pkcs8_der(self) -> bytes:
        """RFC 8410 PrivateKeyInfo：privateKey 为 OCTET STRING(OCTET STRING(seed))。"""
        return asn1.seq(asn1.integer(0), self.alg_id(), asn1.octet(asn1.octet(self.seed)))

    def sig_alg_id(self, hash: str = "") -> bytes:
        return asn1.seq(asn1.oid("Ed25519"))

    def sign_x509(self, tbs: bytes, hash: str = "") -> bytes:
        return self.sign(tbs)

    def params(self) -> dict:
        return {"seed": self.seed.hex(), "pub": self.pub.hex()}

    def __repr__(self) -> str:
        return "Ed25519Key(pub=%s...)" % self.pub.hex()[:16]


def gen_ed25519_key(rng: Optional[random.Random] = None) -> Ed25519Key:
    """确定性生成 Ed25519 私钥（从 rng 取 32 字节种子）。"""
    rng = rng or default_rng("ed25519")
    return Ed25519Key(randbytes(rng, 32))


AnyKey = Union[RSAKey, ECKey, Ed25519Key]
