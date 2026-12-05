r"""PDF 写入器（纯标准库，按 ISO 32000-1 / PDF 1.7 手写对象、交叉引用表与加密）。

功能一览
--------
* 多页文本：中文用 Type0 + CIDFontType0 ``STSong-Light``（``UniGB-UCS2-H`` 编码，不嵌入字体，
  CIDSystemInfo Adobe/GB1/2，带完整 FontDescriptor 与 ``/ToUnicode`` CMap）；英文与 Latin-1 字符用
  标准 14 字体 Helvetica（WinAnsiEncoding，附 Widths）。同一行中英文混排时按字符自动切换字体。
* 自动换行与分页（按字体宽度估算：CJK 全角 1000/1000 em，Helvetica 用 AFM 标准宽度表），
  简单避头尾（，。等不出现在行首）。
* 简单表格（按列宽画网格线 + 单元格内自动换行，跨页时可重复表头）。
* 文档信息字典 Info（Title/Author/Subject/Keywords/Creator/Producer/CreationDate/ModDate 与自定义键；
  非 ASCII 用 UTF-16BE + BOM 的十六进制字符串）。
* 链接注释：URI 动作、Launch 动作（UNC 路径 / file: 规范 + /Win 字典）。
* 纯图片页（DCTDecode 嵌入调用方传入的 JPEG 字节，模拟扫描件；自动读取 SOF 得到宽高与分量数）。
* 书签（大纲），内容流可选 Flate 压缩。
* xref 表偏移精确（每条 20 字节），trailer 含 /Size /Root /Info /ID（由内容 MD5 确定性生成）。
* 标准安全处理器加密：RC4-128（V2 R3）与 AES-128（V4 R4 /AESV2），用户口令 / 所有者口令 / 权限 P。
* 每页页脚自动加测试标记（可关闭），文件头第二行另有 ``%TEST SAMPLE - FICTIONAL DATA`` 注释，加密后原始字节里也能找到标记。

快速示例
--------
>>> from fmtkit.pdf import PdfBuilder
>>> b = PdfBuilder()
>>> _ = b.info(title="网络设备巡检报告", author="张三")
>>> b.heading("一、概述")
['一、概述']
>>> _ = b.paragraph("本次巡检覆盖核心交换机 core-sw01（10.20.0.1），口令 Fake@2024。", keep=["Fake@2024"])
>>> _ = b.table([["设备", "IP"], ["core-sw01", "10.20.0.1"]], col_widths=[200, 150])
>>> _ = b.link(text="运维平台", uri="https://ops.example.com/")
>>> _ = b.launch(text="补丁", path=r"\\fs01.corp.example\share\x.exe")
>>> art = b.build(user_password="open123")
>>> art.ext, art.meta["encrypted"], "Fake@2024" in art.text
('pdf', True, True)
"""
from __future__ import annotations

import datetime as _dt
import hashlib
import struct
import urllib.parse
import zlib
from typing import Dict, Iterable, List, Optional, Sequence, Tuple, Union

from . import aes as _aes
from .common import DEFAULT_DT, TEST_MARKER, TEST_MARKER_LINE, Artifact, pdf_date, save

__all__ = [
    "PdfBuilder", "make_pdf", "jpeg_info", "text_width", "PAGE_SIZES", "PERMISSIONS",
    "permissions_value", "HELVETICA_WIDTHS",
]

# ---------------------------------------------------------------------------
# 常量
# ---------------------------------------------------------------------------

#: 常用页面尺寸（单位 pt，1pt = 1/72 英寸），均为纵向 (宽, 高)
PAGE_SIZES: Dict[str, Tuple[float, float]] = {
    "A3": (841.89, 1190.55),
    "A4": (595.28, 841.89),
    "A5": (419.53, 595.28),
    "B5": (498.9, 708.66),
    "LETTER": (612.0, 792.0),
    "LEGAL": (612.0, 1008.0),
}

# Helvetica AFM 宽度（1/1000 em），WinAnsiEncoding 码位 32..126 与 160..255
_HELV_ASCII = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,  # 32-47
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,  # 48-63
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,  # 64-79
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,  # 80-95
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,  # 96-111
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,       # 112-126
]
_HELV_LATIN1 = [
    278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 333,  # 160-175
    400, 584, 333, 333, 333, 556, 537, 278, 333, 333, 365, 556, 834, 834, 834, 611,  # 176-191
    667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278,  # 192-207
    722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611,  # 208-223
    556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278,  # 224-239
    556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500,  # 240-255
]
assert len(_HELV_ASCII) == 95 and len(_HELV_LATIN1) == 96

#: Helvetica 字符宽度表 {码位: 宽度(1/1000 em)}，码位即 Unicode（WinAnsi 与 Latin-1 在这些范围内一致）
HELVETICA_WIDTHS: Dict[int, int] = {}
for _i, _w in enumerate(_HELV_ASCII):
    HELVETICA_WIDTHS[32 + _i] = _w
for _i, _w in enumerate(_HELV_LATIN1):
    HELVETICA_WIDTHS[160 + _i] = _w

#: 权限名 -> P 的位（ISO 32000-1 表 22，位号从 1 开始）
PERMISSIONS: Dict[str, int] = {
    "print": 3, "modify": 4, "copy": 5, "annotate": 6,
    "fill_forms": 9, "extract_accessibility": 10, "assemble": 11, "print_high": 12,
}

# 标准安全处理器的 32 字节填充串（算法 2 步骤 a）
_PAD = bytes.fromhex("28BF4E5E4E758A4164004E56FFFA01082E2E00B6D0683E802F0CA9FE6453697A")

# STSong-Light 字体描述（与 Adobe 亚洲字体包 / iText 的 STSong-Light 度量一致）
_STSONG_DESC = {
    "Flags": 6, "FontBBox": [-25, -254, 1000, 880], "ItalicAngle": 0, "Ascent": 880,
    "Descent": -120, "CapHeight": 880, "StemV": 93,
}

# 避头尾：不出现在行首 / 行尾的标点
_NO_START = set("，。、；：？！）》」』】〕〉…—’”,.;:!?)]}%·")
_NO_END = set("（《「『【〔〈‘“([{")

# UniGB-UCS2-H 中"至少有一个码位有映射"的高字节（由 Adobe 的 UniGB-UCS2-H 统计得出）。
# 实测 poppler 遇到高字节完全没有映射的码位（如韩文 AC00、泰文 0E01、✓ 2713、私用区 E000）时会错位，
# 吞掉其后的若干字符；因此这类字符改用"占位码位 + ToUnicode 指回原字符"输出。
_MAPPED_HI = frozenset(list(range(0x00, 0x05)) + [0x1E] + list(range(0x20, 0x27)) + list(range(0x2E, 0xA0))
                       + [0xE8, 0xF9, 0xFA, 0xFE, 0xFF])
# 占位码位池：高字节 E8 中 UniGB-UCS2-H 没有映射的私用区码位（共 207 个）
_PLACEHOLDERS = (list(range(0xE800, 0xE816)) + list(range(0xE844, 0xE854)) + list(range(0xE856, 0xE864))
                 + list(range(0xE865, 0xE900)))


# ---------------------------------------------------------------------------
# PDF 对象模型与序列化
# ---------------------------------------------------------------------------

class Name(str):
    """PDF 名字对象（序列化为 /Xxx）。"""


class Ref:
    """间接引用 ``n 0 R``。"""
    __slots__ = ("num",)

    def __init__(self, num: int):
        self.num = num


class PStr:
    """PDF 字符串。data 为原始字节；hex=True 时以 <...> 输出。"""
    __slots__ = ("data", "hex")

    def __init__(self, data: bytes, hex: bool = False):
        self.data = data
        self.hex = hex


class Stream:
    """流对象：dict + 已经过滤（如已 Flate 压缩）的数据。/Length 序列化时自动填写。"""
    __slots__ = ("d", "data")

    def __init__(self, d: dict, data: bytes):
        self.d = d
        self.data = data


def _num(v: Union[int, float]) -> str:
    if isinstance(v, bool):
        raise TypeError("bool 不是数字")
    if isinstance(v, int):
        return str(v)
    r = round(float(v), 3)
    if r == int(r):
        return str(int(r))
    s = ("%.3f" % r).rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


def _name_bytes(n: str) -> bytes:
    out = bytearray()
    for b in n.encode("utf-8"):
        if b < 0x21 or b > 0x7E or b in b"#()<>[]{}/%":
            out += b"#%02X" % b
        else:
            out.append(b)
    return bytes(out)


def _lit(data: bytes) -> bytes:
    """字面字符串 (…) 转义。"""
    out = bytearray(b"(")
    for b in data:
        if b in (0x28, 0x29, 0x5C):
            out += b"\\" + bytes([b])
        elif b == 0x0A:
            out += b"\\n"
        elif b == 0x0D:
            out += b"\\r"
        elif b < 0x20 or b > 0x7E:
            out += b"\\%03o" % b
        else:
            out.append(b)
    out += b")"
    return bytes(out)


