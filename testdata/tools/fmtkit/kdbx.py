"""KeePass 2.x 数据库（KDBX 3.1）写入与独立读取。

结构（KeePass 2.x KdbxFile，FileVersion 0x00030001）：
  外层头：签名 0x9AA2D903 0xB54BFB67、版本 3.1、TLV 字段（id:1 字节, size:2 字节 LE, data）
      2 CipherID = AES-256（31C1F2E6-BF71-4350-BE58-05216AFC5AFF）
      3 CompressionFlags = 1（gzip）     4 MasterSeed（32 字节）
      5 TransformSeed（32）  6 TransformRounds（uint64）  7 EncryptionIV（16）
      8 ProtectedStreamKey（32）  9 StreamStartBytes（32）  10 InnerRandomStreamID = 2（Salsa20）
      0 EndOfHeader = 0D 0A 0D 0A
  复合密钥 = SHA256(SHA256(password_utf8))
  AES-KDF：以 TransformSeed 为密钥对复合密钥（两个 16 字节块）做 rounds 次 AES-256-ECB，再 SHA256
  主密钥 = SHA256(MasterSeed + transformed)
  负载 = AES-256-CBC(主密钥, EncryptionIV, PKCS#7)(StreamStartBytes + HashedBlockStream(gzip(XML)))
  XML 中 Protected="True" 的值：按文档顺序与 Salsa20 密钥流异或后 base64，
      Salsa20 key = SHA256(ProtectedStreamKey)，nonce = E8 30 09 4B 97 20 5D 2A
  XML <Meta><HeaderHash> = base64(SHA256(外层头全部字节))

所有随机字节（种子、IV、UUID 等）都取自调用方传入的 rng，输出确定。

公共函数：
    kdbx(...)          生成 .kdbx（返回 Artifact）
    read_kdbx(data, password)  独立解密读取器：返回头字段、明文 XML、条目（含明文口令）
    Salsa20            Salsa20/20 流密码（自实现，已用 ECRYPT 向量验证）
"""
from __future__ import annotations

import base64
import datetime as _dt
import hashlib
import random
import struct
import xml.etree.ElementTree as ET
import zlib
from typing import Iterable, Optional

from .aes import AES, cbc_decrypt, cbc_encrypt
from .common import Artifact, DEFAULT_DT, TEST_MARKER, TEST_MARKER_LINE, save, w3cdtf, xml_escape

__all__ = ["kdbx", "read_kdbx", "Salsa20", "aes_kdf", "SIG1", "SIG2", "CIPHER_AES", "SALSA20_NONCE"]

SIG1 = 0x9AA2D903
SIG2 = 0xB54BFB67
VERSION_31 = 0x00030001
CIPHER_AES = bytes.fromhex("31c1f2e6bf714350be5805216afc5aff")
SALSA20_NONCE = bytes.fromhex("E830094B97205D2A")


# ---------------------------------------------------------------------------
# Salsa20/20
# ---------------------------------------------------------------------------

def _rotl(v: int, c: int) -> int:
    return ((v << c) & 0xFFFFFFFF) | (v >> (32 - c))


def _salsa20_block(inp: list) -> bytes:
    x = list(inp)
    for _ in range(10):
        # 列轮
        for a, b, c, d in ((0, 4, 8, 12), (5, 9, 13, 1), (10, 14, 2, 6), (15, 3, 7, 11)):
            x[b] ^= _rotl((x[a] + x[d]) & 0xFFFFFFFF, 7)
            x[c] ^= _rotl((x[b] + x[a]) & 0xFFFFFFFF, 9)
            x[d] ^= _rotl((x[c] + x[b]) & 0xFFFFFFFF, 13)
            x[a] ^= _rotl((x[d] + x[c]) & 0xFFFFFFFF, 18)
        # 行轮
        for a, b, c, d in ((0, 1, 2, 3), (5, 6, 7, 4), (10, 11, 8, 9), (15, 12, 13, 14)):
            x[b] ^= _rotl((x[a] + x[d]) & 0xFFFFFFFF, 7)
            x[c] ^= _rotl((x[b] + x[a]) & 0xFFFFFFFF, 9)
            x[d] ^= _rotl((x[c] + x[b]) & 0xFFFFFFFF, 13)
            x[a] ^= _rotl((x[d] + x[c]) & 0xFFFFFFFF, 18)
    return struct.pack("<16I", *[(x[i] + inp[i]) & 0xFFFFFFFF for i in range(16)])


