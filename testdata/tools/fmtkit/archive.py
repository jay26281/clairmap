"""压缩包格式：zip（含嵌套、GBK 文件名、ZipCrypto 传统加密）、tar / tar.gz / tgz / tar.bz2 / tar.xz、
单文件 gz / bz2 / xz、7z（纯 Python 写 LZMA2 / Copy；也可调用 bsdtar），以及 RAR 5.0（只写存储方式）。

zip 结构完全自己写（不用 zipfile 写入），原因：
  * zipfile 遇到非 ASCII 文件名会强制设置 UTF-8 标志位 0x800，无法生成"GBK 文件名 zip"；
  * zipfile 不支持写入 ZipCrypto 加密条目。
输出确定：条目时间来自 dt，属性固定，加密头随机字节来自调用方的 rng。
注意 deflate 字节流取决于 zlib 实现版本（同一台机器、同一 Python 上两次运行完全一致；
不同 Python 发行版自带的 zlib / zlib-ng 可能导致压缩后字节不同，但解压内容相同）。

公共函数：
    zip_archive(entries, ...)     通用 zip（可选存储/压缩、条目注释、包注释、文件名编码、ZipCrypto）
    gbk_zip(entries, ...)         文件名用 cp936 字节写入、不设 0x800 的 zip
    encrypted_zip(entries, ...)   ZipCrypto（PKWARE 传统加密）zip
    nested_zip(entries, ...)      多层嵌套 zip
    tar_archive(entries, ...)     tar（可选 gz / bz2 / xz 压缩）
    tar_gz(entries, ...)          tar.gz / tgz
    gzip_file / bz2_file / xz_file 单文件压缩
    seven_zip_py(entries, ...)    7z（纯 Python：LZMA2 / Copy，确定性，不需要外部工具）
    seven_zip(entries, ...)       7z（调用 bsdtar，可选更多压缩方法；Windows 自带 C:\\Windows\\System32\\tar.exe）
    rar_store(entries, ...)       RAR 5.0（纯 Python，只用存储方式：不压缩、不加密；确定性）
    find_bsdtar()                 查找可用的 bsdtar，不可用时抛 ToolUnavailable
    ZipCrypto                     ZipCrypto 加解密器（可单独用于核验）
    iter_members(data, ...)       读出一层压缩包的成员（供核验）
    extract_texts(data, ...)      递归解开压缩包并返回文本（供核验）
    entry(name, data, ...)        构造条目 dict 的便捷函数
"""
from __future__ import annotations

import bz2 as _bz2
import datetime as _dt
import hashlib
import io
import lzma as _lzma
import os
import random
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import zlib
from typing import Iterable, Iterator, Optional, Union

from .common import Artifact, DEFAULT_DT, DEFAULT_TZ, TEST_MARKER_LINE, save, zip_dt

__all__ = [
    "ToolUnavailable", "entry", "zip_archive", "gbk_zip", "encrypted_zip", "nested_zip",
    "tar_archive", "tar_gz", "gzip_file", "bz2_file", "xz_file", "gzip_bytes", "seven_zip", "find_bsdtar",
    "seven_zip_py", "ZipCrypto", "iter_members", "extract_texts", "unix_time", "sniff", "SEVENZ_SIG",
    "rar_store", "RAR5_SIG",
]


class ToolUnavailable(RuntimeError):
    """所需外部工具（如 bsdtar）不可用。"""


# ---------------------------------------------------------------------------
# 条目
# ---------------------------------------------------------------------------

def entry(name: str, data: Union[bytes, str, Artifact, None] = b"", *, compress: bool = True,
          dt: Optional[_dt.datetime] = None, comment: Optional[str] = None,
          encrypt: Optional[bool] = None, mode: Optional[int] = None) -> dict:
    """构造一个压缩包条目。

    name      条目路径（用 "/" 分隔；以 "/" 结尾表示目录）
    data      内容：bytes、str（按 UTF-8 编码）或 Artifact（其 texts 会并入压缩包 texts）
    compress  zip 中是否 deflate 压缩（False 为存储 STORED）
    dt        条目时间（默认用压缩包的 dt）
    comment   zip 条目注释
    encrypt   ZipCrypto 时该条目是否加密（默认 True；False 则该条目明文）
    mode      tar 中的权限位（默认文件 0o644、目录 0o755）
    返回      dict，可直接放进 entries
    """
    return {"name": name, "data": data, "compress": compress, "dt": dt, "comment": comment,
            "encrypt": encrypt, "mode": mode}


def _text_of(raw: bytes) -> Optional[str]:
    if not raw:
        return None
    if raw[:2] in (b"\xff\xfe", b"\xfe\xff"):
        try:
            return raw.decode("utf-16")
        except UnicodeDecodeError:
            return None
    for enc in ("utf-8-sig", "gb18030"):
        try:
            s = raw.decode(enc)
        except UnicodeDecodeError:
            continue
        printable = sum(1 for c in s if c.isprintable() or c in "\r\n\t")
        if printable >= 0.95 * len(s):
            return s
        return None
    return None


def _norm(entries: Iterable) -> list:
    out = []
    for e in entries:
        if isinstance(e, dict):
            d = dict(e)
        elif isinstance(e, (tuple, list)):
            d = {"name": e[0], "data": e[1] if len(e) > 1 else b""}
            if len(e) > 2 and isinstance(e[2], dict):
                d.update(e[2])
        else:
            raise TypeError("条目应为 dict 或 (name, data[, opts])")
        name = str(d["name"]).replace("\\", "/")
        data = d.get("data", b"")
        texts: list = []
        if isinstance(data, Artifact):
            texts = list(data.texts)
            raw = data.data
        elif isinstance(data, str):
            raw = data.encode("utf-8")
            texts = [data]
        elif data is None:
            raw = b""
        else:
            raw = bytes(data)
            t = _text_of(raw)
            if t:
                texts = [t]
        is_dir = name.endswith("/")
        if is_dir and raw:
            raise ValueError("目录条目不能有内容：%s" % name)
        out.append({"name": name, "raw": raw, "texts": texts, "is_dir": is_dir,
                    "compress": d.get("compress", True), "dt": d.get("dt"), "comment": d.get("comment"),
                    "encrypt": d.get("encrypt"), "mode": d.get("mode")})
    return out