def _ser(o, sc=None) -> bytes:
    """序列化一个直接对象；sc 为字符串加密函数（bytes->bytes）或 None。"""
    if o is None:
        return b"null"
    if o is True:
        return b"true"
    if o is False:
        return b"false"
    if isinstance(o, Name):
        return b"/" + _name_bytes(o)
    if isinstance(o, Ref):
        return b"%d 0 R" % o.num
    if isinstance(o, (int, float)):
        return _num(o).encode("ascii")
    if isinstance(o, PStr):
        data = o.data
        if sc is not None:
            data = sc(data)
            return b"<" + data.hex().upper().encode("ascii") + b">"
        if o.hex:
            return b"<" + data.hex().upper().encode("ascii") + b">"
        return _lit(data)
    if isinstance(o, (list, tuple)):
        return b"[" + b" ".join(_ser(x, sc) for x in o) + b"]"
    if isinstance(o, dict):
        parts = [b"<<"]
        for k, v in o.items():
            parts.append(b"/" + _name_bytes(k) + b" " + _ser(v, sc))
        parts.append(b">>")
        return b"".join(parts)
    if isinstance(o, str):
        raise TypeError("请用 Name 或 PStr 包装字符串：%r" % o)
    raise TypeError("不能序列化的对象：%r" % (o,))


def _clean_info(v) -> str:
    """Info / 书签等"文本字符串"只去掉控制字符（UTF-16BE 可表示全部 Unicode，含超出 BMP 的字符）。"""
    return "".join(ch for ch in str(v) if ord(ch) >= 0x20 and not 0xD800 <= ord(ch) <= 0xDFFF
                   and not 0x7F <= ord(ch) < 0xA0)


def _text_str(s: str) -> PStr:
    """文本字符串：纯 ASCII 用字面串；否则 UTF-16BE + BOM 的十六进制串。"""
    if all(0x20 <= ord(c) < 0x7F for c in s):
        return PStr(s.encode("ascii"))
    return PStr(b"\xfe\xff" + s.encode("utf-16-be"), hex=True)


# ---------------------------------------------------------------------------
# 字体宽度与文本分段
# ---------------------------------------------------------------------------

def _is_helv(ch: str) -> bool:
    return ord(ch) in HELVETICA_WIDTHS


def _char_w(ch: str, font: str) -> int:
    """字符宽度（1/1000 em）。font: 'H' Helvetica / 'C' CJK。"""
    o = ord(ch)
    if font == "H":
        return HELVETICA_WIDTHS.get(o, 556)
    # CJK 字体：ASCII 对应 CID 1..95，W 数组里写入了与 Helvetica 相同的宽度；其他字符 DW=1000
    if 0x20 <= o <= 0x7E:
        return _HELV_ASCII[o - 32]
    return 1000


def _segments(s: str, font: str = "auto") -> List[Tuple[str, str]]:
    """把一行文字切成 [(字体, 片段)]；font: auto / helvetica / cjk。"""
    segs: List[Tuple[str, str]] = []
    for ch in s:
        if font == "cjk":
            f = "C"
        elif font == "helvetica":
            f = "H" if _is_helv(ch) else "C"
        else:
            f = "H" if _is_helv(ch) else "C"
        if segs and segs[-1][0] == f:
            segs[-1] = (f, segs[-1][1] + ch)
        else:
            segs.append((f, ch))
    return segs


def text_width(s: str, size: float = 11, font: str = "auto") -> float:
    """估算一行文字在给定字号下的宽度（pt）。

    s     文字
    size  字号（pt）
    font  "auto"（默认：ASCII/Latin-1 用 Helvetica，其他用 STSong-Light）/ "helvetica" / "cjk"
    返回  宽度（pt），与 PDF 阅读器按字体度量排版的结果一致
    """
    tot = 0
    for f, seg in _segments(s, font):
        tot += sum(_char_w(c, f) for c in seg)
    return tot * size / 1000.0


# ---------------------------------------------------------------------------
# JPEG
# ---------------------------------------------------------------------------

_SOF = {0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF}


def jpeg_info(data: bytes) -> dict:
    """读取 JPEG 的 SOF 段。

    data  JPEG 字节
    返回  {"width", "height", "components", "bits", "progressive", "adobe", "dpi"}；
          adobe 表示存在 APP14 "Adobe" 段（CMYK 时用于决定 /Decode 反相），dpi 为 JFIF 密度（无则 None）
    异常  ValueError：不是 JPEG、找不到 SOF、高度为 0（DNL）等
    """
    if data[:2] != b"\xff\xd8":
        raise ValueError("不是 JPEG（缺 SOI）")
    i, n = 2, len(data)
    adobe = False
    dpi = None
    while i < n:
        if data[i] != 0xFF:
            raise ValueError("JPEG 标记错误 @%d" % i)
        while i < n and data[i] == 0xFF:
            i += 1
        if i >= n:
            break
        m = data[i]
        i += 1
        if m in (0x01,) or 0xD0 <= m <= 0xD7:
            continue
        if m == 0xD9:
            break
        if i + 2 > n:
            break
        ln = struct.unpack(">H", data[i:i + 2])[0]
        seg = data[i + 2:i + ln]
        if m == 0xE0 and seg[:5] == b"JFIF\x00" and len(seg) >= 12:
            unit = seg[7]
            xd, yd = struct.unpack(">HH", seg[8:12])
            if unit == 1 and xd:
                dpi = (xd, yd or xd)
            elif unit == 2 and xd:
                dpi = (round(xd * 2.54), round((yd or xd) * 2.54))
        if m == 0xEE and seg[:5] == b"Adobe":
            adobe = True
        if m in _SOF:
            if len(seg) < 6:
                raise ValueError("SOF 段过短")
            bits = seg[0]
            h, w = struct.unpack(">HH", seg[1:5])
            nf = seg[5]
            if h == 0:
                raise ValueError("JPEG 高度为 0（DNL），不支持")
            return {"width": w, "height": h, "components": nf, "bits": bits,
                    "progressive": m in (0xC2, 0xC6, 0xCA, 0xCE), "adobe": adobe, "dpi": dpi,
                    "sof": m}
        if m == 0xDA:
            break
        i += ln
    raise ValueError("JPEG 中找不到 SOF 段")


# ---------------------------------------------------------------------------
# 加密（标准安全处理器）
# ---------------------------------------------------------------------------

def permissions_value(perms: Union[None, int, Iterable[str]] = None) -> int:
    """计算 /P 值（有符号 32 位整数）。

    perms  None=全部允许；int=直接使用（按 32 位有符号解释）；
           或权限名集合（PERMISSIONS 的键：print/modify/copy/annotate/fill_forms/
           extract_accessibility/assemble/print_high），只允许列出的操作
    返回   int，例如全部允许为 -4，只允许打印为 -3900
    """
    if isinstance(perms, int) and not isinstance(perms, bool):
        v = perms & 0xFFFFFFFF
    else:
        v = 0xFFFFF0C0  # 位 7、8 与 13-32 置 1（R>=3 要求），位 1、2 为 0
        names = list(PERMISSIONS) if perms is None else list(perms)
        for p in names:
            if p not in PERMISSIONS:
                raise ValueError("未知权限 %r；可选：%s" % (p, ", ".join(PERMISSIONS)))
            v |= 1 << (PERMISSIONS[p] - 1)
    v &= ~3
    return v - (1 << 32) if v & 0x80000000 else v


def _pw_bytes(pw: str) -> bytes:
    try:
        return pw.encode("latin-1")  # PDFDocEncoding 在可打印 Latin-1 范围内与之相同
    except UnicodeEncodeError:
        raise ValueError("R3/R4 口令必须是 PDFDocEncoding（Latin-1）字符，不支持中文口令：%r" % pw)


def _pad_pw(pw: str) -> bytes:
    b = _pw_bytes(pw)[:32]
    return b + _PAD[:32 - len(b)]


class _Security:
    """标准安全处理器：算法 1/2/3/4/5（ISO 32000-1 §7.6.3）。"""

    def __init__(self, method: str, user_pw: str, owner_pw: Optional[str], p: int, doc_id: bytes):
        self.method = method  # "rc4" / "aes128"
        self.n = 16
        self.p = p
        self.R = 3 if method == "rc4" else 4
        self.doc_id = doc_id
        self.user_pw = user_pw
        self.owner_pw = owner_pw if owner_pw not in (None, "") else user_pw
        self.O = self._compute_o(self.owner_pw, user_pw)
        self.key = self._compute_key(user_pw)
        self.U = self._compute_u()
        self._iv_counter = 0

    # 算法 3：所有者口令 O
    def _compute_o(self, owner: str, user: str) -> bytes:
        h = hashlib.md5(_pad_pw(owner)).digest()
        for _ in range(50):
            h = hashlib.md5(h[:self.n]).digest()
        key = h[:self.n]
        out = _aes.rc4(key, _pad_pw(user))
        for i in range(1, 20):
            out = _aes.rc4(bytes(b ^ i for b in key), out)
        return out

    # 算法 2：文件加密密钥
    def _compute_key(self, user: str) -> bytes:
        m = hashlib.md5()
        m.update(_pad_pw(user))
        m.update(self.O)
        m.update(struct.pack("<I", self.p & 0xFFFFFFFF))
        m.update(self.doc_id)
        # EncryptMetadata 为 true（默认），R4 也不追加 FFFFFFFF
        h = m.digest()
        for _ in range(50):
            h = hashlib.md5(h[:self.n]).digest()
        return h[:self.n]

    # 算法 5：用户口令 U（R>=3）
    def _compute_u(self) -> bytes:
        h = hashlib.md5(_PAD + self.doc_id).digest()
        out = _aes.rc4(self.key, h)
        for i in range(1, 20):
            out = _aes.rc4(bytes(b ^ i for b in self.key), out)
        # 后 16 字节为任意填充；用确定性值
        return out + hashlib.md5(b"fmtkit-U-pad" + out).digest()

    # 算法 1：对象密钥 + 加密
    def _obj_key(self, num: int, gen: int = 0) -> bytes:
        m = hashlib.md5()
        m.update(self.key)
        m.update(struct.pack("<I", num)[:3])
        m.update(struct.pack("<H", gen))
        if self.method == "aes128":
            m.update(b"sAlT")
        return m.digest()[:min(self.n + 5, 16)]

    def encrypt(self, num: int, data: bytes) -> bytes:
        k = self._obj_key(num)
        if self.method == "rc4":
            return _aes.rc4(k, data)
        self._iv_counter += 1
        iv = hashlib.md5(b"fmtkit-iv" + self.doc_id + struct.pack(">II", num, self._iv_counter)).digest()
        return iv + _aes.cbc_encrypt(k, iv, data, pad=True)

    def encrypt_dict(self) -> dict:
        d: dict = {"Filter": Name("Standard")}
        if self.method == "rc4":
            d.update({"V": 2, "R": 3, "Length": 128})
        else:
            d.update({"V": 4, "R": 4, "Length": 128,
                      "CF": {"StdCF": {"Type": Name("CryptFilter"), "CFM": Name("AESV2"),
                                       "AuthEvent": Name("DocOpen"), "Length": 16}},
                      "StmF": Name("StdCF"), "StrF": Name("StdCF"), "EncryptMetadata": True})
        d["O"] = PStr(self.O, hex=True)
        d["U"] = PStr(self.U, hex=True)
        d["P"] = self.p
        return d