class Salsa20:
    """Salsa20/20 流密码（32 字节密钥、8 字节 nonce、64 位块计数器从 0 开始）。

    s = Salsa20(key32, nonce8)
    out = s.process(data)   # 加解密相同；多次调用时密钥流连续
    """

    _SIGMA = struct.unpack("<4I", b"expand 32-byte k")

    def __init__(self, key: bytes, nonce: bytes):
        if len(key) != 32 or len(nonce) != 8:
            raise ValueError("Salsa20 需要 32 字节密钥与 8 字节 nonce")
        self._k = struct.unpack("<8I", key)
        self._n = struct.unpack("<2I", nonce)
        self._ctr = 0
        self._buf = b""

    def _next(self) -> bytes:
        s, k, n = self._SIGMA, self._k, self._n
        inp = [s[0], k[0], k[1], k[2], k[3], s[1], n[0], n[1],
               self._ctr & 0xFFFFFFFF, (self._ctr >> 32) & 0xFFFFFFFF, s[2], k[4], k[5], k[6], k[7], s[3]]
        self._ctr += 1
        return _salsa20_block(inp)

    def keystream(self, n: int) -> bytes:
        """取出接下来的 n 字节密钥流。"""
        while len(self._buf) < n:
            self._buf += self._next()
        out, self._buf = self._buf[:n], self._buf[n:]
        return out

    def process(self, data: bytes) -> bytes:
        """与密钥流异或（加密与解密相同）。"""
        ks = self.keystream(len(data))
        return bytes(a ^ b for a, b in zip(data, ks))


# ---------------------------------------------------------------------------
# 密钥派生
# ---------------------------------------------------------------------------

def aes_kdf(composite: bytes, transform_seed: bytes, rounds: int) -> bytes:
    """KeePass AES-KDF：以 transform_seed 为 AES-256 密钥，对 32 字节复合密钥做 rounds 次 ECB 加密，返回 SHA256。"""
    a = AES(transform_seed)
    b1, b2 = composite[:16], composite[16:32]
    for _ in range(rounds):
        b1 = a.encrypt_block(b1)
        b2 = a.encrypt_block(b2)
    return hashlib.sha256(b1 + b2).digest()


def _master_key(password: str, master_seed: bytes, transform_seed: bytes, rounds: int) -> bytes:
    composite = hashlib.sha256(hashlib.sha256(password.encode("utf-8")).digest()).digest()
    return hashlib.sha256(master_seed + aes_kdf(composite, transform_seed, rounds)).digest()


def _hashed_blocks(data: bytes, block_size: int = 1024 * 1024) -> bytes:
    out, idx = [], 0
    for off in range(0, len(data), block_size):
        blk = data[off:off + block_size]
        out.append(struct.pack("<I", idx) + hashlib.sha256(blk).digest() + struct.pack("<I", len(blk)) + blk)
        idx += 1
    out.append(struct.pack("<I", idx) + b"\x00" * 32 + struct.pack("<I", 0))
    return b"".join(out)


def _gzip(data: bytes) -> bytes:
    c = zlib.compressobj(6, zlib.DEFLATED, -15)
    body = c.compress(data) + c.flush()
    # .NET GZipStream 风格的头：MTIME=0、XFL=4、OS=0
    return b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x04\x00" + body + struct.pack(
        "<II", zlib.crc32(data) & 0xFFFFFFFF, len(data) & 0xFFFFFFFF)


# ---------------------------------------------------------------------------
# 写入
# ---------------------------------------------------------------------------

def _b64(b: bytes) -> str:
    return base64.b64encode(b).decode("ascii")


class _Xml:
    def __init__(self):
        self.lines: list = []
        self.depth = 0

    def open(self, tag: str):
        self.lines.append("\t" * self.depth + "<%s>" % tag)
        self.depth += 1

    def close(self, tag: str):
        self.depth -= 1
        self.lines.append("\t" * self.depth + "</%s>" % tag)

    def leaf(self, tag: str, value: Optional[str] = None, attrs: str = ""):
        if value is None or value == "":
            self.lines.append("\t" * self.depth + "<%s%s />" % (tag, attrs))
        else:
            self.lines.append("\t" * self.depth + "<%s%s>%s</%s>" % (tag, attrs, xml_escape(value), tag))