def _collect_texts(ents: list, extra: Iterable = ()) -> list:
    texts: list = []
    for e in ents:
        texts.append(e["name"].rstrip("/").rsplit("/", 1)[-1])
        texts.append(e["name"])
        if e.get("comment"):
            texts.append(e["comment"])
        texts += e["texts"]
    texts += [t for t in extra if t]
    seen, out = set(), []
    for t in texts:
        if t and t not in seen:
            seen.add(t)
            out.append(t)
    return out


# ---------------------------------------------------------------------------
# ZipCrypto（PKWARE 传统加密，APPNOTE 6.1）
# ---------------------------------------------------------------------------

def _crc_table() -> list:
    tab = []
    for n in range(256):
        c = n
        for _ in range(8):
            c = (c >> 1) ^ 0xEDB88320 if c & 1 else c >> 1
        tab.append(c)
    return tab


_CRCTAB = _crc_table()


class ZipCrypto:
    """ZipCrypto 流加密器。每个条目用一个新实例（密钥状态随数据推进）。

    zc = ZipCrypto(b"password")
    cipher = zc.encrypt(header12 + compressed)
    plain  = ZipCrypto(b"password").decrypt(cipher)
    """

    def __init__(self, password: bytes):
        self.k0, self.k1, self.k2 = 0x12345678, 0x23456789, 0x34567890
        for b in password:
            self._update(b)

    @staticmethod
    def _crc(crc: int, b: int) -> int:
        return (crc >> 8) ^ _CRCTAB[(crc ^ b) & 0xFF]

    def _update(self, b: int) -> None:
        self.k0 = self._crc(self.k0, b)
        self.k1 = (self.k1 + (self.k0 & 0xFF)) & 0xFFFFFFFF
        self.k1 = (self.k1 * 134775813 + 1) & 0xFFFFFFFF
        self.k2 = self._crc(self.k2, (self.k1 >> 24) & 0xFF)

    def _byte(self) -> int:
        t = (self.k2 | 2) & 0xFFFF
        return ((t * (t ^ 1)) >> 8) & 0xFF

    def encrypt(self, data: bytes) -> bytes:
        """加密（明文字节 -> 密文字节）。"""
        out = bytearray(len(data))
        for i, p in enumerate(data):
            out[i] = p ^ self._byte()
            self._update(p)
        return bytes(out)

    def decrypt(self, data: bytes) -> bytes:
        """解密（密文字节 -> 明文字节）。"""
        out = bytearray(len(data))
        for i, c in enumerate(data):
            p = c ^ self._byte()
            out[i] = p
            self._update(p)
        return bytes(out)


# ---------------------------------------------------------------------------
# zip 写入
# ---------------------------------------------------------------------------

