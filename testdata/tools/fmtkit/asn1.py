"""最小化的 ASN.1 DER 编码 / 解码（只依赖标准库），供 fmtkit.crypto 系列模块使用。

编码：每个函数返回一个完整 TLV（bytes），可直接拼接嵌套：
    from fmtkit import asn1
    der = asn1.seq(asn1.integer(0), asn1.oid("1.2.840.113549.1.1.1"), asn1.null())

解码：asn1.decode(der) 返回 Node 树（独立于编码器实现，供往返校验使用）：
    n = asn1.decode(der)
    n[0].as_int(), n[1].as_oid()
"""
from __future__ import annotations

import datetime as _dt
from typing import Iterable, List, Optional

__all__ = [
    "OID", "tlv", "seq", "set_of", "integer", "boolean", "oid", "null", "octet", "bitstring",
    "utf8", "printable", "ia5", "bmp", "utctime", "gentime", "x509_time", "ctx", "explicit",
    "implicit_prim", "Node", "decode", "decode_all", "ASN1Error", "name_oid", "oid_name",
]


class ASN1Error(ValueError):
    """DER 解码错误。"""


# 常用 OID（名称 -> 点分形式）
OID = {
    # 算法
    "rsaEncryption": "1.2.840.113549.1.1.1",
    "sha256WithRSAEncryption": "1.2.840.113549.1.1.11",
    "sha384WithRSAEncryption": "1.2.840.113549.1.1.12",
    "sha512WithRSAEncryption": "1.2.840.113549.1.1.13",
    "sha1WithRSAEncryption": "1.2.840.113549.1.1.5",
    "id-ecPublicKey": "1.2.840.10045.2.1",
    "prime256v1": "1.2.840.10045.3.1.7",
    "ecdsa-with-SHA256": "1.2.840.10045.4.3.2",
    "ecdsa-with-SHA384": "1.2.840.10045.4.3.3",
    "Ed25519": "1.3.101.112",
    "sha1": "1.3.14.3.2.26",
    "sha256": "2.16.840.1.101.3.4.2.1",
    "sha384": "2.16.840.1.101.3.4.2.2",
    "sha512": "2.16.840.1.101.3.4.2.3",
    "hmacWithSHA1": "1.2.840.113549.2.7",
    "hmacWithSHA256": "1.2.840.113549.2.9",
    "pbes2": "1.2.840.113549.1.5.13",
    "pbkdf2": "1.2.840.113549.1.5.12",
    "aes128-CBC": "2.16.840.1.101.3.4.1.2",
    "aes192-CBC": "2.16.840.1.101.3.4.1.22",
    "aes256-CBC": "2.16.840.1.101.3.4.1.42",
    # PKCS#7 / PKCS#12 / PKCS#9
    "data": "1.2.840.113549.1.7.1",
    "encryptedData": "1.2.840.113549.1.7.6",
    "keyBag": "1.2.840.113549.1.12.10.1.1",
    "pkcs8ShroudedKeyBag": "1.2.840.113549.1.12.10.1.2",
    "certBag": "1.2.840.113549.1.12.10.1.3",
    "x509Certificate": "1.2.840.113549.1.9.22.1",
    "friendlyName": "1.2.840.113549.1.9.20",
    "localKeyID": "1.2.840.113549.1.9.21",
    "emailAddress": "1.2.840.113549.1.9.1",
    # 名称属性
    "C": "2.5.4.6",
    "ST": "2.5.4.8",
    "L": "2.5.4.7",
    "O": "2.5.4.10",
    "OU": "2.5.4.11",
    "CN": "2.5.4.3",
    "serialNumber": "2.5.4.5",
    "street": "2.5.4.9",
    "DC": "0.9.2342.19200300.100.1.25",
    "UID": "0.9.2342.19200300.100.1.1",
    # 扩展
    "subjectKeyIdentifier": "2.5.29.14",
    "keyUsage": "2.5.29.15",
    "subjectAltName": "2.5.29.17",
    "basicConstraints": "2.5.29.19",
    "cRLDistributionPoints": "2.5.29.31",
    "certificatePolicies": "2.5.29.32",
    "authorityKeyIdentifier": "2.5.29.35",
    "extKeyUsage": "2.5.29.37",
    # EKU
    "serverAuth": "1.3.6.1.5.5.7.3.1",
    "clientAuth": "1.3.6.1.5.5.7.3.2",
    "codeSigning": "1.3.6.1.5.5.7.3.3",
    "emailProtection": "1.3.6.1.5.5.7.3.4",
    "timeStamping": "1.3.6.1.5.5.7.3.8",
    "OCSPSigning": "1.3.6.1.5.5.7.3.9",
    # JKS
    "sunJKSKeyProtector": "1.3.6.1.4.1.42.2.17.1.1",
}
_OID_REV = {v: k for k, v in OID.items()}