def kdbx(*, password: str, entries: Iterable[dict], rng: random.Random, dt: Optional[_dt.datetime] = None,
         rounds: int = 6000, database_name: str = "示例数据库", description: Optional[str] = None,
         root_group: str = "Database", default_username: str = "", generator: str = "KeePass",
         compress: bool = True, marker: bool = True, path=None) -> Artifact:
    """生成 KeePass KDBX 3.1 数据库（AES-256 + AES-KDF + gzip + Salsa20 内层保护）。

    password        主口令（请写进 manifest 的 password 字段）
    entries         条目列表，每个 dict 可含：
                      title, username, password, url, notes（str）
                      group     子组名（同名归入同一组，按首次出现顺序创建在根组下；省略则放根组）
                      tags      标签字符串（KDBX 3.1 用 ; 或 , 分隔）
                      fields    额外自定义字符串 {key: value}（不保护）
                      protected 额外受保护的自定义字符串 {key: value}（Salsa20 保护）
                      dt        该条目的时间（默认用 dt）
                      icon      IconID（默认 0）
    rng             random.Random：MasterSeed、TransformSeed、IV、ProtectedStreamKey、StreamStartBytes、UUID 全部取自它
    dt              各种时间字段（UTC 存储，naive 按 +08:00）
    rounds          AES-KDF 轮数（默认 6000；KeePass 默认 60000 以上，这里取小值以免纯 Python 太慢）
    database_name   数据库名
    description     数据库描述（marker=True 时会附加测试标记）
    root_group      根组名
    default_username 默认用户名
    generator       <Generator>（KeePass / KeePassXC 等）
    compress        True 为 gzip 压缩（CompressionFlags=1），False 为不压缩
    marker          True 时在数据库描述里加入 TEST_MARKER_LINE
    path            给出时同时写盘
    返回            Artifact(ext="kdbx")；texts 为解密后可抽取的文字（库名、描述、组名、标题、用户名、口令、URL、备注、
                    自定义字段）；meta 含 password、rounds、header 字段（hex）
    """
    dt = DEFAULT_DT if dt is None else dt
    entries = [dict(e) for e in entries]
    rb = lambda n: bytes(rng.getrandbits(8) for _ in range(n))  # noqa: E731
    master_seed, transform_seed, iv = rb(32), rb(32), rb(16)
    psk, ssb = rb(32), rb(32)

    fields = [
        (2, CIPHER_AES),
        (3, struct.pack("<I", 1 if compress else 0)),
        (4, master_seed),
        (5, transform_seed),
        (6, struct.pack("<Q", rounds)),
        (7, iv),
        (8, psk),
        (9, ssb),
        (10, struct.pack("<I", 2)),
        (0, b"\r\n\r\n"),
    ]
    header = struct.pack("<III", SIG1, SIG2, VERSION_31)
    for fid, data in fields:
        header += struct.pack("<BH", fid, len(data)) + data
    header_hash = hashlib.sha256(header).digest()

    salsa = Salsa20(hashlib.sha256(psk).digest(), SALSA20_NONCE)
    t = w3cdtf(dt)
    if description is None:
        description = "%s 的口令库" % database_name
    if marker and TEST_MARKER not in description:
        description = description + " " + TEST_MARKER_LINE
    texts = [database_name, description, root_group]
    if default_username:
        texts.append(default_username)

    root_uuid = rb(16)
    groups: dict = {}
    for e in entries:
        g = e.get("group")
        if g and g not in groups:
            groups[g] = {"uuid": None, "entries": []}
    order = list(groups)
    for g in order:
        groups[g]["uuid"] = rb(16)
    root_entries = []
    for e in entries:
        e["_uuid"] = rb(16)
        (groups[e["group"]]["entries"] if e.get("group") else root_entries).append(e)

    x = _Xml()
    x.open("KeePassFile")
    x.open("Meta")
    x.leaf("Generator", generator)
    x.leaf("HeaderHash", _b64(header_hash))
    x.leaf("DatabaseName", database_name)
    x.leaf("DatabaseNameChanged", t)
    x.leaf("DatabaseDescription", description)
    x.leaf("DatabaseDescriptionChanged", t)
    x.leaf("DefaultUserName", default_username)
    x.leaf("DefaultUserNameChanged", t)
    x.leaf("MaintenanceHistoryDays", "365")
    x.leaf("Color", "")
    x.leaf("MasterKeyChanged", t)
    x.leaf("MasterKeyChangeRec", "-1")
    x.leaf("MasterKeyChangeForce", "-1")
    x.open("MemoryProtection")
    for k, v in (("ProtectTitle", "False"), ("ProtectUserName", "False"), ("ProtectPassword", "True"),
                 ("ProtectURL", "False"), ("ProtectNotes", "False")):
        x.leaf(k, v)
    x.close("MemoryProtection")
    x.leaf("RecycleBinEnabled", "False")
    x.leaf("RecycleBinUUID", _b64(b"\x00" * 16))
    x.leaf("RecycleBinChanged", t)
    x.leaf("EntryTemplatesGroup", _b64(b"\x00" * 16))
    x.leaf("EntryTemplatesGroupChanged", t)
    x.leaf("HistoryMaxItems", "10")
    x.leaf("HistoryMaxSize", "6291456")
    x.leaf("LastSelectedGroup", _b64(root_uuid))
    x.leaf("LastTopVisibleGroup", _b64(root_uuid))
    x.leaf("Binaries", "")
    x.leaf("CustomData", "")
    x.close("Meta")

    def times(tt: str):
        x.open("Times")
        x.leaf("CreationTime", tt)
        x.leaf("LastModificationTime", tt)
        x.leaf("LastAccessTime", tt)
        x.leaf("ExpiryTime", tt)
        x.leaf("Expires", "False")
        x.leaf("UsageCount", "0")
        x.leaf("LocationChanged", tt)
        x.close("Times")

    def write_entry(e: dict):
        tt = w3cdtf(e.get("dt")) if e.get("dt") else t
        x.open("Entry")
        x.leaf("UUID", _b64(e["_uuid"]))
        x.leaf("IconID", str(e.get("icon", 0)))
        x.leaf("ForegroundColor", "")
        x.leaf("BackgroundColor", "")
        x.leaf("OverrideURL", "")
        x.leaf("Tags", e.get("tags", ""))
        times(tt)
        strings = {"Title": (e.get("title", ""), False), "UserName": (e.get("username", ""), False),
                   "Password": (e.get("password", ""), True), "URL": (e.get("url", ""), False),
                   "Notes": (e.get("notes", ""), False)}
        for k, v in (e.get("fields") or {}).items():
            strings[k] = (v, False)
        for k, v in (e.get("protected") or {}).items():
            strings[k] = (v, True)
        for k in sorted(strings, key=lambda s: [ord(c) for c in s]):
            v, prot = strings[k]
            x.open("String")
            x.leaf("Key", k)
            if prot:
                x.leaf("Value", _b64(salsa.process(v.encode("utf-8"))), ' Protected="True"')
            else:
                x.leaf("Value", v)
            x.close("String")
            if v:
                texts.append(v)
        x.open("AutoType")
        x.leaf("Enabled", "True")
        x.leaf("DataTransferObfuscation", "0")
        x.close("AutoType")
        x.leaf("History", "")
        x.close("Entry")

    def write_group(uuid: bytes, name: str, ents: list, icon: str, subs: list):
        x.open("Group")
        x.leaf("UUID", _b64(uuid))
        x.leaf("Name", name)
        x.leaf("Notes", "")
        x.leaf("IconID", icon)
        times(t)
        x.leaf("IsExpanded", "True")
        x.leaf("DefaultAutoTypeSequence", "")
        x.leaf("EnableAutoType", "null")
        x.leaf("EnableSearching", "null")
        x.leaf("LastTopVisibleEntry", _b64(b"\x00" * 16))
        for e in ents:
            write_entry(e)
        for g in subs:
            write_group(groups[g]["uuid"], g, groups[g]["entries"], "48", [])
            texts.append(g)
        x.close("Group")

    x.open("Root")
    write_group(root_uuid, root_group, root_entries, "49", order)
    x.leaf("DeletedObjects", "")
    x.close("Root")
    x.close("KeePassFile")
    xml = '<?xml version="1.0" encoding="utf-8" standalone="yes"?>\r\n' + "\r\n".join(x.lines)
    xml_bytes = xml.encode("utf-8")

    inner = _gzip(xml_bytes) if compress else xml_bytes
    payload = ssb + _hashed_blocks(inner)
    key = _master_key(password, master_seed, transform_seed, rounds)
    data = header + cbc_encrypt(key, iv, payload, pad=True)

    seen, uniq = set(), []
    for s in texts:
        if s and s not in seen:
            seen.add(s)
            uniq.append(s)
    meta = {"password": password, "rounds": rounds, "xml": xml, "format": "KDBX 3.1",
            "header": {"master_seed": master_seed.hex(), "transform_seed": transform_seed.hex(),
                       "encryption_iv": iv.hex(), "protected_stream_key": psk.hex(),
                       "stream_start_bytes": ssb.hex()}}
    art = Artifact(data=data, texts=uniq, ext="kdbx", meta=meta)
    save(art, path)
    return art