def _dos(dtt: tuple) -> tuple:
    y, mo, d, h, mi, s = dtt
    return (h << 11) | (mi << 5) | (s // 2), ((y - 1980) << 9) | (mo << 5) | d


def _deflate(data: bytes, level: int) -> bytes:
    c = zlib.compressobj(level, zlib.DEFLATED, -15)
    return c.compress(data) + c.flush()


def _build_zip(ents: list, *, dt, name_encoding: str, comment: Optional[str], password: Optional[bytes],
               rng: Optional[random.Random], data_descriptor: bool, level: int, unicode_extra: bool,
               made_by: str) -> tuple:
    utf8 = name_encoding.lower().replace("_", "-") in ("utf-8", "utf8")
    base_dt = zip_dt(dt)
    out = io.BytesIO()
    central = []
    infos = []
    for e in ents:
        name = e["name"]
        try:
            nb = name.encode(name_encoding)
        except UnicodeEncodeError as ex:
            raise ValueError("文件名 %r 无法用 %s 编码" % (name, name_encoding)) from ex
        cb = (e["comment"] or "").encode(name_encoding)
        flags = 0
        if utf8 and (any(ord(c) > 0x7F for c in name) or any(ord(c) > 0x7F for c in (e["comment"] or ""))):
            flags |= 0x800
        raw = e["raw"]
        crc = zlib.crc32(raw) & 0xFFFFFFFF
        if e["is_dir"] or not e["compress"] or not raw:
            method, payload = 0, raw
        else:
            method, payload = 8, _deflate(raw, level)
            if level >= 8:
                flags |= 0x02
            elif level == 2:
                flags |= 0x04
            elif level == 1:
                flags |= 0x06
        dtt = zip_dt(e["dt"]) if e["dt"] else base_dt
        dostime, dosdate = _dos(dtt)
        enc = password is not None and not e["is_dir"] and e["encrypt"] is not False
        use_dd = data_descriptor and not e["is_dir"]
        if use_dd:
            flags |= 0x08
        if enc:
            flags |= 0x01
            r = rng if rng is not None else random.Random(hashlib.sha256(nb + raw).digest())
            head = bytes(r.getrandbits(8) for _ in range(11))
            check = (dostime >> 8) & 0xFF if use_dd else (crc >> 24) & 0xFF
            payload = ZipCrypto(password).encrypt(head + bytes([check]) + payload)
        csize, usize = len(payload), len(raw)
        if csize > 0xFFFFFFFE or usize > 0xFFFFFFFE or out.tell() > 0xFFFFFFFE:
            raise ValueError("不支持 Zip64（条目或压缩包超过 4 GiB）")
        extra = b""
        if unicode_extra and not utf8 and any(ord(c) > 0x7F for c in name):
            u = name.encode("utf-8")
            body = b"\x01" + struct.pack("<I", zlib.crc32(nb) & 0xFFFFFFFF) + u
            extra = struct.pack("<HH", 0x7075, len(body)) + body
        need = 20 if (method == 8 or enc or e["is_dir"]) else 10
        offset = out.tell()
        if use_dd:
            lh_crc, lh_cs, lh_us = 0, 0, 0
        else:
            lh_crc, lh_cs, lh_us = crc, csize, usize
        out.write(struct.pack("<IHHHHHIIIHH", 0x04034B50, need, flags, method, dostime, dosdate,
                              lh_crc, lh_cs, lh_us, len(nb), len(extra)))
        out.write(nb)
        out.write(extra)
        out.write(payload)
        if use_dd:
            out.write(struct.pack("<IIII", 0x08074B50, crc, csize, usize))
        if made_by == "unix":
            vmade = (3 << 8) | 20
            mode = e["mode"] if e["mode"] is not None else (0o755 if e["is_dir"] else 0o644)
            ext_attr = ((0o040000 if e["is_dir"] else 0o100000) | mode) << 16 | (0x10 if e["is_dir"] else 0)
        else:
            vmade = 20
            ext_attr = 0x10 if e["is_dir"] else 0x20
        central.append(struct.pack("<IHHHHHHIIIHHHHHII", 0x02014B50, vmade, need, flags, method, dostime,
                                   dosdate, crc, csize, usize, len(nb), len(extra), len(cb), 0, 0, ext_attr,
                                   offset) + nb + extra + cb)
        infos.append({"name": name, "name_bytes": nb, "flags": flags, "method": method, "crc": crc,
                      "compressed_size": csize, "size": usize, "encrypted": enc})
    cd_off = out.tell()
    cd = b"".join(central)
    out.write(cd)
    zc = (comment or "").encode(name_encoding)
    if len(zc) > 0xFFFF or len(ents) > 0xFFFF:
        raise ValueError("包注释过长或条目过多（不支持 Zip64）")
    out.write(struct.pack("<IHHHHIIH", 0x06054B50, 0, 0, len(ents), len(ents), len(cd), cd_off, len(zc)))
    out.write(zc)
    return out.getvalue(), infos


def zip_archive(entries: Iterable, *, dt: Optional[_dt.datetime] = None, comment: Optional[str] = None,
                name_encoding: str = "utf-8", password: Optional[str] = None,
                password_encoding: str = "utf-8", rng: Optional[random.Random] = None,
                data_descriptor: bool = False, compresslevel: int = 6, unicode_extra: bool = False,
                made_by: str = "dos", marker_comment: bool = True, path=None) -> Artifact:
    """生成确定性 zip。

    entries          条目列表：entry(...) 的 dict，或 (name, data[, opts])；data 可为 bytes/str/Artifact
    dt               条目默认时间（DOS 时间，2 秒精度，1980 年以前截为 1980）
    comment          压缩包注释（EOCD 注释，按 name_encoding 编码）
    name_encoding    文件名 / 注释编码：utf-8（非 ASCII 名设置标志位 0x800）或 cp936 / gbk 等（不设 0x800）
    password         给出时用 ZipCrypto 加密所有文件条目（entry(encrypt=False) 的除外）
    password_encoding 口令编码（建议只用 ASCII 口令以保证各解压工具一致）
    rng              ZipCrypto 加密头 11 个随机字节的来源（random.Random）；不给时由条目内容哈希派生（仍确定）
    data_descriptor  True 时设置通用标志位 bit3，本地头 CRC/大小为 0，数据后写数据描述符；
                     ZipCrypto 校验字节随之改为 DOS 时间高字节
    compresslevel    deflate 级别 0-9（通用标志位 bit1/bit2 同步设置）
    unicode_extra    非 UTF-8 文件名时额外写 Info-ZIP Unicode Path 扩展域（0x7075）
    made_by          "dos"（默认，外部属性为 DOS 属性；解压工具按 OEM 代码页解读非 UTF-8 名）或 "unix"
    marker_comment   True 且未给 comment 时，用 TEST_MARKER_LINE 作为包注释
    path             给出时同时写盘
    返回             Artifact(ext="zip")；texts 含条目名、条目注释、包注释、文本类条目内容（Artifact 条目并入其 texts）；
                     meta["entries"] 为每个条目的 name/flags/method/crc/大小/是否加密
    """
    ents = _norm(entries)
    if comment is None and marker_comment:
        comment = TEST_MARKER_LINE
    pwd = password.encode(password_encoding) if password is not None else None
    data, infos = _build_zip(ents, dt=dt, name_encoding=name_encoding, comment=comment, password=pwd, rng=rng,
                             data_descriptor=data_descriptor, level=compresslevel, unicode_extra=unicode_extra,
                             made_by=made_by)
    meta = {"entries": infos, "name_encoding": name_encoding}
    if password is not None:
        meta["password"] = password
        meta["encryption"] = "ZipCrypto"
    art = Artifact(data=data, texts=_collect_texts(ents, [comment]), ext="zip", meta=meta)
    save(art, path)
    return art


def gbk_zip(entries: Iterable, *, encoding: str = "cp936", **kw) -> Artifact:
    """生成 GBK 文件名 zip：文件名按 cp936 字节写入、不设 UTF-8 标志位 0x800、"made by" 为 MS-DOS。

    中文版 Windows 资源管理器与 7-Zip 按系统 OEM 代码页（936）解读，显示正确；
    非中文区域设置的系统会显示乱码，这正是此类样本要测试的情形。
    entries   同 zip_archive
    encoding  文件名编码（cp936 / gbk / gb18030）
    **kw      其余参数同 zip_archive（如 unicode_extra=True 可附加 0x7075 Unicode Path 扩展域）
    返回      Artifact(ext="zip")
    """
    kw.setdefault("made_by", "dos")
    return zip_archive(entries, name_encoding=encoding, **kw)


def encrypted_zip(entries: Iterable, *, password: str, rng: Optional[random.Random] = None, **kw) -> Artifact:
    """生成 ZipCrypto（PKWARE 传统加密）zip。Python zipfile 的 pwd= 参数、7-Zip、unzip、资源管理器均可解开。

    entries   同 zip_archive
    password  口令（请同时写进 manifest 的 password 字段）
    rng       加密头随机字节来源（random.Random），保证确定
    **kw      其余参数同 zip_archive
    返回      Artifact(ext="zip")，meta["password"] 为口令
    """
    return zip_archive(entries, password=password, rng=rng, **kw)


def nested_zip(entries: Iterable, *, depth: int = 2, names: Optional[list] = None,
               outer_entries: Iterable = (), dt: Optional[_dt.datetime] = None, **kw) -> Artifact:
    """生成多层嵌套 zip：最内层装 entries，每层外面再包一层 zip。

    entries        最内层条目
    depth          总层数（≥2；2 表示 外层.zip/inner_1.zip/entries）
    names          由内向外每层被包装时的条目名，长度 depth-1（默认 "nested_level1.zip" ...）
    outer_entries  额外放在最外层的条目（如 说明.txt）
    dt             时间
    **kw           传给每一层 zip_archive 的其余参数（如 name_encoding、password）
    返回           Artifact(ext="zip")，texts 汇总所有层；meta["layers"] 为由外向内的条目路径
    """
    if depth < 2:
        raise ValueError("depth 至少为 2")
    names = names or ["nested_level%d.zip" % i for i in range(1, depth)]
    if len(names) != depth - 1:
        raise ValueError("names 长度应为 depth-1")
    cur = zip_archive(entries, dt=dt, **kw)
    for i, nm in enumerate(names):
        extra = list(outer_entries) if i == len(names) - 1 else []
        cur = zip_archive([entry(nm, cur, compress=False)] + extra, dt=dt, **kw)
    cur.meta["layers"] = list(reversed(names))
    return cur


# ---------------------------------------------------------------------------
# tar / gz / bz2 / xz
# ---------------------------------------------------------------------------

def unix_time(dt: Optional[_dt.datetime] = None) -> int:
    """把 dt（naive 按 +08:00）转成 Unix 时间戳整数。"""
    dt = DEFAULT_DT if dt is None else dt
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=DEFAULT_TZ)
    return int(dt.timestamp())