def name_oid(name_or_oid: str) -> str:
    """把名称（如 "CN"、"rsaEncryption"）或点分 OID 统一成点分 OID。"""
    if name_or_oid in OID:
        return OID[name_or_oid]
    if all(p.isdigit() for p in name_or_oid.split(".")):
        return name_or_oid
    raise KeyError("unknown OID name: %r" % name_or_oid)


def oid_name(dotted: str) -> str:
    """点分 OID -> 名称（未知时原样返回）。"""
    return _OID_REV.get(dotted, dotted)


# ---------------------------------------------------------------------------
# 编码
# ---------------------------------------------------------------------------

def _enc_len(n: int) -> bytes:
    if n < 0x80:
        return bytes([n])
    b = n.to_bytes((n.bit_length() + 7) // 8, "big")
    return bytes([0x80 | len(b)]) + b


def tlv(tag: int, content: bytes) -> bytes:
    """单字节 tag + DER 长度 + 内容。"""
    return bytes([tag]) + _enc_len(len(content)) + bytes(content)


def seq(*items: bytes) -> bytes:
    """SEQUENCE（items 为已编码的 TLV）。"""
    return tlv(0x30, b"".join(items))


def set_of(*items: bytes, sort: bool = True) -> bytes:
    """SET / SET OF；DER 要求按编码字节排序（sort=True）。"""
    its = sorted(items) if sort else list(items)
    return tlv(0x31, b"".join(its))


def integer(n: int) -> bytes:
    """INTEGER（二进制补码最短编码）。"""
    if n == 0:
        return tlv(0x02, b"\x00")
    if n > 0:
        ln = n.bit_length() // 8 + 1
        b = n.to_bytes(ln, "big")
    else:
        ln = (n + 1).bit_length() // 8 + 1
        b = n.to_bytes(ln, "big", signed=True)
    # 去掉多余前导字节
    while len(b) > 1 and ((b[0] == 0 and b[1] < 0x80) or (b[0] == 0xFF and b[1] >= 0x80)):
        b = b[1:]
    return tlv(0x02, b)


def boolean(v: bool) -> bytes:
    """BOOLEAN（DER：TRUE 为 0xFF）。"""
    return tlv(0x01, b"\xff" if v else b"\x00")


def oid(dotted_or_name: str) -> bytes:
    """OBJECT IDENTIFIER；参数可为点分形式或 OID 表中的名称。"""
    parts = [int(x) for x in name_oid(dotted_or_name).split(".")]
    if len(parts) < 2:
        raise ValueError("OID needs at least two arcs")
    body = bytearray()
    first = parts[0] * 40 + parts[1]
    for v in [first] + parts[2:]:
        chunk = [v & 0x7F]
        v >>= 7
        while v:
            chunk.append(0x80 | (v & 0x7F))
            v >>= 7
        body += bytes(reversed(chunk))
    return tlv(0x06, bytes(body))


def null() -> bytes:
    """NULL。"""
    return b"\x05\x00"


def octet(b: bytes) -> bytes:
    """OCTET STRING。"""
    return tlv(0x04, b)


def bitstring(b: bytes, unused: int = 0) -> bytes:
    """BIT STRING；unused 为最后一个字节未用的位数。"""
    return tlv(0x03, bytes([unused]) + b)


def utf8(s: str) -> bytes:
    """UTF8String。"""
    return tlv(0x0C, s.encode("utf-8"))


_PRINTABLE = set("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789 '()+,-./:=?")


def printable(s: str) -> bytes:
    """PrintableString（字符集受限，不合法时抛 ValueError）。"""
    if any(ch not in _PRINTABLE for ch in s):
        raise ValueError("not a PrintableString: %r" % s)
    return tlv(0x13, s.encode("ascii"))


def ia5(s: str) -> bytes:
    """IA5String（ASCII）。"""
    return tlv(0x16, s.encode("ascii"))


def bmp(s: str) -> bytes:
    """BMPString（UTF-16BE，无 BOM）。"""
    return tlv(0x1E, s.encode("utf-16-be"))


def _utc(dt: _dt.datetime) -> _dt.datetime:
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=_dt.timezone(_dt.timedelta(hours=8)))  # naive 按 +08:00（与 common.DEFAULT_TZ 一致）
    return dt.astimezone(_dt.timezone.utc)