# ---------------------------------------------------------------------------
# 页面
# ---------------------------------------------------------------------------

class _Page:
    def __init__(self, w: float, h: float, kind: str = "text", footer: bool = True):
        self.w = w
        self.h = h
        self.kind = kind          # "text" / "image"
        self.footer = footer
        self.ops: List[bytes] = []
        self.annots: List[dict] = []
        self.images: List[Tuple[str, bytes, dict]] = []  # (资源名, JPEG 字节, jpeg_info)
        self.lines: List[str] = []  # 本页绘制的文字（按绘制顺序）
        self.fonts: set = set()


def _rgb(color) -> Optional[Tuple[float, float, float]]:
    if color is None:
        return None
    if isinstance(color, (int, float)):
        return (float(color),) * 3
    if isinstance(color, str):
        c = color.lstrip("#")
        return tuple(int(c[i:i + 2], 16) / 255.0 for i in (0, 2, 4))  # type: ignore
    r, g, b = color
    if max(r, g, b) > 1:
        return (r / 255.0, g / 255.0, b / 255.0)
    return (float(r), float(g), float(b))


def _resolve_size(page_size, landscape: bool = False) -> Tuple[float, float]:
    if isinstance(page_size, str):
        key = page_size.upper()
        if key not in PAGE_SIZES:
            raise ValueError("未知页面尺寸 %r；可选 %s 或 (宽, 高)" % (page_size, ", ".join(PAGE_SIZES)))
        w, h = PAGE_SIZES[key]
    else:
        w, h = float(page_size[0]), float(page_size[1])
    if landscape and w < h:
        w, h = h, w
    return w, h


# ---------------------------------------------------------------------------
# 构建器
# ---------------------------------------------------------------------------