def gzip_bytes(data: bytes, *, mtime: int = 0, filename: Optional[str] = None, level: int = 9,
               os_byte: int = 255) -> bytes:
    """确定性 gzip（RFC 1952）编码。

    data      原始字节
    mtime     头部 MTIME 字段（Unix 秒；0 表示无时间）
    filename  头部 FNAME 字段（None 则不写；只接受 Latin-1 可编码的名字，建议 ASCII）
    level     deflate 级别；XFL 按 9→2、1→4 设置
    os_byte   头部 OS 字段（255 未知 / 0 FAT / 3 Unix / 11 NTFS）
    返回      gzip 字节
    """
    flg = 0x08 if filename else 0
    xfl = 2 if level >= 9 else (4 if level == 1 else 0)
    head = struct.pack("<BBBBIBB", 0x1F, 0x8B, 8, flg, mtime & 0xFFFFFFFF, xfl, os_byte)
    if filename:
        head += filename.encode("latin-1") + b"\x00"
    return head + _deflate(data, level) + struct.pack("<II", zlib.crc32(data) & 0xFFFFFFFF,
                                                      len(data) & 0xFFFFFFFF)


def _tar_bytes(ents: list, *, dt, fmt: str, uid: int, gid: int, uname: str, gname: str) -> bytes:
    fmts = {"pax": tarfile.PAX_FORMAT, "gnu": tarfile.GNU_FORMAT, "ustar": tarfile.USTAR_FORMAT}
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w", format=fmts[fmt], encoding="utf-8") as tf:
        for e in ents:
            ti = tarfile.TarInfo(e["name"].rstrip("/") if e["is_dir"] else e["name"])
            ti.mtime = unix_time(e["dt"] or dt)
            ti.uid, ti.gid, ti.uname, ti.gname = uid, gid, uname, gname
            if e["is_dir"]:
                ti.type = tarfile.DIRTYPE
                ti.mode = e["mode"] if e["mode"] is not None else 0o755
                tf.addfile(ti)
            else:
                ti.type = tarfile.REGTYPE
                ti.mode = e["mode"] if e["mode"] is not None else 0o644
                ti.size = len(e["raw"])
                tf.addfile(ti, io.BytesIO(e["raw"]))
    return buf.getvalue()


def tar_archive(entries: Iterable, *, dt: Optional[_dt.datetime] = None, compression: Optional[str] = None,
                fmt: str = "pax", uid: int = 0, gid: int = 0, uname: str = "", gname: str = "",
                level: int = 9, gzip_filename: Optional[str] = None, gzip_mtime: Optional[int] = None,
                ext: Optional[str] = None, path=None) -> Artifact:
    """生成确定性 tar（可选外层压缩）。

    entries        条目（同 zip_archive；目录名以 "/" 结尾）
    dt             条目 mtime（整数秒，naive 按 +08:00）
    compression    None / "gz" / "bz2" / "xz"
    fmt            "pax"（默认；非 ASCII 名写 PAX path 记录，UTF-8）/ "gnu" / "ustar"
    uid, gid, uname, gname  固定的属主信息（默认 0/0/空）
    level          压缩级别
    gzip_filename  gz 时头部 FNAME（默认不写）
    gzip_mtime     gz 时头部 MTIME（默认取 dt）
    ext            推荐扩展名（默认 tar / tar.gz / tar.bz2 / tar.xz）
    path           给出时同时写盘
    返回           Artifact；texts 含条目名与文本类条目内容
    """
    ents = _norm(entries)
    raw = _tar_bytes(ents, dt=dt, fmt=fmt, uid=uid, gid=gid, uname=uname, gname=gname)
    if compression is None:
        data, dext = raw, "tar"
    elif compression in ("gz", "gzip"):
        data = gzip_bytes(raw, mtime=unix_time(dt) if gzip_mtime is None else gzip_mtime,
                          filename=gzip_filename, level=level)
        dext = "tar.gz"
    elif compression in ("bz2", "bzip2"):
        data, dext = _bz2.compress(raw, level), "tar.bz2"
    elif compression in ("xz", "lzma"):
        data, dext = _lzma.compress(raw, format=_lzma.FORMAT_XZ, check=_lzma.CHECK_CRC64, preset=min(level, 9)), "tar.xz"
    else:
        raise ValueError("compression 只能是 None/gz/bz2/xz")
    art = Artifact(data=data, texts=_collect_texts(ents), ext=ext or dext,
                   meta={"format": fmt, "compression": compression, "tar_size": len(raw)})
    save(art, path)
    return art


def tar_gz(entries: Iterable, *, ext: str = "tar.gz", **kw) -> Artifact:
    """tar + gzip。ext 可为 "tar.gz" 或 "tgz"；其余参数同 tar_archive。"""
    return tar_archive(entries, compression="gz", ext=ext, **kw)