# ---------------------------------------------------------------------------
# 独立读取器
# ---------------------------------------------------------------------------

def read_kdbx(data: bytes, password: str) -> dict:
    """独立解密读取 KDBX 3.1（AES-256 / AES-KDF / gzip 或不压缩 / Salsa20 内层流）。

    data      .kdbx 字节
    password  主口令
    返回      dict：header（字段 id -> bytes）、version、xml（明文 XML，受保护值已还原为明文写回）、
              entries（[{group, Title, UserName, Password, URL, Notes, ...}]）、meta（DatabaseName 等）、
              texts（所有可抽取文字）
    出错（签名、版本、口令、哈希块校验、HeaderHash 不符）时抛 ValueError
    """
    import gzip
    s1, s2, ver = struct.unpack("<III", data[:12])
    if s1 != SIG1 or s2 != SIG2:
        raise ValueError("不是 KDBX 文件")
    if ver >> 16 != 3:
        raise ValueError("只支持 KDBX 3.x，文件版本 0x%08X" % ver)
    pos = 12
    hdr: dict = {}
    while True:
        fid = data[pos]
        size = struct.unpack("<H", data[pos + 1:pos + 3])[0]
        hdr[fid] = data[pos + 3:pos + 3 + size]
        pos += 3 + size
        if fid == 0:
            break
    header_bytes = data[:pos]
    if hdr.get(2) != CIPHER_AES:
        raise ValueError("只支持 AES 加密")
    rounds = struct.unpack("<Q", hdr[6])[0]
    composite = hashlib.sha256(hashlib.sha256(password.encode("utf-8")).digest()).digest()
    # 独立实现 KDF（不复用 aes_kdf）
    a = AES(hdr[5])
    blk = [composite[:16], composite[16:]]
    for _ in range(rounds):
        blk = [a.encrypt_block(blk[0]), a.encrypt_block(blk[1])]
    key = hashlib.sha256(hdr[4] + hashlib.sha256(blk[0] + blk[1]).digest()).digest()
    try:
        plain = cbc_decrypt(key, hdr[7], data[pos:], unpad=True)
    except Exception as ex:
        raise ValueError("解密失败（口令错误？）：%s" % ex) from ex
    if plain[:32] != hdr[9]:
        raise ValueError("StreamStartBytes 不符（口令错误或文件损坏）")
    p, idx, chunks = 32, 0, []
    while True:
        bi = struct.unpack("<I", plain[p:p + 4])[0]
        bh = plain[p + 4:p + 36]
        bs = struct.unpack("<I", plain[p + 36:p + 40])[0]
        p += 40
        if bi != idx:
            raise ValueError("块序号错误")
        if bs == 0:
            if bh != b"\x00" * 32:
                raise ValueError("结束块哈希应为全 0")
            break
        b = plain[p:p + bs]
        p += bs
        if hashlib.sha256(b).digest() != bh:
            raise ValueError("块 %d 哈希不符" % idx)
        chunks.append(b)
        idx += 1
    inner = b"".join(chunks)
    comp = struct.unpack("<I", hdr[3])[0]
    xml_bytes = gzip.decompress(inner) if comp == 1 else inner
    root = ET.fromstring(xml_bytes)
    hh = root.findtext("Meta/HeaderHash")
    if hh and base64.b64decode(hh) != hashlib.sha256(header_bytes).digest():
        raise ValueError("HeaderHash 不符")
    if struct.unpack("<I", hdr[10])[0] != 2:
        raise ValueError("只支持 Salsa20 内层流")
    salsa = Salsa20(hashlib.sha256(hdr[8]).digest(), SALSA20_NONCE)
    for v in root.iter("Value"):  # 文档顺序
        if v.get("Protected") == "True":
            raw = base64.b64decode(v.text or "")
            v.text = salsa.process(raw).decode("utf-8")
            v.set("Protected", "True")
    meta = {k: root.findtext("Meta/" + k) for k in ("Generator", "DatabaseName", "DatabaseDescription",
                                                    "DefaultUserName")}
    entries = []
    texts = [t for t in meta.values() if t]

    def walk(g, path):
        name = g.findtext("Name") or ""
        texts.append(name)
        gp = path + [name]
        for e in g.findall("Entry"):
            d = {"group": "/".join(gp)}
            for st in e.findall("String"):
                d[st.findtext("Key")] = st.findtext("Value") or ""
            entries.append(d)
            texts.extend(v for k, v in d.items() if k != "group" and v)
        for sg in g.findall("Group"):
            walk(sg, gp)

    for g in root.findall("Root/Group"):
        walk(g, [])
    return {"version": "%d.%d" % (ver >> 16, ver & 0xFFFF), "header": hdr, "rounds": rounds,
            "xml": ET.tostring(root, encoding="unicode"), "xml_raw": xml_bytes.decode("utf-8"),
            "meta": meta, "entries": entries, "texts": texts}