class PdfBuilder:
    """逐页构建 PDF 的构建器。

    坐标系：PDF 原生坐标，单位 pt，原点在页面左下角。``text/line/rect/link(rect=...)`` 用绝对坐标；
    ``heading/paragraph/table/link(text=...)`` 是"流式"排版，从上往下使用内部光标 ``cursor_y``，
    放不下时自动换页。

    参数
    ----
    page_size   "A4"（默认）/"A3"/"A5"/"B5"/"Letter"/"Legal" 或 (宽, 高) pt
    landscape   True 时横向
    margins     页边距 (上, 右, 下, 左) pt，默认 (56, 50, 56, 50)；也可给一个数
    footer      True（默认）每个文字页底部加测试标记页脚；False 不加
    footer_text 页脚模板，可用 {marker} {page} {pages}；默认 "{marker}  第 {page} / {pages} 页"
    non_bmp     超出 BMP 的字符（UniGB-UCS2-H 是 UCS-2，表示不了）的处理："replace"（默认，替换为
                replacement 并记录在 meta["replaced"]）或 "pua"（改用私用区占位码位输出，ToUnicode 指回原字符，
                可抽取出原字符，但阅读器显示为缺字形）
    unmapped    BMP 内、但所在高字节在 UniGB-UCS2-H 中完全无映射的字符（韩文、泰文、阿拉伯文、✓ 等 Dingbats、
                私用区字符）："placeholder"（默认，同上用占位码位 + ToUnicode，可抽取原字符，显示为缺字形，
                记录在 meta["placeholders"]）或 "replace"。占位码位共 207 个（U+E800 起），用完后按 replace 处理
    replacement non_bmp="replace" 时的替换字符，默认 "□"（U+25A1，GB2312 内有字形）
    lang        Catalog /Lang，默认 "zh-CN"；None 不写
    tounicode   True（默认）为中文字体写 /ToUnicode CMap（规范做法，PDFium/poppler/pypdf/Acrobat 按它抽取）；
                False 不写，阅读器改用内置 Adobe-GB1-UCS2 表（pdfminer.six 需要这样才能抽出中文，
                见文档"已知限制"）。non_bmp="pua" 依赖 ToUnicode，不能与 False 同用
    """

    def __init__(self, page_size="A4", landscape: bool = False, margins=None, footer: bool = True,
                 footer_text: Optional[str] = None, non_bmp: str = "replace", replacement: str = "□",
                 lang: Optional[str] = "zh-CN", tounicode: bool = True, unmapped: str = "placeholder"):
        self.page_w, self.page_h = _resolve_size(page_size, landscape)
        if margins is None:
            margins = (56, 50, 56, 50)
        if isinstance(margins, (int, float)):
            margins = (margins,) * 4
        self.mt, self.mr, self.mb, self.ml = [float(x) for x in margins]
        self.footer = footer
        self.footer_text = footer_text or "{marker}  第 {page} / {pages} 页"
        if non_bmp not in ("replace", "pua"):
            raise ValueError("non_bmp 只能是 'replace' 或 'pua'")
        self.non_bmp = non_bmp
        if unmapped not in ("placeholder", "replace"):
            raise ValueError("unmapped 只能是 'placeholder' 或 'replace'")
        if not tounicode:  # 占位码位依赖 ToUnicode
            if non_bmp == "pua":
                raise ValueError("non_bmp='pua' 需要 tounicode=True")
            unmapped = "replace"
        self.unmapped = unmapped
        self.tounicode = tounicode
        if len(replacement) != 1 or not (ord(replacement) in HELVETICA_WIDTHS or (
                (ord(replacement) >> 8) in _MAPPED_HI and not 0xE000 <= ord(replacement) <= 0xF8FF)):
            raise ValueError("replacement 必须是单个可直接输出的字符（ASCII/Latin-1 或 UniGB-UCS2-H 覆盖的 BMP 字符）")
        self.replacement = replacement
        self.lang = lang
        self.pages: List[_Page] = []
        self._cur: Optional[_Page] = None
        self.cursor_y = 0.0
        self._info: dict = {}
        self._outlines: List[Tuple[str, int, int, float]] = []  # (标题, 级别, 页序号, y)
        self._ph: Dict[str, int] = {}
        self.replaced: List[dict] = []
        self.warnings: List[str] = []
        self.links: List[dict] = []
        self.ocr_lines: List[str] = []
        self._extra_texts: List[str] = []

    # ------------------------------------------------------------------ 页面
    def page(self, page_size=None, landscape: bool = False, footer: Optional[bool] = None) -> "PdfBuilder":
        """开始新的文字页。

        page_size  本页尺寸（默认沿用构建器尺寸），同 __init__
        landscape  本页横向
        footer     本页是否加页脚（默认沿用构建器设置）
        返回       self（可链式调用）
        """
        if page_size is None and not landscape:
            w, h = self.page_w, self.page_h
        else:
            w, h = _resolve_size(page_size or (self.page_w, self.page_h), landscape)
        p = _Page(w, h, "text", self.footer if footer is None else footer)
        self.pages.append(p)
        self._cur = p
        self.cursor_y = h - self.mt
        return self

    @property
    def page_count(self) -> int:
        """当前已有页数。"""
        return len(self.pages)

    @property
    def content_width(self) -> float:
        """当前页去掉左右边距后的可用宽度（pt）。"""
        p = self._cur
        w = p.w if p else self.page_w
        return w - self.ml - self.mr

    def _page(self) -> _Page:
        if self._cur is None or self._cur.kind == "image":
            self.page()
        return self._cur  # type: ignore

    def _bottom(self) -> float:
        p = self._page()
        return self.mb + (14 if p.footer else 0)

    def _ensure(self, h: float) -> _Page:
        p = self._page()
        if self.cursor_y - h < self._bottom() and self.cursor_y < p.h - self.mt - 0.01:
            self.page(page_size=(p.w, p.h), footer=p.footer)
        return self._cur  # type: ignore

    def spacer(self, h: float) -> "PdfBuilder":
        """流式光标下移 h pt（不足时换页）。"""
        p = self._page()
        self.cursor_y -= h
        if self.cursor_y < self._bottom():
            self.page(page_size=(p.w, p.h), footer=p.footer)
        return self

    # ------------------------------------------------------------------ 文本处理
    def _prep(self, s, record: bool = True) -> str:
        """清理输入：去控制字符，制表符变空格；UniGB-UCS2-H 表示不了的字符按 non_bmp/unmapped 设置
        改用占位码位或替换。record=False 时不登记替换。"""
        s = "" if s is None else str(s)
        out = []
        for ch in s:
            o = ord(ch)
            if ch == "\t":
                out.append(" ")
            elif o < 0x20 or o == 0x7F or 0x80 <= o < 0xA0 or 0xD800 <= o <= 0xDFFF:
                continue
            elif o > 0xFFFF or (o not in HELVETICA_WIDTHS and
                                ((o >> 8) not in _MAPPED_HI or 0xE000 <= o <= 0xF8FF)):
                want_ph = (self.non_bmp == "pua") if o > 0xFFFF else (self.unmapped == "placeholder")
                if want_ph and (ch in self._ph or len(self._ph) < len(_PLACEHOLDERS)):
                    if ch not in self._ph:
                        self._ph[ch] = _PLACEHOLDERS[len(self._ph)]
                    out.append(ch)
                else:
                    if record:
                        self.replaced.append({
                            "char": ch, "codepoint": "U+%04X" % o, "replacement": self.replacement,
                            "page": len(self.pages) or 1,
                            "reason": "占位码位已用完" if want_ph else
                            ("UniGB-UCS2-H 不支持超出 BMP 的字符" if o > 0xFFFF
                             else "UniGB-UCS2-H 在该高字节无映射")})
                    out.append(self.replacement)
            else:
                out.append(ch)
        return "".join(out)

    def _code(self, ch: str) -> int:
        return self._ph.get(ch, ord(ch))

    def _show_ops(self, s: str, size: float, font: str, page: _Page) -> bytes:
        """生成一段 Tf/Tj 序列（不含 BT/ET 与定位）。"""
        out = []
        for f, seg in _segments(s, font):
            page.fonts.add(f)
            if f == "H":
                out.append(b"/F1 %s Tf " % _num(size).encode() + _lit(seg.encode("latin-1")) + b" Tj")
            else:
                hx = "".join("%04X" % self._code(c) for c in seg)
                out.append(b"/F2 %s Tf <" % _num(size).encode() + hx.encode("ascii") + b"> Tj")
        return b" ".join(out)

    def _draw_line(self, page: _Page, x: float, y: float, s: str, size: float, font: str = "auto",
                   color=None, bold: bool = False, record: bool = True, invisible: bool = False) -> float:
        if not s:
            return 0.0
        c = _rgb(color)
        ops = [b"q"]
        if c:
            ops.append(("%s %s %s rg" % tuple(_num(v) for v in c)).encode())
        ops.append(b"BT")
        if invisible:
            ops.append(b"3 Tr")
        elif bold:
            sw = _num(size * 0.03).encode()
            if c:
                ops.append(("%s %s %s RG" % tuple(_num(v) for v in c)).encode())
            ops.append(b"2 Tr " + sw + b" w")
        ops.append(("%s %s Td" % (_num(x), _num(y))).encode())
        ops.append(self._show_ops(s, size, font, page))
        ops.append(b"ET Q")
        page.ops.append(b" ".join(ops))
        if record:
            page.lines.append(s)
        return text_width(s, size, font)

    def _tokens(self, s: str, keep: Sequence[str]) -> List[str]:
        """切分为换行单元：拉丁词（连续非空格 Helvetica 字符）、空格、单个 CJK 字符、keep 中的整串。"""
        toks: List[str] = []
        i, n = 0, len(s)
        keep = sorted([k for k in keep if k], key=len, reverse=True)
        while i < n:
            hit = next((k for k in keep if s.startswith(k, i)), None)
            if hit:
                toks.append(hit)
                i += len(hit)
                continue
            ch = s[i]
            if ch == " ":
                toks.append(" ")
                i += 1
            elif _is_helv(ch):
                j = i
                while j < n and s[j] != " " and _is_helv(s[j]) and \
                        not any(s.startswith(k, j) for k in keep):
                    j += 1
                toks.append(s[i:j])
                i = j
            else:
                toks.append(ch)
                i += 1
        return toks

    def wrap(self, s: str, width: float, size: float = 11, font: str = "auto",
             first_indent: float = 0.0, keep: Sequence[str] = ()) -> List[str]:
        """把一段文字（不含换行符）按宽度折成多行。

        s             文字
        width         行宽（pt）
        size          字号
        font          字体选择（同 text_width）
        first_indent  首行缩进（pt）
        keep          不允许被折断的子串列表（例如埋设值），放不下时整体移到下一行
        返回          行列表（行首/行尾多余空格已去掉）
        """
        s = self._prep(s)
        toks = self._tokens(s, keep)
        lines: List[str] = []
        cur: List[str] = []
        cur_w = 0.0
        avail = width - first_indent

        def flush():
            nonlocal cur, cur_w, avail
            # 行尾避尾标点移到下一行
            carry: List[str] = []
            while len(cur) > 1 and cur[-1] in _NO_END:
                carry.insert(0, cur.pop())
            line = "".join(cur).rstrip(" ")
            lines.append(line)
            cur = carry
            cur_w = sum(text_width(t, size, font) for t in cur)
            avail = width

        for t in toks:
            tw = text_width(t, size, font)
            if t == " " and not cur:
                continue
            if cur_w + tw <= avail + 0.01:
                cur.append(t)
                cur_w += tw
                continue
            if t == " ":
                flush()
                continue
            if cur and len(t) == 1 and t in _NO_START and cur_w + tw <= avail + size * 1.05:
                cur.append(t)   # 避头：标点挤进本行
                cur_w += tw
                continue
            if cur:
                flush()
            if tw <= avail + 0.01:
                cur.append(t)
                cur_w += tw
                continue
            # 单个单元比整行还宽：按字符硬折。keep 里的整串不能静默折断（抽取时就不连续了），直接报错
            if t in keep:
                raise ValueError("keep 子串 %r 宽 %.1fpt，超过可用行宽 %.1fpt，无法保持连续；"
                                 "请加宽列、减小字号或改放正文段落" % (t, tw, avail))
            for ch in t:
                cw = text_width(ch, size, font)
                if cur and cur_w + cw > avail + 0.01:
                    flush()
                cur.append(ch)
                cur_w += cw
        if cur or not lines:
            line = "".join(cur).rstrip(" ")
            lines.append(line)
        return lines

    # ------------------------------------------------------------------ 绝对定位绘制
    def text(self, x: float, y: float, s: str, size: float = 11, font: str = "auto", color=None,
             bold: bool = False) -> float:
        """在当前页 (x, y) 处（基线左端，PDF 坐标）画一行文字，不换行。

        x, y   基线起点（pt，原点左下）
        s      文字（换行符会被去掉）
        size   字号
        font   "auto" / "helvetica" / "cjk"
        color  颜色：(r,g,b) 0-1 或 0-255、"#RRGGBB"、灰度数
        bold   用描边模拟粗体
        返回   文字宽度（pt）
        """
        p = self._page()
        s = self._prep(str(s).replace("\r", "").replace("\n", " "))
        return self._draw_line(p, x, y, s, size, font, color, bold)

    def line(self, x1: float, y1: float, x2: float, y2: float, width: float = 0.5, color=None) -> "PdfBuilder":
        """画直线（PDF 坐标）。width 线宽，color 颜色。"""
        p = self._page()
        c = _rgb(color)
        ops = "q %s w " % _num(width)
        if c:
            ops += "%s %s %s RG " % tuple(_num(v) for v in c)
        ops += "%s %s m %s %s l S Q" % (_num(x1), _num(y1), _num(x2), _num(y2))
        p.ops.append(ops.encode())
        return self

    def rect(self, x: float, y: float, w: float, h: float, stroke: bool = True, fill=None,
             width: float = 0.5, color=None) -> "PdfBuilder":
        """画矩形。(x, y) 左下角；stroke 是否描边；fill 填充色（None 不填充）；width 线宽；color 描边色。"""
        p = self._page()
        ops = "q %s w " % _num(width)
        c = _rgb(color)
        if c:
            ops += "%s %s %s RG " % tuple(_num(v) for v in c)
        f = _rgb(fill)
        if f:
            ops += "%s %s %s rg " % tuple(_num(v) for v in f)
        ops += "%s %s %s %s re " % (_num(x), _num(y), _num(w), _num(h))
        ops += ("B" if stroke else "f") if f else ("S" if stroke else "n")
        p.ops.append((ops + " Q").encode())
        return self

    # ------------------------------------------------------------------ 流式排版
    def _baseline(self, top: float, size: float, leading: float) -> float:
        return top - (leading - size) / 2.0 - size * 0.86

    def paragraph(self, s: str, size: float = 11, leading: Optional[float] = None, indent: float = 0.0,
                  align: str = "left", color=None, font: str = "auto", bold: bool = False,
                  space_after: Optional[float] = None, keep: Sequence[str] = (),
                  x: Optional[float] = None, width: Optional[float] = None) -> List[str]:
        """流式段落：自动换行、自动分页。文字中的 "\\n" 视为段内硬换行。

        s            文字
        size         字号（默认 11）
        leading      行距（默认 1.5 × size）
        indent       首行缩进（pt；中文常用 2 × size）
        align        "left" / "center" / "right"
        color, font, bold  同 text()
        space_after  段后距（默认 0.5 × size）
        keep         不允许折断的子串（埋设值放这里可保证抽取时连续）
        x, width     自定义左边界与宽度（默认按页边距）
        返回         实际绘制的行列表
        """
        leading = leading or size * 1.5
        drawn: List[str] = []
        for part in str(s).replace("\r\n", "\n").replace("\r", "\n").split("\n"):
            p = self._page()
            x0 = self.ml if x is None else x
            wid = (p.w - self.ml - self.mr) if width is None else width
            lines = self.wrap(part, wid, size, font, first_indent=indent, keep=keep)
            for li, ln in enumerate(lines):
                p = self._ensure(leading)
                base = self._baseline(self.cursor_y, size, leading)
                lx = x0 + (indent if li == 0 else 0)
                if align in ("center", "right"):
                    tw = text_width(ln, size, font)
                    avail = wid - (indent if li == 0 else 0)
                    lx += (avail - tw) / 2.0 if align == "center" else (avail - tw)
                self._draw_line(p, lx, base, ln, size, font, color, bold)
                self.cursor_y -= leading
                drawn.append(ln)
        self.cursor_y -= size * 0.5 if space_after is None else space_after
        return drawn

    def heading(self, s: str, level: int = 1, size: Optional[float] = None, bookmark: bool = True,
                align: str = "left", color=None) -> List[str]:
        """标题：加粗、较大字号，可选生成书签。

        s         标题文字
        level     1/2/3（字号 18/15/13）
        size      自定义字号
        bookmark  是否加入文档大纲（书签）
        返回      实际绘制的行列表
        """
        size = size or {1: 18, 2: 15, 3: 13}.get(level, 12)
        if self._cur is not None and self._cur.kind == "text" and \
                self.cursor_y < self._cur.h - self.mt - 1:
            self.cursor_y -= size * 0.5
        self._ensure(size * 1.4 * 2)  # 标题不孤立在页底
        p = self._page()
        if bookmark:
            self._outlines.append((self._prep(s, record=False), level, self.pages.index(p), self.cursor_y))
        return self.paragraph(s, size=size, leading=size * 1.4, bold=True, align=align, color=color,
                              space_after=size * 0.4)

    def table(self, rows: Sequence[Sequence], col_widths: Optional[Sequence[float]] = None,
              x: Optional[float] = None, y: Optional[float] = None, size: float = 10,
              padding: float = 4, line_width: float = 0.5, header: bool = True,
              repeat_header: bool = True, header_fill=0.88, align: Optional[Sequence[str]] = None,
              keep: Sequence[str] = ()) -> dict:
        """画简单表格（网格线 + 文字，单元格内自动换行，跨页自动续表）。

        rows          二维列表，单元格转为 str（None 为空）
        col_widths    列宽列表（pt）；全部 ≤1 时视为占可用宽度的比例；None 时等分可用宽度
        x             表格左边（默认左边距）
        y             表格顶边（PDF 坐标；默认当前流式光标）
        size          字号
        padding       单元格内边距
        line_width    网格线宽
        header        第一行是否表头（灰底、加粗）
        repeat_header 跨页时是否在新页重复表头
        header_fill   表头底色（灰度或颜色），None 不填充
        align         每列对齐 "l"/"c"/"r" 列表
        keep          单元格内不允许折断的子串
        返回          {"pages": [页序号...], "rows": 行数, "bottom": 结束时光标 y}
        """
        rows = [["" if c is None else str(c) for c in r] for r in rows]
        if not rows:
            return {"pages": [], "rows": 0, "bottom": self.cursor_y}
        ncol = max(len(r) for r in rows)
        rows = [r + [""] * (ncol - len(r)) for r in rows]
        p = self._page()
        avail = p.w - self.ml - self.mr
        if col_widths is None:
            cw = [avail / ncol] * ncol
        else:
            cw = [float(w) for w in col_widths]
            if len(cw) < ncol:
                rest = max(avail - sum(cw), 20 * (ncol - len(cw)))
                cw += [rest / (ncol - len(cw))] * (ncol - len(cw))
            cw = cw[:ncol]
            if all(w <= 1.0 for w in cw):
                cw = [w * avail for w in cw]
        x0 = self.ml if x is None else x
        if x0 + sum(cw) > p.w + 0.01:
            self.warnings.append("表格宽度 %.1f 超出页面" % sum(cw))
        if y is not None:
            self.cursor_y = y
        leading = size * 1.35
        al = list(align or []) + ["l"] * ncol
        # 预先折行
        wrapped = []
        for r in rows:
            cells = [self.wrap(c, max(w - 2 * padding, size), size, keep=keep) for c, w in zip(r, cw)]
            h = max(len(c) for c in cells) * leading + 2 * padding
            wrapped.append((cells, h))
        pages_used: List[int] = []
        block: List[Tuple[float, float]] = []  # 本页已画行的 (top, h)

        def draw_grid(page: _Page):
            if not block:
                return
            top = block[0][0]
            bottom = block[-1][0] - block[-1][1]
            ops = ["q %s w" % _num(line_width)]
            ys = [b[0] for b in block] + [bottom]
            for yy in ys:
                ops.append("%s %s m %s %s l" % (_num(x0), _num(yy), _num(x0 + sum(cw)), _num(yy)))
            xx = x0
            for w in [0.0] + cw:
                xx += w
                ops.append("%s %s m %s %s l" % (_num(xx), _num(top), _num(xx), _num(bottom)))
            ops.append("S Q")
            page.ops.append(" ".join(ops).encode())

        def draw_row(page: _Page, cells, h, is_header):
            top = self.cursor_y
            if is_header and header_fill is not None:
                f = _rgb(header_fill)
                page.ops.append(("q %s %s %s rg %s %s %s %s re f Q" % (
                    *(_num(v) for v in f), _num(x0), _num(top - h), _num(sum(cw)), _num(h))).encode())
            cx = x0
            for ci, (lines, w) in enumerate(zip(cells, cw)):
                for li, ln in enumerate(lines):
                    base = self._baseline(top - padding - li * leading, size, leading)
                    lx = cx + padding
                    a = al[ci]
                    if a in ("c", "center", "r", "right"):
                        tw = text_width(ln, size)
                        inner = w - 2 * padding
                        lx += (inner - tw) / 2.0 if a in ("c", "center") else inner - tw
                    self._draw_line(page, lx, base, ln, size, bold=is_header)
                cx += w
            block.append((top, h))
            self.cursor_y -= h

        page = self._page()
        for ri, (cells, h) in enumerate(wrapped):
            if self.cursor_y - h < self._bottom() and block:
                draw_grid(page)
                block.clear()
                self.page(page_size=(page.w, page.h), footer=page.footer)
                page = self._cur  # type: ignore
                if header and repeat_header and ri > 0:
                    draw_row(page, wrapped[0][0], wrapped[0][1], True)
            elif self.cursor_y - h < self._bottom() and not block and \
                    self.cursor_y < page.h - self.mt - 0.01:
                self.page(page_size=(page.w, page.h), footer=page.footer)
                page = self._cur  # type: ignore
            if h > page.h - self.mt - self._bottom():
                self.warnings.append("表格第 %d 行高于整页，超出部分会被裁切" % (ri + 1))
            idx = self.pages.index(page)
            if idx not in pages_used:
                pages_used.append(idx)
            draw_row(page, cells, h, header and ri == 0)
        draw_grid(page)
        self.cursor_y -= size * 0.8
        return {"pages": pages_used, "rows": len(rows), "bottom": self.cursor_y}

    # ------------------------------------------------------------------ 链接注释
    def _annot(self, rect, action: dict, border: bool) -> dict:
        p = self._page()
        x1, y1, x2, y2 = [float(v) for v in rect]
        a = {"Type": Name("Annot"), "Subtype": Name("Link"),
             "Rect": [min(x1, x2), min(y1, y2), max(x1, x2), max(y1, y2)],
             "Border": [0, 0, 1 if border else 0], "H": Name("I"), "A": action}
        p.annots.append(a)
        return a

    def _flow_link_text(self, text: str, size: float, color) -> Tuple[float, float, float, float]:
        p = self._ensure(size * 1.5)
        text = self._prep(text.replace("\n", " "))
        base = self._baseline(self.cursor_y, size, size * 1.5)
        w = self._draw_line(p, self.ml, base, text, size, color=color)
        p.ops.append(("q 0.5 w %s %s %s RG %s %s m %s %s l S Q" % (
            *(_num(v) for v in (_rgb(color) or (0.0, 0.0, 0.0))), _num(self.ml), _num(base - size * 0.12),
            _num(self.ml + w), _num(base - size * 0.12))).encode())
        self.cursor_y -= size * 1.5 + size * 0.3
        return (self.ml, base - size * 0.25, self.ml + w, base + size * 0.9)

    def link(self, rect=None, uri: Optional[str] = None, text: Optional[str] = None, size: float = 11,
             color=(0, 0, 0.8), border: bool = False) -> Tuple[float, float, float, float]:
        """加 URI 链接注释（/S /URI）。

        rect    (x1, y1, x2, y2) 注释区域（PDF 坐标）；为 None 时必须给 text
        uri     目标 URI（http/https/mailto/file 或 UNC 等）；非 ASCII 字符按 RFC 3986 百分号编码
        text    给出时在流式光标处画一行带下划线的文字，并以其外框作为注释区域
        size    text 字号
        color   text 颜色
        border  是否显示注释边框
        返回    注释矩形
        """
        if not uri:
            raise ValueError("link() 需要 uri")
        if rect is None:
            if not text:
                raise ValueError("link() 需要 rect 或 text")
            rect = self._flow_link_text(text, size, color)
        u = urllib.parse.quote(uri, safe=":/?#[]@!$&'()*+,;=%~-._\\")
        self._annot(rect, {"Type": Name("Action"), "S": Name("URI"), "URI": PStr(u.encode("ascii"))},
                    border)
        self.links.append({"kind": "uri", "uri": u, "page": len(self.pages),
                           "rect": tuple(round(float(v), 2) for v in rect)})
        return tuple(rect)  # type: ignore

    def launch(self, rect=None, path: Optional[str] = None, text: Optional[str] = None,
               params: Optional[str] = None, operation: Optional[str] = None,
               new_window: bool = True, size: float = 11, color=(0.7, 0, 0),
               border: bool = False) -> Tuple[float, float, float, float]:
        """加 Launch 动作链接注释（/S /Launch）。

        path       目标：Windows 路径 / UNC（如 \\\\fs01.corp.example\\share\\x.exe）、相对路径，
                   或 file: URL（如 file://fs01.corp.example/share/x.exe）
                   * 普通路径：/F 为文件规范字典（/F 平台无关形式，反斜杠转为 /，UNC 为 //server/share/…；
                     /UF 为 Unicode 原样），并附 /Win << /F 原始 Windows 路径 /P 参数 /O 操作 >>
                   * file: URL：/F 为 << /FS /URL /F (file:…) >>，不写 /Win
        params     /Win /P 启动参数
        operation  /Win /O（"open" 或 "print"）
        new_window /NewWindow
        rect/text/size/color/border  同 link()
        返回       注释矩形
        """
        if not path:
            raise ValueError("launch() 需要 path")
        if rect is None:
            if not text:
                raise ValueError("launch() 需要 rect 或 text")
            rect = self._flow_link_text(text, size, color)
        if path.lower().startswith("file:"):
            u = urllib.parse.quote(path, safe=":/?#[]@!$&'()*+,;=%~-._")
            fs = {"Type": Name("Filespec"), "FS": Name("URL"), "F": PStr(u.encode("ascii"))}
            act = {"Type": Name("Action"), "S": Name("Launch"), "F": fs, "NewWindow": bool(new_window)}
            rec = {"kind": "launch", "path": path, "filespec": u}
        else:
            indep = path.replace("\\", "/")
            if len(indep) >= 2 and indep[1] == ":" and indep[0].isalpha():  # C:\x -> /C/x
                indep = "/" + indep[0] + indep[2:]
            fs = {"Type": Name("Filespec"), "F": _text_str(indep) if not indep.isascii() else
                  PStr(indep.encode("ascii")), "UF": _text_str(path)}
            win: dict = {"F": PStr(path.encode("latin-1", "replace")) if all(ord(c) < 256 for c in path)
                         else _text_str(path)}
            if params:
                win["P"] = _text_str(params)
            if operation:
                win["O"] = PStr(operation.encode("ascii"))
            act = {"Type": Name("Action"), "S": Name("Launch"), "F": fs, "Win": win,
                   "NewWindow": bool(new_window)}
            rec = {"kind": "launch", "path": path, "filespec": indep, "params": params}
        self._annot(rect, act, border)
        rec.update({"page": len(self.pages), "rect": tuple(round(float(v), 2) for v in rect)})
        self.links.append(rec)
        return tuple(rect)  # type: ignore

    # ------------------------------------------------------------------ 图片页
    def image_page(self, jpeg: bytes, page_size=None, dpi: Optional[float] = None, fit: bool = True,
                   margin: float = 0.0, ocr_text: Optional[Sequence[str]] = None,
                   ocr_layer: bool = False, footer: bool = False) -> dict:
        """新增一页只含一张 JPEG 图片（DCTDecode，原字节嵌入）的页面，模拟扫描件。

        jpeg       JPEG 字节（baseline 或 progressive；1/3/4 分量 -> DeviceGray/RGB/CMYK）
        page_size  页面尺寸；"image" 表示按图片像素与 dpi 定页面大小；None 用构建器尺寸
        dpi        page_size="image" 时使用的分辨率（默认取 JFIF 密度，没有则 200）
        fit        True 时等比缩放铺满页面（留 margin）并居中；False 时按 dpi 原尺寸居中
        margin     图片四周留白（pt）
        ocr_text   图片里"写着"的文字（仅登记到 meta["ocr_lines"]，供 manifest 的 ocr_text 使用）
        ocr_layer  True 时把 ocr_text 以不可见文字（3 Tr）叠加在页面上（"可搜索扫描件"），
                   此时这些文字可被抽取并计入 texts
        footer     是否在该页画测试标记页脚（默认否：保持纯图片页）
        返回       jpeg_info() 的结果加上 "page" 页序号
        """
        info = jpeg_info(jpeg)
        if info["components"] not in (1, 3, 4):
            raise ValueError("不支持 %d 分量的 JPEG" % info["components"])
        d = dpi or (info["dpi"][0] if info["dpi"] else 200)
        nat_w = info["width"] * 72.0 / d
        nat_h = info["height"] * 72.0 / d
        if page_size == "image":
            w, h = nat_w + 2 * margin, nat_h + 2 * margin
        elif page_size is None:
            w, h = self.page_w, self.page_h
        else:
            w, h = _resolve_size(page_size)
        p = _Page(w, h, "image", footer)
        self.pages.append(p)
        self._cur = p
        if fit:
            sc = min((w - 2 * margin) / info["width"], (h - 2 * margin) / info["height"])
            iw, ih = info["width"] * sc, info["height"] * sc
        else:
            iw, ih = nat_w, nat_h
        ix, iy = (w - iw) / 2.0, (h - ih) / 2.0
        name = "Im%d" % (len(self.pages))
        p.images.append((name, bytes(jpeg), info))
        p.ops.append(("q %s 0 0 %s %s %s cm /%s Do Q" % (_num(iw), _num(ih), _num(ix), _num(iy), name)).encode())
        lines = [self._prep(t) for t in (ocr_text or [])]
        self.ocr_lines.extend(lines)
        if ocr_layer and lines:
            size = 10.0
            yy = h - self.mt
            for ln in lines:
                self._draw_line(p, self.ml, yy, ln, size, invisible=True)
                yy -= size * 1.6
        res = dict(info)
        res["page"] = len(self.pages) - 1
        return res

    # ------------------------------------------------------------------ 文档信息
    def info(self, title: Optional[str] = None, author: Optional[str] = None, subject: Optional[str] = None,
             keywords: Optional[str] = None, creator: Optional[str] = None, producer: Optional[str] = None,
             created: Optional[_dt.datetime] = None, modified: Optional[_dt.datetime] = None,
             **custom) -> "PdfBuilder":
        """设置文档信息字典 Info。

        title/author/subject/keywords/creator/producer  字符串；非 ASCII 自动用 UTF-16BE+BOM
        created   CreationDate（datetime；默认 fmtkit.common.DEFAULT_DT，naive 按 +08:00）
        modified  ModDate（默认同 created）
        **custom  自定义键（如 Company="澜川商业银行股份有限公司"），键名需是合法 PDF 名字
        默认值：Creator="fmtkit PdfBuilder"，Producer="fmtkit"，Keywords 未给时为 TEST_MARKER
        """
        for k, v in (("Title", title), ("Author", author), ("Subject", subject), ("Keywords", keywords),
                     ("Creator", creator), ("Producer", producer)):
            if v is not None:
                self._info[k] = _clean_info(v)
        if created is not None:
            self._info["CreationDate"] = created
        if modified is not None:
            self._info["ModDate"] = modified
        for k, v in custom.items():
            self._info[k] = _clean_info(v)
        return self

    # ------------------------------------------------------------------ 输出
    def build(self, compress: bool = True, user_password: Optional[str] = None,
              owner_password: Optional[str] = None, encryption: str = "aes128",
              permissions: Union[None, int, Iterable[str]] = None,
              path=None) -> Artifact:
        """生成 PDF（构建器本身不被修改，可多次调用，同参数结果字节一致）。

        compress        内容流与 ToUnicode CMap 是否 Flate 压缩（JPEG 始终原样 DCTDecode）
        user_password   用户口令（打开口令）；None 且 owner_password 也为 None 时不加密；
                        "" 表示无需口令即可打开但受权限限制（需配 owner_password）
        owner_password  所有者口令；None/"" 时与用户口令相同（规范算法 3 步骤 a）
        encryption      "aes128"（V4 R4 /AESV2，默认）或 "rc4"（V2 R3 RC4-128）
        permissions     权限：None 全部允许，或权限名列表，或 /P 整数（见 permissions_value）
        path            给出时同时写盘
        返回            Artifact(data, texts, ext="pdf", meta)：
                        texts  所有绘制文字（逐行）、页脚、Info 值、书签、URI、Launch 路径
                        meta   pages, page_texts, page_kinds, encrypted, encryption, user_password,
                               owner_password, P, id, replaced, warnings, links, ocr_lines, fonts
        """
        if not self.pages:
            self.page()
        enc_method = None
        if user_password is not None or owner_password is not None:
            em = encryption.lower().replace("-", "").replace("_", "")
            if em in ("aes128", "aes", "aesv2"):
                enc_method = "aes128"
            elif em in ("rc4", "rc4128", "rc4v2"):
                enc_method = "rc4"
            else:
                raise ValueError("encryption 只能是 'aes128' 或 'rc4'（AES-256/R6 未实现）")
        npages = len(self.pages)

        # ---- 页脚（不修改构建器状态）
        footers: List[Optional[Tuple[bytes, str]]] = []
        footer_fonts: List[set] = []
        for i, p in enumerate(self.pages):
            if not p.footer:
                footers.append(None)
                footer_fonts.append(set())
                continue
            s = self._prep(self.footer_text.format(marker=TEST_MARKER_LINE, page=i + 1, pages=npages),
                           record=False)
            tmp = _Page(p.w, p.h)
            size = 8.0
            tw = text_width(s, size)
            self._draw_line(tmp, (p.w - tw) / 2.0, self.mb * 0.5, s, size, color=0.4, record=False)
            footers.append((tmp.ops[0], s))
            footer_fonts.append(tmp.fonts)

        # ---- 收集用到的 CJK 码位
        used_h = any(("H" in p.fonts) or ("H" in ff) for p, ff in zip(self.pages, footer_fonts))
        used_c = any(("C" in p.fonts) or ("C" in ff) for p, ff in zip(self.pages, footer_fonts))
        codes: Dict[int, str] = {}
        for p in self.pages:
            for ln in p.lines:
                self._collect_codes(ln, codes)
        for f in footers:
            if f:
                self._collect_codes(f[1], codes)
        # 页面上也可能有未记录（record=False）的 CJK 文本——都经过 _show_ops，统一扫描十六进制串
        for p in self.pages:
            for op in p.ops:
                self._collect_hex_codes(op, codes)
        for f in footers:
            if f:
                self._collect_hex_codes(f[0], codes)

        def flate(d: dict, data: bytes) -> Stream:
            if compress:
                d["Filter"] = Name("FlateDecode")
                data = zlib.compress(data, 9)
            return Stream(d, data)

        # ---- 分配对象
        objs: Dict[int, object] = {}
        nxt = [0]

        def alloc() -> int:
            nxt[0] += 1
            return nxt[0]

        cat_n, pages_n, info_n = alloc(), alloc(), alloc()
        font_res: dict = {}
        if used_h:
            f1 = alloc()
            objs[f1] = {"Type": Name("Font"), "Subtype": Name("Type1"), "BaseFont": Name("Helvetica"),
                        "Encoding": Name("WinAnsiEncoding"), "FirstChar": 32, "LastChar": 255,
                        "Widths": [HELVETICA_WIDTHS.get(c, 0) for c in range(32, 256)]}
            font_res["F1"] = Ref(f1)
        if used_c:
            f2, cid_n, fd_n = alloc(), alloc(), alloc()
            objs[f2] = {"Type": Name("Font"), "Subtype": Name("Type0"),
                        "BaseFont": Name("STSong-Light-UniGB-UCS2-H"), "Encoding": Name("UniGB-UCS2-H"),
                        "DescendantFonts": [Ref(cid_n)]}
            if self.tounicode:
                tu_n = alloc()
                objs[f2]["ToUnicode"] = Ref(tu_n)
            objs[cid_n] = {"Type": Name("Font"), "Subtype": Name("CIDFontType0"),
                           "BaseFont": Name("STSong-Light"),
                           "CIDSystemInfo": {"Registry": PStr(b"Adobe"), "Ordering": PStr(b"GB1"),
                                             "Supplement": 2},
                           "FontDescriptor": Ref(fd_n), "DW": 1000, "W": [1, list(_HELV_ASCII)]}
            fd = {"Type": Name("FontDescriptor"), "FontName": Name("STSong-Light")}
            fd.update(_STSONG_DESC)
            objs[fd_n] = fd
            if self.tounicode:
                objs[tu_n] = flate({}, _tounicode_cmap(codes))
            font_res["F2"] = Ref(f2)
        fonts_n = alloc()
        objs[fonts_n] = font_res

        page_nums: List[int] = []
        page_texts: List[List[str]] = []
        for i, p in enumerate(self.pages):
            pn, cn = alloc(), alloc()
            page_nums.append(pn)
            ops = list(p.ops)
            if footers[i]:
                ops.append(footers[i][0])
            content = b"\n".join(ops) + b"\n"
            objs[cn] = flate({}, content)
            res: dict = {}
            if p.fonts or footer_fonts[i]:
                res["Font"] = Ref(fonts_n)
            pset = [Name("PDF")]
            if p.fonts or footer_fonts[i]:
                pset.append(Name("Text"))
            if p.images:
                xo = {}
                for name, data, ji in p.images:
                    im = alloc()
                    cs = {1: "DeviceGray", 3: "DeviceRGB", 4: "DeviceCMYK"}[ji["components"]]
                    d = {"Type": Name("XObject"), "Subtype": Name("Image"), "Width": ji["width"],
                         "Height": ji["height"], "ColorSpace": Name(cs), "BitsPerComponent": ji["bits"],
                         "Filter": Name("DCTDecode")}
                    if ji["components"] == 4 and ji["adobe"]:
                        d["Decode"] = [1, 0, 1, 0, 1, 0, 1, 0]
                    objs[im] = Stream(d, data)
                    xo[name] = Ref(im)
                res["XObject"] = xo
                pset.append(Name("ImageB") if any(j[2]["components"] == 1 for j in p.images) else Name("ImageC"))
            res["ProcSet"] = pset
            pd = {"Type": Name("Page"), "Parent": Ref(pages_n), "MediaBox": [0, 0, p.w, p.h],
                  "Resources": res, "Contents": Ref(cn)}
            if p.annots:
                arefs = []
                for a in p.annots:
                    an = alloc()
                    a2 = dict(a)
                    a2["P"] = Ref(pn)
                    objs[an] = a2
                    arefs.append(Ref(an))
                pd["Annots"] = arefs
            objs[pn] = pd
            lines = list(p.lines)
            if footers[i]:
                lines.append(footers[i][1])
            page_texts.append(lines)
        objs[pages_n] = {"Type": Name("Pages"), "Kids": [Ref(n) for n in page_nums], "Count": npages}

        # ---- 书签
        cat = {"Type": Name("Catalog"), "Pages": Ref(pages_n)}
        outline_titles = []
        if self._outlines:
            root = alloc()
            items = [alloc() for _ in self._outlines]
            for k, (title, lvl, pidx, yy) in enumerate(self._outlines):
                it = {"Title": _text_str(title), "Parent": Ref(root),
                      "Dest": [Ref(page_nums[pidx]), Name("XYZ"), 0, round(yy, 2), 0]}
                if k > 0:
                    it["Prev"] = Ref(items[k - 1])
                if k < len(items) - 1:
                    it["Next"] = Ref(items[k + 1])
                objs[items[k]] = it
                outline_titles.append(title)
            objs[root] = {"Type": Name("Outlines"), "First": Ref(items[0]), "Last": Ref(items[-1]),
                          "Count": len(items)}
            cat["Outlines"] = Ref(root)
            cat["PageMode"] = Name("UseOutlines")
        if self.lang:
            cat["Lang"] = PStr(self.lang.encode("ascii"))
        cat["ViewerPreferences"] = {"DisplayDocTitle": True}
        objs[cat_n] = cat

        # ---- Info
        inf = dict(self._info)
        created = inf.pop("CreationDate", None) or DEFAULT_DT
        modified = inf.pop("ModDate", None) or created
        inf.setdefault("Creator", "fmtkit PdfBuilder")
        inf.setdefault("Producer", "fmtkit")
        inf.setdefault("Keywords", TEST_MARKER)
        info_d: dict = {}
        order = ["Title", "Author", "Subject", "Keywords", "Creator", "Producer"]
        for k in order + sorted(k for k in inf if k not in order):
            if k in inf:
                info_d[k] = _text_str(inf[k])
        info_d["CreationDate"] = PStr(pdf_date(created).encode("ascii"))
        info_d["ModDate"] = PStr(pdf_date(modified).encode("ascii"))
        objs[info_n] = info_d

        nobj = nxt[0]
        # ---- 文件 ID：未加密对象内容的 MD5（确定性）
        h = hashlib.md5()
        for n in range(1, nobj + 1):
            h.update(_obj_bytes(n, objs[n], None))
        doc_id = h.digest()

        sec = None
        enc_n = None
        if enc_method:
            sec = _Security(enc_method, user_password or "", owner_password, permissions_value(permissions),
                            doc_id)
            enc_n = nobj + 1
            nobj = enc_n

        # ---- 写文件
        out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n%" + TEST_MARKER.encode() + b" fmtkit\n")
        offsets = [0] * (nobj + 1)
        for n in range(1, nobj + 1):
            offsets[n] = len(out)
            if n == enc_n:
                out += _obj_bytes(n, sec.encrypt_dict(), None)  # type: ignore
            else:
                out += _obj_bytes(n, objs[n], sec)
        xref = len(out)
        out += b"xref\n0 %d\n" % (nobj + 1)
        out += b"0000000000 65535 f\r\n"
        for n in range(1, nobj + 1):
            out += b"%010d 00000 n\r\n" % offsets[n]
        trailer = {"Size": nobj + 1, "Root": Ref(cat_n), "Info": Ref(info_n),
                   "ID": [PStr(doc_id, hex=True), PStr(doc_id, hex=True)]}
        if enc_n:
            trailer["Encrypt"] = Ref(enc_n)
        out += b"trailer\n" + _ser(trailer) + b"\nstartxref\n%d\n%%%%EOF\n" % xref
        data = bytes(out)

        # ---- texts / meta
        texts: List[str] = []
        for pt in page_texts:
            texts.extend(pt)
        for k in order + sorted(k for k in inf if k not in order):
            if k in inf:
                texts.append(inf[k])
        texts.extend(outline_titles)
        for l in self.links:
            texts.append(l.get("uri") or l.get("path"))
            if l.get("kind") == "launch" and l.get("filespec") and l["filespec"] != l["path"]:
                texts.append(l["filespec"])
            if l.get("params"):
                texts.append(l["params"])
        seen = set()
        texts = [t for t in texts if t and not (t in seen or seen.add(t))]
        meta = {
            "pages": npages,
            "page_texts": page_texts,
            "page_kinds": [p.kind for p in self.pages],
            "encrypted": bool(sec),
            "encryption": enc_method,
            "user_password": user_password if sec else None,
            "owner_password": (sec.owner_pw if sec else None),
            "P": sec.p if sec else None,
            "id": doc_id.hex(),
            "replaced": list(self.replaced),
            "placeholders": [{"char": c, "codepoint": "U+%04X" % ord(c), "code": "%04X" % v}
                             for c, v in self._ph.items()],
            "warnings": list(self.warnings),
            "links": [dict(l) for l in self.links],
            "fonts": (["Helvetica"] if "F1" in font_res else []) +
                     (["STSong-Light/UniGB-UCS2-H"] if "F2" in font_res else []),
            "info": {**{k: v for k, v in inf.items()}, "CreationDate": pdf_date(created),
                     "ModDate": pdf_date(modified)},
        }
        if self.ocr_lines:
            meta["ocr_lines"] = list(self.ocr_lines)
        art = Artifact(data=data, texts=texts, ext="pdf", meta=meta)
        save(art, path)
        return art

    def _collect_codes(self, s: str, codes: Dict[int, str]) -> None:
        for f, seg in _segments(s):
            if f == "C":
                for ch in seg:
                    codes[self._code(ch)] = ch

    def _collect_hex_codes(self, op: bytes, codes: Dict[int, str]) -> None:
        import re
        inv = {v: k for k, v in self._ph.items()}
        for m in re.finditer(rb"<([0-9A-F]+)> Tj", op):
            hx = m.group(1).decode()
            for i in range(0, len(hx), 4):
                c = int(hx[i:i + 4], 16)
                if c not in codes:
                    codes[c] = inv.get(c, chr(c))