def _single(data, name: Optional[str]) -> tuple:
    if isinstance(data, Artifact):
        return data.data, list(data.texts)
    if isinstance(data, str):
        return data.encode("utf-8"), [data]
    raw = bytes(data)
    t = _text_of(raw)
    return raw, [t] if t else []


def gzip_file(data, *, filename: Optional[str] = None, dt: Optional[_dt.datetime] = None,
              mtime: Optional[int] = None, level: int = 9, os_byte: int = 255, path=None) -> Artifact:
    """单文件 gzip。

    data      内容（bytes / str / Artifact）
    filename  头部 FNAME（原文件名，建议 ASCII；None 不写）
    dt        头部 MTIME 取自 dt（naive 按 +08:00）；mtime 显式给出时优先（0 表示无时间）
    level     压缩级别
    os_byte   OS 字段
    path      给出时同时写盘
    返回      Artifact(ext="gz")，texts 含文件名与内容文字
    """
    raw, texts = _single(data, filename)
    out = gzip_bytes(raw, mtime=unix_time(dt) if mtime is None else mtime, filename=filename,
                     level=level, os_byte=os_byte)
    art = Artifact(data=out, texts=([filename] if filename else []) + texts, ext="gz",
                   meta={"mtime": unix_time(dt) if mtime is None else mtime, "filename": filename})
    save(art, path)
    return art


def bz2_file(data, *, level: int = 9, path=None) -> Artifact:
    """单文件 bzip2（格式本身不含时间与文件名，天然确定）。返回 Artifact(ext="bz2")。"""
    raw, texts = _single(data, None)
    art = Artifact(data=_bz2.compress(raw, level), texts=texts, ext="bz2")
    save(art, path)
    return art


def xz_file(data, *, preset: int = 6, check: int = _lzma.CHECK_CRC64, path=None) -> Artifact:
    """单文件 xz（.xz 容器，CRC64 校验；不含时间与文件名）。返回 Artifact(ext="xz")。"""
    raw, texts = _single(data, None)
    art = Artifact(data=_lzma.compress(raw, format=_lzma.FORMAT_XZ, check=check, preset=preset),
                   texts=texts, ext="xz")
    save(art, path)
    return art


# ---------------------------------------------------------------------------
# 7z（bsdtar / libarchive）
# ---------------------------------------------------------------------------

SEVENZ_SIG = b"7z\xbc\xaf\x27\x1c"
_PROBE_CACHE: dict = {}


def _candidates(tar_exe: Optional[str]) -> list:
    if tar_exe:
        return [tar_exe if os.path.isfile(tar_exe) else (shutil.which(tar_exe) or tar_exe)]
    c = []
    if os.name == "nt":
        root = os.environ.get("SystemRoot") or os.environ.get("windir") or r"C:\Windows"
        c.append(os.path.join(root, "System32", "tar.exe"))
        c.append(os.path.join(root, "Sysnative", "tar.exe"))  # 32 位 Python 在 64 位 Windows 上看到的 System32
    for n in ("bsdtar", "tar"):
        p = shutil.which(n)
        if p:
            c.append(p)
    seen, out = set(), []
    for p in c:
        if p not in seen:
            seen.add(p)
            out.append(p)
    return out


