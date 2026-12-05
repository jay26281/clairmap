"""独立的格式嗅探与文本抽取器（validate / coverage 使用）。

设计原则：
* 只依赖 Python 标准库（AES/RC4 用 fmtkit.aes），**不复用任何 fmtkit 写入器代码**——
  这样 validate 才能独立地核对写入器产物，而不是"自己验证自己"。
* 抽取尽量全：正文、隐藏内容、批注、属性、文件名、附件、嵌套压缩包、宏源码等。
* 抽取出的文本只用于"子串匹配"核验，不做模糊匹配；抽取时可以产生多个变体
  （例如 XML 文本节点直接拼接 / 按换行拼接），变体只会增加真实出现过的文本。

主要入口：
    sniff(data, name="") -> str               真实格式（kind）
    extract(data, name="", password=None)    -> Extraction
    normalize(s) -> str                      匹配用规范化（NFC + 空白折叠）

Extraction 字段：
    texts         抽取出的文本片段列表
    issues        [(类别, 详情)]  抽取过程中发现的结构问题（validate 作为错误报告）
    unverifiable  [详情]          无法抽取/核验的部分（如缺口令、缺外部工具）
    encrypted     是否检测到加密
    decrypted     加密内容是否成功解开
    kind          顶层文件的真实格式
    members       [(成员路径, kind, 大小)] 递归访问到的嵌套成员
"""
from __future__ import annotations

import base64
import binascii
import bz2
import gzip
import hashlib
import html
import io
import json
import lzma
import os
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import unicodedata
import urllib.parse
import zipfile
import zlib
from typing import Callable, Dict, List, Optional, Tuple
from xml.etree import ElementTree as ET

__all__ = [
    "Extraction", "sniff", "extract", "normalize", "contains", "decode_text",
    "CFB", "CFBError", "read_zip_members", "pdf_xref_problems", "PDFDoc", "PDFError",
    "xml_texts", "ovba_decompress", "lzfu_decompress", "rtf_text", "der_strings",
    "SevenZip", "SevenZipError", "find_7z_tool", "TEXT_KINDS", "IMAGE_KINDS",
]

TEXT_KINDS = frozenset({"text", "xml", "html", "json", "mime", "drawio", "pem", "ppk"})
IMAGE_KINDS = frozenset({"png", "jpeg", "gif", "bmp", "tiff", "webp"})

MAX_DEPTH = 10
MAX_TOTAL = 400 * 1024 * 1024   # 递归解压的总字节上限（防 zip 炸弹）


# ===========================================================================
# 规范化与匹配
# ===========================================================================

_WS_RE = re.compile(r"\s+")


def normalize(s: str) -> str:
    """匹配用规范化：Unicode NFC + 把任意连续空白（含全角空格、NBSP、换行）折叠为一个空格。"""
    s = unicodedata.normalize("NFC", str(s))
    return _WS_RE.sub(" ", s).strip()


def contains(corpus_norm: str, value: str) -> bool:
    """严格子串匹配（两侧都先 normalize）。空值永不匹配。"""
    v = normalize(value)
    return bool(v) and v in corpus_norm


# ===========================================================================
# 结果容器
# ===========================================================================

class Extraction:
    def __init__(self, password: Optional[str] = None, member_hook: Optional[Callable] = None,
                 skip_unavailable: bool = False):
        self.texts: List[str] = []
        self.issues: List[Tuple[str, str]] = []
        self.unverifiable: List[str] = []
        self.encrypted = False
        self.decrypted = False
        self.encrypted_parts: List[str] = []   # 未能解开的加密部分
        self.kind = ""
        self.members: List[Tuple[str, str, int]] = []
        self.password = password
        self.member_hook = member_hook
        self.skip_unavailable = skip_unavailable
        self.total = 0
        self.notes: List[str] = []

    # 文本
    def add(self, *ss) -> None:
        for s in ss:
            if s is None:
                continue
            if isinstance(s, bytes):
                s = s.decode("utf-8", "replace")
            s = str(s)
            if s.strip():
                self.texts.append(s)

    def issue(self, cat: str, detail: str) -> None:
        self.issues.append((cat, detail))

    def unver(self, detail: str) -> None:
        self.unverifiable.append(detail)

    def corpus(self) -> str:
        return normalize("\n".join(self.texts))

    def passwords(self) -> List[str]:
        out = []
        if self.password is not None:
            out.append(self.password)
        return out


# ===========================================================================
# 文本解码
# ===========================================================================

_BOMS = [
    (b"\xef\xbb\xbf", "utf-8"),
    (b"\xff\xfe\x00\x00", "utf-32-le"),
    (b"\x00\x00\xfe\xff", "utf-32-be"),
    (b"\xff\xfe", "utf-16-le"),
    (b"\xfe\xff", "utf-16-be"),
]


def detect_bom(data: bytes) -> Optional[Tuple[str, int]]:
    for bom, enc in _BOMS:
        if data.startswith(bom):
            return enc, len(bom)
    return None


def _looks_utf16_nobom(data: bytes) -> Optional[str]:
    """无 BOM 的 UTF-16：偶数长度且大量 NUL 交替出现。"""
    if len(data) < 4 or len(data) % 2:
        return None
    sample = data[:4096]
    ev = sample[0::2].count(0)
    od = sample[1::2].count(0)
    half = len(sample) // 2
    if od > half * 0.3 and ev < half * 0.05:
        return "utf-16-le"
    if ev > half * 0.3 and od < half * 0.05:
        return "utf-16-be"
    return None


def decode_text(data: bytes) -> Optional[Tuple[str, str]]:
    """按 BOM → UTF-8 → UTF-16(无 BOM) → GB18030 顺序严格解码；都失败返回 None。

    返回 (文本, 编码名)。
    """
    b = detect_bom(data)
    if b:
        enc, n = b
        try:
            return data[n:].decode(enc), enc + "-bom"
        except UnicodeDecodeError:
            return None
    try:
        s = data.decode("utf-8")
        if "\x00" not in s:
            return s, "utf-8"
    except UnicodeDecodeError:
        pass
    u16 = _looks_utf16_nobom(data)
    if u16:
        try:
            return data.decode(u16), u16
        except UnicodeDecodeError:
            pass
    try:
        s = data.decode("gb18030")
        if "\x00" not in s:
            return s, "gb18030"
    except UnicodeDecodeError:
        pass
    return None