def utctime(dt: _dt.datetime) -> bytes:
    """UTCTime（YYMMDDHHMMSSZ）；naive 时间按 +08:00 解释后换算成 UTC。"""
    return tlv(0x17, _utc(dt).strftime("%y%m%d%H%M%SZ").encode("ascii"))


def gentime(dt: _dt.datetime) -> bytes:
    """GeneralizedTime（YYYYMMDDHHMMSSZ）。"""
    return tlv(0x18, _utc(dt).strftime("%Y%m%d%H%M%SZ").encode("ascii"))


def x509_time(dt: _dt.datetime) -> bytes:
    """RFC 5280 规则：2050 年以前用 UTCTime，之后用 GeneralizedTime。"""
    u = _utc(dt)
    return utctime(dt) if 1950 <= u.year < 2050 else gentime(dt)


def ctx(n: int, content: bytes, constructed: bool = True) -> bytes:
    """上下文标签 [n]；constructed=True 时为构造型（0xA0|n），否则为原始型（0x80|n）。n < 31。"""
    if not 0 <= n < 31:
        raise ValueError("context tag number out of range")
    return tlv((0xA0 if constructed else 0x80) | n, content)


def explicit(n: int, inner: bytes) -> bytes:
    """[n] EXPLICIT 包装。"""
    return ctx(n, inner, True)


def implicit_prim(n: int, content: bytes) -> bytes:
    """[n] IMPLICIT 原始型（如 IMPLICIT OCTET STRING 的内容字节）。"""
    return ctx(n, content, False)


# ---------------------------------------------------------------------------
# 解码（独立实现，严格 DER 检查）
# ---------------------------------------------------------------------------