def _run(cmd: list, cwd: Optional[str] = None, timeout: int = 60) -> subprocess.CompletedProcess:
    kw = {}
    if os.name == "nt":
        kw["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    return subprocess.run(cmd, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, timeout=timeout, **kw)


def _probe(exe: str) -> tuple:
    """返回 (ok, 说明)。先看 --version 是否为 bsdtar/libarchive，再实际打包一个小 7z 检查签名。"""
    if exe in _PROBE_CACHE:
        return _PROBE_CACHE[exe]
    res = (False, "")
    try:
        if not os.path.isfile(exe):
            res = (False, "%s 不存在" % exe)
        else:
            v = _run([exe, "--version"], timeout=20)
            ver = (v.stdout + v.stderr).decode("utf-8", "replace").strip()
            if "bsdtar" not in ver.lower() and "libarchive" not in ver.lower():
                res = (False, "%s 不是 bsdtar（--version: %s）" % (exe, ver.splitlines()[0] if ver else "?"))
            else:
                with tempfile.TemporaryDirectory(prefix="fmtkit7zp_") as td:
                    with open(os.path.join(td, "in.tar"), "wb") as f:
                        f.write(_tar_bytes(_norm([("probe.txt", b"probe")]), dt=None, fmt="pax", uid=0, gid=0,
                                           uname="", gname=""))
                    r = _run([exe, "--format", "7zip", "-cf", "out.7z", "@in.tar"], cwd=td, timeout=30)
                    op = os.path.join(td, "out.7z")
                    if r.returncode == 0 and os.path.isfile(op):
                        with open(op, "rb") as f:
                            head = f.read(6)
                        if head == SEVENZ_SIG:
                            res = (True, ver.splitlines()[0])
                        else:
                            res = (False, "%s 生成的文件不是 7z（签名 %s）" % (exe, head.hex()))
                    else:
                        res = (False, "%s 不支持 --format 7zip：%s" % (
                            exe, r.stderr.decode("utf-8", "replace").strip()[:200]))
    except (OSError, subprocess.SubprocessError) as ex:
        res = (False, "%s 无法运行：%s" % (exe, ex))
    _PROBE_CACHE[exe] = res
    return res


def find_bsdtar(tar_exe: Optional[str] = None) -> str:
    """查找支持 --format 7zip 的 bsdtar。

    查找顺序：tar_exe 参数 → Windows 的 %SystemRoot%\\System32\\tar.exe → PATH 中的 bsdtar → PATH 中的 tar。
    每个候选先检查 `--version` 含 bsdtar/libarchive，再实际打包一个小 7z 并核对签名。
    tar_exe  显式指定的可执行文件路径
    返回     可用的可执行文件路径；都不可用时抛 ToolUnavailable（消息里列出每个候选失败原因）
    """
    reasons = []
    for exe in _candidates(tar_exe):
        ok, why = _probe(exe)
        if ok:
            return exe
        reasons.append(why)
    raise ToolUnavailable("找不到支持 --format 7zip 的 bsdtar（libarchive）。" +
                          ("；".join(reasons) if reasons else "PATH 中没有 bsdtar/tar") +
                          "。Windows 10/11 自带 C:\\Windows\\System32\\tar.exe 即可。")


def seven_zip(entries: Iterable, *, dt: Optional[_dt.datetime] = None, compression: Optional[str] = None,
              level: Optional[int] = None, tar_exe: Optional[str] = None, timeout: int = 120,
              verify: bool = True, path=None) -> Artifact:
    """调用 bsdtar 生成 7z。

    做法：先用 tar_archive 在临时目录生成一个确定性的 PAX tar（mtime 取 dt，uid/gid=0，无 atime/ctime），
    再执行  bsdtar --format 7zip [--options 7zip:compression=...,7zip:compression-level=N] -cf out.7z @in.tar
    让 bsdtar 从 tar 读条目（"@archive" 语法），从而不读取任何文件系统时间戳 / 属主，避免不确定性。
    7z 的确定性因此只取决于 bsdtar/libarchive 版本及其压缩库；同一台机器上重复运行字节一致。

    entries      条目（同 zip_archive）
    dt           条目修改时间
    compression  None（bsdtar 默认：有 liblzma 时为 lzma1，否则 bzip2 → deflate → copy；Windows 自带
                 tar.exe 3.5.2 未链接 liblzma，默认为 bzip2）或 "copy"/"deflate"/"bzip2"/"lzma1"/"lzma2"/"ppmd"
    level        7zip:compression-level（0-9），None 不指定
    tar_exe      bsdtar 路径（默认自动查找，见 find_bsdtar）
    timeout      子进程超时秒数
    verify       True 时检查签名，并用 bsdtar -tf 列出条目数核对
    path         给出时同时写盘
    返回         Artifact(ext="7z")；bsdtar 不可用时抛 ToolUnavailable，bsdtar 报错时抛 RuntimeError
    """
    exe = find_bsdtar(tar_exe)
    ents = _norm(entries)
    tar = _tar_bytes(ents, dt=dt, fmt="pax", uid=0, gid=0, uname="", gname="")
    opts = []
    if compression:
        opts.append("7zip:compression=%s" % compression)
    if level is not None:
        opts.append("7zip:compression-level=%d" % int(level))
    with tempfile.TemporaryDirectory(prefix="fmtkit7z_") as td:
        with open(os.path.join(td, "in.tar"), "wb") as f:
            f.write(tar)
        cmd = [exe, "--format", "7zip"]
        if opts:
            cmd += ["--options", ",".join(opts)]
        cmd += ["-cf", "out.7z", "@in.tar"]
        r = _run(cmd, cwd=td, timeout=timeout)
        op = os.path.join(td, "out.7z")
        if r.returncode != 0 or not os.path.isfile(op):
            raise RuntimeError("bsdtar 生成 7z 失败（%s）：%s" % (" ".join(cmd), r.stderr.decode("utf-8", "replace")))
        with open(op, "rb") as f:
            data = f.read()
        if verify:
            if data[:6] != SEVENZ_SIG:
                raise RuntimeError("bsdtar 输出不是 7z（签名 %s）" % data[:6].hex())
            lr = _run([exe, "-tf", "out.7z"], cwd=td, timeout=timeout)
            n = len([ln for ln in lr.stdout.splitlines() if ln.strip()])
            if lr.returncode != 0 or n != len(ents):
                raise RuntimeError("bsdtar -tf 列出 %d 个条目，应为 %d：%s" % (
                    n, len(ents), lr.stderr.decode("utf-8", "replace")))
    art = Artifact(data=data, texts=_collect_texts(ents), ext="7z",
                   meta={"tool": exe, "command": cmd, "compression": compression})
    save(art, path)
    return art


# ---------------------------------------------------------------------------
# 7z 纯 Python 写入（不依赖 bsdtar；LZMA2 或 Copy，单个 solid 文件夹，未压缩头）
# ---------------------------------------------------------------------------

def _7z_num(n: int) -> bytes:
    """7z 的变长 UINT64：首字节高位 k 个 1 表示后跟 k 个字节（小端），首字节余下位放高位部分。"""
    if n < 0:
        raise ValueError("7z 数值不能为负")
    for k in range(8):
        if (n >> (8 * k)) < (1 << (7 - k)):
            first = (0xFF00 >> k) & 0xFF | (n >> (8 * k))
            return bytes([first]) + n.to_bytes(8, "little")[:k]
    return b"\xff" + n.to_bytes(8, "little")


def _7z_filetime(dt: _dt.datetime) -> int:
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=DEFAULT_TZ)
    epoch = _dt.datetime(1601, 1, 1, tzinfo=_dt.timezone.utc)
    return int((dt - epoch).total_seconds()) * 10_000_000