def _is_texty(s: str) -> bool:
    if not s:
        return True
    bad = sum(1 for ch in s[:20000] if (ord(ch) < 32 and ch not in "\t\r\n\x0c\x1b") or ch == "�")
    return bad <= max(2, len(s[:20000]) // 200)


_PRINT_RUN = re.compile(r"[^\x00-\x08\x0b\x0e-\x1f\x7f�\ud800-\udfff]{2,}")


def scan_strings(data: bytes, min_len: int = 2) -> List[str]:
    """扫描二进制里的可读字符串：UTF-16LE（两种对齐）、UTF-8、GB18030、Latin-1。"""
    out: List[str] = []
    if not data:
        return out
    n = len(data)
    for off in (0, 1):
        end = n - ((n - off) % 2)
        if end - off >= 4:
            s = data[off:end].decode("utf-16-le", "replace")
            out.extend(m.group(0) for m in _PRINT_RUN.finditer(s) if len(m.group(0).strip()) >= min_len)
    for enc in ("utf-8", "gb18030", "latin-1"):
        s = data.decode(enc, "replace")
        out.extend(m.group(0) for m in _PRINT_RUN.finditer(s) if len(m.group(0).strip()) >= min_len)
    return out


def html_to_text(s: str) -> str:
    s = re.sub(r"(?s)<!--.*?-->", " ", s)
    s = re.sub(r"(?i)<br\s*/?>|</p\s*>|</div\s*>|</tr\s*>|</li\s*>", "\n", s)
    s = re.sub(r"(?s)<[^>]*>", "", s)
    return html.unescape(s)


# ===========================================================================
# 嗅探
# ===========================================================================

def _zip_names(data: bytes) -> Optional[List[str]]:
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as zf:
            return [i.filename for i in zf.infolist()]
    except Exception:
        return None


def _zip_read_plain(data: bytes, name: str) -> Optional[bytes]:
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as zf:
            return zf.read(name)
    except Exception:
        return None


def _sniff_zip(data: bytes) -> str:
    names = _zip_names(data)
    if names is None:
        return "zip"
    s = set(names)
    if "[Content_Types].xml" in s:
        ct = _zip_read_plain(data, "[Content_Types].xml") or b""
        ctl = ct.decode("utf-8", "replace").lower()
        if "word/document.xml" in s or any(n.startswith("word/") for n in s):
            return "docm" if "macroenabled" in ctl else "docx"
        if "xl/workbook.xml" in s:
            return "xlsm" if "macroenabled" in ctl else "xlsx"
        if "xl/workbook.bin" in s:
            return "xlsb"
        if "ppt/presentation.xml" in s:
            return "pptm" if "macroenabled" in ctl else "pptx"
        if "visio/document.xml" in s:
            return "vsdm" if "macroenabled" in ctl else "vsdx"
        return "ooxml"
    if names and names[0] == "mimetype":
        mt = (_zip_read_plain(data, "mimetype") or b"").decode("ascii", "replace").strip()
        return {
            "application/vnd.oasis.opendocument.text": "odt",
            "application/vnd.oasis.opendocument.spreadsheet": "ods",
            "application/vnd.oasis.opendocument.presentation": "odp",
            "application/vnd.oasis.opendocument.graphics": "odg",
            "application/epub+zip": "epub",
        }.get(mt, "odf")
    if "OFD.xml" in s:
        return "ofd"
    if "META-INF/manifest.xml" in s and "content.xml" in s:
        return "odf"
    if "META-INF/MANIFEST.MF" in s:
        return "jar"
    return "zip"


def _sniff_cfb(data: bytes) -> str:
    try:
        c = CFB(data)
    except Exception:
        return "cfb"
    names = set(p.split("/")[-1] for p in c.streams) | set(p.split("/")[-1] for p in c.storages)
    if "EncryptionInfo" in names and "EncryptedPackage" in names:
        return "ooxml-encrypted"
    if "WordDocument" in names:
        return "doc"
    if "Workbook" in names or "Book" in names:
        return "xls"
    if "PowerPoint Document" in names:
        return "ppt"
    if "__properties_version1.0" in names and any(n.startswith("__substg1.0_") for n in names):
        return "msg"
    if "VBA" in names and ("PROJECT" in names or "dir" in names):
        return "vba"
    return "cfb"


def _sniff_text(text: str, name: str) -> str:
    t = text.lstrip("﻿ \t\r\n")
    low = t[:2000].lower()
    if t.startswith("-----BEGIN ") or "\n-----BEGIN " in t[:4000]:
        if re.search(r"-----BEGIN [A-Z0-9 ]+-----", t):
            return "pem"
    if t.startswith("PuTTY-User-Key-File-"):
        return "ppk"
    if low.startswith("<mxfile") or (low.startswith("<?xml") and "<mxfile" in low[:500]) or low.startswith("<mxgraphmodel"):
        return "drawio"
    if low.startswith("<!doctype html") or low.startswith("<html") or re.match(r"(?s)(<!--.*?-->\s*)*<html", low):
        return "html"
    if t.startswith("<?xml") or re.match(r"<[A-Za-z_][\w:.-]*[\s>/]", t):
        if "<html" in low[:300]:
            return "html"
        return "xml"
    if t[:1] in "{[":
        try:
            json.loads(t)
            return "json"
        except Exception:
            pass
    # MIME：开头若干行是 RFC 822 头，含 MIME-Version 或 From+Subject/Content-Type
    head = t[:8192].replace("\r\n", "\n").split("\n\n", 1)[0]
    lines = head.split("\n")
    if lines and re.match(r"^[A-Za-z][A-Za-z0-9-]*:", lines[0]):
        keys = set()
        ok = True
        for ln in lines:
            if not ln:
                continue
            if ln[:1] in " \t":
                continue
            m = re.match(r"^([A-Za-z][A-Za-z0-9-]*):", ln)
            if not m:
                ok = False
                break
            keys.add(m.group(1).lower())
        if ok and ("mime-version" in keys or ({"from", "subject"} <= keys) or
                   ("content-type" in keys and ("from" in keys or "subject" in keys or "content-location" in keys))):
            return "mime"
    return "text"


def sniff(data: bytes, name: str = "") -> str:
    """按魔数 / 结构嗅探真实格式，返回 kind 字符串（见 appendix_b 的 kinds）。"""
    if not data:
        return "empty"
    h = data[:16]
    if h.startswith(b"PK\x03\x04") or h.startswith(b"PK\x05\x06"):
        return _sniff_zip(data)
    if h.startswith(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"):
        return _sniff_cfb(data)
    if h.startswith(b"%PDF-"):
        return "pdf"
    if data[:1024].find(b"%PDF-") > 0 and data[:1024].find(b"%PDF-") < 1024:
        return "pdf"
    if h.startswith(b"\x89PNG\r\n\x1a\n"):
        return "png"
    if h.startswith(b"\xff\xd8\xff"):
        return "jpeg"
    if h[:6] in (b"GIF87a", b"GIF89a"):
        return "gif"
    if h.startswith(b"BM") and len(data) >= 26:
        return "bmp"
    if h[:4] in (b"II*\x00", b"MM\x00*"):
        return "tiff"
    if h[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "webp"
    if h.startswith(b"SQLite format 3\x00"):
        return "sqlite"
    if h.startswith(b"7z\xbc\xaf\x27\x1c"):
        return "7z"
    if h.startswith(b"Rar!\x1a\x07"):
        return "rar"
    if h.startswith(b"\x1f\x8b"):
        try:
            inner = gzip.GzipFile(fileobj=io.BytesIO(data)).read(1024)
            if len(inner) >= 262 and inner[257:262] == b"ustar":
                return "tgz"
            if len(inner) >= 512 and _tar_checksum_ok(inner[:512]):
                return "tgz"
        except Exception:
            pass
        return "gzip"
    if h.startswith(b"BZh"):
        try:
            inner = bz2.BZ2Decompressor().decompress(data[:65536])
            if len(inner) >= 262 and inner[257:262] == b"ustar":
                return "tbz2"
        except Exception:
            pass
        return "bz2"
    if h.startswith(b"\xfd7zXZ\x00"):
        try:
            inner = lzma.LZMADecompressor().decompress(data[:65536], 1024)
            if len(inner) >= 262 and inner[257:262] == b"ustar":
                return "txz"
        except Exception:
            pass
        return "xz"
    if len(data) >= 512 and (data[257:262] == b"ustar" or _tar_checksum_ok(data[:512])):
        return "tar"
    if h[:8] == b"\x03\xd9\xa2\x9a\x67\xfb\x4b\xb5":
        return "kdbx"
    if h[:8] == b"\x03\xd9\xa2\x9a\x65\xfb\x4b\xb5":
        return "kdb"
    if h.startswith(b"ElfFile\x00"):
        return "evtx"
    if h[:4] == b"\x00\x01\x00\x00" and data[4:19] == b"Standard Jet DB":
        return "mdb"
    if h[:4] == b"\x00\x01\x00\x00" and data[4:19] == b"Standard ACE DB":
        return "accdb"
    if h[:4] == b"\xfe\xed\xfe\xed":
        return "jks"
    if h[:4] == b"\xce\xce\xce\xce":
        return "jceks"
    if h.startswith(b"bplist0"):
        return "bplist"
    if h.startswith(b"{\\rtf"):
        return "rtf"
    if h[:1] == b"\x30":
        d = _der_kind(data)
        if d:
            return d
    dec = decode_text(data)
    if dec is not None:
        text, _enc = dec
        if text.lstrip("﻿ \r\n\t").startswith("{\\rtf"):
            return "rtf"
        if _is_texty(text):
            return _sniff_text(text, name)
    return "binary"


def _tar_checksum_ok(block: bytes) -> bool:
    if len(block) < 512 or block[:1] == b"\x00":
        return False
    try:
        stored = block[148:156].replace(b"\x00", b" ").strip()
        if not stored:
            return False
        val = int(stored, 8)
    except ValueError:
        return False
    calc = sum(block[:148]) + 8 * 32 + sum(block[156:512])
    return val == calc


# ===========================================================================
# DER / ASN.1
# ===========================================================================

class DERError(Exception):
    pass


def _der_read(data: bytes, pos: int) -> Tuple[int, int, int, int]:
    """返回 (tag, 内容起点, 内容长度, 下一个 TLV 位置)。"""
    if pos + 2 > len(data):
        raise DERError("TLV 截断")
    tag = data[pos]
    pos += 1
    if tag & 0x1F == 0x1F:
        while pos < len(data) and data[pos] & 0x80:
            pos += 1
        pos += 1
    if pos >= len(data):
        raise DERError("长度截断")
    ln = data[pos]
    pos += 1
    if ln & 0x80:
        n = ln & 0x7F
        if n == 0 or n > 4 or pos + n > len(data):
            raise DERError("非法长度编码")
        ln = int.from_bytes(data[pos:pos + n], "big")
        pos += n
    if pos + ln > len(data):
        raise DERError("内容越界")
    return tag, pos, ln, pos + ln


def der_walk(data: bytes, out: List[str], depth: int = 0, strict: bool = True) -> None:
    """递归遍历 DER，把字符串类型的值放进 out。结构错误时抛 DERError。"""
    pos = 0
    while pos < len(data):
        tag, cs, ln, nxt = _der_read(data, pos)
        content = data[cs:cs + ln]
        constructed = bool(tag & 0x20)
        num = tag & 0x1F
        cls = tag >> 6
        if constructed:
            if depth < 40:
                der_walk(content, out, depth + 1, strict)
        elif cls == 0:
            if num in (0x0C, 0x12, 0x13, 0x14, 0x15, 0x16, 0x19, 0x1A, 0x1B, 0x17, 0x18):
                out.append(content.decode("utf-8", "replace") if num == 0x0C else content.decode("latin-1"))
            elif num == 0x1E:
                out.append(content.decode("utf-16-be", "replace"))
            elif num == 0x1C:
                out.append(content.decode("utf-32-be", "replace"))
            elif num == 0x04 and content[:1] == b"\x30" and depth < 40:
                try:
                    sub: List[str] = []
                    der_walk(content, sub, depth + 1, strict)
                    out.extend(sub)
                except DERError:
                    pass
            elif num == 0x04:
                if content and _is_texty(content.decode("latin-1")) and len(content) >= 2:
                    try:
                        out.append(content.decode("utf-8"))
                    except UnicodeDecodeError:
                        pass
                    try:
                        if len(content) % 2 == 0:
                            u = content.decode("utf-16-be")
                            if _is_texty(u):
                                out.append(u)
                    except UnicodeDecodeError:
                        pass
        elif cls == 2:
            # 上下文标签的基本类型（SAN 里的 dNSName/rfc822Name/URI/IP）
            if num in (1, 2, 6):
                out.append(content.decode("latin-1"))
            elif num == 7 and len(content) in (4, 16):
                import ipaddress
                out.append(str(ipaddress.ip_address(content)))
        pos = nxt


def _der_kind(data: bytes) -> Optional[str]:
    try:
        tag, cs, ln, nxt = _der_read(data, 0)
    except DERError:
        return None
    if tag != 0x30 or nxt != len(data):
        return None
    # PKCS#12: SEQUENCE { INTEGER 3, ContentInfo, ... }
    try:
        t2, c2, l2, n2 = _der_read(data, cs)
        if t2 == 0x02 and data[c2:c2 + l2] == b"\x03":
            return "pkcs12"
    except DERError:
        pass
    return "der"


def der_strings(data: bytes) -> Tuple[List[str], Optional[str]]:
    out: List[str] = []
    try:
        der_walk(data, out)
        return out, None
    except DERError as e:
        return out, str(e)


# ===========================================================================
# XML
# ===========================================================================

def _strip_doctype_external(data: bytes) -> bytes:
    return data


def xml_parse(data: bytes):
    """解析 XML（字节），失败抛 ET.ParseError。"""
    parser = ET.XMLParser()
    parser.feed(data)
    return parser.close()


def _local(tag) -> str:
    if not isinstance(tag, str):
        return ""
    return tag.rsplit("}", 1)[-1]


_BLOCK_TAGS = {"p", "para", "tr", "row", "si", "br", "tab", "cr", "h", "list-item", "table-row", "TextCode",
               "Paragraph", "Row", "Cell", "mxCell", "Shape", "Text", "comment", "t", "item"}


# 平铺变体中加分隔的元素：SpreadsheetML 单元格 c / 共享字符串 si，WordprocessingML 与 DrawingML 的表格单元格 tc、
# 段落 p，ODF 的表格单元格 table-cell 与标题 h
_FLAT_SEPARATED = frozenset({"c", "si", "tc", "p", "table-cell", "h"})


def xml_texts(data: bytes, out: List[str], drawio: bool = True) -> Optional[str]:
    """抽取 XML 全部文本节点与属性值。返回解析错误信息（成功时 None）。

    产生的变体：
      1. 全部文本节点按文档顺序直接拼接（应对 Word 等把一句话拆成多个 run 的情况）
      2. 块级元素之间加换行的版本
      3. 每个属性值单独一条；含 HTML 的属性额外给出去标签+反转义版本
      4. draw.io 压缩的 <diagram> 内容解压后递归抽取
    """
    try:
        root = xml_parse(data)
    except ET.ParseError as e:
        return str(e)
    flat: List[str] = []
    blocky: List[str] = []
    attrs: List[str] = []

    def walk(el, depth=0):
        if depth > 400:
            return
        tag = _local(el.tag)
        if tag in _BLOCK_TAGS:
            blocky.append("\n")
        if tag in _FLAT_SEPARATED and flat:
            # 单元格、共享字符串、段落、标题之间加分隔：平铺变体只用来拼接同一段落里被拆开的 run，
            # 相邻单元格或段落不能连成一个词（否则 "coredb-dr1" + "10.12.64.11" 会拼出假地址 110.12.64.11）
            flat.append("\t")
        if el.text:
            flat.append(el.text)
            blocky.append(el.text)
        for k, v in el.attrib.items():
            if v:
                attrs.append(v)
                if "<" in v or "&" in v:
                    attrs.append(html_to_text(v))
        for ch in el:
            walk(ch, depth + 1)
            if ch.tail:
                flat.append(ch.tail)
                blocky.append(ch.tail)
        if tag in _BLOCK_TAGS:
            blocky.append("\n")
        if drawio and tag == "diagram" and el.text and el.text.strip() and len(el) == 0:
            sub = drawio_decompress(el.text.strip())
            if sub is not None:
                err = xml_texts(sub, out, drawio=True)
                if err:
                    out.append("\x00drawio-error:" + err)

    walk(root)
    f = "".join(flat)
    out.append(f)
    b = "".join(blocky)
    if b != f:
        out.append(b)
    if "&" in f or "<" in f:
        out.append(html_to_text(f))
    out.extend(attrs)
    return None


def drawio_decompress(text: str) -> Optional[bytes]:
    """draw.io 压缩图：base64 → raw deflate → URL 解码 → XML。"""
    try:
        raw = base64.b64decode(text, validate=False)
        inflated = zlib.decompress(raw, -15)
        return urllib.parse.unquote(inflated.decode("utf-8")).encode("utf-8")
    except Exception:
        try:
            t = urllib.parse.unquote(text)
            if t.lstrip().startswith("<"):
                return t.encode("utf-8")
        except Exception:
            pass
    return None


# ===========================================================================
# ZIP（含 ZipCrypto / WinZip AES、GBK 文件名）
# ===========================================================================

def zip_member_name(info: zipfile.ZipInfo) -> str:
    """还原成员真实文件名：Info-ZIP Unicode Path 扩展 → UTF-8 标志 → 否则按 cp437 回退再以 cp936 解码。"""
    extra = info.extra
    pos = 0
    while pos + 4 <= len(extra):
        hid, hlen = struct.unpack("<HH", extra[pos:pos + 4])
        body = extra[pos + 4:pos + 4 + hlen]
        if hid == 0x7075 and len(body) > 5:
            try:
                return body[5:].decode("utf-8")
            except UnicodeDecodeError:
                pass
        pos += 4 + hlen
    if info.flag_bits & 0x800:
        return info.filename
    try:
        raw = info.filename.encode("cp437")
    except UnicodeEncodeError:
        return info.filename
    try:
        raw.decode("ascii")
        return info.filename
    except UnicodeDecodeError:
        pass
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError:
        pass
    try:
        return raw.decode("cp936")
    except UnicodeDecodeError:
        return info.filename


def _winzip_aes_decrypt(raw: bytes, info: zipfile.ZipInfo, pwd: str) -> bytes:
    """WinZip AE-1/AE-2：PBKDF2-HMAC-SHA1(1000) + AES-CTR(小端计数器，从 1 开始)。"""
    from . import aes as _aes
    extra = info.extra
    pos = 0
    strength = method = None
    while pos + 4 <= len(extra):
        hid, hlen = struct.unpack("<HH", extra[pos:pos + 4])
        if hid == 0x9901:
            body = extra[pos + 4:pos + 4 + hlen]
            _ver, _vend, strength, method = struct.unpack("<H2sBH", body[:7])
        pos += 4 + hlen
    if strength is None:
        raise ValueError("缺少 AES 扩展字段 0x9901")
    klen = {1: 16, 2: 24, 3: 32}[strength]
    slen = klen // 2
    salt = raw[:slen]
    pv = raw[slen:slen + 2]
    body = raw[slen + 2:-10]
    mac = raw[-10:]
    dk = hashlib.pbkdf2_hmac("sha1", pwd.encode("utf-8"), salt, 1000, 2 * klen + 2)
    if dk[-2:] != pv:
        raise ValueError("口令校验值不符（口令错误）")
    import hmac
    if hmac.new(dk[klen:2 * klen], body, hashlib.sha1).digest()[:10] != mac:
        raise ValueError("HMAC 校验失败")
    cipher = _aes.AES(dk[:klen])
    out = bytearray()
    for i in range(0, len(body), 16):
        ks = cipher.encrypt_block(((i // 16) + 1).to_bytes(16, "little"))
        blk = body[i:i + 16]
        out.extend(b ^ k for b, k in zip(blk, ks))
    data = bytes(out)
    if method == 0:
        return data
    if method == 8:
        return zlib.decompress(data, -15)
    if method == 12:
        return bz2.decompress(data)
    if method == 14:
        return _zip_lzma(data)
    raise ValueError("不支持的压缩方法 %d" % method)


def _zip_lzma(data: bytes) -> bytes:
    psize = struct.unpack("<H", data[2:4])[0]
    props = data[4:4 + psize]
    filt = lzma._decode_filter_properties(lzma.FILTER_LZMA1, props)
    return lzma.LZMADecompressor(lzma.FORMAT_RAW, filters=[filt]).decompress(data[4 + psize:])


def read_zip_members(data: bytes, password: Optional[str] = None,
                     problems: Optional[List[Tuple[str, str]]] = None):
    """读出 zip 全部成员：返回 [(真实名, ZipInfo, bytes 或 None)]。

    逐个成员完整解压并校验 CRC（zipfile 在 read 时校验）；问题追加到 problems。
    加密成员（ZipCrypto / AES）用 password；没有口令或口令错误时数据为 None 并记录问题。
    """
    probs = problems if problems is not None else []
    out = []
    try:
        zf = zipfile.ZipFile(io.BytesIO(data))
    except zipfile.BadZipFile as e:
        probs.append(("zip", "无法打开 zip：%s" % e))
        return out
    with zf:
        seen = set()
        for info in zf.infolist():
            name = zip_member_name(info)
            if name in seen:
                probs.append(("zip", "zip 内成员名重复：%s" % name))
            seen.add(name)
            if info.is_dir():
                out.append((name, info, b""))
                continue
            encrypted = bool(info.flag_bits & 0x1)
            try:
                if encrypted and info.compress_type == 99:
                    if password is None:
                        probs.append(("encrypted", "成员 %s 使用 WinZip AES 加密但 没有可用的候选口令（各文件 credential 埋设值）" % name))
                        out.append((name, info, None))
                        continue
                    with zf.open(info) as _f:
                        pass
                    raw = _zip_raw(data, info)
                    d = _winzip_aes_decrypt(raw, info, password)
                    if info.CRC and zlib.crc32(d) != info.CRC and _aes_ae1(info):
                        probs.append(("zip", "成员 %s CRC 不符" % name))
                    out.append((name, info, d))
                    continue
                if encrypted:
                    if password is None:
                        probs.append(("encrypted", "成员 %s 已加密但 没有可用的候选口令（各文件 credential 埋设值）" % name))
                        out.append((name, info, None))
                        continue
                    d = zf.read(info, pwd=password.encode("utf-8"))
                else:
                    d = zf.read(info)
                if len(d) != info.file_size:
                    probs.append(("zip", "成员 %s 解压长度 %d 与目录记录 %d 不符" % (name, len(d), info.file_size)))
                out.append((name, info, d))
            except RuntimeError as e:
                # 口令错误；再试 GBK 编码的口令
                d = None
                if encrypted and password is not None:
                    try:
                        d = zf.read(info, pwd=password.encode("gbk"))
                    except Exception:
                        d = None
                if d is None:
                    probs.append(("encrypted", "成员 %s 解密失败（口令错误？）：%s" % (name, e)))
                out.append((name, info, d))
            except (zipfile.BadZipFile, zlib.error, EOFError, ValueError, NotImplementedError, lzma.LZMAError, OSError) as e:
                probs.append(("zip", "成员 %s 读取失败（CRC/压缩数据损坏）：%s" % (name, e)))
                out.append((name, info, None))
    return out


def _aes_ae1(info) -> bool:
    extra = info.extra
    pos = 0
    while pos + 4 <= len(extra):
        hid, hlen = struct.unpack("<HH", extra[pos:pos + 4])
        if hid == 0x9901:
            return struct.unpack("<H", extra[pos + 4:pos + 6])[0] == 1
        pos += 4 + hlen
    return False


def _zip_raw(data: bytes, info: zipfile.ZipInfo) -> bytes:
    off = info.header_offset
    if data[off:off + 4] != b"PK\x03\x04":
        raise ValueError("本地文件头签名错误")
    nlen, elen = struct.unpack("<HH", data[off + 26:off + 30])
    start = off + 30 + nlen + elen
    return data[start:start + info.compress_size]


def zip_structure_problems(data: bytes) -> List[str]:
    """检查 zip 的本地文件头与中央目录是否一致（名称、压缩方法、CRC/大小、偏移）。"""
    probs: List[str] = []
    try:
        zf = zipfile.ZipFile(io.BytesIO(data))
    except zipfile.BadZipFile as e:
        return ["无法打开 zip：%s" % e]
    with zf:
        for info in zf.infolist():
            off = info.header_offset
            if off + 30 > len(data) or data[off:off + 4] != b"PK\x03\x04":
                probs.append("成员 %s 的本地文件头偏移 %d 无效" % (info.filename, off))
                continue
            (_sig, _ver, flag, method, _t, _d, crc, csize, usize, nlen, elen) = struct.unpack(
                "<IHHHHHIIIHH", data[off:off + 30])
            lname = data[off + 30:off + 30 + nlen]
            cname = info.orig_filename.encode("utf-8" if info.flag_bits & 0x800 else "cp437", "replace")
            if lname != cname and lname.decode("cp437", "replace") != info.orig_filename:
                probs.append("成员 %s 本地头文件名与中央目录不一致" % info.filename)
            if method != info.compress_type:
                probs.append("成员 %s 本地头压缩方法 %d 与中央目录 %d 不一致" % (info.filename, method, info.compress_type))
            if not flag & 0x8:
                if crc != info.CRC or csize != info.compress_size or usize != info.file_size:
                    if not (csize == 0xFFFFFFFF or usize == 0xFFFFFFFF):
                        probs.append("成员 %s 本地头 CRC/大小与中央目录不一致" % info.filename)
    return probs


# ===========================================================================
# CFB（MS-CFB 复合文档）独立读取器
# ===========================================================================

class CFBError(Exception):
    pass


FREESECT, ENDOFCHAIN, FATSECT, DIFSECT = 0xFFFFFFFF, 0xFFFFFFFE, 0xFFFFFFFD, 0xFFFFFFFC
NOSTREAM = 0xFFFFFFFF


class CFB:
    """最小但严格的 CFB 读取器。

    属性：
      streams   {路径: bytes}（路径不含 Root Entry，用 / 分隔）
      storages  {路径: 目录项索引}
      problems  [str] 结构问题（扇区链环、越界、长度不符、目录树错误等）
      entries   目录项列表（dict）
    构造时若头部完全无法解析则抛 CFBError；其它问题记入 problems。
    """

    def __init__(self, data: bytes):
        self.data = data
        self.problems: List[str] = []
        self.streams: Dict[str, bytes] = {}
        self.storages: Dict[str, int] = {}
        self.stream_clsid: Dict[str, bytes] = {}
        if len(data) < 512 or data[:8] != b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1":
            raise CFBError("CFB 签名错误或文件过短")
        (minor, major, bo, sshift, mshift) = struct.unpack("<HHHHH", data[24:34])
        if bo != 0xFFFE:
            raise CFBError("字节序标记不是 0xFFFE")
        if major not in (3, 4):
            raise CFBError("不支持的主版本 %d" % major)
        if (major == 3 and sshift != 9) or (major == 4 and sshift != 12):
            raise CFBError("扇区大小移位 %d 与版本 %d 不符" % (sshift, major))
        if mshift != 6:
            raise CFBError("迷你扇区移位应为 6，实际 %d" % mshift)
        self.ss = 1 << sshift
        ss = self.ss
        (ndir, nfat, dir_start, _tx, cutoff, mfat_start, nmfat, difat_start, ndifat) = struct.unpack(
            "<IIIIIIIII", data[40:76])
        if major == 3 and ndir != 0:
            self.problems.append("v3 文件目录扇区数字段应为 0")
        if cutoff != 4096:
            self.problems.append("迷你流截止大小应为 4096，实际 %d" % cutoff)
        self.cutoff = cutoff
        if (len(data) - ss) % ss and major == 4:
            self.problems.append("文件长度不是扇区大小的整数倍")
        self.nsect = (len(data) - ss + ss - 1) // ss
        # DIFAT
        difat = list(struct.unpack("<109I", data[76:512]))
        fat_sids = [s for s in difat if s != FREESECT]
        if any(s == FREESECT for s in difat):
            first_free = difat.index(FREESECT)
            if any(s != FREESECT for s in difat[first_free:]):
                self.problems.append("头部 DIFAT 中空闲项之后仍有 FAT 扇区")
        difat_sects = []
        sid = difat_start
        seen = set()
        cnt = 0
        while sid not in (ENDOFCHAIN, FREESECT) and cnt < ndifat + 1:
            if sid in seen or sid >= self.nsect:
                self.problems.append("DIFAT 链无效（环或越界）")
                break
            seen.add(sid)
            difat_sects.append(sid)
            blk = self._sector(sid)
            vals = struct.unpack("<%dI" % (ss // 4), blk)
            fat_sids.extend(v for v in vals[:-1] if v != FREESECT)
            sid = vals[-1]
            cnt += 1
        if len(difat_sects) != ndifat:
            self.problems.append("DIFAT 扇区数 %d 与头部记录 %d 不符" % (len(difat_sects), ndifat))
        if len(fat_sids) != nfat:
            self.problems.append("FAT 扇区数 %d 与头部记录 %d 不符" % (len(fat_sids), nfat))
        fat_bytes = bytearray()
        for s in fat_sids:
            if s >= self.nsect:
                raise CFBError("FAT 扇区号越界：%d" % s)
            fat_bytes += self._sector(s)
        self.fat = list(struct.unpack("<%dI" % (len(fat_bytes) // 4), bytes(fat_bytes)))
        for s in fat_sids:
            if s < len(self.fat) and self.fat[s] != FATSECT:
                self.problems.append("FAT 扇区 %d 在 FAT 中未标记为 FATSECT" % s)
        for s in difat_sects:
            if s < len(self.fat) and self.fat[s] != DIFSECT:
                self.problems.append("DIFAT 扇区 %d 在 FAT 中未标记为 DIFSECT" % s)
        if len(self.fat) < self.nsect:
            self.problems.append("FAT 项数 %d 少于文件扇区数 %d" % (len(self.fat), self.nsect))
        # 目录
        dchain = self.chain(dir_start, "目录")
        if major == 4 and ndir and len(dchain) != ndir:
            self.problems.append("目录扇区数与头部不符")
        ddata = b"".join(self._sector(s) for s in dchain)
        self.entries = []
        for i in range(len(ddata) // 128):
            e = ddata[i * 128:(i + 1) * 128]
            nlen = struct.unpack("<H", e[64:66])[0]
            etype = e[66]
            if nlen > 64 or (nlen % 2):
                if etype != 0:
                    self.problems.append("目录项 %d 名称长度非法 %d" % (i, nlen))
                nlen = min(nlen, 64) & ~1
            name = e[:max(0, nlen - 2)].decode("utf-16-le", "replace")
            left, right, child = struct.unpack("<III", e[68:80])
            clsid = e[80:96]
            start = struct.unpack("<I", e[116:120])[0]
            size = struct.unpack("<Q", e[120:128])[0]
            if major == 3:
                size &= 0xFFFFFFFF
            self.entries.append(dict(name=name, type=etype, left=left, right=right, child=child,
                                     start=start, size=size, clsid=clsid, color=e[67]))
        if not self.entries or self.entries[0]["type"] != 5:
            raise CFBError("第 0 个目录项不是 Root Entry")
        root = self.entries[0]
        # 迷你流与 MiniFAT
        self.ministream = b""
        if root["size"]:
            mchain = self.chain(root["start"], "迷你流")
            self.ministream = b"".join(self._sector(s) for s in mchain)
            if len(self.ministream) < root["size"]:
                self.problems.append("迷你流扇区链长度不足")
            self.ministream = self.ministream[:root["size"]]
        self.minifat: List[int] = []
        if nmfat:
            mfc = self.chain(mfat_start, "MiniFAT")
            if len(mfc) != nmfat:
                self.problems.append("MiniFAT 扇区数 %d 与头部 %d 不符" % (len(mfc), nmfat))
            mb = b"".join(self._sector(s) for s in mfc)
            self.minifat = list(struct.unpack("<%dI" % (len(mb) // 4), mb))
        # 目录树
        self._visited = set()
        self._walk(root["child"], "", 0)
        for i, e in enumerate(self.entries):
            if i and e["type"] in (1, 2) and i not in self._visited:
                self.problems.append("目录项 %d（%s）在目录树中不可达" % (i, e["name"]))

    def _sector(self, sid: int) -> bytes:
        off = (sid + 1) * self.ss
        blk = self.data[off:off + self.ss]
        if len(blk) < self.ss:
            blk = blk + b"\x00" * (self.ss - len(blk))
        return blk

    def chain(self, start: int, what: str = "") -> List[int]:
        out = []
        seen = set()
        sid = start
        while sid != ENDOFCHAIN:
            if sid == FREESECT and not out:
                return out
            if sid >= len(self.fat) or sid >= self.nsect + 1 or sid in (FREESECT, FATSECT, DIFSECT):
                self.problems.append("%s扇区链含无效扇区号 0x%X" % (what, sid))
                break
            if sid in seen:
                self.problems.append("%s扇区链出现环" % what)
                break
            seen.add(sid)
            out.append(sid)
            sid = self.fat[sid]
        return out

    def _minichain(self, start: int, what: str) -> List[int]:
        out = []
        seen = set()
        sid = start
        while sid != ENDOFCHAIN:
            if sid >= len(self.minifat) or sid in seen:
                self.problems.append("%s 迷你扇区链无效" % what)
                break
            seen.add(sid)
            out.append(sid)
            sid = self.minifat[sid]
        return out

    def _walk(self, idx: int, prefix: str, depth: int) -> None:
        stack = [idx]
        while stack:
            i = stack.pop()
            if i == NOSTREAM:
                continue
            if i >= len(self.entries):
                self.problems.append("目录树引用越界的项 %d" % i)
                continue
            if i in self._visited:
                self.problems.append("目录树出现环（项 %d）" % i)
                continue
            self._visited.add(i)
            e = self.entries[i]
            stack.append(e["left"])
            stack.append(e["right"])
            path = prefix + e["name"]
            if e["type"] == 1:
                self.storages[path] = i
                if depth < 64:
                    self._walk(e["child"], path + "/", depth + 1)
            elif e["type"] == 2:
                self.streams[path] = self._read_stream(e, path)
                self.stream_clsid[path] = e["clsid"]
            elif e["type"] == 0:
                self.problems.append("目录树引用了空目录项 %d" % i)

    def _read_stream(self, e: dict, path: str) -> bytes:
        size = e["size"]
        if size == 0:
            return b""
        if size < self.cutoff:
            ch = self._minichain(e["start"], path)
            need = (size + 63) // 64
            if len(ch) < need:
                self.problems.append("流 %s 迷你扇区链长度不足（%d < %d）" % (path, len(ch), need))
            elif len(ch) > need:
                self.problems.append("流 %s 迷你扇区链比所需长（%d > %d）" % (path, len(ch), need))
            buf = b"".join(self.ministream[s * 64:(s + 1) * 64] for s in ch)
        else:
            ch = self.chain(e["start"], "流 %s " % path)
            need = (size + self.ss - 1) // self.ss
            if len(ch) < need:
                self.problems.append("流 %s 扇区链长度不足（%d < %d）" % (path, len(ch), need))
            elif len(ch) > need:
                self.problems.append("流 %s 扇区链比所需长（%d > %d）" % (path, len(ch), need))
            buf = b"".join(self._sector(s) for s in ch)
        return buf[:size]


# ===========================================================================
# MS-OVBA 压缩（VBA 源码）
# ===========================================================================

def ovba_decompress(buf: bytes) -> bytes:
    if not buf or buf[0] != 1:
        raise ValueError("压缩容器签名不是 0x01")
    out = bytearray()
    pos = 1
    n = len(buf)
    while pos + 2 <= n:
        hdr = struct.unpack("<H", buf[pos:pos + 2])[0]
        size = (hdr & 0x0FFF) + 3
        flag = hdr >> 15
        if (hdr >> 12) & 7 != 3:
            raise ValueError("块头签名错误")
        end = min(pos + size, n)
        pos += 2
        cstart = len(out)
        if not flag:
            out += buf[pos:pos + 4096]
            pos += 4096
            continue
        while pos < end:
            flags = buf[pos]
            pos += 1
            for bit in range(8):
                if pos >= end:
                    break
                if not (flags >> bit) & 1:
                    out.append(buf[pos])
                    pos += 1
                else:
                    if pos + 2 > end:
                        raise ValueError("复制标记截断")
                    tok = struct.unpack("<H", buf[pos:pos + 2])[0]
                    pos += 2
                    d = len(out) - cstart
                    bc = max((d - 1).bit_length(), 4)
                    lmask = 0xFFFF >> bc
                    off = (tok >> (16 - bc)) + 1
                    ln = (tok & lmask) + 3
                    if off > len(out) - cstart:
                        raise ValueError("复制偏移越界")
                    for _ in range(ln):
                        out.append(out[-off])
        pos = end
    return bytes(out)


def vba_sources(cfb: CFB, prefix: str = "") -> Tuple[List[Tuple[str, str]], List[str]]:
    """从 CFB 的 VBA 存储中解出模块源码。返回 ([(模块名, 源码)], 问题列表)。"""
    probs: List[str] = []
    out: List[Tuple[str, str]] = []
    dirp = None
    for p in cfb.streams:
        if p.endswith("VBA/dir") and p.startswith(prefix):
            dirp = p
            break
    if dirp is None:
        return out, probs
    vba_root = dirp[:-3]
    try:
        d = ovba_decompress(cfb.streams[dirp])
    except Exception as e:
        probs.append("VBA dir 流解压失败：%s" % e)
        return out, probs
    pos = 0
    codepage = 1252
    modules = []
    cur = {}
    try:
        while pos + 6 <= len(d):
            rid, size = struct.unpack("<HI", d[pos:pos + 6])
            if rid == 0x0009:
                size = 6
            body = d[pos + 6:pos + 6 + size]
            pos += 6 + size
            if rid == 0x0003 and len(body) >= 2:
                codepage = struct.unpack("<H", body[:2])[0]
            elif rid == 0x0019:
                cur = {"name": body}
            elif rid == 0x001A:
                cur["stream"] = body
            elif rid == 0x0032:
                cur["stream_u"] = body
            elif rid == 0x0031 and len(body) >= 4:
                cur["offset"] = struct.unpack("<I", body[:4])[0]
            elif rid == 0x002B:
                modules.append(cur)
                cur = {}
            elif rid == 0x0010:
                break
    except Exception as e:
        probs.append("VBA dir 记录解析失败：%s" % e)
    enc = "cp%d" % codepage
    try:
        "".encode(enc)
    except LookupError:
        enc = "cp1252"
    if not modules:
        probs.append("VBA dir 流中没有模块记录")
    for m in modules:
        if "stream_u" in m:
            sname = m["stream_u"].decode("utf-16-le", "replace")
        else:
            sname = m.get("stream", b"").decode(enc, "replace")
        sp = vba_root + sname
        if sp not in cfb.streams:
            probs.append("VBA 模块流 %s 不存在" % sname)
            continue
        raw = cfb.streams[sp]
        off = m.get("offset", 0)
        try:
            src = ovba_decompress(raw[off:])
            out.append((sname, src.decode(enc, "replace")))
        except Exception as e:
            probs.append("VBA 模块 %s 源码解压失败：%s" % (sname, e))
    return out, probs


# ===========================================================================
# MSG 压缩 RTF（MS-OXRTFCP LZFu）
# ===========================================================================

_LZFU_PRE = (b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript "
             b"\\fdecor MS Sans SerifSymbolArialTimes New RomanCourier{\\colortbl\\red0\\green0\\blue0\r\n\\par "
             b"\\pard\\plain\\f0\\fs20\\b\\i\\u\\tab\\tx")


def lzfu_decompress(data: bytes) -> bytes:
    if len(data) < 16:
        raise ValueError("压缩 RTF 头过短")
    csize, rsize, ctype, _crc = struct.unpack("<IIII", data[:16])
    if ctype == 0x414C454D:   # MELA：未压缩
        return data[16:16 + rsize]
    if ctype != 0x75465A4C:
        raise ValueError("未知压缩类型 0x%08X" % ctype)
    dic = bytearray(4096)
    dic[:len(_LZFU_PRE)] = _LZFU_PRE
    wp = len(_LZFU_PRE)
    out = bytearray()
    pos = 16
    end = min(len(data), csize + 4)
    while pos < end:
        flags = data[pos]
        pos += 1
        for bit in range(8):
            if pos >= end:
                break
            if (flags >> bit) & 1:
                if pos + 2 > end:
                    break
                ref = (data[pos] << 8) | data[pos + 1]
                pos += 2
                off = ref >> 4
                ln = (ref & 0xF) + 2
                if off == wp:
                    return bytes(out[:rsize])
                for i in range(ln):
                    c = dic[(off + i) % 4096]
                    out.append(c)
                    dic[wp] = c
                    wp = (wp + 1) % 4096
            else:
                c = data[pos]
                pos += 1
                out.append(c)
                dic[wp] = c
                wp = (wp + 1) % 4096
    return bytes(out[:rsize])


# ===========================================================================
# RTF
# ===========================================================================

_CHARSET_CP = {0: None, 1: None, 2: "latin-1", 77: "mac_roman", 128: "cp932", 129: "cp949", 130: "cp1361",
               134: "gb18030", 136: "cp950", 161: "cp1253", 162: "cp1254", 163: "cp1258", 177: "cp1255",
               178: "cp1256", 186: "cp1257", 204: "cp1251", 222: "cp874", 238: "cp1250", 255: "cp437"}


def rtf_text(data: bytes) -> Tuple[List[str], Optional[str]]:
    """RTF → 文本：处理 \\uN（\\ucN 跳过）、\\'xx（按字体 fcharset 或 \\ansicpg 解码）、\\binN。

    返回 ([文本变体], 结构问题或 None)。
    """
    s = data.decode("latin-1")
    n = len(s)
    i = 0
    out: List[str] = []
    out_ansi: List[str] = []
    pend = bytearray()
    ansicp = "cp1252"
    fonts: Dict[int, str] = {}
    cur_font = None
    def_font = None
    uc_stack = [1]
    font_stack = [None]
    skip = 0
    depth = 0
    in_fonttbl_depth = None
    fonttbl_cur = None
    problem = None

    def font_cp():
        f = cur_font if cur_font is not None else def_font
        if f is not None and fonts.get(f):
            return fonts[f]
        return ansicp

    def flush():
        if pend:
            cp = font_cp()
            try:
                out.append(bytes(pend).decode(cp, "replace"))
            except LookupError:
                out.append(bytes(pend).decode("cp1252", "replace"))
            try:
                out_ansi.append(bytes(pend).decode(ansicp, "replace"))
            except LookupError:
                out_ansi.append(bytes(pend).decode("cp1252", "replace"))
            pend.clear()

    def emit(t):
        flush()
        out.append(t)
        out_ansi.append(t)

    while i < n:
        c = s[i]
        if c == "{":
            flush()
            depth += 1
            uc_stack.append(uc_stack[-1])
            font_stack.append(cur_font)
            i += 1
            continue
        if c == "}":
            flush()
            depth -= 1
            if depth < 0:
                problem = "右花括号多于左花括号"
                depth = 0
            if len(uc_stack) > 1:
                uc_stack.pop()
            if len(font_stack) > 1:
                cur_font = font_stack.pop()
            if in_fonttbl_depth is not None and depth < in_fonttbl_depth:
                in_fonttbl_depth = None
            i += 1
            continue
        if c == "\\":
            if i + 1 >= n:
                break
            d = s[i + 1]
            if d.isalpha():
                j = i + 1
                while j < n and s[j].isalpha():
                    j += 1
                word = s[i + 1:j]
                k = j
                if k < n and (s[k] == "-" or s[k].isdigit()):
                    k2 = k + 1
                    while k2 < n and s[k2].isdigit():
                        k2 += 1
                    param = int(s[k:k2]) if s[k:k2] not in ("-", "") else 0
                    k = k2
                else:
                    param = None
                if k < n and s[k] == " ":
                    k += 1
                i = k
                if word == "bin" and param:
                    i += param
                    continue
                if skip > 0:
                    skip -= 1
                    continue
                if word == "u" and param is not None:
                    v = param + 65536 if param < 0 else param
                    emit(chr(v) if v < 0xD800 or v > 0xDFFF else "")
                    skip = uc_stack[-1]
                elif word == "uc" and param is not None:
                    uc_stack[-1] = param
                elif word == "ansicpg" and param:
                    ansicp = "gb18030" if param == 936 else "cp%d" % param
                elif word == "deff" and param is not None:
                    def_font = param
                elif word == "fonttbl":
                    in_fonttbl_depth = depth
                elif word == "f" and param is not None:
                    flush()
                    if in_fonttbl_depth is not None:
                        fonttbl_cur = param
                    else:
                        cur_font = param
                elif word == "fcharset" and param is not None and fonttbl_cur is not None:
                    cp = _CHARSET_CP.get(param)
                    if cp:
                        fonts[fonttbl_cur] = cp
                elif word in ("par", "line", "row", "sect", "page", "pard"):
                    emit("\n")
                elif word in ("tab", "cell"):
                    emit("\t")
                continue
            if d == "'":
                hx = s[i + 2:i + 4]
                i += 4
                if skip > 0:
                    skip -= 1
                    continue
                try:
                    pend.append(int(hx, 16))
                except ValueError:
                    problem = problem or "非法的 \\' 转义"
                continue
            i += 2
            if skip > 0 and d not in "\r\n":
                skip -= 1
                continue
            if d in "\\{}":
                emit(d)
            elif d == "~":
                emit(" ")
            elif d in "\r\n":
                emit("\n")
            elif d == "_":
                emit("-")
            continue
        if c in "\r\n":
            i += 1
            continue
        if skip > 0:
            skip -= 1
            i += 1
            continue
        flush()
        out.append(c)
        out_ansi.append(c)
        i += 1
    flush()
    if depth != 0 and problem is None:
        problem = "花括号不平衡（未闭合 %d 层）" % depth
    a = "".join(out)
    b = "".join(out_ansi)
    return ([a] if a == b else [a, b]), problem


# ===========================================================================
# ECMA-376 加密 OOXML（Agile / Standard）独立解密
# ===========================================================================

def _hash_new(name: str):
    n = name.replace("-", "").lower()
    return {"sha1": hashlib.sha1, "sha256": hashlib.sha256, "sha384": hashlib.sha384,
            "sha512": hashlib.sha512, "md5": hashlib.md5}[n]


def _fix_len(b: bytes, n: int, padbyte: int = 0x36) -> bytes:
    return b[:n] if len(b) >= n else b + bytes([padbyte]) * (n - len(b))


def ooxml_decrypt(info: bytes, package: bytes, password: str) -> bytes:
    """解密 ECMA-376 EncryptedPackage。支持 Agile（4.4）与 Standard（3.2/4.2，AES-ECB）。

    口令错误抛 ValueError。
    """
    from . import aes as _aes
    vmaj, vmin, _flags = struct.unpack("<HHI", info[:8])
    pwd = password.encode("utf-16-le")
    total = struct.unpack("<Q", package[:8])[0]
    enc = package[8:]
    if (vmaj, vmin) == (4, 4):
        root = xml_parse(info[8:])
        kd = ek = None
        for el in root.iter():
            ln = _local(el.tag)
            if ln == "keyData":
                kd = el.attrib
            elif ln == "encryptedKey" and "spinCount" in el.attrib:
                ek = el.attrib
        if kd is None or ek is None:
            raise ValueError("EncryptionInfo 缺少 keyData / encryptedKey")
        H = _hash_new(ek["hashAlgorithm"])
        salt = base64.b64decode(ek["saltValue"])
        h = H(salt + pwd).digest()
        for i in range(int(ek["spinCount"])):
            h = H(struct.pack("<I", i) + h).digest()
        kbytes = int(ek["keyBits"]) // 8
        bs = int(ek.get("blockSize", 16))

        def dkey(block):
            return _fix_len(H(h + block).digest(), kbytes)
        vin = _aes.cbc_decrypt(dkey(bytes.fromhex("fea7d2763b4b9e79")), _fix_len(salt, bs),
                               base64.b64decode(ek["encryptedVerifierHashInput"]), unpad=False)
        vhash = _aes.cbc_decrypt(dkey(bytes.fromhex("d7aa0f6d3061344e")), _fix_len(salt, bs),
                                 base64.b64decode(ek["encryptedVerifierHashValue"]), unpad=False)
        hs = int(ek.get("hashSize", H().digest_size))
        if H(vin[:int(ek.get("saltSize", 16))]).digest()[:hs] != vhash[:hs]:
            raise ValueError("口令校验失败")
        key = _aes.cbc_decrypt(dkey(bytes.fromhex("146e0be7abacd0d6")), _fix_len(salt, bs),
                               base64.b64decode(ek["encryptedKeyValue"]), unpad=False)[:kbytes]
        KH = _hash_new(kd["hashAlgorithm"])
        ksalt = base64.b64decode(kd["saltValue"])
        kbs = int(kd.get("blockSize", 16))
        out = bytearray()
        for i in range(0, len(enc), 4096):
            iv = _fix_len(KH(ksalt + struct.pack("<I", i // 4096)).digest(), kbs)
            seg = enc[i:i + 4096]
            seg = seg + b"\x00" * ((-len(seg)) % 16)
            out += _aes.cbc_decrypt(key, iv, seg, unpad=False)
        return bytes(out[:total])
    if vmin == 2 and vmaj in (2, 3, 4):
        hsize = struct.unpack("<I", info[8:12])[0]
        hdr = info[12:12 + hsize]
        _hflags, _sx, alg, _algh, keybits = struct.unpack("<IIIII", hdr[:20])
        ver = info[12 + hsize:]
        ssz = struct.unpack("<I", ver[:4])[0]
        salt = ver[4:4 + ssz]
        everif = ver[4 + ssz:20 + ssz]
        _vhs = struct.unpack("<I", ver[20 + ssz:24 + ssz])[0]
        evhash = ver[24 + ssz:24 + ssz + 32]
        h = hashlib.sha1(salt + pwd).digest()
        for i in range(50000):
            h = hashlib.sha1(struct.pack("<I", i) + h).digest()
        hf = hashlib.sha1(h + struct.pack("<I", 0)).digest()
        x1 = hashlib.sha1(bytes(0x36 ^ b for b in _fix_len(hf, 64, 0))).digest()
        x2 = hashlib.sha1(bytes(0x5C ^ b for b in _fix_len(hf, 64, 0))).digest()
        key = (x1 + x2)[:keybits // 8]
        v = _aes.ecb_decrypt(key, everif)
        vh = _aes.ecb_decrypt(key, evhash)
        if hashlib.sha1(v).digest() != vh[:20]:
            raise ValueError("口令校验失败")
        body = enc[:len(enc) - len(enc) % 16]
        return _aes.ecb_decrypt(key, body)[:total]
    raise ValueError("不支持的 EncryptionInfo 版本 %d.%d" % (vmaj, vmin))


# ===========================================================================
# BIFF8（xls Workbook 流）轻量解析：SST、LABEL、数值、公式缓存、工作表名、批注
# ===========================================================================

def _fmt_num(x: float) -> List[str]:
    out = []
    if x == x and abs(x) < 1e16 and x == int(x):
        out.append(str(int(x)))
    out.append(repr(x))
    out.append("%g" % x)
    return out


def _rk(v: int) -> float:
    if v & 2:
        x = float(v >> 2 if not (v & 0x80000000) else (v >> 2) - (1 << 30))
    else:
        x = struct.unpack("<d", struct.pack("<Q", (v & 0xFFFFFFFC) << 32))[0]
    if v & 1:
        x /= 100.0
    return x


class _Segs:
    """跨 CONTINUE 记录读取 Unicode 字符串。"""

    def __init__(self, segs):
        self.segs = segs
        self.si = 0
        self.pos = 0

    def _ensure(self):
        while self.si < len(self.segs) and self.pos >= len(self.segs[self.si]):
            self.si += 1
            self.pos = 0
            return True
        return False

    def read(self, n):
        out = bytearray()
        while n > 0:
            self._ensure()
            if self.si >= len(self.segs):
                raise ValueError("SST 截断")
            seg = self.segs[self.si]
            take = min(n, len(seg) - self.pos)
            out += seg[self.pos:self.pos + take]
            self.pos += take
            n -= take
        return bytes(out)

    def chars(self, cch, high):
        out = []
        while cch > 0:
            if self.si < len(self.segs) and self.pos >= len(self.segs[self.si]):
                self.si += 1
                self.pos = 0
                if self.si >= len(self.segs):
                    raise ValueError("SST 截断")
                high = self.segs[self.si][0] & 1
                self.pos = 1
            seg = self.segs[self.si]
            w = 2 if high else 1
            avail = (len(seg) - self.pos) // w
            take = min(cch, avail)
            if take <= 0:
                raise ValueError("SST 字符跨界异常")
            b = seg[self.pos:self.pos + take * w]
            out.append(b.decode("utf-16-le" if high else "latin-1"))
            self.pos += take * w
            cch -= take
        return "".join(out)


def _xl_ustr(b: bytes, pos: int, cch_size: int = 2) -> Tuple[str, int]:
    cch = b[pos] if cch_size == 1 else struct.unpack("<H", b[pos:pos + 2])[0]
    pos += cch_size
    fl = b[pos]
    pos += 1
    rich = ext = 0
    if fl & 8:
        rich = struct.unpack("<H", b[pos:pos + 2])[0]
        pos += 2
    if fl & 4:
        ext = struct.unpack("<I", b[pos:pos + 4])[0]
        pos += 4
    if fl & 1:
        s = b[pos:pos + 2 * cch].decode("utf-16-le", "replace")
        pos += 2 * cch
    else:
        s = b[pos:pos + cch].decode("latin-1")
        pos += cch
    return s, pos + 4 * rich + ext


def biff_texts(wb: bytes, out: List[str]) -> Tuple[List[str], bool]:
    """返回 (问题列表, 是否 FILEPASS 加密)。"""
    probs: List[str] = []
    recs = []
    pos = 0
    while pos + 4 <= len(wb):
        rt, ln = struct.unpack("<HH", wb[pos:pos + 4])
        recs.append((rt, wb[pos + 4:pos + 4 + ln]))
        if pos + 4 + ln > len(wb):
            probs.append("BIFF 记录越界（类型 0x%04X）" % rt)
            break
        pos += 4 + ln
    if not recs or recs[0][0] != 0x0809:
        probs.append("Workbook 流不以 BOF 记录开头")
    encrypted = any(rt == 0x002F for rt, _ in recs)
    if encrypted:
        return probs, True
    i = 0
    while i < len(recs):
        rt, b = recs[i]
        try:
            if rt == 0x00FC:   # SST
                segs = [b[8:]]
                j = i + 1
                while j < len(recs) and recs[j][0] == 0x003C:
                    segs.append(recs[j][1])
                    j += 1
                _tot, uniq = struct.unpack("<II", b[:8])
                rd = _Segs(segs)
                for _ in range(uniq):
                    cch = struct.unpack("<H", rd.read(2))[0]
                    fl = rd.read(1)[0]
                    rich = ext = 0
                    if fl & 8:
                        rich = struct.unpack("<H", rd.read(2))[0]
                    if fl & 4:
                        ext = struct.unpack("<I", rd.read(4))[0]
                    out.append(rd.chars(cch, fl & 1))
                    if rich:
                        rd.read(4 * rich)
                    if ext:
                        rd.read(ext)
                i = j
                continue
            if rt == 0x0204:   # LABEL
                out.append(_xl_ustr(b, 6)[0])
            elif rt == 0x0203:   # NUMBER
                out.extend(_fmt_num(struct.unpack("<d", b[6:14])[0]))
            elif rt == 0x027E:   # RK
                out.extend(_fmt_num(_rk(struct.unpack("<I", b[6:10])[0])))
            elif rt == 0x00BD:   # MULRK
                for k in range(4, len(b) - 2, 6):
                    out.extend(_fmt_num(_rk(struct.unpack("<I", b[k + 2:k + 6])[0])))
            elif rt == 0x0006:   # FORMULA
                res = b[6:14]
                if res[6:8] != b"\xff\xff":
                    out.extend(_fmt_num(struct.unpack("<d", res)[0]))
            elif rt == 0x0207 and len(b) >= 3:   # STRING
                out.append(_xl_ustr(b, 0)[0])
            elif rt == 0x0085:   # BOUNDSHEET
                out.append(_xl_ustr(b, 6, 1)[0])
            elif rt in (0x0014, 0x0015) and len(b) >= 3:   # HEADER/FOOTER
                out.append(_xl_ustr(b, 0)[0])
            elif rt == 0x01B6:   # TXO（批注文本在后续 CONTINUE）
                cch = struct.unpack("<H", b[10:12])[0] if len(b) >= 12 else 0
                if cch and i + 1 < len(recs) and recs[i + 1][0] == 0x003C:
                    cb = recs[i + 1][1]
                    out.append(cb[1:].decode("utf-16-le" if cb[0] & 1 else "latin-1", "replace"))
            elif rt == 0x0018 and len(b) >= 15:   # NAME
                cch = b[3]
                fl = b[14]
                nb = b[15:15 + (2 * cch if fl & 1 else cch)]
                out.append(nb.decode("utf-16-le" if fl & 1 else "latin-1", "replace"))
        except Exception as e:  # noqa: BLE001
            probs.append("BIFF 记录 0x%04X 解析失败：%s" % (rt, e))
        i += 1
    return probs, False


# ===========================================================================
# CFB 内容抽取（含 msg、xls、vba、ECMA-376 加密包）
# ===========================================================================

_SUBSTG = re.compile(r"__substg1\.0_([0-9A-Fa-f]{4})([0-9A-Fa-f]{4})(?:-[0-9A-Fa-f]{8})?$")


def _decode_8bit(b: bytes) -> str:
    for enc in ("utf-8", "gb18030"):
        try:
            return b.decode(enc)
        except UnicodeDecodeError:
            pass
    return b.decode("cp1252", "replace")


def _extract_cfb(data: bytes, name: str, ex: "Extraction", depth: int, kind: str) -> None:
    try:
        c = CFB(data)
    except CFBError as e:
        ex.issue("cfb", "%s：CFB 无法解析：%s" % (name or "文件", e))
        ex.add(*scan_strings(data))
        return
    for p in c.problems:
        ex.issue("cfb", "%s：%s" % (name or "CFB", p))
    names = {p.rsplit("/", 1)[-1]: p for p in c.streams}
    # ECMA-376 加密包
    if "EncryptionInfo" in names and "EncryptedPackage" in names:
        ex.encrypted = True
        pw = ex.password
        if pw is None:
            ex.encrypted_parts.append(name or "ECMA-376 加密包")
            ex.unver("%s：ECMA-376 加密包，没有可用的候选口令（各文件 credential 埋设值）" % (name or "文件"))
            return
        plain = None
        err = None
        try:
            plain = ooxml_decrypt(c.streams[names["EncryptionInfo"]], c.streams[names["EncryptedPackage"]], pw)
        except Exception as e:  # noqa: BLE001
            err = "独立解密失败：%s" % e
        if plain is None:
            try:
                from . import ooxml_encrypt as _oe  # type: ignore
                plain = _oe.decrypt_ooxml(data, pw)
                ex.notes.append("ECMA-376 包由 fmtkit.ooxml_encrypt.decrypt_ooxml 解开（独立解密失败：%s）" % err)
            except Exception as e2:  # noqa: BLE001
                err = (err or "") + "；fmtkit.ooxml_encrypt 不可用或失败：%s" % e2
        if plain is None:
            ex.encrypted_parts.append(name or "ECMA-376 加密包")
            ex.unver("%s：ECMA-376 加密包无法解密（%s）" % (name or "文件", err))
            return
        ex.decrypted = True
        _extract(plain, (name or "package") + "!EncryptedPackage", ex, depth + 1)
        return
    # VBA
    srcs, probs = vba_sources(c)
    for p in probs:
        ex.issue("vba", "%s：%s" % (name or "CFB", p))
    for _mn, src in srcs:
        ex.add(src)
    # xls
    for wbn in ("Workbook", "Book"):
        if wbn in names:
            bt: List[str] = []
            bprobs, encrypted = biff_texts(c.streams[names[wbn]], bt)
            for p in bprobs:
                ex.issue("xls", "%s：%s" % (name or "xls", p))
            if encrypted:
                ex.encrypted = True
                ex.encrypted_parts.append(name or "xls")
                ex.unver("%s：xls 使用 FILEPASS 加密，独立核验器不支持解密" % (name or "文件"))
            ex.add(*bt)
    # msg 属性流
    for path, sdata in c.streams.items():
        leaf = path.rsplit("/", 1)[-1]
        m = _SUBSTG.match(leaf)
        if m:
            pid, ptype = m.group(1).upper(), m.group(2).upper()
            if ptype in ("001F", "101F"):
                ex.add(sdata.decode("utf-16-le", "replace").rstrip("\x00"))
            elif ptype in ("001E", "101E"):
                ex.add(_decode_8bit(sdata.rstrip(b"\x00")))
            elif ptype == "0102":
                if pid == "1009":
                    try:
                        rtf = lzfu_decompress(sdata)
                        ex.add(*rtf_text(rtf)[0])
                    except Exception as e:  # noqa: BLE001
                        ex.issue("msg", "%s：压缩 RTF 正文解压失败：%s" % (path, e))
                elif pid == "1013":
                    t = _decode_8bit(sdata)
                    ex.add(t, html_to_text(t))
                elif pid == "3701":
                    parent = path.rsplit("/", 1)[0] if "/" in path else ""
                    fname = None
                    for cand in ("3707001F", "3704001F", "3001001F"):
                        q = (parent + "/" if parent else "") + "__substg1.0_" + cand
                        if q in c.streams:
                            fname = c.streams[q].decode("utf-16-le", "replace").rstrip("\x00")
                            break
                    _extract(sdata, "%s!%s" % (name or "msg", fname or path), ex, depth + 1)
    # 其余流：通用字符串扫描（doc/ppt 正文、属性集等）
    for path, sdata in c.streams.items():
        leaf = path.rsplit("/", 1)[-1]
        if _SUBSTG.match(leaf):
            continue
        if "/VBA/" in "/" + path:
            continue   # VBA 模块流是 p-code 加压缩源码：源码已由 vba_sources 解压抽出，原始扫描只会产生乱码
        if leaf in ("Workbook", "Book"):
            ex.add(*scan_strings(sdata, 3))
            continue
        ex.add(*scan_strings(sdata))
    # 嵌入的 OLE/包对象（\x01Ole10Native、Package）
    for path, sdata in c.streams.items():
        leaf = path.rsplit("/", 1)[-1]
        if leaf == "\x01Ole10Native" and len(sdata) > 8:
            try:
                total = struct.unpack("<I", sdata[:4])[0]
                body = sdata[4:4 + total]
                p = 2
                fn_end = body.index(b"\x00", p)
                p = body.index(b"\x00", fn_end + 1) + 1
                p += 4
                tl = struct.unpack("<I", body[p:p + 4])[0]
                p += 4 + tl
                dl = struct.unpack("<I", body[p:p + 4])[0]
                _extract(body[p + 4:p + 4 + dl], "%s!%s" % (name, path), ex, depth + 1)
            except Exception:  # noqa: BLE001
                pass
        elif leaf in ("Package", "CONTENTS") and sdata[:4] in (b"PK\x03\x04", b"\xd0\xcf\x11\xe0"):
            _extract(sdata, "%s!%s" % (name, path), ex, depth + 1)


# ===========================================================================
# PDF：词法、对象、xref 校验、标准安全处理器解密、文本抽取
# ===========================================================================

class PDFError(Exception):
    pass


class PName(str):
    pass


class PStr(bytes):
    hexform = False


class PRef(tuple):
    @property
    def num(self):
        return self[0]

    @property
    def gen(self):
        return self[1]


class PKeyword(bytes):
    pass


class PStream:
    def __init__(self, d: dict, raw: bytes, num: int = 0, gen: int = 0):
        self.d = d
        self.raw = raw
        self.num = num
        self.gen = gen


_PDF_WS = b"\x00\t\n\x0c\r "
_PDF_DELIM = b"()<>[]{}/%"
_NUM_RE = re.compile(rb"[+-]?(\d+\.?\d*|\.\d+)")


class PLexer:
    def __init__(self, data: bytes, pos: int = 0, end: Optional[int] = None):
        self.d = data
        self.p = pos
        self.end = len(data) if end is None else end

    def ws(self):
        d, p, e = self.d, self.p, self.end
        while p < e:
            c = d[p]
            if c in _PDF_WS:
                p += 1
            elif c == 0x25:  # %
                while p < e and d[p] not in b"\r\n":
                    p += 1
            else:
                break
        self.p = p

    def token(self):
        self.ws()
        d, p, e = self.d, self.p, self.end
        if p >= e:
            return None
        c = d[p:p + 1]
        if c == b"(":
            return self._lit()
        if c == b"<":
            if d[p + 1:p + 2] == b"<":
                self.p = p + 2
                return PKeyword(b"<<")
            return self._hex()
        if c == b">":
            if d[p + 1:p + 2] == b">":
                self.p = p + 2
                return PKeyword(b">>")
            self.p = p + 1
            return PKeyword(b">")
        if c in (b"[", b"]", b"{", b"}"):
            self.p = p + 1
            return PKeyword(c)
        if c == b"/":
            q = p + 1
            while q < e and d[q] not in _PDF_WS and d[q] not in _PDF_DELIM:
                q += 1
            raw = d[p + 1:q]
            self.p = q
            name = re.sub(rb"#([0-9A-Fa-f]{2})", lambda m: bytes([int(m.group(1), 16)]), raw)
            return PName(name.decode("latin-1"))
        q = p
        while q < e and d[q] not in _PDF_WS and d[q] not in _PDF_DELIM:
            q += 1
        if q == p:
            self.p = p + 1
            return PKeyword(d[p:p + 1])
        w = d[p:q]
        self.p = q
        m = _NUM_RE.fullmatch(w)
        if m:
            if b"." in w:
                try:
                    return float(w)
                except ValueError:
                    return PKeyword(w)
            return int(w)
        return PKeyword(w)

    def _lit(self):
        d, e = self.d, self.end
        p = self.p + 1
        depth = 1
        out = bytearray()
        while p < e:
            c = d[p]
            if c == 0x5C:  # backslash
                p += 1
                if p >= e:
                    break
                c = d[p]
                m = {0x6E: 10, 0x72: 13, 0x74: 9, 0x62: 8, 0x66: 12, 0x28: 0x28, 0x29: 0x29, 0x5C: 0x5C}
                if c in m:
                    out.append(m[c])
                    p += 1
                elif 0x30 <= c <= 0x37:
                    q = p
                    while q < e and q < p + 3 and 0x30 <= d[q] <= 0x37:
                        q += 1
                    out.append(int(d[p:q], 8) & 0xFF)
                    p = q
                elif c == 0x0D:
                    p += 1
                    if p < e and d[p] == 0x0A:
                        p += 1
                elif c == 0x0A:
                    p += 1
                else:
                    out.append(c)
                    p += 1
                continue
            if c == 0x28:
                depth += 1
            elif c == 0x29:
                depth -= 1
                if depth == 0:
                    p += 1
                    break
            out.append(c)
            p += 1
        self.p = p
        return PStr(bytes(out))

    def _hex(self):
        d, e = self.d, self.end
        q = d.find(b">", self.p)
        if q < 0 or q > e:
            raise PDFError("十六进制字符串未闭合")
        h = re.sub(rb"[\s]", b"", d[self.p + 1:q])
        self.p = q + 1
        if len(h) % 2:
            h += b"0"
        try:
            s = PStr(binascii.unhexlify(h))
        except binascii.Error:
            raise PDFError("十六进制字符串非法")
        s.hexform = True
        return s


def _pparse(lx: PLexer, tok=None, depth=0):
    if tok is None:
        tok = lx.token()
    if depth > 200:
        raise PDFError("嵌套过深")
    if isinstance(tok, PKeyword):
        if tok == b"<<":
            dct = {}
            while True:
                k = lx.token()
                if k is None:
                    raise PDFError("字典未闭合")
                if isinstance(k, PKeyword) and k == b">>":
                    return dct
                if not isinstance(k, PName):
                    raise PDFError("字典键不是名字：%r" % (k,))
                dct[str(k)] = _pparse(lx, None, depth + 1)
        if tok == b"[":
            arr = []
            while True:
                t = lx.token()
                if t is None:
                    raise PDFError("数组未闭合")
                if isinstance(t, PKeyword) and t == b"]":
                    return arr
                arr.append(_pparse(lx, t, depth + 1))
        if tok == b"true":
            return True
        if tok == b"false":
            return False
        if tok == b"null":
            return None
        return tok
    if isinstance(tok, int) and not isinstance(tok, bool):
        save = lx.p
        t2 = lx.token()
        if isinstance(t2, int) and not isinstance(t2, bool):
            t3 = lx.token()
            if isinstance(t3, PKeyword) and t3 == b"R":
                return PRef((tok, t2))
        lx.p = save
        return tok
    return tok


_OBJ_RE = re.compile(rb"(\d+)\s+(\d+)\s+obj\b")
_PAD = bytes.fromhex("28BF4E5E4E758A4164004E56FFFA01082E2E00B6D0683E802F0CA9FE6453697A")


def pdf_xref_problems(data: bytes) -> List[str]:
    """严格检查 PDF 交叉引用：startxref → xref（表或流），每个 n 条目偏移处必须恰好是 "N G obj"，
    跟随 /Prev 链；对象出现在文件里但不在任何 xref 节中也报错。"""
    probs: List[str] = []
    tail = data[-2048:]
    if b"%%EOF" not in tail:
        probs.append("文件末尾缺少 %%EOF")
    si = data.rfind(b"startxref")
    if si < 0:
        return probs + ["缺少 startxref"]
    m = re.match(rb"startxref\s+(\d+)", data[si:si + 40])
    if not m:
        return probs + ["startxref 后没有偏移数字"]
    off = int(m.group(1))
    seen_sections = set()
    inuse: Dict[int, Tuple[int, int]] = {}
    compressed: Dict[int, int] = {}
    first = True
    while off is not None:
        if off in seen_sections:
            probs.append("xref /Prev 链出现环")
            break
        seen_sections.add(off)
        if off >= len(data):
            probs.append("xref 偏移 %d 超出文件长度" % off)
            break
        trailer = None
        if data[off:off + 4] == b"xref":
            p = off + 4
            lx = PLexer(data, p)
            while True:
                lx.ws()
                if data[lx.p:lx.p + 7] == b"trailer":
                    lx.p += 7
                    try:
                        trailer = _pparse(lx)
                    except PDFError as e:
                        probs.append("trailer 字典解析失败：%s" % e)
                        trailer = {}
                    break
                mm = re.match(rb"(\d+)[ \t]+(\d+)[ \t]*\r?\n?", data[lx.p:lx.p + 40])
                if not mm:
                    probs.append("xref 子节头格式错误（偏移 %d）" % lx.p)
                    break
                start, count = int(mm.group(1)), int(mm.group(2))
                q = lx.p + mm.end()
                # 子节头后允许单个 EOL；条目各 20 字节
                for k in range(count):
                    ent = data[q:q + 20]
                    em = re.fullmatch(rb"(\d{10}) (\d{5}) ([nf])(\r\n| \r| \n)", ent)
                    if not em:
                        probs.append("xref 条目 %d 不是 20 字节标准格式：%r" % (start + k, ent))
                        q += 20
                        continue
                    o, g, t = int(em.group(1)), int(em.group(2)), em.group(3)
                    num = start + k
                    if num == 0 and (t != b"f" or g != 65535) and first and start == 0:
                        probs.append("xref 第 0 项应为 0000000000 65535 f")
                    if t == b"n" and num not in inuse and num not in compressed:
                        inuse[num] = (o, g)
                    q += 20
                lx.p = q
        else:
            mo = _OBJ_RE.match(data, off)
            if not mo:
                probs.append("startxref/Prev 偏移 %d 处既不是 xref 也不是对象" % off)
                break
            try:
                lx = PLexer(data, mo.end())
                d = _pparse(lx)
            except PDFError as e:
                probs.append("xref 流对象解析失败：%s" % e)
                break
            if not isinstance(d, dict) or d.get("Type") != "XRef":
                probs.append("偏移 %d 处对象不是 /Type /XRef" % off)
                break
            trailer = d
            try:
                raw = _stream_raw_at(data, lx, d, None)
                dec = _apply_filters(raw, d)
                w = d.get("W")
                size = d.get("Size", 0)
                idx = d.get("Index", [0, size])
                rowlen = sum(w)
                pos = 0
                for a in range(0, len(idx), 2):
                    s0, cnt = idx[a], idx[a + 1]
                    for k in range(cnt):
                        row = dec[pos:pos + rowlen]
                        pos += rowlen
                        if len(row) < rowlen:
                            probs.append("xref 流数据长度不足")
                            break
                        f = []
                        q = 0
                        for wi in w:
                            f.append(int.from_bytes(row[q:q + wi], "big") if wi else None)
                            q += wi
                        typ = 1 if w[0] == 0 else f[0]
                        num = s0 + k
                        if typ == 1 and num not in inuse and num not in compressed:
                            inuse[num] = (f[1], f[2] or 0)
                        elif typ == 2 and num not in inuse and num not in compressed:
                            compressed[num] = f[1]
            except Exception as e:  # noqa: BLE001
                probs.append("xref 流解码失败：%s" % e)
                break
        if not isinstance(trailer, dict):
            break
        if first:
            if "Root" not in trailer:
                probs.append("trailer 缺少 /Root")
            if "Size" not in trailer:
                probs.append("trailer 缺少 /Size")
        if isinstance(trailer.get("XRefStm"), int):
            # 混合文件：只检查其可达性
            xo = trailer["XRefStm"]
            if not _OBJ_RE.match(data, xo):
                probs.append("/XRefStm 偏移 %d 处不是对象" % xo)
        prev = trailer.get("Prev")
        off = prev if isinstance(prev, int) else None
        first = False
    for num, (o, g) in sorted(inuse.items()):
        if num == 0:
            continue
        mo = _OBJ_RE.match(data, o) if o < len(data) else None
        if not mo:
            probs.append("xref 中对象 %d 的偏移 %d 处不是 \"%d %d obj\"（实际：%r）" % (num, o, num, g, data[o:o + 16]))
        elif int(mo.group(1)) != num or int(mo.group(2)) != g:
            probs.append("xref 中对象 %d %d 的偏移 %d 处是 \"%s %s obj\"" % (num, g, o, mo.group(1).decode(), mo.group(2).decode()))
    # 文件中存在却不在任何 xref 节中的对象
    for mo in _OBJ_RE.finditer(data):
        num = int(mo.group(1))
        st = mo.start()
        if st > 0 and data[st - 1] not in _PDF_WS:
            continue
        if num not in inuse and num not in compressed:
            probs.append("对象 %d 出现在偏移 %d，但不在任何 xref 节中" % (num, st))
    return probs


def _stream_raw_at(data: bytes, lx: PLexer, d: dict, resolve) -> bytes:
    lx.ws()
    if data[lx.p:lx.p + 6] != b"stream":
        raise PDFError("缺少 stream 关键字")
    p = lx.p + 6
    if data[p:p + 2] == b"\r\n":
        p += 2
    elif data[p:p + 1] in (b"\n", b"\r"):
        p += 1
    ln = d.get("Length")
    if isinstance(ln, PRef) and resolve is not None:
        ln = resolve(ln)
    if not isinstance(ln, int):
        e = data.find(b"endstream", p)
        if e < 0:
            raise PDFError("流没有 endstream")
        raw = data[p:e].rstrip(b"\r\n")
        return raw
    raw = data[p:p + ln]
    after = data[p + ln:p + ln + 20].lstrip(b"\r\n \t")
    if not after.startswith(b"endstream"):
        raise PDFError("流 /Length %d 与 endstream 位置不符" % ln)
    return raw


def _png_unpredict(data: bytes, cols: int, bpc: int = 8, colors: int = 1) -> bytes:
    bpp = max(1, colors * bpc // 8)
    rowlen = (cols * colors * bpc + 7) // 8
    out = bytearray()
    prev = bytearray(rowlen)
    p = 0
    while p < len(data):
        ft = data[p]
        row = bytearray(data[p + 1:p + 1 + rowlen])
        p += 1 + rowlen
        for i in range(len(row)):
            a = row[i - bpp] if i >= bpp else 0
            b = prev[i] if i < len(prev) else 0
            c = prev[i - bpp] if i >= bpp else 0
            if ft == 1:
                row[i] = (row[i] + a) & 0xFF
            elif ft == 2:
                row[i] = (row[i] + b) & 0xFF
            elif ft == 3:
                row[i] = (row[i] + (a + b) // 2) & 0xFF
            elif ft == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                row[i] = (row[i] + pr) & 0xFF
        out += row
        prev = row
    return bytes(out)


def _a85(data: bytes) -> bytes:
    d = data.strip()
    if d.startswith(b"<~"):
        d = d[2:]
    i = d.find(b"~>")
    if i >= 0:
        d = d[:i]
    d = re.sub(rb"\s", b"", d)
    return base64.a85decode(d)


def _lzw(data: bytes, early: int = 1) -> bytes:
    out = bytearray()
    table = [bytes([i]) for i in range(256)] + [b"", b""]
    bits = 9
    buf = 0
    nb = 0
    prev = None
    for byte in data:
        buf = (buf << 8) | byte
        nb += 8
        while nb >= bits:
            nb -= bits
            code = (buf >> nb) & ((1 << bits) - 1)
            if code == 256:
                table = table[:258]
                bits = 9
                prev = None
                continue
            if code == 257:
                return bytes(out)
            if prev is None:
                entry = table[code]
            elif code < len(table):
                entry = table[code]
                table.append(prev + entry[:1])
            else:
                entry = prev + prev[:1]
                table.append(entry)
            out += entry
            prev = entry
            if len(table) + early >= (1 << bits) and bits < 12:
                bits += 1
    return bytes(out)


def _apply_filters(raw: bytes, d: dict, resolve=None) -> bytes:
    f = d.get("Filter")
    parms = d.get("DecodeParms")
    if resolve:
        f = resolve(f)
        parms = resolve(parms)
    if f is None:
        return raw
    fl = f if isinstance(f, list) else [f]
    pl = parms if isinstance(parms, list) else [parms] * len(fl)
    data = raw
    for i, name in enumerate(fl):
        if resolve:
            name = resolve(name)
        p = pl[i] if i < len(pl) else None
        if resolve:
            p = resolve(p)
        if name in ("FlateDecode", "Fl"):
            try:
                data = zlib.decompress(data)
            except zlib.error:
                do = zlib.decompressobj()
                data = do.decompress(data)
                if not data:
                    raise PDFError("FlateDecode 解压失败")
        elif name in ("ASCIIHexDecode", "AHx"):
            h = re.sub(rb"\s", b"", data).rstrip(b">")
            if len(h) % 2:
                h += b"0"
            data = binascii.unhexlify(h)
        elif name in ("ASCII85Decode", "A85"):
            data = _a85(data)
        elif name in ("LZWDecode", "LZW"):
            data = _lzw(data, (p or {}).get("EarlyChange", 1) if isinstance(p, dict) else 1)
        elif name in ("RunLengthDecode", "RL"):
            out = bytearray()
            q = 0
            while q < len(data):
                n = data[q]
                if n == 128:
                    break
                if n < 128:
                    out += data[q + 1:q + 2 + n]
                    q += n + 2
                else:
                    out += data[q + 1:q + 2] * (257 - n)
                    q += 2
            data = bytes(out)
        elif name in ("DCTDecode", "DCT", "JPXDecode", "CCITTFaxDecode", "CCF", "JBIG2Decode", "Crypt"):
            raise PDFError("图像/特殊过滤器 %s（不解码）" % name)
        else:
            raise PDFError("未知过滤器 %s" % name)
        if isinstance(p, dict) and p.get("Predictor", 1) >= 10 and name in ("FlateDecode", "Fl", "LZWDecode", "LZW"):
            data = _png_unpredict(data, p.get("Columns", 1), p.get("BitsPerComponent", 8), p.get("Colors", 1))
    return data


def pdf_text_string(b: bytes) -> str:
    if b.startswith(b"\xfe\xff"):
        return b[2:].decode("utf-16-be", "replace")
    if b.startswith(b"\xff\xfe"):
        return b[2:].decode("utf-16-le", "replace")
    if b.startswith(b"\xef\xbb\xbf"):
        return b[3:].decode("utf-8", "replace")
    return b.decode("latin-1")


class PDFDoc:
    """独立的 PDF 读取器（对象定位、过滤器、加密、文本）。"""

    def __init__(self, data: bytes, password: Optional[str] = None):
        self.data = data
        self.problems: List[str] = []
        self.offsets: Dict[int, int] = {}
        self.in_objstm: Dict[int, int] = {}
        self.cache: Dict[int, object] = {}
        self.trailer: dict = {}
        self.encrypted = False
        self.decrypt_ok = True
        self.crypt = None
        self._load_xref()
        if "Encrypt" in self.trailer:
            self.encrypted = True
            self.decrypt_ok = False
            self._setup_crypt(password)

    # --- 对象定位 ---
    def _load_xref(self):
        d = self.data
        for mo in _OBJ_RE.finditer(d):
            st = mo.start()
            if st > 0 and d[st - 1] not in _PDF_WS:
                continue
            self.offsets[int(mo.group(1))] = st   # 后出现的覆盖前面（增量更新）
        si = d.rfind(b"startxref")
        m = re.match(rb"startxref\s+(\d+)", d[si:si + 40]) if si >= 0 else None
        off = int(m.group(1)) if m else None
        seen = set()
        trailers = []
        while off is not None and off not in seen and off < len(d):
            seen.add(off)
            tr = None
            if d[off:off + 4] == b"xref":
                t = d.find(b"trailer", off)
                if t < 0:
                    break
                try:
                    tr = _pparse(PLexer(d, t + 7))
                except PDFError:
                    tr = None
            else:
                mo = _OBJ_RE.match(d, off)
                if mo:
                    try:
                        lx = PLexer(d, mo.end())
                        tr = _pparse(lx)
                        if isinstance(tr, dict) and tr.get("Type") == "XRef":
                            raw = _stream_raw_at(d, lx, tr, None)
                            dec = _apply_filters(raw, tr)
                            w = tr["W"]
                            idx = tr.get("Index", [0, tr.get("Size", 0)])
                            rl = sum(w)
                            pos = 0
                            for a in range(0, len(idx), 2):
                                for k in range(idx[a + 1]):
                                    row = dec[pos:pos + rl]
                                    pos += rl
                                    f = []
                                    q = 0
                                    for wi in w:
                                        f.append(int.from_bytes(row[q:q + wi], "big") if wi else None)
                                        q += wi
                                    typ = 1 if w[0] == 0 else f[0]
                                    if typ == 2:
                                        self.in_objstm.setdefault(idx[a] + k, f[1])
                    except Exception:  # noqa: BLE001
                        tr = None
            if not isinstance(tr, dict):
                break
            trailers.append(tr)
            off = tr.get("Prev") if isinstance(tr.get("Prev"), int) else None
        merged: dict = {}
        for tr in reversed(trailers):
            merged.update(tr)
        if not merged:
            # 没有可用 trailer：找最后一个 trailer 关键字
            t = d.rfind(b"trailer")
            if t >= 0:
                try:
                    merged = _pparse(PLexer(d, t + 7))
                except PDFError:
                    merged = {}
        self.trailer = merged if isinstance(merged, dict) else {}

    def resolve(self, o, depth=0):
        while isinstance(o, PRef) and depth < 50:
            o = self.get(o.num)
            depth += 1
        return o

    def get(self, num: int):
        if num in self.cache:
            return self.cache[num]
        self.cache[num] = None
        obj = None
        if num in self.in_objstm:
            obj = self._from_objstm(num, self.in_objstm[num])
        elif num in self.offsets:
            obj = self._parse_at(self.offsets[num], num)
        self.cache[num] = obj
        return obj

    def _parse_at(self, off: int, num: int):
        d = self.data
        mo = _OBJ_RE.match(d, off)
        if not mo:
            return None
        gen = int(mo.group(2))
        lx = PLexer(d, mo.end())
        try:
            o = _pparse(lx)
        except PDFError as e:
            self.problems.append("对象 %d 解析失败：%s" % (num, e))
            return None
        lx.ws()
        if isinstance(o, dict) and d[lx.p:lx.p + 6] == b"stream":
            try:
                raw = _stream_raw_at(d, lx, o, self.resolve)
            except PDFError as e:
                self.problems.append("对象 %d：%s" % (num, e))
                e2 = d.find(b"endstream", lx.p)
                raw = d[lx.p + 7:e2] if e2 > 0 else b""
            return PStream(o, raw, num, gen)
        return self._decrypt_obj(o, num, gen) if self.crypt and not self._is_encrypt_dict(num) else o

    def _is_encrypt_dict(self, num):
        e = self.trailer.get("Encrypt")
        return isinstance(e, PRef) and e.num == num

    def _from_objstm(self, num: int, stm_num: int):
        st = self.get(stm_num)
        if not isinstance(st, PStream):
            return None
        try:
            data = self.stream_data(st)
        except Exception as e:  # noqa: BLE001
            self.problems.append("对象流 %d 解码失败：%s" % (stm_num, e))
            return None
        n = st.d.get("N", 0)
        first = st.d.get("First", 0)
        lx = PLexer(data)
        pairs = []
        for _ in range(n):
            a = lx.token()
            b = lx.token()
            pairs.append((a, b))
        for a, b in pairs:
            if a == num:
                lx2 = PLexer(data, first + b)
                try:
                    return _pparse(lx2)
                except PDFError:
                    return None
        return None

    # --- 流 ---
    def stream_data(self, st: PStream) -> bytes:
        raw = st.raw
        if self.crypt and st.d.get("Type") != "XRef":
            if not (st.d.get("Type") == "Metadata" and not self.crypt["encmeta"]):
                fl = st.d.get("Filter")
                ident = False
                if fl == "Crypt" or (isinstance(fl, list) and "Crypt" in fl):
                    ident = True
                if not ident:
                    raw = self._crypt_bytes(raw, st.num, st.gen, True)
        return _apply_filters(raw, st.d, self.resolve)

    # --- 加密 ---
    def _setup_crypt(self, password: Optional[str]):
        enc = self.resolve(self.trailer.get("Encrypt"))
        if not isinstance(enc, dict) or enc.get("Filter") != "Standard":
            self.problems.append("不支持的加密处理器：%r" % (enc.get("Filter") if isinstance(enc, dict) else enc))
            return
        V = enc.get("V", 0)
        R = enc.get("R", 2)
        O = bytes(enc.get("O", b""))
        U = bytes(enc.get("U", b""))
        P = enc.get("P", 0)
        idarr = self.trailer.get("ID") or [b""]
        id0 = bytes(self.resolve(idarr[0])) if idarr else b""
        encmeta = enc.get("EncryptMetadata", True) is not False
        klen = (enc.get("Length", 40) // 8) if V in (2, 3) else (5 if V == 1 else 16)
        strm = "V2"
        strf = "V2"
        if V >= 4:
            cf = enc.get("CF", {}) or {}
            sname = enc.get("StmF", "Identity")
            tname = enc.get("StrF", "Identity")
            def cfm(n):
                if n == "Identity":
                    return "None"
                c = cf.get(n, {}) if isinstance(cf, dict) else {}
                return c.get("CFM", "None")
            strm = cfm(sname)
            strf = cfm(tname)
            if V == 4:
                klen = 16
                lk = None
                c = cf.get(sname) if isinstance(cf, dict) else None
                if isinstance(c, dict) and isinstance(c.get("Length"), int):
                    lk = c["Length"]
                if lk:
                    klen = lk if lk <= 32 else lk // 8
        pwds = []
        if password is not None:
            pwds.append(password)
        pwds.append("")
        key = None
        for pw in pwds:
            try:
                if R >= 5:
                    key = self._r6_key(pw, R, O, U, enc)
                else:
                    key = self._r4_user(pw.encode("latin-1", "replace") if not _has_nonlatin(pw) else pw.encode("utf-8"),
                                        O, U, P, id0, R, klen, encmeta)
                    if key is None:
                        key = self._r4_owner(pw.encode("latin-1", "replace") if not _has_nonlatin(pw) else pw.encode("utf-8"),
                                             O, U, P, id0, R, klen, encmeta)
            except Exception as e:  # noqa: BLE001
                self.problems.append("解密计算出错：%s" % e)
                key = None
            if key:
                break
        if not key:
            return
        self.crypt = {"key": key, "R": R, "V": V, "stm": strm, "str": strf, "encmeta": encmeta}
        self.decrypt_ok = True
        self.cache.clear()

    @staticmethod
    def _r4_key(pw: bytes, O, P, id0, R, klen, encmeta):
        h = hashlib.md5((pw + _PAD)[:32] + O[:32] + struct.pack("<i", P if P < 2 ** 31 else P - 2 ** 32) + id0
                        + (b"\xff\xff\xff\xff" if R >= 4 and not encmeta else b"")).digest()
        if R >= 3:
            for _ in range(50):
                h = hashlib.md5(h[:klen]).digest()
        return h[:klen]

    def _r4_user(self, pw, O, U, P, id0, R, klen, encmeta):
        from . import aes as _aes
        key = self._r4_key(pw, O, P, id0, R, klen, encmeta)
        if R == 2:
            ok = _aes.rc4(key, _PAD) == U[:32]
        else:
            x = _aes.rc4(key, hashlib.md5(_PAD + id0).digest())
            for i in range(1, 20):
                x = _aes.rc4(bytes(b ^ i for b in key), x)
            ok = x[:16] == U[:16]
        return key if ok else None

    def _r4_owner(self, pw, O, U, P, id0, R, klen, encmeta):
        from . import aes as _aes
        h = hashlib.md5((pw + _PAD)[:32]).digest()
        if R >= 3:
            for _ in range(50):
                h = hashlib.md5(h).digest()
        ok = h[:klen if R >= 3 else 5]
        if R == 2:
            upw = _aes.rc4(ok, O[:32])
        else:
            x = O[:32]
            for i in range(19, -1, -1):
                x = _aes.rc4(bytes(b ^ i for b in ok), x)
            upw = x
        return self._r4_user(upw, O, U, P, id0, R, klen, encmeta)

    @staticmethod
    def _hash2b(pw: bytes, salt: bytes, udata: bytes, R: int) -> bytes:
        from . import aes as _aes
        k = hashlib.sha256(pw + salt + udata).digest()
        if R == 5:
            return k
        i = 0
        while True:
            k1 = (pw + k + udata) * 64
            e = _aes.cbc_encrypt(k[:16], k[16:32], k1, pad=False)
            m = sum(e[:16]) % 3
            k = (hashlib.sha256, hashlib.sha384, hashlib.sha512)[m](e).digest()
            i += 1
            if i >= 64 and e[-1] <= i - 32:
                break
        return k[:32]

    def _r6_key(self, pw: str, R, O, U, enc):
        from . import aes as _aes
        p = pw.encode("utf-8")[:127]
        if self._hash2b(p, U[32:40], b"", R) == U[:32]:
            ik = self._hash2b(p, U[40:48], b"", R)
            return _aes.cbc_decrypt(ik, b"\x00" * 16, bytes(enc.get("UE", b"")), unpad=False)
        if self._hash2b(p, O[32:40], U[:48], R) == O[:32]:
            ik = self._hash2b(p, O[40:48], U[:48], R)
            return _aes.cbc_decrypt(ik, b"\x00" * 16, bytes(enc.get("OE", b"")), unpad=False)
        return None

    def _crypt_bytes(self, b: bytes, num: int, gen: int, is_stream: bool) -> bytes:
        from . import aes as _aes
        c = self.crypt
        method = c["stm"] if is_stream else c["str"]
        if c["V"] < 4:
            method = "V2"
        if method == "None":
            return b
        if c["R"] >= 5:
            if len(b) < 16:
                return b
            try:
                return _aes.cbc_decrypt(c["key"], b[:16], b[16:] if len(b[16:]) % 16 == 0 else b[16:len(b) - len(b) % 16])
            except Exception:  # noqa: BLE001
                return _aes.cbc_decrypt(c["key"], b[:16], b[16:len(b) - (len(b) - 16) % 16], unpad=False)
        key = c["key"]
        ok = hashlib.md5(key + struct.pack("<I", num)[:3] + struct.pack("<I", gen)[:2]
                         + (b"sAlT" if method == "AESV2" else b"")).digest()[:min(len(key) + 5, 16)]
        if method == "AESV2":
            if len(b) < 32:
                return b
            try:
                return _aes.cbc_decrypt(ok, b[:16], b[16:])
            except Exception:  # noqa: BLE001
                return _aes.cbc_decrypt(ok, b[:16], b[16:len(b) - (len(b) - 16) % 16], unpad=False)
        return _aes.rc4(ok, b)

    def _decrypt_obj(self, o, num, gen):
        if isinstance(o, PStr):
            n = PStr(self._crypt_bytes(bytes(o), num, gen, False))
            n.hexform = o.hexform
            return n
        if isinstance(o, list):
            return [self._decrypt_obj(x, num, gen) for x in o]
        if isinstance(o, dict):
            return {k: self._decrypt_obj(v, num, gen) for k, v in o.items()}
        return o

    # --- 文本 ---
    def all_objects(self):
        nums = set(self.offsets) | set(self.in_objstm)
        for n in sorted(nums):
            yield n, self.get(n)


def _has_nonlatin(s: str) -> bool:
    return any(ord(c) > 255 for c in s)


def _parse_cmap(data: bytes) -> Tuple[Dict[bytes, str], List[int]]:
    m: Dict[bytes, str] = {}
    lens = set()
    s = data
    for blk in re.finditer(rb"begincodespacerange(.*?)endcodespacerange", s, re.S):
        for a, _b in re.findall(rb"<([0-9A-Fa-f]+)>\s*<([0-9A-Fa-f]+)>", blk.group(1)):
            lens.add(len(a) // 2)

    def u(h):
        try:
            return binascii.unhexlify(h if len(h) % 2 == 0 else h + b"0").decode("utf-16-be", "replace")
        except Exception:  # noqa: BLE001
            return ""
    for blk in re.finditer(rb"beginbfchar(.*?)endbfchar", s, re.S):
        for a, b in re.findall(rb"<([0-9A-Fa-f]+)>\s*<([0-9A-Fa-f]*)>", blk.group(1)):
            m[binascii.unhexlify(a)] = u(b)
            lens.add(len(a) // 2)
    for blk in re.finditer(rb"beginbfrange(.*?)endbfrange", s, re.S):
        body = blk.group(1)
        for mm in re.finditer(rb"<([0-9A-Fa-f]+)>\s*<([0-9A-Fa-f]+)>\s*(<[0-9A-Fa-f]*>|\[[^\]]*\])", body):
            lo, hi, dst = int(mm.group(1), 16), int(mm.group(2), 16), mm.group(3)
            nb = len(mm.group(1)) // 2
            lens.add(nb)
            if hi - lo > 65536:
                continue
            if dst.startswith(b"["):
                items = re.findall(rb"<([0-9A-Fa-f]*)>", dst)
                for k, it in enumerate(items):
                    m[(lo + k).to_bytes(nb, "big")] = u(it)
            else:
                base = binascii.unhexlify(dst[1:-1]) if len(dst) > 2 else b""
                for k in range(hi - lo + 1):
                    if len(base) >= 2:
                        v = int.from_bytes(base, "big") + k
                        try:
                            ch = v.to_bytes(len(base), "big").decode("utf-16-be")
                        except (UnicodeDecodeError, OverflowError):
                            ch = ""
                    else:
                        ch = ""
                    m[(lo + k).to_bytes(nb, "big")] = ch
    return m, sorted(lens) or [1]


class _Font:
    def __init__(self, doc: PDFDoc, fd):
        self.cmap = None
        self.lens = [1]
        self.two_byte = False
        self.enc = "cp1252"
        fd = doc.resolve(fd)
        if not isinstance(fd, dict):
            return
        st = doc.resolve(fd.get("ToUnicode"))
        if isinstance(st, PStream):
            try:
                self.cmap, self.lens = _parse_cmap(doc.stream_data(st))
            except Exception:  # noqa: BLE001
                self.cmap = None
        if fd.get("Subtype") == "Type0":
            self.two_byte = True
            e = doc.resolve(fd.get("Encoding"))
            if isinstance(e, str):
                if "GBK" in e or "GB-EUC" in e or "GBpc" in e or "GBT" in e:
                    self.enc = "gb18030"
                elif "B5" in e or "ETen" in e:
                    self.enc = "cp950"
                else:
                    self.enc = "utf-16-be"
            else:
                self.enc = "utf-16-be"
        else:
            e = doc.resolve(fd.get("Encoding"))
            if isinstance(e, dict):
                e = e.get("BaseEncoding")
            self.enc = {"MacRomanEncoding": "mac_roman", "WinAnsiEncoding": "cp1252"}.get(e, "cp1252")

    def decode(self, b: bytes) -> str:
        if self.cmap:
            out = []
            i = 0
            lens = sorted(self.lens, reverse=True)
            while i < len(b):
                for L in lens:
                    c = b[i:i + L]
                    if c in self.cmap:
                        out.append(self.cmap[c])
                        i += L
                        break
                else:
                    L = 2 if self.two_byte else 1
                    out.append(b[i:i + L].decode(self.enc if self.two_byte else "cp1252", "replace"))
                    i += L
            return "".join(out)
        if self.two_byte:
            return b.decode(self.enc, "replace")
        return b.decode(self.enc, "replace")


def _content_text(doc: PDFDoc, data: bytes, resources, out: List[str], depth: int = 0,
                  seen_xobj: Optional[set] = None) -> None:
    if depth > 12:
        return
    seen_xobj = seen_xobj if seen_xobj is not None else set()
    res = doc.resolve(resources) or {}
    fonts = doc.resolve(res.get("Font")) if isinstance(res, dict) else None
    fonts = fonts if isinstance(fonts, dict) else {}
    xobjs = doc.resolve(res.get("XObject")) if isinstance(res, dict) else None
    xobjs = xobjs if isinstance(xobjs, dict) else {}
    fcache: Dict[str, _Font] = {}
    cur = None
    lines: List[str] = []
    lines_sp: List[str] = []
    line: List[str] = []
    line_sp: List[str] = []

    def nl():
        if line or line_sp:
            lines.append("".join(line))
            lines_sp.append("".join(line_sp))
        line.clear()
        line_sp.clear()

    def dec(s):
        if cur is not None:
            return cur.decode(bytes(s))
        b = bytes(s)
        if getattr(s, "hexform", False) and len(b) % 2 == 0:
            return b.decode("utf-16-be", "replace")
        return b.decode("latin-1")

    lx = PLexer(data)
    stack: List[object] = []
    guard = 0
    while True:
        guard += 1
        if guard > 2000000:
            break
        try:
            t = lx.token()
        except PDFError:
            break
        if t is None:
            break
        if isinstance(t, PKeyword) and t not in (b"<<", b"[", b">>", b"]"):
            op = bytes(t)
            if op == b"BI":
                q = data.find(b"ID", lx.p)
                if q < 0:
                    break
                r = re.compile(rb"\sEI(\s|$)").search(data, q + 3)
                lx.p = r.end() if r else len(data)
                stack.clear()
                continue
            if op == b"Tf" and len(stack) >= 2 and isinstance(stack[-2], str):
                fn = stack[-2]
                if fn not in fcache:
                    fcache[fn] = _Font(doc, fonts.get(fn))
                cur = fcache[fn]
            elif op in (b"Tj", b"'", b'"') and stack and isinstance(stack[-1], PStr):
                if op != b"Tj":
                    nl()
                s = dec(stack[-1])
                line.append(s)
                line_sp.append(s)
            elif op == b"TJ" and stack and isinstance(stack[-1], list):
                for it in stack[-1]:
                    if isinstance(it, PStr):
                        s = dec(it)
                        line.append(s)
                        line_sp.append(s)
                    elif isinstance(it, (int, float)) and it < -250:
                        line_sp.append(" ")
            elif op in (b"Td", b"TD") and len(stack) >= 2:
                if stack[-1] != 0:
                    nl()
                else:
                    line_sp.append(" ")
            elif op in (b"T*", b"ET", b"BT", b"Tm"):
                nl()
            elif op == b"Do" and stack and isinstance(stack[-1], str):
                xo = xobjs.get(stack[-1])
                key = xo.num if isinstance(xo, PRef) else id(xo)
                xo = doc.resolve(xo)
                if isinstance(xo, PStream) and xo.d.get("Subtype") == "Form" and key not in seen_xobj:
                    seen_xobj.add(key)
                    try:
                        _content_text(doc, doc.stream_data(xo), xo.d.get("Resources", res), out, depth + 1, seen_xobj)
                    except Exception:  # noqa: BLE001
                        pass
            stack.clear()
            continue
        try:
            stack.append(_pparse(lx, t))
        except PDFError:
            stack.clear()
    nl()
    out.append("\n".join(lines))
    sp = "\n".join(lines_sp)
    if sp != out[-1]:
        out.append(sp)


def _extract_pdf(data: bytes, name: str, ex: "Extraction", depth: int) -> None:
    doc = PDFDoc(data, ex.password)
    for p in doc.problems:
        ex.issue("pdf", "%s：%s" % (name or "PDF", p))
    if doc.encrypted:
        ex.encrypted = True
        if not doc.crypt:
            ex.encrypted_parts.append(name or "PDF")
            ex.unver("%s：PDF 已加密且无法用 候选口令（credential 埋设值，或空口令）解密" % (name or "文件"))
            return
        ex.decrypted = True
    used_streams = set()
    # 页面内容
    root = doc.resolve(doc.trailer.get("Root"))
    pages: List[Tuple[dict, object]] = []

    def walk_pages(node, inh_res, d=0, seen=None):
        seen = seen if seen is not None else set()
        if d > 64:
            return
        nd = doc.resolve(node)
        if not isinstance(nd, dict):
            return
        key = node.num if isinstance(node, PRef) else id(nd)
        if key in seen:
            return
        seen.add(key)
        res = nd.get("Resources", inh_res)
        if nd.get("Type") == "Pages" or "Kids" in nd:
            for k in doc.resolve(nd.get("Kids")) or []:
                walk_pages(k, res, d + 1, seen)
        else:
            pages.append((nd, res))
    if isinstance(root, dict):
        walk_pages(root.get("Pages"), None)
    else:
        ex.issue("pdf", "%s：无法解析 /Root 目录对象" % (name or "PDF"))
    for pg, res in pages:
        cont = pg.get("Contents")
        cl = doc.resolve(cont)
        items = cl if isinstance(cl, list) else [cont]
        buf = b""
        for it in items:
            st = doc.resolve(it)
            if isinstance(it, PRef):
                used_streams.add(it.num)
            if isinstance(st, PStream):
                try:
                    buf += doc.stream_data(st) + b"\n"
                except Exception as e:  # noqa: BLE001
                    ex.issue("pdf", "%s：页面内容流解码失败：%s" % (name or "PDF", e))
        if buf:
            out: List[str] = []
            _content_text(doc, buf, res, out)
            ex.add(*out)
        for an in doc.resolve(pg.get("Annots")) or []:
            a = doc.resolve(an)
            if isinstance(a, dict):
                ap = doc.resolve(a.get("AP"))
                if isinstance(ap, dict):
                    n = doc.resolve(ap.get("N"))
                    sts = [n] if isinstance(n, PStream) else ([doc.resolve(v) for v in n.values()] if isinstance(n, dict) else [])
                    for st in sts:
                        if isinstance(st, PStream):
                            used_streams.add(st.num)
                            try:
                                out = []
                                _content_text(doc, doc.stream_data(st), st.d.get("Resources", res), out)
                                ex.add(*out)
                            except Exception:  # noqa: BLE001
                                pass
    # 所有对象里的字符串（Info、注释、书签、URI、表单、JS…）+ 文本类流 + 嵌入文件
    enc_num = doc.trailer.get("Encrypt").num if isinstance(doc.trailer.get("Encrypt"), PRef) else None

    def strings_in(o, d=0):
        if d > 60:
            return
        if isinstance(o, PStr):
            ex.add(pdf_text_string(bytes(o)))
        elif isinstance(o, list):
            for x in o:
                strings_in(x, d + 1)
        elif isinstance(o, dict):
            for k, v in o.items():
                if k in ("ID", "O", "U", "OE", "UE", "Perms"):
                    continue
                strings_in(v, d + 1)
    info = doc.resolve(doc.trailer.get("Info"))
    if isinstance(info, dict):
        strings_in(info)
    filespecs: Dict[int, str] = {}
    for num, o in doc.all_objects():
        if num == enc_num:
            continue
        if isinstance(o, PStream):
            strings_in(o.d)
        else:
            strings_in(o)
        if isinstance(o, dict) and ("EF" in o):
            ef = doc.resolve(o.get("EF"))
            fn = o.get("UF") or o.get("F")
            fn = pdf_text_string(bytes(fn)) if isinstance(fn, PStr) else "embedded"
            if isinstance(ef, dict):
                for v in ef.values():
                    if isinstance(v, PRef):
                        filespecs[v.num] = fn
    for num, o in doc.all_objects():
        if not isinstance(o, PStream) or num in used_streams:
            continue
        t = o.d.get("Type")
        st = o.d.get("Subtype")
        if t in ("XRef", "ObjStm") or st == "Image" or t == "XObject" and st == "Image":
            if t == "ObjStm":
                continue
            continue
        try:
            dd = doc.stream_data(o)
        except PDFError:
            continue
        except Exception:  # noqa: BLE001
            continue
        if num in filespecs or t == "EmbeddedFile":
            _extract(dd, "%s!%s" % (name or "pdf", filespecs.get(num, "embedded")), ex, depth + 1)
            continue
        if st == "Form":
            out = []
            _content_text(doc, dd, o.d.get("Resources"), out)
            ex.add(*out)
            continue
        if "Length1" in o.d or "Length2" in o.d or st in ("Type1C", "CIDFontType0C", "OpenType"):
            continue
        dt = decode_text(dd)
        if dt and _is_texty(dt[0]):
            ex.add(dt[0])
            if dt[0].lstrip().startswith("<"):
                xo: List[str] = []
                if xml_texts(dd, xo) is None:
                    ex.add(*xo)


# ===========================================================================
# 7z 独立读取器（Copy / LZMA / LZMA2 / Deflate / BZip2 / BCJ / Delta / 7zAES）
# ===========================================================================

class SevenZipError(Exception):
    pass


class _B:
    def __init__(self, b: bytes):
        self.b = b
        self.p = 0

    def byte(self) -> int:
        if self.p >= len(self.b):
            raise SevenZipError("头部截断")
        v = self.b[self.p]
        self.p += 1
        return v

    def bytes(self, n: int) -> bytes:
        if self.p + n > len(self.b):
            raise SevenZipError("头部截断")
        v = self.b[self.p:self.p + n]
        self.p += n
        return v

    def num(self) -> int:
        first = self.byte()
        mask = 0x80
        val = 0
        for i in range(8):
            if not first & mask:
                hi = first & (mask - 1)
                return val | (hi << (8 * i))
            val |= self.byte() << (8 * i)
            mask >>= 1
        return val

    def u32(self) -> int:
        return struct.unpack("<I", self.bytes(4))[0]

    def u64(self) -> int:
        return struct.unpack("<Q", self.bytes(8))[0]


def _bits(r: _B, n: int) -> List[bool]:
    out = []
    mask = 0
    cur = 0
    for _ in range(n):
        if mask == 0:
            cur = r.byte()
            mask = 0x80
        out.append(bool(cur & mask))
        mask >>= 1
    return out


class SevenZip:
    """读取 7z：files = [(名称, bytes 或 None(目录))]；problems 为结构问题。"""

    def __init__(self, data: bytes, password: Optional[str] = None):
        self.data = data
        self.password = password
        self.problems: List[str] = []
        self.files: List[Tuple[str, Optional[bytes]]] = []
        self.encrypted = False
        if data[:6] != b"7z\xbc\xaf\x27\x1c":
            raise SevenZipError("7z 签名错误")
        start_crc = struct.unpack("<I", data[8:12])[0]
        if zlib.crc32(data[12:32]) != start_crc:
            raise SevenZipError("起始头 CRC 不符")
        nofs, nsize, ncrc = struct.unpack("<QQI", data[12:32])
        hb = data[32 + nofs:32 + nofs + nsize]
        if len(hb) != nsize:
            raise SevenZipError("下一个头越界")
        if zlib.crc32(hb) != ncrc:
            raise SevenZipError("下一个头 CRC 不符")
        if nsize == 0:
            return
        r = _B(hb)
        t = r.byte()
        guard = 0
        while t == 0x17:
            guard += 1
            if guard > 4:
                raise SevenZipError("编码头嵌套过多")
            si = self._streams_info(r)
            outs = self._unpack_all(si)
            hb = b"".join(outs)
            r = _B(hb)
            t = r.byte()
        if t != 0x01:
            raise SevenZipError("未知头类型 0x%02X" % t)
        self._header(r)

    # -- 结构 --
    def _streams_info(self, r: _B) -> dict:
        si = {"packpos": 0, "packsizes": [], "folders": [], "sub": None}
        while True:
            t = r.byte()
            if t == 0x00:
                return si
            if t == 0x06:
                si["packpos"] = r.num()
                n = r.num()
                while True:
                    u = r.byte()
                    if u == 0x00:
                        break
                    if u == 0x09:
                        si["packsizes"] = [r.num() for _ in range(n)]
                    elif u == 0x0A:
                        self._digests(r, n)
                    else:
                        raise SevenZipError("PackInfo 未知属性 %d" % u)
            elif t == 0x07:
                if r.byte() != 0x0B:
                    raise SevenZipError("缺少 kFolder")
                nf = r.num()
                if r.byte() != 0:
                    raise SevenZipError("不支持外部 folder")
                folders = [self._folder(r) for _ in range(nf)]
                if r.byte() != 0x0C:
                    raise SevenZipError("缺少 kCodersUnPackSize")
                for f in folders:
                    f["unpack"] = [r.num() for _ in range(f["nout"])]
                u = r.byte()
                if u == 0x0A:
                    dg = self._digests(r, nf)
                    for f, d in zip(folders, dg):
                        f["crc"] = d
                    u = r.byte()
                if u != 0x00:
                    raise SevenZipError("UnPackInfo 结尾错误")
                si["folders"] = folders
            elif t == 0x08:
                si["sub"] = self._substreams(r, si["folders"])
            else:
                raise SevenZipError("StreamsInfo 未知属性 %d" % t)

    def _digests(self, r: _B, n: int) -> List[Optional[int]]:
        alldef = r.byte()
        defined = [True] * n if alldef else _bits(r, n)
        return [r.u32() if d else None for d in defined]

    def _folder(self, r: _B) -> dict:
        nc = r.num()
        coders = []
        nin = nout = 0
        for _ in range(nc):
            fl = r.byte()
            mid = r.bytes(fl & 0x0F)
            ci, co = (r.num(), r.num()) if fl & 0x10 else (1, 1)
            props = r.bytes(r.num()) if fl & 0x20 else b""
            if fl & 0x80:
                raise SevenZipError("不支持替代方法")
            coders.append({"id": mid, "nin": ci, "nout": co, "props": props, "in0": nin, "out0": nout})
            nin += ci
            nout += co
        binds = [(r.num(), r.num()) for _ in range(nout - 1)]
        npacked = nin - len(binds)
        if npacked == 1:
            bound_in = {b[0] for b in binds}
            packed = [i for i in range(nin) if i not in bound_in]
        else:
            packed = [r.num() for _ in range(npacked)]
        return {"coders": coders, "binds": binds, "packed": packed, "nin": nin, "nout": nout}

    def _substreams(self, r: _B, folders) -> dict:
        nums = [1] * len(folders)
        sizes: List[List[int]] = []
        t = r.byte()
        if t == 0x0D:
            nums = [r.num() for _ in folders]
            t = r.byte()
        if t == 0x09:
            for f, n in zip(folders, nums):
                if n == 0:
                    sizes.append([])
                    continue
                s = [r.num() for _ in range(n - 1)]
                s.append(self._folder_size(f) - sum(s))
                sizes.append(s)
            t = r.byte()
        else:
            for f, n in zip(folders, nums):
                sizes.append([self._folder_size(f)] if n == 1 else [])
        crcs: List[Optional[int]] = []
        unknown = 0
        for f, n in zip(folders, nums):
            if not (n == 1 and f.get("crc") is not None):
                unknown += n
        if t == 0x0A:
            dg = self._digests(r, unknown)
            k = 0
            for f, n in zip(folders, nums):
                if n == 1 and f.get("crc") is not None:
                    crcs.append(f["crc"])
                else:
                    for _ in range(n):
                        crcs.append(dg[k])
                        k += 1
            t = r.byte()
        else:
            for f, n in zip(folders, nums):
                if n == 1 and f.get("crc") is not None:
                    crcs.append(f["crc"])
                else:
                    crcs.extend([None] * n)
        if t != 0x00:
            raise SevenZipError("SubStreamsInfo 结尾错误")
        return {"nums": nums, "sizes": sizes, "crcs": crcs}

    def _folder_size(self, f) -> int:
        bound_out = {b[1] for b in f["binds"]}
        for i in range(f["nout"]):
            if i not in bound_out:
                return f["unpack"][i]
        return 0

    # -- 解码 --
    def _unpack_all(self, si) -> List[bytes]:
        outs = []
        pos = 32 + si["packpos"]
        pi = 0
        for f in si["folders"]:
            packs = []
            for _ in f["packed"]:
                sz = si["packsizes"][pi]
                packs.append(self.data[pos:pos + sz])
                if len(packs[-1]) != sz:
                    raise SevenZipError("压缩流越界")
                pos += sz
                pi += 1
            out = self._decode_folder(f, packs)
            if f.get("crc") is not None and zlib.crc32(out) != f["crc"]:
                raise SevenZipError("folder CRC 不符")
            outs.append(out)
        return outs

    def _decode_folder(self, f, packs) -> bytes:
        bound_out = {b[1] for b in f["binds"]}
        main_out = [i for i in range(f["nout"]) if i not in bound_out][0]
        return self._decode_out(f, packs, main_out, 0)

    def _decode_out(self, f, packs, out_idx, depth) -> bytes:
        if depth > 8:
            raise SevenZipError("coder 链过深")
        coder = None
        for c in f["coders"]:
            if c["out0"] <= out_idx < c["out0"] + c["nout"]:
                coder = c
        if coder is None or coder["nin"] != 1 or coder["nout"] != 1:
            raise SevenZipError("不支持的 coder 结构（如 BCJ2）")
        in_idx = coder["in0"]
        size = f["unpack"][out_idx]
        mid = coder["id"]
        # 输入
        src_pair = None
        for b in f["binds"]:
            if b[0] == in_idx:
                src_pair = b
        # 可以合并成一条 lzma 原始过滤器链的情况：BCJ/Delta 的输入来自 LZMA/LZMA2
        if mid in (b"\x03\x03\x01\x03", b"\x03") and src_pair is not None:
            sub = [c for c in f["coders"] if c["out0"] == src_pair[1]][0]
            if sub["id"] in (b"\x03\x01\x01", b"\x21") and sub["in0"] not in {b[0] for b in f["binds"]}:
                filt0 = {"id": lzma.FILTER_X86} if mid != b"\x03" else {"id": lzma.FILTER_DELTA, "dist": coder["props"][0] + 1}
                raw = packs[f["packed"].index(sub["in0"])]
                return self._lzma(sub, raw, size, pre=filt0)
        if src_pair is not None:
            inp = self._decode_out(f, packs, src_pair[1], depth + 1)
        else:
            inp = packs[f["packed"].index(in_idx)]
        if mid == b"\x00":
            return inp[:size]
        if mid in (b"\x03\x01\x01", b"\x21"):
            return self._lzma(coder, inp, size)
        if mid == b"\x04\x01\x08":
            return zlib.decompressobj(-15).decompress(inp)[:size]
        if mid == b"\x04\x02\x02":
            return bz2.decompress(inp)[:size]
        if mid == b"\x06\xf1\x07\x01":
            self.encrypted = True
            return self._aes(coder["props"], inp, size)
        if mid in (b"\x03\x03\x01\x03", b"\x03"):
            filt = {"id": lzma.FILTER_X86} if mid != b"\x03" else {"id": lzma.FILTER_DELTA, "dist": coder["props"][0] + 1}
            raise SevenZipError("单独的 BCJ/Delta 过滤器暂不支持（%r）" % (filt,))
        raise SevenZipError("不支持的压缩方法 %s" % mid.hex())

    def _lzma(self, coder, raw, size, pre=None) -> bytes:
        p = coder["props"]
        if coder["id"] == b"\x21":
            d = p[0]
            dict_size = 0xFFFFFFFF if d == 40 else (2 | (d & 1)) << (d // 2 + 11)
            filt = {"id": lzma.FILTER_LZMA2, "dict_size": dict_size}
        else:
            b0 = p[0]
            filt = {"id": lzma.FILTER_LZMA1, "lc": b0 % 9, "lp": (b0 // 9) % 5, "pb": b0 // 45,
                    "dict_size": struct.unpack("<I", p[1:5])[0]}
        chain = ([pre] if pre else []) + [filt]
        dec = lzma.LZMADecompressor(format=lzma.FORMAT_RAW, filters=chain)
        try:
            out = dec.decompress(raw, max_length=size)
        except lzma.LZMAError as e:
            raise SevenZipError("LZMA 解压失败：%s" % e)
        if len(out) != size:
            raise SevenZipError("LZMA 输出长度 %d ≠ %d" % (len(out), size))
        return out

    def _aes(self, props: bytes, data: bytes, size: int) -> bytes:
        from . import aes as _aes
        if self.password is None:
            raise SevenZipError("7zAES 加密，没有可用的候选口令（各文件 credential 埋设值）")
        b0 = props[0]
        ncp = b0 & 0x3F
        salt = iv = b""
        if b0 & 0xC0:
            b1 = props[1]
            ssz = ((b0 >> 7) & 1) + (b1 >> 4)
            isz = ((b0 >> 6) & 1) + (b1 & 0x0F)
            salt = props[2:2 + ssz]
            iv = props[2 + ssz:2 + ssz + isz]
        pw = self.password.encode("utf-16-le")
        if ncp == 0x3F:
            key = (salt + pw + b"\x00" * 32)[:32]
        else:
            h = hashlib.sha256()
            blk = salt + pw
            for i in range(1 << ncp):
                h.update(blk + i.to_bytes(8, "little"))
            key = h.digest()
        iv = (iv + b"\x00" * 16)[:16]
        body = data[:len(data) - len(data) % 16]
        return _aes.cbc_decrypt(key, iv, body, unpad=False)[:size]

    def _header(self, r: _B) -> None:
        t = r.byte()
        si = None
        if t == 0x02:
            while r.byte() != 0:
                r.bytes(r.num())
            t = r.byte()
        if t == 0x03:
            self._streams_info(r)
            t = r.byte()
        if t == 0x04:
            si = self._streams_info(r)
            t = r.byte()
        names: List[str] = []
        empty_stream: List[bool] = []
        empty_file: List[bool] = []
        nfiles = 0
        if t == 0x05:
            nfiles = r.num()
            while True:
                pt = r.byte()
                if pt == 0:
                    break
                sz = r.num()
                body = _B(r.bytes(sz))
                if pt == 0x11:
                    if body.byte() != 0:
                        raise SevenZipError("不支持外部文件名")
                    raw = body.b[body.p:]
                    names = raw.decode("utf-16-le").split("\x00")[:nfiles]
                elif pt == 0x0E:
                    empty_stream = _bits(body, nfiles)
                elif pt == 0x0F:
                    empty_file = _bits(body, sum(empty_stream))
            t = r.byte()
        if t != 0x00:
            raise SevenZipError("头部结尾错误")
        if not empty_stream:
            empty_stream = [False] * nfiles
        streams: List[bytes] = []
        crcs: List[Optional[int]] = []
        if si and si["folders"]:
            outs = self._unpack_all(si)
            sub = si["sub"] or {"nums": [1] * len(outs), "sizes": [[len(o)] for o in outs],
                                "crcs": [f.get("crc") for f in si["folders"]]}
            k = 0
            for o, n, szs in zip(outs, sub["nums"], sub["sizes"]):
                p = 0
                for s in szs:
                    streams.append(o[p:p + s])
                    p += s
                k += n
            crcs = sub["crcs"]
        si_idx = 0
        ei = 0
        for i in range(nfiles):
            nm = names[i] if i < len(names) else "file%d" % i
            if empty_stream[i]:
                isdir = not (empty_file[ei] if ei < len(empty_file) else False)
                ei += 1
                self.files.append((nm, None if isdir else b""))
                continue
            if si_idx >= len(streams):
                self.problems.append("文件 %s 没有对应的数据流" % nm)
                continue
            d = streams[si_idx]
            c = crcs[si_idx] if si_idx < len(crcs) else None
            if c is not None and zlib.crc32(d) != c:
                self.problems.append("文件 %s CRC 不符" % nm)
            si_idx += 1
            self.files.append((nm, d))


def find_7z_tool() -> Optional[List[str]]:
    """查找可以解 7z / rar 的外部工具，7-Zip 优先（Windows 自带的 tar.exe 没有 LZMA 解码器）：
    7z / 7za / 7zz（PATH 或 Program Files\\7-Zip）、bsdtar、Windows 自带 tar.exe（bsdtar）。"""
    cands = [w for w in (shutil.which(n) for n in ("7z", "7za", "7zz")) if w]
    if os.name == "nt":
        for var in ("ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"):
            base = os.environ.get(var)
            if base:
                cands.append(os.path.join(base, "7-Zip", "7z.exe"))
    w = shutil.which("bsdtar")
    if w:
        cands.append(w)
    if os.name == "nt":
        sysroot = os.environ.get("SystemRoot", r"C:\Windows")
        cands.append(os.path.join(sysroot, "System32", "tar.exe"))
    for c in cands:
        if os.path.isfile(c):
            return [c]
    return None


class RarUnsupported(ValueError):
    """RAR 用了独立读取器不支持的特性（RAR 4、压缩成员、加密），需要外部工具。"""


def _rar_vint(d: bytes, i: int) -> Tuple[int, int]:
    v = shift = 0
    while True:
        b = d[i]
        v |= (b & 0x7F) << shift
        i += 1
        if not b & 0x80:
            return v, i
        shift += 7
        if shift > 63:
            raise ValueError("RAR 变长整数过长")


def rar5_store_members(data: bytes) -> List[Tuple[str, bytes]]:
    """独立读取 RAR 5.0（只支持存储方式）：逐块核对头 CRC32 与成员数据 CRC32，返回 [(成员名, 字节)]，目录跳过。

    RAR 4、压缩成员、加密（头加密或文件加密）抛 RarUnsupported，交给外部工具；
    结构错误（CRC 不符、截断、缺结束头）抛 ValueError。
    """
    sig5 = b"Rar!\x1a\x07\x01\x00"
    if not data.startswith(sig5):
        raise RarUnsupported("不是 RAR 5.0（可能是 RAR 4）")
    pos, items, ended = len(sig5), [], False
    try:
        while pos < len(data):
            crc = struct.unpack_from("<I", data, pos)[0]
            size, hs = _rar_vint(data, pos + 4)
            hend = hs + size
            if hend > len(data) or zlib.crc32(data[pos + 4:hend]) & 0xFFFFFFFF != crc:
                raise ValueError("RAR 头 CRC 错误（偏移 %d）" % pos)
            typ, i = _rar_vint(data, hs)
            flags, i = _rar_vint(data, i)
            esize = dsize = 0
            if flags & 0x0001:
                esize, i = _rar_vint(data, i)
            if flags & 0x0002:
                dsize, i = _rar_vint(data, i)
            if typ == 4:
                raise RarUnsupported("RAR 头已加密（需要口令）")
            if typ == 2:
                j = hend - esize
                while j < hend:                              # 附加区记录：类型 0x01 为文件加密
                    rsize, k = _rar_vint(data, j)
                    rtype, _ = _rar_vint(data, k)
                    if rtype == 0x01:
                        raise RarUnsupported("RAR 成员已加密（需要口令）")
                    j = k + rsize
                fflags, i = _rar_vint(data, i)
                usize, i = _rar_vint(data, i)
                _, i = _rar_vint(data, i)                    # 属性
                if fflags & 0x0002:
                    i += 4                                   # Unix 时间
                dcrc = None
                if fflags & 0x0004:
                    dcrc = struct.unpack_from("<I", data, i)[0]
                    i += 4
                comp, i = _rar_vint(data, i)
                _, i = _rar_vint(data, i)                    # 主机系统
                nlen, i = _rar_vint(data, i)
                name = data[i:i + nlen].decode("utf-8")
                body = data[hend:hend + dsize]
                method = (comp >> 7) & 7
                if method:
                    raise RarUnsupported("RAR 成员 %s 使用压缩方式 %d，独立读取器只支持存储" % (name, method))
                if not fflags & 0x0001:
                    if len(body) != usize:
                        raise ValueError("RAR 成员 %s 大小不符" % name)
                    if dcrc is not None and zlib.crc32(body) & 0xFFFFFFFF != dcrc:
                        raise ValueError("RAR 成员 %s 数据 CRC 错误" % name)
                    items.append((name, body))
            elif typ == 5:
                ended = True
                break
            pos = hend + dsize
    except (struct.error, IndexError, UnicodeDecodeError) as e:
        raise ValueError("RAR 结构无效：%s" % e) from None
    if not ended:
        raise ValueError("RAR 缺少结束头")
    return items


def _extract_7z_external(data: bytes, password: Optional[str]) -> Tuple[Optional[List[Tuple[str, bytes]]], str]:
    tool = find_7z_tool()
    if not tool:
        return None, "没有可用的 bsdtar / tar.exe / 7z"
    exe = os.path.basename(tool[0]).lower()
    with tempfile.TemporaryDirectory(prefix="fmtkit7z-") as td:
        arc = os.path.join(td, "a.7z")
        outd = os.path.join(td, "out")
        os.makedirs(outd)
        with open(arc, "wb") as f:
            f.write(data)
        if exe.startswith("7z"):
            cmd = tool + ["x", "-y", "-o" + outd, "-p" + (password or ""), arc]
        else:
            cmd = tool + ["-xf", arc, "-C", outd]
            if password:
                cmd = tool + ["--passphrase", password, "-xf", arc, "-C", outd]
        try:
            pr = subprocess.run(cmd, capture_output=True, timeout=120)
        except Exception as e:  # noqa: BLE001
            return None, "外部工具执行失败：%s" % e
        if pr.returncode != 0:
            return None, "外部工具解包失败：%s" % pr.stderr.decode("utf-8", "replace")[:300]
        files = []
        for dp, _dn, fns in os.walk(outd):
            for fn in fns:
                p = os.path.join(dp, fn)
                with open(p, "rb") as f:
                    files.append((os.path.relpath(p, outd).replace("\\", "/"), f.read()))
        return files, ""


# ===========================================================================
# KDBX（KeePass 2.x）独立读取器：KDBX 3.1 / 4.x，AES-KDF，AES-256-CBC / ChaCha20，
# 内部流 Salsa20 / ChaCha20。Argon2 不在标准库中，退回 fmtkit.kdbx（若提供）。
# ===========================================================================

def _rotl(v, c):
    return ((v << c) & 0xFFFFFFFF) | (v >> (32 - c))


def _salsa20_block(key: bytes, nonce: bytes, counter: int) -> bytes:
    c = [0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]
    k = struct.unpack("<8I", key)
    n = struct.unpack("<2I", nonce)
    st = [c[0], k[0], k[1], k[2], k[3], c[1], n[0], n[1], counter & 0xFFFFFFFF, counter >> 32,
          c[2], k[4], k[5], k[6], k[7], c[3]]
    x = st[:]
    for _ in range(10):
        for a, b, cc, d in ((0, 4, 8, 12), (5, 9, 13, 1), (10, 14, 2, 6), (15, 3, 7, 11)):
            x[b] ^= _rotl((x[a] + x[d]) & 0xFFFFFFFF, 7)
            x[cc] ^= _rotl((x[b] + x[a]) & 0xFFFFFFFF, 9)
            x[d] ^= _rotl((x[cc] + x[b]) & 0xFFFFFFFF, 13)
            x[a] ^= _rotl((x[d] + x[cc]) & 0xFFFFFFFF, 18)
        for a, b, cc, d in ((0, 1, 2, 3), (5, 6, 7, 4), (10, 11, 8, 9), (15, 12, 13, 14)):
            x[b] ^= _rotl((x[a] + x[d]) & 0xFFFFFFFF, 7)
            x[cc] ^= _rotl((x[b] + x[a]) & 0xFFFFFFFF, 9)
            x[d] ^= _rotl((x[cc] + x[b]) & 0xFFFFFFFF, 13)
            x[a] ^= _rotl((x[d] + x[cc]) & 0xFFFFFFFF, 18)
    return struct.pack("<16I", *((x[i] + st[i]) & 0xFFFFFFFF for i in range(16)))


def _chacha20_block(key: bytes, nonce: bytes, counter: int) -> bytes:
    st = [0x61707865, 0x3320646e, 0x79622d32, 0x6b206574] + list(struct.unpack("<8I", key)) + \
         [counter & 0xFFFFFFFF] + list(struct.unpack("<3I", nonce))
    x = st[:]

    def qr(a, b, c, d):
        x[a] = (x[a] + x[b]) & 0xFFFFFFFF
        x[d] = _rotl(x[d] ^ x[a], 16)
        x[c] = (x[c] + x[d]) & 0xFFFFFFFF
        x[b] = _rotl(x[b] ^ x[c], 12)
        x[a] = (x[a] + x[b]) & 0xFFFFFFFF
        x[d] = _rotl(x[d] ^ x[a], 8)
        x[c] = (x[c] + x[d]) & 0xFFFFFFFF
        x[b] = _rotl(x[b] ^ x[c], 7)
    for _ in range(10):
        qr(0, 4, 8, 12); qr(1, 5, 9, 13); qr(2, 6, 10, 14); qr(3, 7, 11, 15)  # noqa: E702
        qr(0, 5, 10, 15); qr(1, 6, 11, 12); qr(2, 7, 8, 13); qr(3, 4, 9, 14)  # noqa: E702
    return struct.pack("<16I", *((x[i] + st[i]) & 0xFFFFFFFF for i in range(16)))


class _KeyStream:
    def __init__(self, fn, key, nonce, counter=0):
        self.fn, self.key, self.nonce, self.ctr = fn, key, nonce, counter
        self.buf = b""

    def xor(self, data: bytes) -> bytes:
        while len(self.buf) < len(data):
            self.buf += self.fn(self.key, self.nonce, self.ctr)
            self.ctr += 1
        ks, self.buf = self.buf[:len(data)], self.buf[len(data):]
        return bytes(a ^ b for a, b in zip(data, ks))


def _vardict(b: bytes) -> dict:
    out = {}
    p = 2
    while p < len(b):
        t = b[p]
        p += 1
        if t == 0:
            break
        kl = struct.unpack("<I", b[p:p + 4])[0]
        k = b[p + 4:p + 4 + kl].decode("utf-8")
        p += 4 + kl
        vl = struct.unpack("<I", b[p:p + 4])[0]
        v = b[p + 4:p + 4 + vl]
        p += 4 + vl
        if t == 0x05:
            v = struct.unpack("<Q", v)[0]
        elif t == 0x04:
            v = struct.unpack("<I", v)[0]
        out[k] = v
    return out


_KDBX_MAX_AES_ROUNDS = 2_000_000


def kdbx_decrypt(data: bytes, password: str) -> bytes:
    """解出 KDBX 的 XML（受保护值已还原为明文）。失败抛 ValueError。"""
    from . import aes as _aes
    if data[:8] != b"\x03\xd9\xa2\x9a\x67\xfb\x4b\xb5":
        raise ValueError("KDBX 签名错误")
    minor, major = struct.unpack("<HH", data[8:12])
    p = 12
    hdr: Dict[int, bytes] = {}
    szlen = 4 if major >= 4 else 2
    while True:
        fid = data[p]
        sz = int.from_bytes(data[p + 1:p + 1 + szlen], "little")
        val = data[p + 1 + szlen:p + 1 + szlen + sz]
        p += 1 + szlen + sz
        if fid == 0:
            break
        hdr[fid] = val
    hdr_end = p
    comp = hashlib.sha256(hashlib.sha256(password.encode("utf-8")).digest()).digest()
    # KDF
    if major >= 4:
        kdf = _vardict(hdr[11])
        uid = kdf.get("$UUID", b"").hex()
        if uid in ("c9d9f39a628a4460bf740d08c18a4fea", "7c02bb8279a74ac0927d114a00648238"):
            rounds, seed = kdf["R"], kdf["S"]
        else:
            raise ValueError("KDF 为 Argon2（%s），标准库无法计算" % uid)
    else:
        rounds = struct.unpack("<Q", hdr[6])[0]
        seed = hdr[5]
    if rounds > _KDBX_MAX_AES_ROUNDS:
        raise ValueError("AES-KDF 轮数 %d 过大，纯 Python 核验不现实" % rounds)
    a = _aes.AES(seed)
    l, r = comp[:16], comp[16:]
    for _ in range(rounds):
        l = a.encrypt_block(l)
        r = a.encrypt_block(r)
    transformed = hashlib.sha256(l + r).digest()
    mseed = hdr[4]
    cipher = hdr[2].hex()
    iv = hdr[7]
    if major >= 4:
        hsha = data[hdr_end:hdr_end + 32]
        if hashlib.sha256(data[:hdr_end]).digest() != hsha:
            raise ValueError("头部 SHA-256 不符（文件损坏）")
        import hmac
        hkey = hashlib.sha512(mseed + transformed + b"\x01").digest()
        hm = data[hdr_end + 32:hdr_end + 64]
        k0 = hashlib.sha512(b"\xff" * 8 + hkey).digest()
        if hmac.new(k0, data[:hdr_end], hashlib.sha256).digest() != hm:
            raise ValueError("头部 HMAC 不符（口令错误）")
        q = hdr_end + 64
        blocks = bytearray()
        idx = 0
        while q < len(data):
            bh = data[q:q + 32]
            bl = struct.unpack("<I", data[q + 32:q + 36])[0]
            bd = data[q + 36:q + 36 + bl]
            bk = hashlib.sha512(struct.pack("<Q", idx) + hkey).digest()
            if hmac.new(bk, struct.pack("<Q", idx) + struct.pack("<I", bl) + bd, hashlib.sha256).digest() != bh:
                raise ValueError("块 %d HMAC 不符" % idx)
            q += 36 + bl
            idx += 1
            if bl == 0:
                break
            blocks += bd
        payload = bytes(blocks)
    else:
        payload = data[hdr_end:]
    key = hashlib.sha256(mseed + transformed).digest()
    if cipher == "31c1f2e6bf714350be5805216afc5aff":
        plain = _aes.cbc_decrypt(key, iv, payload)
    elif cipher == "d6038a2b8b6f4cb5a524339a31dbb59a":
        plain = _KeyStream(_chacha20_block, key, iv, 0).xor(payload)
    else:
        raise ValueError("不支持的外层加密算法 %s" % cipher)
    if major < 4:
        if plain[:32] != hdr[9]:
            raise ValueError("StreamStartBytes 不符（口令错误）")
        q = 32
        body = bytearray()
        while q < len(plain):
            _i, bh, bl = struct.unpack("<I32sI", plain[q:q + 40])
            bd = plain[q + 40:q + 40 + bl]
            if bl == 0:
                break
            if hashlib.sha256(bd).digest() != bh:
                raise ValueError("块哈希不符")
            body += bd
            q += 40 + bl
        plain = bytes(body)
    if struct.unpack("<I", hdr.get(3, b"\x00\x00\x00\x00"))[0] == 1:
        plain = gzip.decompress(plain)
    if major >= 4:
        q = 0
        inner: Dict[int, bytes] = {}
        while True:
            fid = plain[q]
            sz = struct.unpack("<I", plain[q + 1:q + 5])[0]
            inner.setdefault(fid, plain[q + 5:q + 5 + sz])
            q += 5 + sz
            if fid == 0:
                break
        xml = plain[q:]
        sid = struct.unpack("<I", inner.get(1, b"\x03\x00\x00\x00"))[0]
        skey = inner.get(2, b"")
    else:
        xml = plain
        sid = struct.unpack("<I", hdr.get(10, b"\x02\x00\x00\x00"))[0]
        skey = hdr.get(8, b"")
    if sid == 2:
        ks = _KeyStream(_salsa20_block, hashlib.sha256(skey).digest(), bytes.fromhex("e830094b97205d2a"))
    elif sid == 3:
        h = hashlib.sha512(skey).digest()
        ks = _KeyStream(_chacha20_block, h[:32], h[32:44])
    else:
        ks = None
    root = xml_parse(xml)
    if ks is not None:
        for el in root.iter():
            if el.attrib.get("Protected", "").lower() == "true" and el.text:
                try:
                    el.text = ks.xor(base64.b64decode(el.text)).decode("utf-8", "replace")
                    del el.attrib["Protected"]
                except binascii.Error:
                    pass
    return ET.tostring(root, encoding="utf-8")


def _extract_kdbx(data: bytes, name: str, ex: "Extraction", depth: int) -> None:
    ex.encrypted = True
    if ex.password is None:
        ex.encrypted_parts.append(name or "kdbx")
        ex.unver("%s：KDBX 需要 候选口令" % (name or "文件"))
        return
    xmlb = None
    err = ""
    try:
        xmlb = kdbx_decrypt(data, ex.password)
    except Exception as e:  # noqa: BLE001
        err = "独立读取器：%s" % e
    if xmlb is None:
        try:
            from . import kdbx as _k  # type: ignore
            fn = None
            for cand in ("read_kdbx", "decrypt_kdbx", "read", "decrypt", "load"):
                if hasattr(_k, cand):
                    fn = getattr(_k, cand)
                    break
            if fn is None:
                raise ImportError("fmtkit.kdbx 未提供 read/decrypt 函数")
            r = fn(data, ex.password)
            if isinstance(r, (bytes, bytearray)):
                xmlb = bytes(r)
            elif isinstance(r, str):
                xmlb = r.encode("utf-8")
            elif isinstance(r, dict) and ("xml" in r):
                xmlb = r["xml"] if isinstance(r["xml"], bytes) else str(r["xml"]).encode("utf-8")
            else:
                ex.add(*[str(x) for x in (r if isinstance(r, (list, tuple)) else [r])])
                xmlb = b""
            ex.notes.append("KDBX 由 fmtkit.kdbx 解开（%s）" % err)
        except Exception as e2:  # noqa: BLE001
            err += "；fmtkit.kdbx：%s" % e2
    if xmlb is None:
        ex.encrypted_parts.append(name or "kdbx")
        ex.unver("%s：KDBX 无法解密（%s）" % (name or "文件", err))
        return
    ex.decrypted = True
    if xmlb:
        out: List[str] = []
        e = xml_texts(xmlb, out, drawio=False)
        if e:
            ex.issue("kdbx", "%s：解密后的 XML 不是良好格式：%s" % (name, e))
        ex.add(*out)
        # 附件（KDBX4 二进制在内部头，KDBX3 在 Meta/Binaries，base64 可能 gzip）
        try:
            root = xml_parse(xmlb)
            for el in root.iter():
                if _local(el.tag) == "Binary" and el.text and el.attrib.get("ID") is not None:
                    raw = base64.b64decode(el.text)
                    if el.attrib.get("Compressed", "").lower() == "true":
                        raw = gzip.decompress(raw)
                    _extract(raw, "%s!binary%s" % (name, el.attrib.get("ID")), ex, depth + 1)
        except Exception:  # noqa: BLE001
            pass


# ===========================================================================
# MIME（eml / mht）
# ===========================================================================

def _extract_mime(data: bytes, name: str, ex: "Extraction", depth: int) -> None:
    import email
    import email.policy
    try:
        msg = email.message_from_bytes(data, policy=email.policy.default)
    except Exception as e:  # noqa: BLE001
        ex.issue("mime", "%s：MIME 解析失败：%s" % (name or "邮件", e))
        return
    for part in msg.walk():
        for d in getattr(part, "defects", []) or []:
            ex.issue("mime", "%s：MIME 缺陷 %s" % (name or "邮件", type(d).__name__))
        try:
            for k, v in part.items():
                ex.add("%s: %s" % (k, str(v)))
        except Exception as e:  # noqa: BLE001
            ex.issue("mime", "%s：邮件头解码失败：%s" % (name or "邮件", e))
        if part.is_multipart():
            continue
        ctype = part.get_content_type()
        try:
            fname = part.get_filename()
        except Exception:  # noqa: BLE001
            fname = None
        if fname:
            ex.add(fname)
        try:
            payload = part.get_payload(decode=True)
        except Exception as e:  # noqa: BLE001
            ex.issue("mime", "%s：正文解码失败：%s" % (name or "邮件", e))
            continue
        for d in getattr(part, "defects", []) or []:
            ex.issue("mime", "%s：MIME 缺陷 %s" % (name or "邮件", type(d).__name__))
        if payload is None:
            continue
        cte = (part.get("Content-Transfer-Encoding") or "").strip().lower()
        if cte == "base64":
            raw = part.get_payload(decode=False)
            if isinstance(raw, str):
                try:
                    base64.b64decode(re.sub(r"\s", "", raw), validate=True)
                except binascii.Error as e:
                    ex.issue("mime", "%s：base64 正文非法：%s" % (fname or ctype, e))
        if ctype.startswith("text/") and not fname or ctype in ("text/plain", "text/html") and (part.get_content_disposition() != "attachment"):
            cs = part.get_content_charset()
            txt = None
            if cs:
                try:
                    txt = payload.decode("gb18030" if cs.lower() in ("gb2312", "gbk") else cs)
                except (LookupError, UnicodeDecodeError) as e:
                    ex.issue("mime", "%s：按声明字符集 %s 解码失败：%s" % (fname or ctype, cs, e))
            if txt is None:
                dt = decode_text(payload)
                txt = dt[0] if dt else payload.decode("utf-8", "replace")
            ex.add(txt)
            if ctype == "text/html" or "<html" in txt[:500].lower():
                ex.add(html_to_text(txt))
            continue
        _extract(payload, "%s!%s" % (name or "mail", fname or ctype), ex, depth + 1)


# ===========================================================================
# tar / gz / bz2 / xz
# ===========================================================================

def _extract_tar(data: bytes, name: str, ex: "Extraction", depth: int) -> None:
    try:
        tf = tarfile.open(fileobj=io.BytesIO(data), mode="r:")
    except tarfile.TarError as e:
        ex.issue("tar", "%s：tar 无法打开：%s" % (name or "tar", e))
        return
    with tf:
        try:
            members = tf.getmembers()
        except (tarfile.TarError, EOFError, OSError) as e:
            ex.issue("tar", "%s：tar 成员表读取失败：%s" % (name or "tar", e))
            return
        for m in members:
            ex.add(m.name)
            if m.isfile():
                try:
                    f = tf.extractfile(m)
                    d = f.read() if f else b""
                except (tarfile.TarError, EOFError, OSError) as e:
                    ex.issue("tar", "%s：成员 %s 读取失败：%s" % (name, m.name, e))
                    continue
                if len(d) != m.size:
                    ex.issue("tar", "%s：成员 %s 长度不足" % (name, m.name))
                _member(d, "%s!%s" % (name or "tar", m.name), ex, depth)


def _gz_names(data: bytes) -> List[str]:
    out = []
    if len(data) > 10 and data[3] & 0x08:
        p = 10
        if data[3] & 0x04:
            p += 2 + struct.unpack("<H", data[10:12])[0]
        e = data.find(b"\x00", p)
        if e > 0:
            raw = data[p:e]
            try:
                out.append(raw.decode("utf-8"))
            except UnicodeDecodeError:
                out.append(raw.decode("latin-1"))
    return out


def _strip_ext(name: str, exts) -> str:
    low = name.lower()
    for e in exts:
        if low.endswith(e):
            return name[:-len(e)]
    return name


# ===========================================================================
# SQLite
# ===========================================================================

def _extract_sqlite(data: bytes, name: str, ex: "Extraction", depth: int) -> None:
    import sqlite3
    fd, path = tempfile.mkstemp(suffix=".sqlite", prefix="fmtkit-")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
        from pathlib import Path as _P
        uri = _P(path).resolve().as_uri() + "?mode=ro&immutable=1"
        con = sqlite3.connect(uri, uri=True)
        try:
            r = con.execute("PRAGMA integrity_check").fetchall()
            if [x[0] for x in r] != ["ok"]:
                ex.issue("sqlite", "%s：integrity_check 未通过：%s" % (name or "sqlite", r[:5]))
            objs = con.execute("SELECT type, name, tbl_name, sql FROM sqlite_master").fetchall()
            for t, n, tn, sql in objs:
                ex.add(n, sql)
            for t, n, tn, sql in objs:
                if t != "table":
                    continue
                try:
                    cur = con.execute('SELECT * FROM "%s"' % n.replace('"', '""'))
                except sqlite3.Error as e:
                    ex.issue("sqlite", "%s：读取表 %s 失败：%s" % (name, n, e))
                    continue
                cols = [d[0] for d in cur.description or []]
                ex.add(" ".join(cols))
                for row in cur:
                    for v in row:
                        if v is None:
                            continue
                        if isinstance(v, bytes):
                            dt = decode_text(v)
                            if dt and _is_texty(dt[0]):
                                ex.add(dt[0])
                            elif len(v) > 16:
                                _extract(v, "%s!%s.blob" % (name, n), ex, depth + 1)
                        elif isinstance(v, float):
                            ex.add(*_fmt_num(v))
                        else:
                            ex.add(str(v))
        finally:
            con.close()
    except Exception as e:  # noqa: BLE001
        ex.issue("sqlite", "%s：SQLite 无法打开：%s" % (name or "sqlite", e))
    finally:
        try:
            os.unlink(path)
        except OSError:
            pass


# ===========================================================================
# JSON / plist / PEM / 文本
# ===========================================================================

def _json_strings(o, out: List[str], depth=0) -> None:
    if depth > 200:
        return
    if isinstance(o, dict):
        for k, v in o.items():
            out.append(str(k))
            _json_strings(v, out, depth + 1)
    elif isinstance(o, list):
        for v in o:
            _json_strings(v, out, depth + 1)
    elif isinstance(o, bool) or o is None:
        return
    elif isinstance(o, (int, float)):
        out.append(str(o))
    elif isinstance(o, bytes):
        out.append(o.decode("utf-8", "replace"))
    elif isinstance(o, str):
        out.append(o)
    else:
        out.append(str(o))


def _pem_blocks(text: str):
    for m in re.finditer(r"-----BEGIN ([A-Z0-9 ]+)-----(.*?)-----END ([A-Z0-9 ]+)-----", text, re.S):
        yield m.group(1), m.group(2), m.group(3)


def _extract_pkcs8_encrypted(raw: bytes, name: str, ex: "Extraction") -> None:
    """BEGIN ENCRYPTED PRIVATE KEY（PKCS#8 EncryptedPrivateKeyInfo）：有 ex.password 时按 PBES2（PBKDF2 + AES-CBC，
    与 p12 的 pkcs8ShroudedKeyBag 同一条解密路径）解开，成功则 decrypted=True 并把明文私钥块（BEGIN PRIVATE KEY）
    加入抽取文本；没有口令、口令不对或算法不支持时把文件记入 encrypted_parts（validate 报“加密内容无法解开”）。"""
    ex.encrypted = True
    label = name or "PKCS#8 加密私钥"
    if ex.password is None:
        why = "未提供口令"
    else:
        try:
            epki = _der_children(_der_children(raw)[0][1])          # SEQUENCE { AlgorithmIdentifier, OCTET STRING }
            der = _pbes2_decrypt(epki[0][1], epki[1][1], ex.password)
            if not _is_pkcs8(der):
                raise ValueError("解密结果不是 PKCS#8 结构，口令不对")
            ex.add(_pkcs8_pem(der))
            ex.decrypted = True
            return
        except Exception as e:  # noqa: BLE001  # DER 结构坏、算法不认识、口令不对都按“无法解开”处理，不让抽取中断
            why = str(e) or type(e).__name__
    if label not in ex.encrypted_parts:
        ex.encrypted_parts.append(label)
    ex.unver("%s：PKCS#8 加密私钥无法解开：%s" % (label, why))


# OpenSSH 私钥段的对称算法：名称 -> (密钥字节数, 模式)；IV 一律 16 字节，与密钥一并由 bcrypt_pbkdf 一次派生
_SSH_CIPHERS = {"aes256-ctr": (32, "ctr"), "aes192-ctr": (24, "ctr"), "aes128-ctr": (16, "ctr"),
                "aes256-cbc": (32, "cbc"), "aes192-cbc": (24, "cbc"), "aes128-cbc": (16, "cbc")}
_SSH_MAX_ROUNDS = 1024          # 纯 Python 的 bcrypt_pbkdf 约 2 秒/轮，超过这个轮数不尝试（视为无法核验）


def _ssh_str(b: bytes) -> bytes:
    return struct.pack(">I", len(b)) + b


def _openssh_unlock(cipher: bytes, kdf: bytes, kdfopt: bytes, priv: bytes, password: str) -> bytes:
    """解开加密的 OpenSSH 私钥段（kdf=bcrypt）；返回明文（checkint ×2 + 密钥 + 注释 + 填充）。
    口令不对、算法不支持、结构不对一律抛 ValueError。校验方式与 ssh 相同：两个 checkint 相等。"""
    from . import sshkeys as _ssh
    from . import aes as _aes
    cname = cipher.decode("ascii", "replace")
    if cname not in _SSH_CIPHERS:
        raise ValueError("不支持的 OpenSSH 私钥算法 %s" % cname)
    if kdf != b"bcrypt":
        raise ValueError("不支持的 OpenSSH kdf %s" % kdf.decode("ascii", "replace"))
    if not password:
        raise ValueError("口令为空")
    try:
        kr = _B(kdfopt)
        salt = kr.bytes(struct.unpack(">I", kr.bytes(4))[0])
        rounds = struct.unpack(">I", kr.bytes(4))[0]
    except SevenZipError:
        raise ValueError("bcrypt 参数截断") from None
    if not salt or not 1 <= rounds <= _SSH_MAX_ROUNDS:
        raise ValueError("bcrypt 参数（盐 %d 字节，%d 轮）不在核验范围内" % (len(salt), rounds))
    klen, mode = _SSH_CIPHERS[cname]
    if not priv or len(priv) % 16:
        raise ValueError("私钥段长度 %d 不是 16 的倍数" % len(priv))
    kiv = _ssh.bcrypt_kdf(password, salt, klen + 16, rounds)       # 带 fmtkit.keycache 缓存
    key, iv = kiv[:klen], kiv[klen:klen + 16]
    plain = _aes.ctr_crypt(key, iv, priv) if mode == "ctr" else _aes.cbc_decrypt(key, iv, priv, unpad=False)
    if plain[:4] != plain[4:8]:
        raise ValueError("checkint 不一致，口令不对")
    return plain


def _openssh_plain_pem(pubs: List[bytes], plain: bytes) -> str:
    """把解开的私钥段重新封成未加密（cipher=none、kdf=none）的 OpenSSH 私钥 PEM，等同 ssh-keygen -p -N "" 的结果。"""
    pad = 0
    for k in range(1, 16):                       # 块填充是 1,2,3…；取末尾符合 1..k 的最长一段
        if len(plain) > k and plain[-k:] == bytes(range(1, k + 1)):
            pad = k
    body = plain[:len(plain) - pad]
    i = 1
    while len(body) % 8:                         # cipher=none 的块大小为 8
        body += bytes([i])
        i += 1
    blob = (b"openssh-key-v1\x00" + _ssh_str(b"none") + _ssh_str(b"none") + _ssh_str(b"")
            + struct.pack(">I", len(pubs)) + b"".join(_ssh_str(p) for p in pubs) + _ssh_str(body))
    b64 = base64.b64encode(blob).decode("ascii")
    return "\n".join(["-----BEGIN OPENSSH PRIVATE KEY-----"] + [b64[j:j + 70] for j in range(0, len(b64), 70)]
                     + ["-----END OPENSSH PRIVATE KEY-----"])


def _openssh_private_strings(priv: bytes, ex: "Extraction") -> None:
    """明文私钥段里的可读字符串（密钥类型、注释等）加入抽取文本。"""
    ex.add(*[s for s in re.findall(rb"[\x20-\x7e]{4,}", priv) for s in [s.decode()]])
    for m in re.finditer(rb"[\x20-\x7e\x80-\xff]{2,}", priv):
        try:
            ex.add(m.group(0).decode("utf-8"))
        except UnicodeDecodeError:
            pass


def _extract_openssh_key(raw: bytes, name: str, ex: "Extraction") -> None:
    """BEGIN OPENSSH PRIVATE KEY。cipher=none 直接抽取；cipher 不是 none 时有 ex.password 就按 bcrypt_pbkdf + AES 解开，
    成功则 decrypted=True 并把明文私钥块加入抽取文本；没有口令、口令不对或算法不支持时记入 encrypted_parts。"""
    if not raw.startswith(b"openssh-key-v1\x00"):
        ex.issue("pem", "%s：OpenSSH 私钥缺少 openssh-key-v1 魔数" % name)
        return
    try:
        r = _B(raw[15:])

        def sstr():
            n = struct.unpack(">I", r.bytes(4))[0]
            return r.bytes(n)
        cipher = sstr()
        kdf = sstr()
        kdfopt = sstr()
        nkeys = struct.unpack(">I", r.bytes(4))[0]
        pubs = [sstr() for _ in range(nkeys)]
        priv = sstr()
    except SevenZipError:
        ex.issue("pem", "%s：OpenSSH 私钥结构截断" % name)
        return
    if cipher == b"none":
        if priv[:4] != priv[4:8]:
            ex.issue("pem", "%s：OpenSSH 私钥 checkint 不一致" % name)
        _openssh_private_strings(priv, ex)
        return
    ex.encrypted = True
    label = name or "OpenSSH 私钥"
    if ex.password is None:
        why = "未提供口令"
    else:
        try:
            plain = _openssh_unlock(cipher, kdf, kdfopt, priv, ex.password)
        except ValueError as e:
            why = str(e)
        else:
            ex.add(_openssh_plain_pem(pubs, plain))
            _openssh_private_strings(plain, ex)
            ex.decrypted = True
            return
    if label not in ex.encrypted_parts:
        ex.encrypted_parts.append(label)
    ex.unver("%s：OpenSSH 加密私钥无法解开：%s" % (label, why))


def _extract_pem_text(text: str, name: str, ex: "Extraction") -> None:
    for label, body, endlabel in _pem_blocks(text):
        if label != endlabel:
            ex.issue("pem", "%s：PEM 块 BEGIN %s 与 END %s 不匹配" % (name, label, endlabel))
        if "\\n" in body:
            # JSON / HCL 等字符串里的 PEM：换行写成了 \n 转义
            body = body.replace("\\r\\n", "\n").replace("\\n", "\n").replace("\\/", "/")
        lines = [ln for ln in body.strip().splitlines()]
        hdrs = [ln for ln in lines if ":" in ln]
        b64 = "".join(ln.strip() for ln in lines if ":" not in ln)
        try:
            raw = base64.b64decode(b64, validate=True)
        except binascii.Error as e:
            ex.issue("pem", "%s：PEM 块 %s base64 非法：%s" % (name, label, e))
            continue
        if label == "ENCRYPTED PRIVATE KEY" and not hdrs:
            _extract_pkcs8_encrypted(raw, name, ex)       # PKCS#8 EncryptedPrivateKeyInfo：有口令时按 PBES2 解开
            continue
        if any("ENCRYPTED" in h for h in hdrs) or "ENCRYPTED" in label:
            ex.encrypted = True                           # Proc-Type: 4,ENCRYPTED 的传统加密 PEM：仅识别，不解
            continue
        if label == "OPENSSH PRIVATE KEY":
            _extract_openssh_key(raw, name, ex)
            continue
        if raw[:1] == b"\x30":
            strs, err = der_strings(raw)
            if err:
                ex.issue("pem", "%s：PEM 块 %s 的 DER 结构错误：%s" % (name, label, err))
            ex.add(*strs)


def _extract_text(data: bytes, name: str, ex: "Extraction", kind: str) -> None:
    dt = decode_text(data)
    if dt is None:
        ex.add(data.decode("utf-8", "replace"))
        return
    text, _enc = dt
    ex.add(text)
    low = name.lower()
    if kind in ("xml", "drawio", "html") or low.endswith((".xml", ".drawio", ".ncx", ".plist", ".svg", ".html", ".htm")):
        out: List[str] = []
        err = xml_texts(text.encode("utf-8") if not text.lstrip().startswith("<?xml") else _xml_bytes(data), out)
        if err is None:
            ex.add(*out)
        if kind == "html" or "<" in text:
            ex.add(html_to_text(text))
    if kind == "json" or low.endswith((".json", ".ipynb", ".har", ".tfstate", ".jsonl")):
        try:
            if low.endswith(".jsonl"):
                for ln in text.splitlines():
                    if ln.strip():
                        o: List[str] = []
                        _json_strings(json.loads(ln), o)
                        ex.add(*o)
            else:
                o2: List[str] = []
                _json_strings(json.loads(text), o2)
                ex.add(*o2)
                if low.endswith(".ipynb"):
                    for s in list(o2):
                        pass
        except Exception:  # noqa: BLE001
            pass
    if kind == "pem" or "-----BEGIN " in text:
        _extract_pem_text(text, name, ex)
    if kind == "ppk":
        m = re.search(r"^Encryption:\s*(\S+)", text, re.M)
        if m and m.group(1).lower() != "none":
            ex.encrypted = True   # 私钥部分加密；Comment / 公钥部分仍为明文
    if low.endswith(".reg") or text.startswith("Windows Registry Editor"):
        for m in re.finditer(r"hex(?:\([0-9a-fA-F]+\))?:((?:[0-9a-fA-F]{2},?(?:\\\r?\n\s*)?)+)", text):
            hb = re.sub(r"[^0-9a-fA-F]", "", m.group(1))
            try:
                b = binascii.unhexlify(hb)
            except binascii.Error:
                continue
            if len(b) >= 2 and b[1::2].count(0) >= len(b) // 4:
                ex.add(b.decode("utf-16-le", "replace").rstrip("\x00"))
            ex.add(b.decode("utf-8", "replace").rstrip("\x00"))
        if "\\\\" in text or '\\"' in text:
            ex.add(_reg_unescape(text))
    if "&" in text and kind not in ("xml", "drawio", "html"):
        ex.add(html.unescape(text))
    if low.endswith(".properties") and "\\" in text:
        ex.add(_properties_unescape(text))


def _reg_unescape(text: str) -> str:
    """regedit 导出的字符串值里 \\\\ 与 \\" 是转义（键路径 [..] 不转义）：还原成注册表里保存的原值，
    这样 "\\\\\\\\fs01.example\\\\share" 这类值可以按原样（\\\\fs01.example\\share）埋设。"""
    return re.sub(r'\\([\\"])', r"\1", text)


def _properties_unescape(text: str) -> str:
    """按 java.util.Properties.load 的规则反转义：行尾奇数个反斜杠表示续行（下一行去掉行首空白），
    \\uXXXX、\\t \\n \\r \\f 按转义还原，其余 \\x 还原为 x。"""
    lines, buf = [], None
    for line in text.splitlines():
        s = line.lstrip(" \t\f") if buf is not None else line
        m = re.search(r"\\+$", s)
        if m and len(m.group(0)) % 2 == 1:
            buf = (buf or "") + s[:-1]
            continue
        lines.append((buf or "") + s)
        buf = None
    if buf is not None:
        lines.append(buf)

    def rep(m):
        c = m.group(1)
        if len(c) == 5:
            return chr(int(c[1:], 16))
        return {"t": "\t", "n": "\n", "r": "\r", "f": "\f"}.get(c, c)

    return re.sub(r"\\(u[0-9a-fA-F]{4}|.)", rep, "\n".join(lines))


def _xml_bytes(data: bytes) -> bytes:
    b = detect_bom(data)
    if b and b[0].startswith("utf-16"):
        # ElementTree 能处理带 BOM 的 UTF-16，但声明里的 encoding 也要一致
        return data
    return data


def _extract_plist(data: bytes, name: str, ex: "Extraction") -> None:
    try:
        o = plistlib.loads(data)
    except Exception as e:  # noqa: BLE001
        ex.issue("plist", "%s：plistlib 无法读取：%s" % (name or "plist", e))
        return
    out: List[str] = []
    _json_strings(o, out)
    ex.add(*out)


# ===========================================================================
# 调度
# ===========================================================================

_OOXML_KINDS = {"docx", "docm", "xlsx", "xlsm", "xlsb", "pptx", "pptm", "vsdx", "vsdm", "ooxml"}
_ZIPLIKE = _OOXML_KINDS | {"odt", "ods", "odp", "odg", "odf", "ofd", "zip", "jar", "epub"}
_IMAGE_EXTS = (".png", ".jpg", ".jpeg", ".gif", ".bmp", ".tif", ".tiff", ".webp", ".emf", ".wmf", ".ico")


def _member(d: Optional[bytes], mname: str, ex: "Extraction", depth: int) -> None:
    if d is None:
        return
    ex.add(mname.rsplit("!", 1)[-1])
    _extract(d, mname, ex, depth + 1)


def _extract_zipish(data: bytes, name: str, ex: "Extraction", depth: int, kind: str) -> None:
    probs: List[Tuple[str, str]] = []
    mem = read_zip_members(data, ex.password, probs)
    for cat, det in probs:
        if cat == "encrypted":
            ex.encrypted = True
            ex.encrypted_parts.append("%s!%s" % (name, det))
            ex.unver("%s：%s" % (name or "zip", det))
        else:
            ex.issue("zip", "%s：%s" % (name or "zip", det))
    if any(info.flag_bits & 1 for _n, info, _d in mem):
        ex.encrypted = True
        if all(d is not None for _n, info, d in mem if info.flag_bits & 1):
            ex.decrypted = True
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as zf:
            if zf.comment:
                ex.add(_decode_8bit(zf.comment))
    except Exception:  # noqa: BLE001
        pass
    for mname, info, d in mem:
        if d is None or info.is_dir():
            if info.is_dir():
                ex.add(mname)
            continue
        full = "%s!%s" % (name or "zip", mname)
        low = mname.lower()
        if kind != "zip" and (low.endswith((".xml", ".rels", ".vml")) or low == "mimetype" or low.endswith(".ofd")):
            if ex.member_hook:
                ex.member_hook(full, d, "xml" if not low == "mimetype" else "text")
            if low == "mimetype":
                ex.add(d.decode("ascii", "replace"))
                continue
            out: List[str] = []
            err = xml_texts(d, out)
            if err is not None and not low.endswith(".vml"):
                ex.issue("xml", "%s：XML 不是良好格式：%s" % (full, err))
            elif err is not None:
                dt = decode_text(d)
                if dt:
                    ex.add(html_to_text(dt[0]))
            ex.add(*out)
            continue
        if kind != "zip":
            ex.add(mname)
            _extract(d, full, ex, depth + 1)
        else:
            _member(d, full, ex, depth)


def _extract(data: bytes, name: str, ex: "Extraction", depth: int = 0) -> str:
    if depth > MAX_DEPTH:
        ex.unver("%s：嵌套层数超过 %d，停止递归" % (name, MAX_DEPTH))
        return "binary"
    ex.total += len(data)
    if ex.total > MAX_TOTAL:
        if ex.total - len(data) <= MAX_TOTAL:
            ex.unver("递归解压总量超过 %d MB，停止" % (MAX_TOTAL >> 20))
        return "binary"
    kind = sniff(data, name)
    if depth == 0:
        ex.kind = kind
    else:
        ex.members.append((name, kind, len(data)))
        if ex.member_hook:
            try:
                ex.member_hook(name, data, kind)
            except Exception as e:  # noqa: BLE001
                ex.issue("internal", "%s：嵌套成员检查异常：%s" % (name, e))
    try:
        _dispatch(data, name, ex, depth, kind)
    except RecursionError:
        ex.issue("internal", "%s：递归过深" % name)
    except Exception as e:  # noqa: BLE001
        ex.issue("extract", "%s：抽取时出错（%s: %s）" % (name or kind, type(e).__name__, e))
    return kind


def _dispatch(data: bytes, name: str, ex: "Extraction", depth: int, kind: str) -> None:
    if kind in _ZIPLIKE:
        _extract_zipish(data, name, ex, depth, kind)
    elif kind in ("cfb", "doc", "xls", "ppt", "msg", "vba", "ooxml-encrypted"):
        _extract_cfb(data, name, ex, depth, kind)
    elif kind == "pdf":
        _extract_pdf(data, name, ex, depth)
    elif kind == "mime":
        ex.add(*[t for t in [decode_text(data)[0]] if t] if decode_text(data) else [])
        _extract_mime(data, name, ex, depth)
    elif kind in ("tar",):
        _extract_tar(data, name, ex, depth)
    elif kind in ("gzip", "tgz"):
        try:
            d = gzip.decompress(data)
        except (OSError, EOFError, zlib.error) as e:
            ex.issue("gzip", "%s：gzip 解压失败（CRC/截断）：%s" % (name or "gz", e))
            return
        ex.add(*_gz_names(data))
        inner = _strip_ext(name, (".tgz", ".gz")) + (".tar" if name.lower().endswith(".tgz") else "")
        _extract(d, inner, ex, depth + 1)
    elif kind in ("bz2", "tbz2"):
        try:
            d = bz2.decompress(data)
        except (OSError, EOFError, ValueError) as e:
            ex.issue("bz2", "%s：bzip2 解压失败：%s" % (name or "bz2", e))
            return
        _extract(d, _strip_ext(name, (".bz2", ".tbz2", ".tbz")), ex, depth + 1)
    elif kind in ("xz", "txz"):
        try:
            d = lzma.decompress(data)
        except (lzma.LZMAError, EOFError) as e:
            ex.issue("xz", "%s：xz 解压失败：%s" % (name or "xz", e))
            return
        _extract(d, _strip_ext(name, (".xz", ".txz")), ex, depth + 1)
    elif kind == "7z":
        files = None
        err = ""
        try:
            sz = SevenZip(data, ex.password)
            for p in sz.problems:
                ex.issue("7z", "%s：%s" % (name or "7z", p))
            files = [(n, d) for n, d in sz.files if d is not None]
            if sz.encrypted:
                ex.encrypted = True
                ex.decrypted = True
        except SevenZipError as e:
            err = str(e)
            if "password" in err or "7zAES" in err:
                ex.encrypted = True
        if files is None:
            files, err2 = _extract_7z_external(data, ex.password)
            if files is None:
                ex.encrypted_parts.append(name or "7z")
                ex.unver("%s：7z 无法解开（独立读取器：%s；%s）" % (name or "7z", err, err2))
                return
            ex.notes.append("7z 由外部工具解开（独立读取器：%s）" % err)
        for n, d in files:
            _member(d, "%s!%s" % (name or "7z", n), ex, depth)
    elif kind == "rar":
        try:
            files = rar5_store_members(data)
        except RarUnsupported as e:
            if "口令" in str(e):
                ex.encrypted = True
            files, err2 = _extract_7z_external(data, ex.password)
            if files is None:
                ex.unver("%s：RAR 无法解开（独立读取器：%s；%s）" % (name or "rar", e, err2))
                return
            if ex.encrypted:
                ex.decrypted = True
            ex.notes.append("RAR 由外部工具解开（独立读取器：%s）" % e)
        except ValueError as e:
            ex.issue("rar", "%s：%s" % (name or "rar", e))
            return
        for n, d in files:
            _member(d, "%s!%s" % (name or "rar", n), ex, depth)
    elif kind == "sqlite":
        _extract_sqlite(data, name, ex, depth)
    elif kind == "rtf":
        texts, prob = rtf_text(data)
        if prob:
            ex.issue("rtf", "%s：%s" % (name or "rtf", prob))
        ex.add(*texts)
        ex.add(data.decode("latin-1"))
    elif kind == "kdbx":
        _extract_kdbx(data, name, ex, depth)
    elif kind == "bplist":
        _extract_plist(data, name, ex)
    elif kind in IMAGE_KINDS:
        return   # 图片不抽文字（OCR 文本由 manifest.ocr_text 提供）
    elif kind in ("der", "pkcs12"):
        strs, err = der_strings(data)
        if err:
            ex.issue("der", "%s：DER 结构错误：%s" % (name or "der", err))
        ex.add(*strs)
        if kind == "pkcs12":
            ex.encrypted = True
            _extract_p12(data, name, ex)
    elif kind in TEXT_KINDS or kind == "text":
        _extract_text(data, name, ex, kind)
        if name.lower().endswith(".plist") and kind == "xml":
            _extract_plist(data, name, ex)
    elif kind in ("jks", "jceks"):
        _extract_jks(data, name, ex, kind)
    elif kind == "empty":
        return
    else:
        ex.add(*scan_strings(data))


def extract(data: bytes, name: str = "", password: Optional[str] = None,
            member_hook: Optional[Callable] = None) -> Extraction:
    """抽取文件全部可见/隐藏文本。

    data         文件字节
    name         文件名（用于判断 JSON/plist 等文本子类与嵌套成员命名）
    password     manifest 中的 password（zip / 7z / PDF / ECMA-376 / KDBX 解密）
    member_hook  可选回调 hook(成员路径, bytes, kind)：递归遇到嵌套成员时调用（validate 用来做嵌套成员的结构检查）
    返回 Extraction。
    """
    ex = Extraction(password=password, member_hook=member_hook)
    _extract(data, name, ex, 0)
    return ex


# ===========================================================================
# PKCS#12：解开 PBES2(PBKDF2 + AES-CBC) 加密的 SafeContents（OpenSSL 3 默认算法）
# ===========================================================================

def _der_children(b: bytes) -> List[Tuple[int, bytes]]:
    out = []
    p = 0
    while p < len(b):
        tag, cs, ln, nxt = _der_read(b, p)
        out.append((tag, b[cs:cs + ln]))
        p = nxt
    return out


def _oid(b: bytes) -> str:
    vals = []
    v = 0
    for c in b:
        v = (v << 7) | (c & 0x7F)
        if not c & 0x80:
            vals.append(v)
            v = 0
    if not vals:
        return ""
    first = vals[0]
    head = [min(first // 40, 2), first - 40 * min(first // 40, 2)]
    return ".".join(str(x) for x in head + vals[1:])


_AES_OIDS = {"2.16.840.1.101.3.4.1.2": 16, "2.16.840.1.101.3.4.1.22": 24, "2.16.840.1.101.3.4.1.42": 32}
_PRF = {"1.2.840.113549.2.7": "sha1", "1.2.840.113549.2.9": "sha256", "1.2.840.113549.2.10": "sha384",
        "1.2.840.113549.2.11": "sha512", "1.2.840.113549.2.8": "sha224"}


def _pbes2_decrypt(alg: bytes, enc: bytes, password: str) -> bytes:
    from . import aes as _aes
    kids = _der_children(alg)
    if _oid(kids[0][1]) != "1.2.840.113549.1.5.13":
        raise ValueError("非 PBES2 算法 %s（旧式 RC2/3DES 不支持）" % _oid(kids[0][1]))
    params = _der_children(kids[1][1])
    kdf = _der_children(params[0][1])
    if _oid(kdf[0][1]) != "1.2.840.113549.1.5.12":
        raise ValueError("不支持的 PBES2 口令派生函数 %s（只支持 PBKDF2，如 scrypt 不支持）" % _oid(kdf[0][1]))
    kp = _der_children(kdf[1][1])
    salt = kp[0][1]
    iters = int.from_bytes(kp[1][1], "big")
    prf = "sha1"
    for t, c in kp[2:]:
        if t == 0x30:
            prf = _PRF.get(_oid(_der_children(c)[0][1]), "sha1")
    encs = _der_children(params[1][1])
    eoid = _oid(encs[0][1])
    if eoid not in _AES_OIDS:
        raise ValueError("不支持的对称算法 %s" % eoid)
    iv = encs[1][1]
    key = hashlib.pbkdf2_hmac(prf, password.encode("utf-8"), salt, iters, _AES_OIDS[eoid])
    return _aes.cbc_decrypt(key, iv, enc)


_P12_MAC_HASH = {"1.3.14.3.2.26": "sha1", "2.16.840.1.101.3.4.2.4": "sha224", "2.16.840.1.101.3.4.2.1": "sha256",
                 "2.16.840.1.101.3.4.2.2": "sha384", "2.16.840.1.101.3.4.2.3": "sha512"}


def _p12_kdf(pw: bytes, salt: bytes, iterations: int, hname: str, n: int, ident: int = 3) -> bytes:
    """RFC 7292 附录 B.2 的 PKCS#12 口令派生；ident=3 派生 MAC 密钥。pw 为 BMPString（含结尾两字节 0）。"""
    u, v = hashlib.new(hname).digest_size, hashlib.new(hname).block_size

    def fill(b: bytes) -> bytes:
        """把 b 重复到 v 的整数倍长度（空串保持为空）。"""
        if not b:
            return b""
        size = v * ((len(b) + v - 1) // v)
        return (b * (size // len(b) + 1))[:size]

    d = bytes([ident]) * v
    i_buf = bytearray(fill(salt) + fill(pw))
    out = b""
    while len(out) < n:
        a = hashlib.new(hname, d + bytes(i_buf)).digest()
        for _ in range(iterations - 1):
            a = hashlib.new(hname, a).digest()
        out += a
        if len(out) < n and i_buf:
            b = int.from_bytes((a * (v // u + 1))[:v], "big")
            for j in range(0, len(i_buf), v):
                blk = (int.from_bytes(i_buf[j:j + v], "big") + b + 1) % (1 << (8 * v))
                i_buf[j:j + v] = blk.to_bytes(v, "big")
    return out[:n]


def _p12_mac_ok(top, auth: bytes, password: str) -> Optional[bool]:
    """核对 PFX 的 MacData：HMAC(PKCS#12 KDF 派生的密钥, AuthenticatedSafe)。
    返回 True / False；没有 MacData、算法不认识（如 PBMAC1）或结构读不懂时返回 None（不据此判断口令）。"""
    import hmac
    if len(top) < 3:
        return None
    try:
        md = _der_children(top[2][1])
        dinfo = _der_children(md[0][1])
        hname = _P12_MAC_HASH.get(_oid(_der_children(dinfo[0][1])[0][1]))
        digest, salt = dinfo[1][1], md[1][1]
        iters = int.from_bytes(md[2][1], "big") if len(md) > 2 else 1
    except Exception:  # noqa: BLE001
        return None
    if not hname or not 0 < iters <= 10_000_000:
        return None
    # 空口令有两种约定：BMPString 只含结尾 0（OpenSSL）或完全为空（部分实现），两种都试
    cands = [password.encode("utf-16-be") + b"\x00\x00"] + ([b""] if not password else [])
    for pw in cands:
        key = _p12_kdf(pw, salt, iters, hname, hashlib.new(hname).digest_size)
        if hmac.compare_digest(hmac.new(key, auth, hname).digest(), digest):
            return True
    return False


_P12_KEYBAG = "1.2.840.113549.1.12.10.1.1"
_P12_SHROUDED_KEYBAG = "1.2.840.113549.1.12.10.1.2"


def _is_pkcs8(der: bytes) -> bool:
    """PrivateKeyInfo ::= SEQUENCE { version INTEGER, privateKeyAlgorithm AlgorithmIdentifier, privateKey OCTET STRING, ... }，
    且整段正好是这一个 SEQUENCE（错误口令解出的随机字节几乎不可能满足）。"""
    try:
        top = _der_children(der)
        if len(top) != 1 or top[0][0] != 0x30:
            return False
        kids = _der_children(top[0][1])
        return len(kids) >= 3 and kids[0][0] == 0x02 and kids[1][0] == 0x30 and kids[2][0] == 0x04
    except Exception:  # noqa: BLE001
        return False


def _pkcs8_pem(der: bytes) -> str:
    """PKCS#8 PrivateKeyInfo 的 PEM 形式（与 openssl pkcs12 -nodes 输出的私钥块相同）。"""
    b = base64.b64encode(der).decode("ascii")
    return "-----BEGIN PRIVATE KEY-----\n%s\n-----END PRIVATE KEY-----" % "\n".join(b[i:i + 64] for i in range(0, len(b), 64))


def _p12_key_bags(safe_contents: bytes, name: str, ex: "Extraction", mac_ok: Optional[bool]) -> None:
    """SafeContents ::= SEQUENCE OF SafeBag；把 keyBag（明文 PKCS#8）与 pkcs8ShroudedKeyBag（PBES2 加密的 PKCS#8）
    还原成 PEM 私钥块加入抽取文本，这样 p12 / pfx 里的私钥可以按 private_key 埋设（值写 -----BEGIN PRIVATE KEY-----）。"""
    for _t, bag in _der_children(_der_children(safe_contents)[0][1]):
        kids = _der_children(bag)
        bid = _oid(kids[0][1]) if kids and kids[0][0] == 0x06 else ""
        if bid not in (_P12_KEYBAG, _P12_SHROUDED_KEYBAG) or len(kids) < 2:
            continue
        val = kids[1][1]          # [0] EXPLICIT 的内容：完整的 PrivateKeyInfo / EncryptedPrivateKeyInfo DER
        if bid == _P12_KEYBAG:
            der = val
        else:
            epki = _der_children(_der_children(val)[0][1])
            try:
                der = _pbes2_decrypt(epki[0][1], epki[1][1], ex.password)
            except ValueError as e:
                if "PBES2" in str(e) or "不支持" in str(e):
                    ex.unver("%s：私钥包未解开（%s）" % (name, e))
                    continue
                if mac_ok is None:
                    raise ValueError("私钥包解密失败，口令很可能不对：%s" % e)
                ex.issue("p12", "%s：私钥包解密失败：%s" % (name, e))
                continue
        if not _is_pkcs8(der):
            if mac_ok is None and bid == _P12_SHROUDED_KEYBAG:
                raise ValueError("私钥包解密结果不是 PKCS#8 结构，口令很可能不对")
            ex.issue("p12", "%s：私钥包内容不是 PKCS#8 PrivateKeyInfo" % name)
            continue
        ex.add(_pkcs8_pem(der))


def _extract_p12(data: bytes, name: str, ex: "Extraction") -> None:
    if ex.password is None:
        ex.encrypted_parts.append(name or "p12")
        ex.unver("%s：PKCS#12 未提供 password，加密的 SafeContents 无法核验" % (name or "文件"))
        return
    try:
        top = _der_children(_der_children(data)[0][1])
        ci = _der_children(top[1][1])
        auth = _der_children(ci[1][1])[0][1]   # [0] EXPLICIT OCTET STRING
        mac_ok = _p12_mac_ok(top, auth, ex.password)
        if mac_ok is False:
            raise ValueError("MacData 校验失败，口令不对")
        safes = _der_children(_der_children(auth)[0][1])
        okc = 0
        for tag, c in safes:
            parts = _der_children(c)
            oid = _oid(parts[0][1])
            if oid == "1.2.840.113549.1.7.1":            # data：明文 SafeContents（OpenSSL 把私钥包放在这里）
                o = _der_children(parts[1][1])[0]
                sc = o[1] if o[0] == 0x04 else b"".join(x for _t, x in _der_children(o[1]))
                _p12_key_bags(sc, name, ex, mac_ok)
            elif oid == "1.2.840.113549.1.7.6":          # encryptedData：PBES2 加密的 SafeContents
                ed = _der_children(_der_children(parts[1][1])[0][1])
                eci = _der_children(ed[1][1])
                alg = eci[1][1]
                encc = eci[2][1] if eci[2][0] == 0x80 else b"".join(x for _t, x in _der_children(eci[2][1]))
                plain = _pbes2_decrypt(alg, encc, ex.password)
                strs, err = der_strings(plain)
                if err and mac_ok is None:
                    # 没有 MacData 可核对：CBC 去填充碰巧合法（约 1/256）时错误口令也会走到这里，按口令不对处理
                    raise ValueError("解密结果不是合法 DER，口令很可能不对：%s" % err)
                if err:
                    ex.issue("der", "%s：解密后的 SafeContents DER 错误：%s" % (name, err))
                ex.add(*strs)
                if not err:
                    _p12_key_bags(plain, name, ex, mac_ok)
                okc += 1
        ex.decrypted = True
    except Exception as e:  # noqa: BLE001
        ex.encrypted_parts.append(name or "p12")
        ex.unver("%s：PKCS#12 加密内容无法解开：%s" % (name or "文件", e))


# ===========================================================================
# JKS / JCEKS
# ===========================================================================

def _extract_jks(data: bytes, name: str, ex: "Extraction", kind: str) -> None:
    """解析 JKS/JCEKS：别名、证书（DER 字符串）、完整性摘要（有口令时校验）、
    JKS 私钥条目（Sun KeyProtector，SHA-1 异或流）在有口令时解开。"""
    r = _B(data)
    try:
        r.bytes(4)   # 魔数（sniff 已判断）
        ver = struct.unpack(">I", r.bytes(4))[0]
        n = struct.unpack(">I", r.bytes(4))[0]
        if ver not in (1, 2):
            ex.issue("jks", "%s：未知 keystore 版本 %d" % (name, ver))

        def utf():
            ln = struct.unpack(">H", r.bytes(2))[0]
            return r.bytes(ln).decode("utf-8", "replace")

        def cert():
            if ver == 2:
                ex.add(utf())
            ln = struct.unpack(">I", r.bytes(4))[0]
            der = r.bytes(ln)
            strs, err = der_strings(der)
            if err:
                ex.issue("jks", "%s：证书 DER 结构错误：%s" % (name, err))
            ex.add(*strs)
        privs = []
        for _ in range(n):
            tag = struct.unpack(">I", r.bytes(4))[0]
            ex.add(utf())
            r.bytes(8)
            if tag == 1:
                ln = struct.unpack(">I", r.bytes(4))[0]
                privs.append(r.bytes(ln))
                nc = struct.unpack(">I", r.bytes(4))[0]
                for _c in range(nc):
                    cert()
            elif tag == 2:
                cert()
            elif tag == 3:   # JCEKS secret key（Java 序列化对象）
                ex.encrypted = True
                rest = data[r.p:]
                ex.add(*scan_strings(rest[:4096]))
                break
            else:
                ex.issue("jks", "%s：未知条目类型 %d" % (name, tag))
                break
        digest = data[-20:]
        if privs or tag == 3:
            ex.encrypted = True
        if ex.password is not None:
            pw = ex.password.encode("utf-16-be")
            if hashlib.sha1(pw + b"Mighty Aphrodite" + data[:-20]).digest() != digest:
                ex.issue("jks", "%s：keystore 完整性摘要与候选口令都不符" % name)
            elif kind == "jks":
                ok = True
                for blob in privs:
                    try:
                        epki = _der_children(_der_children(blob)[0][1])
                        enc = epki[1][1]
                        salt, body, chk = enc[:20], enc[20:-20], enc[-20:]
                        out = bytearray()
                        d = salt
                        while len(out) < len(body):
                            d = hashlib.sha1(pw + d).digest()
                            out += d
                        plain = bytes(a ^ b for a, b in zip(body, out))
                        if hashlib.sha1(pw + plain).digest() != chk:
                            ok = False
                            ex.issue("jks", "%s：私钥条目校验和不符（口令错误或数据损坏）" % name)
                        else:
                            ex.add(*der_strings(plain)[0])
                    except Exception as e:  # noqa: BLE001
                        ok = False
                        ex.issue("jks", "%s：私钥条目解析失败：%s" % (name, e))
                if privs and ok:
                    ex.decrypted = True
        elif privs:
            ex.encrypted_parts.append(name)
    except SevenZipError:
        ex.issue("jks", "%s：keystore 结构截断" % name)