def _obj_bytes(n: int, o, sec: Optional[_Security]) -> bytes:
    sc = (lambda b: sec.encrypt(n, b)) if sec else None
    if isinstance(o, Stream):
        data = sec.encrypt(n, o.data) if sec else o.data
        d = dict(o.d)
        d["Length"] = len(data)
        return b"%d 0 obj\n" % n + _ser(d, sc) + b"\nstream\n" + data + b"\nendstream\nendobj\n"
    return b"%d 0 obj\n" % n + _ser(o, sc) + b"\nendobj\n"


def _tounicode_cmap(codes: Dict[int, str]) -> bytes:
    """生成 ToUnicode CMap：连续码位（同一高字节内、Unicode 也连续）用 bfrange，其余 bfchar。"""
    items = sorted(codes.items())
    ranges: List[Tuple[int, int, str]] = []
    singles: List[Tuple[int, str]] = []
    i = 0
    while i < len(items):
        c0, u0 = items[i]
        j = i
        if ord(u0) <= 0xFFFF:
            while j + 1 < len(items):
                c1, u1 = items[j + 1]
                if c1 == items[j][0] + 1 and (c1 >> 8) == (c0 >> 8) and ord(u1) <= 0xFFFF \
                        and ord(u1) == ord(items[j][1]) + 1:
                    j += 1
                else:
                    break
        if j > i:
            ranges.append((c0, items[j][0], u0))
        else:
            singles.append((c0, u0))
        i = j + 1

    def u16(s: str) -> str:
        return s.encode("utf-16-be").hex().upper()

    lines = [
        "/CIDInit /ProcSet findresource begin",
        "12 dict begin",
        "begincmap",
        "/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def",
        "/CMapName /Adobe-Identity-UCS def",
        "/CMapType 2 def",
        "1 begincodespacerange",
        "<0000> <FFFF>",
        "endcodespacerange",
    ]
    for k in range(0, len(ranges), 100):
        chunk = ranges[k:k + 100]
        lines.append("%d beginbfrange" % len(chunk))
        for a, b, u in chunk:
            lines.append("<%04X> <%04X> <%s>" % (a, b, u16(u)))
        lines.append("endbfrange")
    for k in range(0, len(singles), 100):
        chunk = singles[k:k + 100]
        lines.append("%d beginbfchar" % len(chunk))
        for a, u in chunk:
            lines.append("<%04X> <%s>" % (a, u16(u)))
        lines.append("endbfchar")
    lines += ["endcmap", "CMapName currentdict /CMap defineresource pop", "end", "end", ""]
    return "\n".join(lines).encode("ascii")