def _lzma2_dict_prop(dict_size: int) -> int:
    for p in range(41):
        if ((2 | (p & 1)) << (p // 2 + 11)) >= dict_size:
            return p
    return 40


def seven_zip_py(entries: Iterable, *, dt: Optional[_dt.datetime] = None, method: str = "lzma2",
                 preset: int = 6, path=None) -> Artifact:
    """纯 Python 生成 7z（确定性：相同条目、dt、method 字节完全一致）。

    method  "lzma2"（默认，标准库 lzma 的原始 LZMA2 流，字典 1 MiB）或 "copy"（不压缩）
    条目    同 zip_archive；目录与空文件写为 EmptyStream / EmptyFile 属性
    7-Zip、bsdtar、extract.SevenZip 均可读取。不支持 7zAES 加密（加密 7z 用 seven_zip 调用外部工具）。
    """
    dt = dt or DEFAULT_DT
    ents = _norm(entries)
    names, payloads, is_dir = [], [], []
    for e in ents:
        nm = e["name"].replace("\\", "/")
        d = nm.endswith("/")
        names.append(nm.rstrip("/"))
        is_dir.append(d)
        payloads.append(b"" if d else e["raw"])
    streams = [p for p, d in zip(payloads, is_dir) if not d and p]
    unpacked = b"".join(streams)
    if method == "copy":
        coder = b"\x01\x00"                       # id 长度 1，id 00（Copy），无属性
        packed = unpacked
    elif method == "lzma2":
        dsz = 1 << 20
        packed = _lzma.compress(unpacked, format=_lzma.FORMAT_RAW,
                                filters=[{"id": _lzma.FILTER_LZMA2, "preset": preset, "dict_size": dsz}]) if unpacked else b""
        coder = b"\x21\x21\x01" + bytes([_lzma2_dict_prop(dsz)])   # 0x20=有属性 | id 长度 1；id 21；属性 1 字节
    else:
        raise ValueError("method 只能是 lzma2 / copy")
    h = bytearray(b"\x01")                         # kHeader
    if streams:
        h += b"\x04"                               # kMainStreamsInfo
        h += b"\x06" + _7z_num(0) + _7z_num(1) + b"\x09" + _7z_num(len(packed)) + b"\x00"   # PackInfo
        h += b"\x07\x0b" + _7z_num(1) + b"\x00"    # UnPackInfo / Folder ×1 / 非外部
        h += _7z_num(1) + coder                    # 1 个 coder
        h += b"\x0c" + _7z_num(len(unpacked)) + b"\x00"
        h += b"\x08\x0d" + _7z_num(len(streams))   # SubStreamsInfo
        if len(streams) > 1:
            h += b"\x09" + b"".join(_7z_num(len(x)) for x in streams[:-1])
        h += b"\x0a\x01" + b"".join(struct.pack("<I", zlib.crc32(x) & 0xFFFFFFFF) for x in streams)
        h += b"\x00\x00"
    h += b"\x05" + _7z_num(len(names))             # kFilesInfo

    def prop(pid: int, body: bytes):
        h.extend(bytes([pid]) + _7z_num(len(body)) + body)

    def bitfield(flags):
        out = bytearray((len(flags) + 7) // 8)
        for i, f in enumerate(flags):
            if f:
                out[i // 8] |= 0x80 >> (i % 8)
        return bytes(out)

    empty = [d or not p for p, d in zip(payloads, is_dir)]
    if any(empty):
        prop(0x0E, bitfield(empty))                            # kEmptyStream
        empties = [i for i, x in enumerate(empty) if x]
        prop(0x0F, bitfield([not is_dir[i] for i in empties]))  # kEmptyFile
    prop(0x11, b"\x00" + b"".join(n.encode("utf-16-le") + b"\x00\x00" for n in names))  # kName
    ft = _7z_filetime(dt)
    prop(0x14, b"\x01\x00" + struct.pack("<Q", ft) * len(names))                       # kMTime
    prop(0x15, b"\x01\x00" + b"".join(struct.pack("<I", 0x10 if d else 0x20) for d in is_dir))  # kWinAttributes
    h += b"\x00\x00"                               # kEnd FilesInfo / kEnd Header
    hdr = bytes(h)
    tail = struct.pack("<QQI", len(packed), len(hdr), zlib.crc32(hdr) & 0xFFFFFFFF)
    data = SEVENZ_SIG + b"\x00\x04" + struct.pack("<I", zlib.crc32(tail) & 0xFFFFFFFF) + tail + packed + hdr
    art = Artifact(data=data, texts=_collect_texts(ents), ext="7z",
                   meta={"tool": "fmtkit.archive.seven_zip_py", "method": method})
    save(art, path)
    return art


# ---------------------------------------------------------------------------
# RAR 5.0（只写存储方式；移植自桌面端 fmtkit.archive.rar_store）
# ---------------------------------------------------------------------------

RAR5_SIG = b"Rar!\x1a\x07\x01\x00"
RAR4_SIG = b"Rar!\x1a\x07\x00"


def _rar_vint(n: int) -> bytes:
    """RAR 5.0 变长整数：每字节放 7 位（小端），最高位为 1 表示后面还有字节。"""
    if n < 0:
        raise ValueError("RAR 数值不能为负")
    out = bytearray()
    while True:
        b, n = n & 0x7F, n >> 7
        out.append(b | (0x80 if n else 0))
        if not n:
            return bytes(out)


def _rar_block(header: bytes, data: bytes = b"") -> bytes:
    """一个 RAR 5.0 块：头 CRC32（覆盖"头大小"字段与头内容）、头大小、头内容，后接数据区。"""
    size = _rar_vint(len(header))
    return struct.pack("<I", zlib.crc32(size + header) & 0xFFFFFFFF) + size + header + data


def rar_store(entries: Iterable, *, dt: Optional[_dt.datetime] = None, path=None) -> Artifact:
    """RAR 5.0 压缩包，只用存储方式（不压缩、不加密、非固实、单卷），输出确定。

    RAR 的压缩算法不公开，因此只写存储方式；块结构按 RARLAB 公开的 RAR 5.0 格式说明。
    entries  同 zip_archive；以 "/" 结尾的条目写成目录；成员名按 UTF-8 写入（中文名可用）
    dt       条目修改时间（默认 DEFAULT_DT；条目自己的 dt 优先），写成 Unix 时间
    7-Zip、WinRAR、bsdtar（libarchive 3.4 起）均可读取；独立读取器是 extract.rar5_store_members。
    """
    dt = dt or DEFAULT_DT
    ents = _norm(entries)
    out = bytearray(RAR5_SIG)
    out += _rar_block(_rar_vint(1) + _rar_vint(0) + _rar_vint(0))    # 主头：类型 1，无头标志，归档标志 0
    for e in ents:
        name = e["name"].rstrip("/").encode("utf-8")
        mtime = struct.pack("<I", unix_time(e["dt"] or dt) & 0xFFFFFFFF)
        tail = _rar_vint(0) + _rar_vint(0) + _rar_vint(len(name)) + name  # 存储方式、主机 Windows、名字
        # 头标志总带"有数据区"（目录与空文件的数据区长度为 0）：libarchive 的 RAR5 读取器要求文件头带这个标志
        if e["is_dir"]:
            # 文件标志：目录 | 带 Unix 时间；解包大小 0；Windows 目录属性
            out += _rar_block(_rar_vint(2) + _rar_vint(0x0002) + _rar_vint(0) + _rar_vint(0x0001 | 0x0002)
                              + _rar_vint(0) + _rar_vint(0x10) + mtime + tail)
            continue
        body = e["raw"]
        crc = struct.pack("<I", zlib.crc32(body) & 0xFFFFFFFF)
        # 文件标志：带 Unix 时间 | 带 CRC32；解包大小；Windows 归档属性
        out += _rar_block(_rar_vint(2) + _rar_vint(0x0002) + _rar_vint(len(body)) + _rar_vint(0x0002 | 0x0004)
                          + _rar_vint(len(body)) + _rar_vint(0x20) + mtime + crc + tail, body)
    out += _rar_block(_rar_vint(5) + _rar_vint(0) + _rar_vint(0))    # 结束头
    art = Artifact(data=bytes(out), texts=_collect_texts(ents), ext="rar",
                   meta={"tool": "fmtkit.archive.rar_store", "method": "store"})
    save(art, path)
    return art


# ---------------------------------------------------------------------------
# 读取（核验用）
# ---------------------------------------------------------------------------

def _zip_name(zi) -> str:
    if zi.flag_bits & 0x800:
        return zi.filename
    try:
        b = zi.filename.encode("cp437")
    except UnicodeEncodeError:
        return zi.filename
    for enc in ("utf-8", "cp936"):
        try:
            return b.decode(enc)
        except UnicodeDecodeError:
            pass
    return zi.filename


def sniff(data: bytes) -> Optional[str]:
    """按魔数判断压缩格式：zip / gz / bz2 / xz / 7z / rar / tar，未知返回 None。"""
    if data[:4] in (b"PK\x03\x04", b"PK\x05\x06"):
        return "zip"
    if data[:8] == RAR5_SIG or data[:7] == RAR4_SIG:
        return "rar"
    if data[:2] == b"\x1f\x8b":
        return "gz"
    if data[:3] == b"BZh":
        return "bz2"
    if data[:6] == b"\xfd7zXZ\x00":
        return "xz"
    if data[:6] == SEVENZ_SIG:
        return "7z"
    if len(data) >= 512 and data[257:262] == b"ustar":
        return "tar"
    return None


def iter_members(data: bytes, *, password: Optional[str] = None, name: str = "") -> Iterator[tuple]:
    """读出一层压缩包的成员 (成员名, 字节)。目录条目跳过。

    data      压缩包字节
    password  ZipCrypto 口令（用 zipfile 的 pwd= 解密）
    name      外层文件名（gz/bz2/xz 无 FNAME 时用它去掉扩展名作为成员名）
    支持 zip / tar / gz / bz2 / xz / rar（RAR 5.0 存储方式，用 extract.rar5_store_members）；
    7z 需要 bsdtar（不可用时抛 ToolUnavailable）；rar 遇到压缩或加密成员时抛 ValueError
    """
    import zipfile
    kind = sniff(data)
    if kind == "zip":
        with zipfile.ZipFile(io.BytesIO(data)) as zf:
            for zi in zf.infolist():
                if zi.is_dir():
                    continue
                pwd = password.encode("utf-8") if (password and zi.flag_bits & 1) else None
                yield _zip_name(zi), zf.read(zi, pwd=pwd)
    elif kind == "tar":
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as tf:
            for ti in tf.getmembers():
                if ti.isfile():
                    yield ti.name, tf.extractfile(ti).read()
    elif kind == "gz":
        import gzip
        fname = None
        if data[3] & 0x08:
            off = 10
            if data[3] & 0x04:
                off += 2 + struct.unpack("<H", data[10:12])[0]
            end = data.index(b"\x00", off)
            fname = data[off:end].decode("latin-1")
        base = name.rsplit("/", 1)[-1]
        mname = fname or (base[:-3] if base.endswith(".gz") else (base[:-4] + ".tar" if base.endswith(".tgz") else base + ".out"))
        yield mname, gzip.decompress(data)
    elif kind == "bz2":
        base = name.rsplit("/", 1)[-1]
        yield (base[:-4] if base.endswith(".bz2") else base + ".out"), _bz2.decompress(data)
    elif kind == "xz":
        base = name.rsplit("/", 1)[-1]
        yield (base[:-3] if base.endswith(".xz") else base + ".out"), _lzma.decompress(data)
    elif kind == "7z":
        exe = find_bsdtar()
        with tempfile.TemporaryDirectory(prefix="fmtkit7zr_") as td:
            with open(os.path.join(td, "in.7z"), "wb") as f:
                f.write(data)
            r = _run([exe, "--format", "pax", "-cf", "out.tar", "@in.7z"], cwd=td)
            if r.returncode != 0:
                raise RuntimeError(r.stderr.decode("utf-8", "replace"))
            with open(os.path.join(td, "out.tar"), "rb") as f:
                yield from iter_members(f.read())
    elif kind == "rar":
        from .extract import rar5_store_members
        yield from rar5_store_members(data)
    else:
        raise ValueError("不是可识别的压缩包")


def extract_texts(data: bytes, *, password: Optional[str] = None, name: str = "", max_depth: int = 8) -> list:
    """递归解开压缩包（含嵌套），返回成员名与可解码的文本内容（eml/mht 成员用 mail.parse_texts 解析 MIME）。

    data       压缩包字节
    password   ZipCrypto 口令（各层共用）
    name       文件名（用于推断 gz/bz2/xz 成员名）
    max_depth  最大递归层数
    返回       文本列表
    """
    out: list = []

    def rec(d: bytes, nm: str, depth: int):
        for mn, mb in iter_members(d, password=password, name=nm):
            out.append(mn)
            if depth < max_depth and sniff(mb) is not None:
                rec(mb, mn, depth + 1)
                continue
            if mb[:2] == b"PK" or sniff(mb):
                continue
            if mn.lower().endswith((".eml", ".mht", ".mhtml")) or mb[:4096].find(b"\r\nMIME-Version:") >= 0:
                try:
                    from .mail import parse_texts
                    out.extend(parse_texts(mb))
                    continue
                except Exception:
                    pass
            t = _text_of(mb)
            if t:
                out.append(t)

    rec(data, name, 0)
    return out