class Node:
    """解码后的 TLV 节点。

    tag         首字节（含类别与构造位）
    cls         0 universal / 1 application / 2 context / 3 private
    constructed 是否构造型
    number      tag 号
    content     内容字节
    raw         完整 TLV 字节
    children    构造型的子节点列表
    """

    __slots__ = ("tag", "cls", "constructed", "number", "content", "raw", "children")

    def __init__(self, tag: int, content: bytes, raw: bytes, children: Optional[List["Node"]]):
        self.tag = tag
        self.cls = tag >> 6
        self.constructed = bool(tag & 0x20)
        self.number = tag & 0x1F
        self.content = content
        self.raw = raw
        self.children = children or []

    def __getitem__(self, i: int) -> "Node":
        return self.children[i]

    def __len__(self) -> int:
        return len(self.children)

    def __iter__(self):
        return iter(self.children)

    def as_int(self) -> int:
        if self.tag != 0x02:
            raise ASN1Error("not INTEGER (tag %#x)" % self.tag)
        c = self.content
        if not c:
            raise ASN1Error("empty INTEGER")
        if len(c) > 1 and ((c[0] == 0 and c[1] < 0x80) or (c[0] == 0xFF and c[1] >= 0x80)):
            raise ASN1Error("non-minimal INTEGER")
        return int.from_bytes(c, "big", signed=True)

    def as_oid(self) -> str:
        if self.tag != 0x06:
            raise ASN1Error("not OID (tag %#x)" % self.tag)
        vals, v = [], 0
        for b in self.content:
            v = (v << 7) | (b & 0x7F)
            if not b & 0x80:
                vals.append(v)
                v = 0
        if not vals:
            raise ASN1Error("empty OID")
        first = vals[0]
        a = min(first // 40, 2)
        return ".".join(str(x) for x in [a, first - 40 * a] + vals[1:])

    def as_str(self) -> str:
        t = self.tag
        if t == 0x0C:
            return self.content.decode("utf-8")
        if t in (0x13, 0x16, 0x14, 0x17, 0x18, 0x1A):
            return self.content.decode("latin-1")
        if t == 0x1E:
            return self.content.decode("utf-16-be")
        raise ASN1Error("not a string type (tag %#x)" % t)

    def as_bits(self) -> bytes:
        if self.tag != 0x03:
            raise ASN1Error("not BIT STRING")
        return self.content[1:]

    def as_bool(self) -> bool:
        if self.tag != 0x01 or self.content not in (b"\x00", b"\xff"):
            raise ASN1Error("bad BOOLEAN")
        return self.content == b"\xff"

    def __repr__(self) -> str:
        return "Node(tag=%#x, len=%d, children=%d)" % (self.tag, len(self.content), len(self.children))


def _parse(data: bytes, pos: int, strict: bool, limit: Optional[int] = None):
    if limit is None:
        limit = len(data)
    if pos >= limit:
        raise ASN1Error("truncated (tag)")
    tag = data[pos]
    if tag & 0x1F == 0x1F:
        raise ASN1Error("high tag numbers not supported")
    pos += 1
    if pos >= limit:
        raise ASN1Error("truncated (length)")
    lb = data[pos]
    pos += 1
    if lb < 0x80:
        ln = lb
    elif lb == 0x80:
        raise ASN1Error("indefinite length not allowed in DER")
    else:
        nb = lb & 0x7F
        if nb > 4 or pos + nb > limit:
            raise ASN1Error("truncated (long length)")
        ln = int.from_bytes(data[pos:pos + nb], "big")
        if strict and (ln < 0x80 or data[pos] == 0):
            raise ASN1Error("non-minimal length")
        pos += nb
    start = pos
    end = pos + ln
    if end > limit:
        raise ASN1Error("truncated (content)")
    content = data[start:end]
    children = None
    if tag & 0x20:
        children = []
        p = start
        while p < end:
            child, p = _parse(data, p, strict, end)
            children.append(child)
    return Node(tag, content, b"", children), end


def decode(data: bytes, strict: bool = True) -> Node:
    """解码一个完整的 DER 元素（不允许尾随数据）。"""
    data = bytes(data)
    node, end = _parse(data, 0, strict)
    if end != len(data):
        raise ASN1Error("trailing data after DER element (%d bytes)" % (len(data) - end))
    return _fix_raw(node, data, 0)[0]


def _fix_raw(node: Node, data: bytes, pos: int):
    # 重新计算每个节点的 raw（按头部长度）
    hdr = 2 if data[pos + 1] < 0x80 else 2 + (data[pos + 1] & 0x7F)
    end = pos + hdr + len(node.content)
    node.raw = data[pos:end]
    p = pos + hdr
    for ch in node.children:
        _, p = _fix_raw(ch, data, p)
    return node, end


def decode_all(data: bytes, strict: bool = True) -> List[Node]:
    """解码连续的多个 DER 元素。"""
    data = bytes(data)
    out, p = [], 0
    while p < len(data):
        node, end = _parse(data, p, strict)
        _fix_raw(node, data, p)
        out.append(node)
        p = end
    return out