# ---------------------------------------------------------------------------
# 便捷函数
# ---------------------------------------------------------------------------

def make_pdf(pages: Sequence, title: Optional[str] = None, author: Optional[str] = None,
             subject: Optional[str] = None, keywords: Optional[str] = None,
             creator: Optional[str] = None, producer: Optional[str] = None,
             created: Optional[_dt.datetime] = None, modified: Optional[_dt.datetime] = None,
             page_size="A4", footer: bool = True, path=None, info_extra: Optional[dict] = None,
             **build_kwargs) -> Artifact:
    """用声明式结构一次生成 PDF。

    pages  列表，每个元素是一页（内容超长会自动续页）：
           * str：一段或多段文字（"\\n\\n" 分段）
           * bytes：JPEG，生成纯图片页
           * list：块列表，块可以是
               str                                   段落
               {"heading": "…", "level": 1}
               {"paragraph": "…", "size": 11, "indent": 22, "keep": [...]}
               {"table": rows, "col_widths": [...], "header": True}
               {"link": "https://…", "text": "显示文字"}
               {"launch": r"\\\\fs01.corp.example\\share\\x.exe", "text": "…", "params": "…"}
               {"text": "…", "x": 50, "y": 700, "size": 11}   绝对定位
               {"spacer": 12}
               {"image": jpeg_bytes, "ocr_text": [...], "ocr_layer": False}  纯图片页
    title … modified  文档信息（见 PdfBuilder.info）
    page_size, footer  见 PdfBuilder
    info_extra         自定义 Info 键
    path               写盘路径
    **build_kwargs     传给 build()：compress / user_password / owner_password / encryption / permissions
    返回 Artifact
    """
    b = PdfBuilder(page_size=page_size, footer=footer)
    b.info(title=title, author=author, subject=subject, keywords=keywords, creator=creator,
           producer=producer, created=created, modified=modified, **(info_extra or {}))
    for pg in pages:
        if isinstance(pg, (bytes, bytearray)):
            b.image_page(bytes(pg))
            continue
        if isinstance(pg, dict) and "image" in pg:
            b.image_page(pg["image"], ocr_text=pg.get("ocr_text"), ocr_layer=pg.get("ocr_layer", False))
            continue
        b.page()
        blocks = [pg] if isinstance(pg, (str, dict)) else list(pg)
        for blk in blocks:
            if isinstance(blk, str):
                for para in blk.split("\n\n"):
                    b.paragraph(para)
            elif isinstance(blk, (bytes, bytearray)):
                b.image_page(bytes(blk))
            elif "heading" in blk:
                b.heading(blk["heading"], level=blk.get("level", 1))
            elif "paragraph" in blk:
                kw = {k: v for k, v in blk.items() if k != "paragraph"}
                b.paragraph(blk["paragraph"], **kw)
            elif "table" in blk:
                kw = {k: v for k, v in blk.items() if k != "table"}
                b.table(blk["table"], **kw)
            elif "link" in blk:
                b.link(uri=blk["link"], text=blk.get("text") or blk["link"], rect=blk.get("rect"))
            elif "launch" in blk:
                b.launch(path=blk["launch"], text=blk.get("text") or blk["launch"], rect=blk.get("rect"),
                         params=blk.get("params"))
            elif "image" in blk:
                b.image_page(blk["image"], ocr_text=blk.get("ocr_text"), ocr_layer=blk.get("ocr_layer", False))
            elif "spacer" in blk:
                b.spacer(blk["spacer"])
            elif "text" in blk:
                b.text(blk["x"], blk["y"], blk["text"], size=blk.get("size", 11), font=blk.get("font", "auto"))
            else:
                raise ValueError("无法识别的块：%r" % (list(blk),))
    return b.build(path=path, **build_kwargs)
